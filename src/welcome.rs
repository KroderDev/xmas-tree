use std::ffi::CString;
use std::fs;
use std::io::Read;
use std::net::UdpSocket;
use std::process::Command;

use crate::cli::WelcomeSource;
use crate::color::{Rgb, Theme};
use crate::i18n::Lang;
use crate::renderer::{write_bg, write_fg};

#[derive(Debug, Clone)]
pub struct SystemSnapshot {
    pub user: String,
    pub host: String,
    pub os_name: String,
    pub kernel: String,
    pub uptime: String,
    pub cpu_model: String,
    pub cpu_cores: usize,
    pub load_avg: String,
    pub mem_used_mib: u64,
    pub mem_total_mib: u64,
    pub disk_used_gib: f64,
    pub disk_total_gib: f64,
    pub ip_addr: String,
    pub shell: String,
    pub terminal: String,
    pub is_ssh: bool,
}

pub enum WelcomeContent {
    System(SystemSnapshot),
    Fastfetch(Vec<String>),
    CustomLines(Vec<String>),
    None,
}

impl WelcomeContent {
    pub fn load(source: &WelcomeSource, lang: Lang, show_ip: bool) -> Self {
        match source {
            WelcomeSource::SystemInfo => Self::System(SystemSnapshot::collect(show_ip)),
            WelcomeSource::Fastfetch { config } => match run_fastfetch(config.as_deref()) {
                Some(lines) => Self::Fastfetch(lines),
                None => Self::System(SystemSnapshot::collect(show_ip)),
            },
            WelcomeSource::MotdFile(path) => match fs::read_to_string(path) {
                Ok(text) => Self::CustomLines(split_lines_preserving_empty(&text)),
                Err(err) => Self::CustomLines(vec![
                    lang.err_read_motd(path),
                    format!("Error: {}", err),
                ]),
            },
            WelcomeSource::Command(cmd) => {
                let output = Command::new("sh").arg("-c").arg(cmd).output();
                match output {
                    Ok(out) => {
                        let stdout = String::from_utf8_lossy(&out.stdout);
                        let lines = split_lines_preserving_empty(&stdout);
                        if lines.is_empty() {
                            let stderr = String::from_utf8_lossy(&out.stderr);
                            Self::CustomLines(split_lines_preserving_empty(&stderr))
                        } else {
                            Self::CustomLines(lines)
                        }
                    }
                    Err(err) => Self::CustomLines(vec![lang.err_run_cmd(&err)]),
                }
            }
            WelcomeSource::Stdin => {
                let mut buf = String::new();
                let _ = std::io::stdin().read_to_string(&mut buf);
                Self::CustomLines(split_lines_preserving_empty(&buf))
            }
            WelcomeSource::None => Self::None,
        }
    }

