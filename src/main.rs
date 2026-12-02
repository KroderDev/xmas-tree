mod banner;
mod cli;
mod color;
mod i18n;
mod renderer;
mod snow;
mod terminal;
mod tree;
mod welcome;

use std::io;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use cli::{Config, ParseOutcome};
use color::Theme;
use i18n::Lang;
use renderer::{RenderMode, Renderer, write_fg};
use snow::SnowField;
use terminal::{KeyEvent, TerminalGuard, is_stdout_tty, query_terminal_size};
use tree::TreeModel;
use welcome::{WelcomeContent, clip_ansi_line};

struct Layout {
    total_cols: usize,
    total_rows: usize,
    canvas_rows: usize,
    tree_cols: usize,
    panel_cols: usize,
    gap_cols: usize,
    left_pad: usize,
    top_pad: usize,
    show_panel: bool,
    show_footer: bool,
}

fn compute_layout(
    term_cols: usize,
    term_rows: usize,
    fullscreen: bool,
    requested_height: Option<usize>,
    want_panel: bool,
    want_footer: bool,
) -> Layout {
    let total_cols = term_cols.max(20);
    let max_rows = if fullscreen {
        term_rows.max(10)
    } else {
        let auto_h = (term_rows.saturating_sub(2)).clamp(12, 24);
        requested_height
            .map(|h| h.min(term_rows.saturating_sub(1).max(10)))
            .unwrap_or(auto_h)
    };

    let show_footer = want_footer && max_rows >= 12;
    let body_rows = if show_footer {
        max_rows.saturating_sub(1)
    } else {
        max_rows
    };

    let show_panel = want_panel && total_cols >= 66 && body_rows >= 10;

    if !show_panel {
        return Layout {
            total_cols,
            total_rows: max_rows,
            canvas_rows: body_rows,
            tree_cols: total_cols,
            panel_cols: 0,
            gap_cols: 0,
            left_pad: 0,
            top_pad: 0,
            show_panel: false,
            show_footer,
        };
    }

    let gap_cols = 3usize;
    let ideal_tree_cols = ((body_rows as f32) * 1.80).round() as usize;

    if fullscreen {
        // Keep the tree lush and the welcome card gracefully nearby even on ultrawide monitors
        let max_panel = 56usize;
        let min_panel = 34usize;
        let panel_cols = ((total_cols * 42) / 100).clamp(min_panel, max_panel);
        let avail_for_tree = total_cols.saturating_sub(panel_cols + gap_cols);
        let tree_cols = ideal_tree_cols.min(avail_for_tree).max(24);
        let block_w = tree_cols + gap_cols + panel_cols;
        let left_pad = total_cols.saturating_sub(block_w) / 2;

        Layout {
            total_cols,
            total_rows: max_rows,
            canvas_rows: body_rows,
            tree_cols,
            panel_cols,
            gap_cols,
            left_pad,
            top_pad: 0,
            show_panel: true,
            show_footer,
        }
    } else {
        // Inline MOTD / CachyOS greeting: snug side-by-side right from left margin
        let max_tree = total_cols.saturating_sub(36 + gap_cols).max(24);
        let tree_cols = ideal_tree_cols.clamp(28, max_tree.max(28));
        let panel_cols = total_cols
            .saturating_sub(tree_cols + gap_cols)
            .clamp(24, 62);

        Layout {
            total_cols,
            total_rows: max_rows,
            canvas_rows: body_rows,
            tree_cols,
            panel_cols,
            gap_cols,
            left_pad: 0,
            top_pad: 0,
            show_panel: true,
            show_footer,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compose_frame(
    renderer: &Renderer,
    layout: &Layout,
    panel_lines: &[String],
    theme: &Theme,
    lang: Lang,
    render_mode: RenderMode,
    point_count: usize,
    fps_actual: f32,
    fps_target: u32,
    render_ms: f32,
    paused: bool,
    show_stats: bool,
    out: &mut Vec<u8>,
) {
    out.clear();

    // Vertically center the welcome panel alongside the 3D tree
    let panel_offset = if layout.show_panel && panel_lines.len() < layout.canvas_rows {
        (layout.canvas_rows - panel_lines.len()) / 2
    } else {
        0
    };

    for row in 0..layout.canvas_rows {
        if layout.top_pad > 0 && row < layout.top_pad {
            out.extend_from_slice(b"\x1b[K\r\n");
            continue;
        }
        if layout.left_pad > 0 {
            for _ in 0..layout.left_pad {
                out.push(b' ');
            }
        }

        renderer.encode_row(row, out);

        if layout.show_panel {
            for _ in 0..layout.gap_cols {
                out.push(b' ');
            }
            if row >= panel_offset {
                let p_idx = row - panel_offset;
                if let Some(line) = panel_lines.get(p_idx) {
                    out.extend_from_slice(line.as_bytes());
                }
            }
        }

        // Clear to end of line to prevent leftover artifacts after resize
        out.extend_from_slice(b"\x1b[0m\x1b[K");

        let is_last = row + 1 == layout.canvas_rows && !layout.show_footer;
        if !is_last {
            out.extend_from_slice(b"\r\n");
        }
    }

    if layout.show_footer {
        write_footer(
            out,
            layout.total_cols,
            theme,
            lang,
            render_mode,
            point_count,
            fps_actual,
            fps_target,
            render_ms,
            paused,
            show_stats,
        );
        out.extend_from_slice(b"\x1b[0m\x1b[K");
    }
}

#[allow(clippy::too_many_arguments)]
fn write_footer(
    out: &mut Vec<u8>,
    max_cols: usize,
    theme: &Theme,
    lang: Lang,
    render_mode: RenderMode,
    point_count: usize,
    fps_actual: f32,
    fps_target: u32,
    render_ms: f32,
    paused: bool,
    show_stats: bool,
) {
    let mut line = Vec::with_capacity(200);
    line.push(b' ');
    write_fg(&mut line, theme.ui_border);
    line.extend_from_slice("★ ".as_bytes());
    write_fg(&mut line, theme.ui_title);
    line.extend_from_slice(theme.name(lang).as_bytes());
    write_fg(&mut line, theme.ui_muted);

    if show_stats {
        let stats = format!(
            " · {} pts · {:.0}/{} FPS ({:.2}ms) · {} · {} cols",
            point_count,
            fps_actual,
            fps_target,
            render_ms,
            render_mode.label(),
            max_cols,
        );
        line.extend_from_slice(stats.as_bytes());
    } else {
        let hints = lang.footer_hints(paused, fps_target, render_mode.label());
        line.extend_from_slice(hints.as_bytes());
    }
    line.extend_from_slice(b"\x1b[0m");

    let clipped = clip_ansi_line(&String::from_utf8_lossy(&line), max_cols);
    out.extend_from_slice(clipped.as_bytes());
}

fn run(cfg: Config) -> io::Result<()> {
    let stdout_is_tty = is_stdout_tty();
    let static_only = cfg.once || !stdout_is_tty;

    // Generate >= 15,500-point 3D tree cloud and 3D snowfall
    let tree = TreeModel::generate(cfg.points);
    let mut snow = SnowField::new(cfg.snow_flakes);
    let mut lang = cfg.lang;
    let mut welcome = WelcomeContent::load(&cfg.welcome_source, lang, cfg.show_ip);
    let show_footer = cfg.show_footer && !static_only;
    let height = cfg.height.or_else(|| {
        welcome
            .fastfetch_rows()
            .map(|rows| rows.max(14) + usize::from(show_footer))
    });

    let (mut term_cols, mut term_rows) = resolve_size(&cfg);
    let mut theme_id = cfg.theme;
    let mut render_mode = cfg.render_mode;
    let mut snow_enabled = cfg.snow;
    let mut show_welcome = !welcome.is_none();
    let mut show_stats = cfg.show_stats;
    let mut paused = false;
    let mut speed = cfg.speed;

    let mut layout = compute_layout(
        term_cols,
        term_rows,
        cfg.fullscreen,
        height,
        show_welcome,
        show_footer,
    );

    let mut renderer = Renderer::new(layout.tree_cols, layout.canvas_rows, render_mode);
    let mut panel_lines = if layout.show_panel {
        welcome.render_lines(
            theme_id.palette(),
            lang,
            layout.panel_cols,
            layout.canvas_rows,
            cfg.title.as_deref(),
            &cfg.motd_extra,
        )
    } else {
        Vec::new()
    };

    let mut frame_buf = Vec::with_capacity(64 * 1024);

    if static_only {
        renderer.render_scene(
            &tree,
            if snow_enabled { Some(&snow) } else { None },
            theme_id.palette(),
            cfg.initial_angle,
            0.0,
        );
        compose_frame(
            &renderer,
            &layout,
            &panel_lines,
            theme_id.palette(),
            lang,
            render_mode,
            tree.point_count(),
            cfg.fps as f32,
            cfg.fps,
            0.0,
            false,
            show_stats,
            &mut frame_buf,
        );
        let mut guard = TerminalGuard::enter(false, false)?;
        guard.present_frame(&frame_buf, layout.total_rows)?;
        return Ok(());
    }

    let mut guard = TerminalGuard::enter(cfg.fullscreen, true)?;

    let mut target_fps = cfg.fps;
    let mut frame_period = Duration::from_secs_f64(1.0 / (target_fps as f64));
    let start_time = Instant::now();
    let mut last_tick = start_time;
    let mut last_stats_refresh = start_time;
    let mut angle = cfg.initial_angle;
    let mut fps_ema = target_fps as f32;
    let mut render_ms_ema = 1.0f32;
    let mut panel_dirty = false;

    loop {
        if guard.should_shutdown() {
            break;
        }

        let frame_start = Instant::now();
        let dt = (frame_start - last_tick).as_secs_f32().min(0.1);
        last_tick = frame_start;
        let elapsed = (frame_start - start_time).as_secs_f32();

        if dt > 0.0005 {
            let inst_fps = (1.0 / dt).min(240.0);
            fps_ema = fps_ema * 0.90 + inst_fps * 0.10;
        }

        // Poll keyboard controls (non-blocking)
        let mut should_exit = false;
        while let Some(key) = guard.poll_key() {
            match key {
                KeyEvent::CtrlC | KeyEvent::Esc => {
                    should_exit = true;
                    break;
                }
                KeyEvent::Enter if cfg.exit_on_key => {
                    should_exit = true;
                    break;
                }
                KeyEvent::Char(c) => match c {
                    'q' | 'Q' => {
                        should_exit = true;
                        break;
                    }
                    '1' => {
                        theme_id = color::ThemeId::Classic;
                        panel_dirty = true;
                    }
                    '2' => {
                        theme_id = color::ThemeId::Frost;
                        panel_dirty = true;
                    }
                    '3' => {
                        theme_id = color::ThemeId::Neon;
                        panel_dirty = true;
                    }
                    't' | 'T' => {
                        theme_id = theme_id.next();
                        panel_dirty = true;
                    }
                    'r' | 'R' => {
                        render_mode = render_mode.toggle();
                        renderer.resize(layout.tree_cols, layout.canvas_rows, render_mode);
                    }
                    's' | 'S' => snow_enabled = !snow_enabled,
                    'w' | 'W' => {
                        if !welcome.is_none() {
                            show_welcome = !show_welcome;
                            panel_dirty = true;
                            layout = compute_layout(
                                term_cols,
                                term_rows,
                                cfg.fullscreen,
                                height,
                                show_welcome,
                                cfg.show_footer,
                            );
                            renderer.resize(layout.tree_cols, layout.canvas_rows, render_mode);
                        }
                    }
                    'l' | 'L' => {
                        lang = lang.toggle();
                        panel_dirty = true;
                    }
                    'p' | 'P' | ' ' => paused = !paused,
                    '+' | '=' => speed = (speed + 0.18).min(4.0),
                    '-' | '_' => speed = (speed - 0.18).max(-4.0),
                    '[' => {
                        target_fps = target_fps.saturating_sub(5).max(cli::MIN_FPS);
                        frame_period = Duration::from_secs_f64(1.0 / (target_fps as f64));
                    }
                    ']' => {
                        target_fps = (target_fps + 5).min(cli::MAX_FPS);
                        frame_period = Duration::from_secs_f64(1.0 / (target_fps as f64));
                    }
                    'i' | 'I' => show_stats = !show_stats,
                    _ if cfg.exit_on_key => {
                        should_exit = true;
                        break;
                    }
                    _ => {}
                },
                _ if cfg.exit_on_key => {
                    should_exit = true;
                    break;
                }
                _ => {}
            }
        }
        if should_exit {
            break;
        }

        // Dynamic terminal resize detection (both via SIGWINCH and live ioctl check)
        let sig_resized = guard.take_resized();
        let (now_cols, now_rows) = resolve_size(&cfg);
        if sig_resized || now_cols != term_cols || now_rows != term_rows {
            term_cols = now_cols;
            term_rows = now_rows;
            layout = compute_layout(
                term_cols,
                term_rows,
                cfg.fullscreen,
                height,
                show_welcome,
                cfg.show_footer,
            );
            renderer.resize(layout.tree_cols, layout.canvas_rows, render_mode);
            panel_dirty = true;
        }

        // Refresh live server metrics (uptime, RAM, disk, load) every 2 seconds
        if frame_start.duration_since(last_stats_refresh) >= Duration::from_secs(2) {
            welcome.refresh_dynamic();
            last_stats_refresh = frame_start;
            panel_dirty = true;
        }

        if panel_dirty {
            panel_lines = if layout.show_panel {
                welcome.render_lines(
                    theme_id.palette(),
                    lang,
                    layout.panel_cols,
                    layout.canvas_rows,
                    cfg.title.as_deref(),
                    &cfg.motd_extra,
                )
            } else {
                Vec::new()
            };
            panel_dirty = false;
        }

        // Advance continuous 3D rotation & 3D snowfall
        if !paused {
            angle = (angle + speed * dt) % std::f32::consts::TAU;
            if snow_enabled {
                snow.update(dt, elapsed);
            }
        }

        // Render 3D scene + Z-buffer + glow + snow
        let theme = theme_id.palette();
        renderer.render_scene(
            &tree,
            if snow_enabled { Some(&snow) } else { None },
            theme,
            angle,
            elapsed,
        );

        compose_frame(
            &renderer,
            &layout,
            &panel_lines,
            theme,
            lang,
            render_mode,
            tree.point_count(),
            fps_ema,
            target_fps,
            render_ms_ema,
            paused,
            show_stats,
            &mut frame_buf,
        );

        let compute_ms = frame_start.elapsed().as_secs_f32() * 1000.0;
        render_ms_ema = render_ms_ema * 0.85 + compute_ms * 0.15;

        guard.present_frame(&frame_buf, layout.total_rows)?;

        // Optional timed MOTD exit (leaves final clean frame in inline mode without hint bar)
        if let Some(limit) = cfg.duration {
            if elapsed >= limit {
                if !cfg.fullscreen && layout.show_footer {
                    // Redraw final inline frame with footer cleared so shell greeting looks spotless
                    let mut clean_layout = layout;
                    clean_layout.show_footer = false;
                    // Overwrite last footer line with spaces while keeping tree intact
                    compose_frame(
                        &renderer,
                        &clean_layout,
                        &panel_lines,
                        theme,
                        lang,
                        render_mode,
                        tree.point_count(),
                        fps_ema,
                        target_fps,
                        render_ms_ema,
                        paused,
                        false,
                        &mut frame_buf,
                    );
                    frame_buf.extend_from_slice(b"\r\n\x1b[K");
                    let _ = guard.present_frame(&frame_buf, clean_layout.canvas_rows + 1);
                }
                break;
            }
        }

        // Precise 60 FPS frame pacing
        let spent = frame_start.elapsed();
        if spent < frame_period {
            std::thread::sleep(frame_period - spent);
        }
    }

    Ok(())
}

fn resolve_size(cfg: &Config) -> (usize, usize) {
    let (det_cols, det_rows) = query_terminal_size().unwrap_or((100, 28));
    (
        cfg.force_cols.unwrap_or(det_cols),
        cfg.force_rows.unwrap_or(det_rows),
    )
}

fn main() -> ExitCode {
    match Config::parse_args(std::env::args()) {
        Ok(ParseOutcome::Help(lang)) => {
            print!("{}", lang.help_text());
            ExitCode::SUCCESS
        }
        Ok(ParseOutcome::Version) => {
            println!("xmas-tree {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(ParseOutcome::Run(cfg)) => {
            if cfg.banner && is_stdout_tty() {
                ExitCode::from(banner::run_banner(cfg))
            } else {
                match run(cfg) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(err) => {
                        eprintln!("Error: {}", err);
                        ExitCode::FAILURE
                    }
                }
            }
        }
        Err(msg) => {
            eprintln!("Error: {}", msg);
            ExitCode::from(2)
        }
    }
}