    /// Lightweight refresh of dynamic server stats (uptime, load, RAM, disk).
    pub fn refresh_dynamic(&mut self) {
        if let Self::System(snap) = self {
            snap.uptime = read_uptime();
            snap.load_avg = read_loadavg();
            let (used, total) = read_mem_mib();
            snap.mem_used_mib = used;
            snap.mem_total_mib = total;
            let (d_used, d_total) = read_root_disk_gib();
            snap.disk_used_gib = d_used;
            snap.disk_total_gib = d_total;
        }
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    pub fn fastfetch_rows(&self) -> Option<usize> {
        match self {
            Self::Fastfetch(lines) => Some(lines.len()),
            _ => None,
        }
    }

    /// Produces the formatted TrueColor ANSI lines ready to sit cleanly beside the 3D tree.
    pub fn render_lines(
        &self,
        theme: &Theme,
        lang: Lang,
        width: usize,
        max_rows: usize,
        custom_title: Option<&str>,
        motd_extra: &[String],
    ) -> Vec<String> {
        if width < 18 || max_rows < 4 {
            return Vec::new();
        }
        match self {
            Self::None => Vec::new(),
            Self::CustomLines(raw) | Self::Fastfetch(raw) => {
                let mut out = Vec::with_capacity(max_rows);
                if let Some(title) = custom_title {
                    out.push(styled_bold_line(title, theme.ui_title, width));
                    out.push(divider_line(theme.ui_border, width.min(46)));
                }
                for line in raw {
                    if out.len() >= max_rows {
                        break;
                    }
                    out.push(clip_ansi_line(line, width));
                }
                for extra in motd_extra {
                    if out.len() >= max_rows {
                        break;
                    }
                    out.push(styled_text_line(extra, theme.ui_subtitle, width));
                }
                out
            }
            Self::System(s) => {
                build_system_panel(s, theme, lang, width, max_rows, custom_title, motd_extra)
            }
        }
    }
}

fn run_fastfetch(config: Option<&str>) -> Option<Vec<String>> {
    // Keep the user's modules and colors, but leave the logo and terminal state to xmas-tree.
    let mut cmd = Command::new("fastfetch");
    cmd.args([
        "--logo", "none", "--logo-type", "none", "--pipe", "false",
        "--hide-cursor", "false", "--disable-linewrap", "false",
    ]);
    if let Some(path) = config {
        cmd.arg("--config").arg(path);
    }
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let lines = split_lines_preserving_empty(&String::from_utf8_lossy(&output.stdout));
    lines.iter().any(|line| !line.trim().is_empty()).then_some(lines)
}

fn build_system_panel(
    s: &SystemSnapshot,
    theme: &Theme,
    lang: Lang,
    width: usize,
    max_rows: usize,
    custom_title: Option<&str>,
    motd_extra: &[String],
) -> Vec<String> {
    let mut lines: Vec<String> = Vec::with_capacity(max_rows);
    let inner_w = width.min(58);

    // Header: user@hostname
    let header_left = format!("{}@{}", s.user, s.host);
    let badge = if s.is_ssh { "SSH" } else { "LOCAL" };
    let mut hbuf = Vec::with_capacity(96);
    hbuf.extend_from_slice(b"\x1b[1m");
    write_fg(&mut hbuf, theme.ui_title);
    hbuf.extend_from_slice(header_left.as_bytes());
    hbuf.extend_from_slice(b"\x1b[0m ");
    write_fg(&mut hbuf, theme.ui_muted);
    hbuf.extend_from_slice(b"[");
    write_fg(&mut hbuf, theme.ui_subtitle);
    hbuf.extend_from_slice(badge.as_bytes());
    write_fg(&mut hbuf, theme.ui_muted);
    hbuf.extend_from_slice(b"]\x1b[0m");
    lines.push(clip_ansi_line(&String::from_utf8_lossy(&hbuf), inner_w));

    // Custom welcome subtitle or localized OS/server greeting
    let greeting = if let Some(t) = custom_title {
        t.to_string()
    } else if s.os_name.to_ascii_lowercase().contains("cachyos") {
        lang.greeting_cachyos().to_string()
    } else if s.is_ssh {
        lang.greeting_ssh(&s.host)
    } else {
        lang.greeting_local(&s.host)
    };
    lines.push(styled_text_line(&greeting, theme.ui_subtitle, inner_w));

    // Sleek rule divider
    let div_len = inner_w.min(44);
    lines.push(divider_line(theme.ui_border, div_len));

    // Core system info rows (CachyOS / fastfetch-inspired clean key-value alignment)
    lines.push(kv_line(lang.label_os(), &s.os_name, theme, inner_w));
    lines.push(kv_line(lang.label_kernel(), &s.kernel, theme, inner_w));
    lines.push(kv_line(lang.label_uptime(), &s.uptime, theme, inner_w));

    if !s.cpu_model.is_empty() {
        let cpu_text = if s.cpu_cores > 0 {
            format!("{} ({}c)", s.cpu_model, s.cpu_cores)
        } else {
            s.cpu_model.clone()
        };
        lines.push(kv_line(lang.label_cpu(), &cpu_text, theme, inner_w));
    } else if s.cpu_cores > 0 {
        lines.push(kv_line(
            lang.label_cpu(),
            &lang.cpu_cores_fallback(s.cpu_cores),
            theme,
            inner_w,
        ));
    }

    // Memory with TrueColor progress bar
    if s.mem_total_mib > 0 {
        let pct = (s.mem_used_mib as f64 / s.mem_total_mib as f64).clamp(0.0, 1.0);
        let mem_text = format!(
            "{:.1} / {:.1} GiB ({:.0}%)",
            s.mem_used_mib as f64 / 1024.0,
            s.mem_total_mib as f64 / 1024.0,
            pct * 100.0
        );
        lines.push(kv_bar_line(lang.label_memory(), &mem_text, pct, theme, inner_w));
    }

    // Disk usage with TrueColor progress bar
    if s.disk_total_gib > 0.0 {
        let pct = (s.disk_used_gib / s.disk_total_gib).clamp(0.0, 1.0);
        let disk_text = format!(
            "{:.1} / {:.1} GiB ({:.0}%)",
            s.disk_used_gib,
            s.disk_total_gib,
            pct * 100.0
        );
        lines.push(kv_bar_line(lang.label_disk(), &disk_text, pct, theme, inner_w));
    }

    lines.push(kv_line(lang.label_load(), &s.load_avg, theme, inner_w));

    if !s.ip_addr.is_empty() {
        lines.push(kv_line(lang.label_local_ip(), &s.ip_addr, theme, inner_w));
    }

    let env_str = if !s.terminal.is_empty() {
        format!("{} · {}", s.shell, s.terminal)
    } else {
        s.shell.clone()
    };
    lines.push(kv_line(lang.label_shell(), &env_str, theme, inner_w));

    // User-provided custom MOTD lines
    if !motd_extra.is_empty() {
        lines.push(String::new());
        for m in motd_extra {
            lines.push(styled_text_line(m, theme.ui_value, inner_w));
        }
    }

    // Active theme badge + TrueColor palette swatches (classic fastfetch touch)
    if lines.len() + 2 <= max_rows {
        lines.push(String::new());
        lines.push(swatch_line(theme, lang, inner_w));
    }

    lines.truncate(max_rows);
    lines
}

fn kv_line(label: &str, value: &str, theme: &Theme, max_w: usize) -> String {
    let mut out = Vec::with_capacity(96);
    out.extend_from_slice(b"\x1b[1m");
    write_fg(&mut out, theme.ui_label);
    let padded = format!("{:<9}", label);
    out.extend_from_slice(padded.as_bytes());
    out.extend_from_slice(b"\x1b[0m");
    write_fg(&mut out, theme.ui_muted);
    out.extend_from_slice("│ ".as_bytes());
    write_fg(&mut out, theme.ui_value);
    out.extend_from_slice(value.as_bytes());
    out.extend_from_slice(b"\x1b[0m");
    clip_ansi_line(&String::from_utf8_lossy(&out), max_w)
}

fn kv_bar_line(label: &str, text: &str, pct: f64, theme: &Theme, max_w: usize) -> String {
    let mut out = Vec::with_capacity(160);
    out.extend_from_slice(b"\x1b[1m");
    write_fg(&mut out, theme.ui_label);
    let padded = format!("{:<9}", label);
    out.extend_from_slice(padded.as_bytes());
    out.extend_from_slice(b"\x1b[0m");
    write_fg(&mut out, theme.ui_muted);
    out.extend_from_slice("│ ".as_bytes());

    // Render mini bar if there is room beside the numeric text
    let bar_len = if max_w >= 44 { 10 } else { 0 };
    if bar_len > 0 {
        let filled = ((pct * bar_len as f64).round() as usize).min(bar_len);
        let fill_color = if pct > 0.82 {
            theme.ui_bar_warn
        } else {
            theme.ui_bar_fill
        };
        write_fg(&mut out, fill_color);
        for _ in 0..filled {
            out.extend_from_slice("━".as_bytes());
        }
        write_fg(&mut out, theme.ui_bar_empty);
        for _ in filled..bar_len {
            out.extend_from_slice("━".as_bytes());
        }
        out.push(b' ');
    }

    write_fg(&mut out, theme.ui_value);
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(b"\x1b[0m");
    clip_ansi_line(&String::from_utf8_lossy(&out), max_w)
}

fn swatch_line(theme: &Theme, lang: Lang, max_w: usize) -> String {
    let mut out = Vec::with_capacity(160);
    for &c in &theme.ui_swatches {
        write_bg(&mut out, c);
        out.extend_from_slice(b"   ");
    }
    out.extend_from_slice(b"\x1b[0m  ");
    write_fg(&mut out, theme.ui_muted);
    out.extend_from_slice(theme.name(lang).as_bytes());
    out.extend_from_slice(b"\x1b[0m");
    clip_ansi_line(&String::from_utf8_lossy(&out), max_w)
}

fn divider_line(color: Rgb, len: usize) -> String {
    let mut out = Vec::with_capacity(len * 3 + 32);
    write_fg(&mut out, color);
    for _ in 0..len {
        out.extend_from_slice("─".as_bytes());
    }
    out.extend_from_slice(b"\x1b[0m");
    String::from_utf8(out).unwrap_or_default()
}

fn styled_bold_line(text: &str, color: Rgb, max_w: usize) -> String {
    let mut out = Vec::with_capacity(text.len() + 32);
    out.extend_from_slice(b"\x1b[1m");
    write_fg(&mut out, color);
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(b"\x1b[0m");
    clip_ansi_line(&String::from_utf8_lossy(&out), max_w)
}

fn styled_text_line(text: &str, color: Rgb, max_w: usize) -> String {
    let mut out = Vec::with_capacity(text.len() + 32);
    write_fg(&mut out, color);
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(b"\x1b[0m");
    clip_ansi_line(&String::from_utf8_lossy(&out), max_w)
}

fn split_lines_preserving_empty(s: &str) -> Vec<String> {
    s.lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

/// Clips an arbitrary string (possibly containing ANSI CSI escape sequences & UTF-8)
/// to at most `max_cols` visible terminal columns without breaking escape sequences.
pub fn clip_ansi_line(input: &str, max_cols: usize) -> String {
    if max_cols == 0 {
        return String::new();
    }
    let mut out = String::with_capacity(input.len() + 8);
    let mut chars = input.chars().peekable();
    let mut col = 0usize;
    let mut saw_escape = false;

    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            saw_escape = true;
            out.push(ch);
            if let Some(&next) = chars.peek() {
                if next == '[' {
                    out.push(chars.next().unwrap());
                    for esc_ch in chars.by_ref() {
                        out.push(esc_ch);
                        if ('@'..='~').contains(&esc_ch) {
                            break;
                        }
                    }
                } else if next == ']' {
                    // OSC sequence terminated by BEL or ESC \
                    out.push(chars.next().unwrap());
                    let mut prev_esc = false;
                    for esc_ch in chars.by_ref() {
                        out.push(esc_ch);
                        if esc_ch == '\x07' || (prev_esc && esc_ch == '\\') {
                            break;
                        }
                        prev_esc = esc_ch == '\x1b';
                    }
                }
            }
            continue;
        }

        if ch == '\t' {
            let spaces = 4 - (col % 4);
            for _ in 0..spaces {
                if col >= max_cols {
                    break;
                }
                out.push(' ');
                col += 1;
            }
            continue;
        }

        if ch.is_control() {
            continue;
        }

        let w = char_display_width(ch);
        if col + w > max_cols {
            break;
        }
        out.push(ch);
        col += w;
    }

    if saw_escape {
        out.push_str("\x1b[0m");
    }
    out
}

fn char_display_width(ch: char) -> usize {
    let cp = ch as u32;
    // Combining diacritical marks have width 0
    if (0x0300..=0x036F).contains(&cp) || (0x200B..=0x200F).contains(&cp) || cp == 0xFE0F {
        return 0;
    }
    // Common wide CJK & emoji ranges
    if (0x1100..=0x115F).contains(&cp)
        || (0x2E80..=0xA4CF).contains(&cp)
        || (0xAC00..=0xD7A3).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0x1F300..=0x1FAFF).contains(&cp)
    {
        return 2;
    }
    1
}

impl SystemSnapshot {
    pub fn collect(show_ip: bool) -> Self {
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("LOGNAME"))
            .unwrap_or_else(|_| "user".to_string());
        let host = read_hostname();
        let os_name = read_os_pretty_name();
        let kernel = read_kernel();
        let uptime = read_uptime();
        let (cpu_model, cpu_cores) = read_cpu_info();
        let load_avg = read_loadavg();
        let (mem_used_mib, mem_total_mib) = read_mem_mib();
        let (disk_used_gib, disk_total_gib) = read_root_disk_gib();
        let ip_addr = if show_ip {
            read_local_ip()
        } else {
            String::new()
        };
        let shell = std::env::var("SHELL")
            .ok()
            .and_then(|p| p.rsplit('/').next().map(|s| s.to_string()))
            .unwrap_or_else(|| "sh".to_string());
        let terminal = std::env::var("TERM_PROGRAM")
            .or_else(|_| std::env::var("TERMINAL_EMULATOR"))
            .or_else(|_| std::env::var("TERM"))
            .unwrap_or_default();
        let is_ssh = std::env::var_os("SSH_CONNECTION").is_some()
            || std::env::var_os("SSH_TTY").is_some();

        Self {
            user,
            host,
            os_name,
            kernel,
            uptime,
            cpu_model,
            cpu_cores,
            load_avg,
            mem_used_mib,
            mem_total_mib,
            disk_used_gib,
            disk_total_gib,
            ip_addr,
            shell,
            terminal,
            is_ssh,
        }
    }
}

fn read_hostname() -> String {
    if let Ok(h) = fs::read_to_string("/proc/sys/kernel/hostname") {
        let trimmed = h.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    if let Ok(h) = fs::read_to_string("/etc/hostname") {
        let trimmed = h.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    "localhost".to_string()
}

fn read_os_pretty_name() -> String {
    if let Ok(content) = fs::read_to_string("/etc/os-release") {
        for line in content.lines() {
            if let Some(rest) = line.strip_prefix("PRETTY_NAME=") {
                return rest.trim().trim_matches('"').to_string();
            }
        }
        for line in content.lines() {
            if let Some(rest) = line.strip_prefix("NAME=") {
                return rest.trim().trim_matches('"').to_string();
            }
        }
    }
    std::env::consts::OS.to_string()
}

fn read_kernel() -> String {
    if let Ok(k) = fs::read_to_string("/proc/sys/kernel/osrelease") {
        let trimmed = k.trim();
        if !trimmed.is_empty() {
            return format!("Linux {}", trimmed);
        }
    }
    "Linux".to_string()
}

fn read_uptime() -> String {
    if let Ok(content) = fs::read_to_string("/proc/uptime") {
        if let Some(secs_str) = content.split_whitespace().next() {
            if let Ok(secs_f) = secs_str.parse::<f64>() {
                let total = secs_f as u64;
                let days = total / 86_400;
                let hours = (total % 86_400) / 3_600;
                let mins = (total % 3_600) / 60;
                if days > 0 {
                    return format!("{}d {}h {}m", days, hours, mins);
                } else if hours > 0 {
                    return format!("{}h {}m", hours, mins);
                } else {
                    return format!("{}m {}s", mins, total % 60);
                }
            }
        }
    }
    "—".to_string()
}

fn read_cpu_info() -> (String, usize) {
    if let Ok(content) = fs::read_to_string("/proc/cpuinfo") {
        let mut model = String::new();
        let mut cores = 0usize;
        for line in content.lines() {
            if line.starts_with("processor") {
                cores += 1;
            } else if model.is_empty()
                && (line.starts_with("model name") || line.starts_with("Model"))
            {
                if let Some((_, val)) = line.split_once(':') {
                    model = clean_cpu_name(val.trim());
                }
            }
        }
        return (model, cores);
    }
    (String::new(), 0)
}

fn clean_cpu_name(raw: &str) -> String {
    let mut s = raw
        .replace("(R)", "")
        .replace("(TM)", "")
        .replace("CPU ", "")
        .replace("Processor", "")
        .replace("12-Core ", "")
        .replace("16-Core ", "")
        .replace("8-Core ", "")
        .replace("6-Core ", "");
    while s.contains("  ") {
        s = s.replace("  ", " ");
    }
    if let Some((before_at, _)) = s.split_once(" @ ") {
        s = before_at.to_string();
    }
    s.trim().to_string()
}

fn read_loadavg() -> String {
    if let Ok(content) = fs::read_to_string("/proc/loadavg") {
        let parts: Vec<&str> = content.split_whitespace().take(3).collect();
        if parts.len() == 3 {
            return format!("{}, {}, {}", parts[0], parts[1], parts[2]);
        }
    }
    "—".to_string()
}

fn read_mem_mib() -> (u64, u64) {
    let Ok(content) = fs::read_to_string("/proc/meminfo") else {
        return (0, 0);
    };
    let mut total_kib = 0u64;
    let mut avail_kib = 0u64;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kib = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kib = rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        }
    }
    let used_kib = total_kib.saturating_sub(avail_kib);
    (used_kib / 1024, total_kib / 1024)
}

fn read_root_disk_gib() -> (f64, f64) {
    let Ok(path) = CString::new("/") else {
        return (0.0, 0.0);
    };
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(path.as_ptr(), &mut stat) };
    if rc != 0 {
        return (0.0, 0.0);
    }
    let block_size = stat.f_frsize as f64;
    let total = (stat.f_blocks as f64) * block_size;
    let avail = (stat.f_bavail as f64) * block_size;
    let used = (total - avail).max(0.0);
    let gib = 1024.0 * 1024.0 * 1024.0;
    (used / gib, total / gib)
}

fn read_local_ip() -> String {
    // Kernel routing lookup via UDP connect (sends zero packets on the wire)
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("1.1.1.1:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip().to_string();
                if ip != "0.0.0.0" {
                    return ip;
                }
            }
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ansi_clipping_preserves_escape_codes_and_clamps_width() {
        let colored = "\x1b[38;2;0;245;212mBienvenido a CachyOS Linux 2026\x1b[0m";
        let clipped = clip_ansi_line(colored, 12);
        assert!(clipped.starts_with("\x1b[38;2;0;245;212m"));
        assert!(clipped.ends_with("\x1b[0m"));
        assert!(clipped.contains("Bienvenido a"));
        assert!(!clipped.contains("CachyOS"));
    }

    #[test]
    fn native_system_snapshot_collects_without_error() {
        let snap = SystemSnapshot::collect(false);
        assert!(!snap.host.is_empty());
        assert!(!snap.os_name.is_empty());
        assert!(snap.mem_total_mib > 0);
        assert!(snap.ip_addr.is_empty());
    }
}
