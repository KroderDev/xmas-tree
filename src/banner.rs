use std::ffi::{CStr, CString};
use std::io::{self, Write};
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::cli::Config;
use crate::renderer::Renderer;
use crate::snow::SnowField;
use crate::terminal::query_terminal_size;
use crate::tree::TreeModel;
use crate::welcome::WelcomeContent;

static BANNER_WINCH: AtomicBool = AtomicBool::new(false);
static BANNER_CHLD: AtomicBool = AtomicBool::new(false);
static BANNER_TERM: AtomicBool = AtomicBool::new(false);

extern "C" fn on_winch(_: libc::c_int) {
    BANNER_WINCH.store(true, Ordering::Relaxed);
}

extern "C" fn on_chld(_: libc::c_int) {
    BANNER_CHLD.store(true, Ordering::Relaxed);
}

extern "C" fn on_term(_: libc::c_int) {
    BANNER_TERM.store(true, Ordering::Relaxed);
}

/// Exit code reserved for pre-shell PTY setup failures so shell rc hooks can safely fall back.
pub const BANNER_SETUP_FAILED_CODE: u8 = 125;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrackState {
    Normal,
    Esc,
    Csi,
    Osc,
    OscEsc,
    Dcs,
    DcsEsc,
    /// Ignore one intermediate/designate byte (e.g. `ESC ( B`)
    Charset,
}

/// Lightweight VT100/xterm cursor & scroll tracker for the child shell stream.
/// Instead of forcing a sticky top scroll region or wiping the terminal, this tracks
/// where the inline 3D greeting sits in the live viewport so:
/// - It keeps animating smoothly at 24 FPS while you type commands underneath.
/// - As command output scrolls the screen upward, the tree scrolls naturally into scrollback
///   (only repainting still-visible rows) and stops automatically once fully scrolled off.
/// - `clear` / `Ctrl+L` cleanly clears the screen and stops animating (just like fastfetch).
/// - Fullscreen alt-screen TUIs (`vim`, `htop`, `less`) pause the banner and resume cleanly on exit.
pub struct TerminalTracker {
    state: TrackState,
    csi_buf: Vec<u8>,
    utf8_rem: u8,
    term_rows: usize,
    term_cols: usize,
    pub cur_row: usize, // 1-based [1..=term_rows]
    pub cur_col: usize, // 1-based [1..=term_cols]
    pending_wrap: bool,
    /// 1-based screen row of tree row 0 (decreases as terminal scrolls upward; may become <= 0)
    pub banner_top: isize,
    pub banner_rows: usize,
    pub banner_active: bool,
    pub in_alt_screen: bool,
    pub alt_screen_exited: bool,
    pub cursor_visible: bool,
    pub saw_save_cursor: bool,
}

impl TerminalTracker {
    pub fn new(
        term_rows: usize,
        term_cols: usize,
        banner_top: isize,
        banner_rows: usize,
        cur_row: usize,
        cur_col: usize,
    ) -> Self {
        Self {
            state: TrackState::Normal,
            csi_buf: Vec::with_capacity(32),
            utf8_rem: 0,
            term_rows: term_rows.max(1),
            term_cols: term_cols.max(1),
            cur_row: cur_row.clamp(1, term_rows.max(1)),
            cur_col: cur_col.clamp(1, term_cols.max(1)),
            pending_wrap: false,
            banner_top,
            banner_rows,
            banner_active: banner_rows > 0,
            in_alt_screen: false,
            alt_screen_exited: false,
            cursor_visible: true,
            saw_save_cursor: false,
        }
    }

    pub fn update_term_size(&mut self, term_rows: usize, term_cols: usize) {
        self.term_rows = term_rows.max(1);
        self.term_cols = term_cols.max(1);
        self.cur_row = self.cur_row.clamp(1, self.term_rows);
        self.cur_col = self.cur_col.clamp(1, self.term_cols);
        self.pending_wrap = false;
        self.check_scrolled_off();
    }

    /// Returns `(first_tree_row, first_screen_row_1based, row_count)` of the banner currently visible on screen.
    pub fn visible_slice(&self) -> Option<(usize, usize, usize)> {
        if !self.banner_active || self.in_alt_screen || self.banner_rows == 0 {
            return None;
        }
        let first_tree_row = (1 - self.banner_top).max(0) as usize;
        if first_tree_row >= self.banner_rows {
            return None;
        }
        let first_screen_row = (self.banner_top + first_tree_row as isize) as usize;
        if first_screen_row > self.term_rows {
            return None;
        }
        let max_by_tree = self.banner_rows - first_tree_row;
        let max_by_screen = self.term_rows - first_screen_row + 1;
        let count = max_by_tree.min(max_by_screen);
        if count == 0 {
            None
        } else {
            Some((first_tree_row, first_screen_row, count))
        }
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        self.alt_screen_exited = false;

        for &b in bytes {
            match self.state {
                TrackState::Normal => self.feed_normal(b),
                TrackState::Esc => self.feed_esc(b),
                TrackState::Charset => {
                    self.state = TrackState::Normal;
                }
                TrackState::Csi => {
                    if (0x40..=0x7E).contains(&b) {
                        self.handle_csi(b);
                        self.state = TrackState::Normal;
                    } else if self.csi_buf.len() < 64 {
                        self.csi_buf.push(b);
                    } else {
                        self.csi_buf.clear();
                        self.state = TrackState::Normal;
                    }
                }
                TrackState::Osc => {
                    if b == 0x07 {
                        self.state = TrackState::Normal;
                    } else if b == 0x1b {
                        self.state = TrackState::OscEsc;
                    }
                }
                TrackState::OscEsc => {
                    if b == b'\\' {
                        self.state = TrackState::Normal;
                    } else if b != 0x1b {
                        self.state = TrackState::Osc;
                    }
                }
                TrackState::Dcs => {
                    if b == 0x1b {
                        self.state = TrackState::DcsEsc;
                    }
                }
                TrackState::DcsEsc => {
                    if b == b'\\' {
                        self.state = TrackState::Normal;
                    } else if b != 0x1b {
                        self.state = TrackState::Dcs;
                    }
                }
            }
        }
    }

    fn feed_normal(&mut self, b: u8) {
        if self.utf8_rem > 0 {
            if (b & 0xC0) == 0x80 {
                self.utf8_rem -= 1;
                return;
            }
            self.utf8_rem = 0;
        }

        match b {
            0x1b => self.state = TrackState::Esc,
            b'\n' | 0x0b | 0x0c => {
                if !self.in_alt_screen {
                    self.linefeed();
                }
            }
            b'\r' => {
                if !self.in_alt_screen {
                    self.cur_col = 1;
                    self.pending_wrap = false;
                }
            }
            0x08 => {
                if !self.in_alt_screen {
                    self.cur_col = self.cur_col.saturating_sub(1).max(1);
                    self.pending_wrap = false;
                }
            }
            b'\t' => {
                if !self.in_alt_screen {
                    self.cur_col = (((self.cur_col - 1) / 8 + 1) * 8 + 1).min(self.term_cols);
                    self.pending_wrap = false;
                }
            }
            0x00..=0x1f | 0x7f => {}
            0x20..=0x7e => {
                if !self.in_alt_screen {
                    self.advance_printable();
                }
            }
            _ => {
                // Start of multi-byte UTF-8 sequence: count 1 column on leading byte
                if b >= 0xF0 {
                    self.utf8_rem = 3;
                } else if b >= 0xE0 {
                    self.utf8_rem = 2;
                } else if b >= 0xC0 {
                    self.utf8_rem = 1;
                }
                if !self.in_alt_screen && b >= 0xC0 {
                    self.advance_printable();
                }
            }
        }
    }

    fn feed_esc(&mut self, b: u8) {
        match b {
            b'[' => {
                self.csi_buf.clear();
                self.state = TrackState::Csi;
            }
            b']' => self.state = TrackState::Osc,
            b'P' | b'^' | b'_' => self.state = TrackState::Dcs,
            b'(' | b')' | b'*' | b'+' | b'#' => self.state = TrackState::Charset,
            b'7' => {
                self.saw_save_cursor = true;
                self.state = TrackState::Normal;
            }
            b'8' => {
                self.saw_save_cursor = false;
                self.state = TrackState::Normal;
            }
            b'D' => {
                // IND (Index): linefeed
                if !self.in_alt_screen {
                    self.linefeed();
                }
                self.state = TrackState::Normal;
            }
            b'E' => {
                // NEL (Next Line)
                if !self.in_alt_screen {
                    self.cur_col = 1;
                    self.linefeed();
                }
                self.state = TrackState::Normal;
            }
            b'M' => {
                // RI (Reverse Index)
                if !self.in_alt_screen {
                    if self.cur_row > 1 {
                        self.cur_row -= 1;
                    } else if self.banner_active {
                        self.banner_top += 1;
                    }
                    self.pending_wrap = false;
                }
                self.state = TrackState::Normal;
            }
            b'c' => {
                // RIS (Full terminal reset)
                self.banner_active = false;
                self.in_alt_screen = false;
                self.cur_row = 1;
                self.cur_col = 1;
                self.pending_wrap = false;
                self.state = TrackState::Normal;
            }
            _ => self.state = TrackState::Normal,
        }
    }

    fn advance_printable(&mut self) {
        if self.pending_wrap {
            self.cur_col = 1;
            self.linefeed();
            self.pending_wrap = false;
        }
        // If child program explicitly moved up into the banner area and wrote text there,
        // politely yield the screen so we never paint over its output.
        if self.banner_active {
            let r = self.cur_row as isize;
            if r >= self.banner_top && r < self.banner_top + self.banner_rows as isize {
                self.banner_active = false;
            }
        }
        if self.cur_col >= self.term_cols {
            self.cur_col = self.term_cols;
            self.pending_wrap = true;
        } else {
            self.cur_col += 1;
        }
    }

    fn linefeed(&mut self) {
        self.pending_wrap = false;
        if self.cur_row < self.term_rows {
            self.cur_row += 1;
        } else if self.banner_active {
            self.banner_top -= 1;
            self.check_scrolled_off();
        }
    }

    fn check_scrolled_off(&mut self) {
        // Last banner row sits at 1-based screen row `banner_top + banner_rows - 1`.
        // Once that row < 1 (i.e. `banner_top + banner_rows <= 1`), the whole banner is in scrollback.
        if self.banner_active && self.banner_top + self.banner_rows as isize <= 1 {
            self.banner_active = false;
        }
    }

    fn handle_csi(&mut self, final_byte: u8) {
        let params = std::str::from_utf8(&self.csi_buf).unwrap_or("");

        if let Some(priv_params) = params.strip_prefix('?') {
            if final_byte == b'h' || final_byte == b'l' {
                let enable = final_byte == b'h';
                for code in priv_params.split(';') {
                    match code {
                        "1049" | "1047" | "47" => {
                            if self.in_alt_screen && !enable {
                                self.alt_screen_exited = true;
                            }
                            self.in_alt_screen = enable;
                        }
                        "25" => {
                            self.cursor_visible = enable;
                        }
                        _ => {}
                    }
                }
            }
            return;
        }

        if self.in_alt_screen {
            return;
        }

        let first_param = |default: usize| -> usize {
            params
                .split(';')
                .next()
                .and_then(|s| if s.is_empty() { None } else { s.parse::<usize>().ok() })
                .unwrap_or(default)
        };

        match final_byte {
            b'A' => {
                let n = first_param(1).max(1);
                self.cur_row = self.cur_row.saturating_sub(n).max(1);
                self.pending_wrap = false;
            }
            b'B' => {
                let n = first_param(1).max(1);
                self.cur_row = (self.cur_row + n).min(self.term_rows);
                self.pending_wrap = false;
            }
            b'C' => {
                let n = first_param(1).max(1);
                self.cur_col = (self.cur_col + n).min(self.term_cols);
                self.pending_wrap = false;
            }
            b'D' => {
                let n = first_param(1).max(1);
                self.cur_col = self.cur_col.saturating_sub(n).max(1);
                self.pending_wrap = false;
            }
            b'E' => {
                let n = first_param(1).max(1);
                self.cur_row = (self.cur_row + n).min(self.term_rows);
                self.cur_col = 1;
                self.pending_wrap = false;
            }
            b'F' => {
                let n = first_param(1).max(1);
                self.cur_row = self.cur_row.saturating_sub(n).max(1);
                self.cur_col = 1;
                self.pending_wrap = false;
            }
            b'G' => {
                let n = first_param(1).max(1);
                self.cur_col = n.clamp(1, self.term_cols);
                self.pending_wrap = false;
            }
            b'd' => {
                let n = first_param(1).max(1);
                self.cur_row = n.clamp(1, self.term_rows);
                self.pending_wrap = false;
            }
            b'H' | b'f' => {
                let mut parts = params.split(';');
                let r = parts
                    .next()
                    .and_then(|s| if s.is_empty() { None } else { s.parse::<usize>().ok() })
                    .unwrap_or(1);
                let c = parts
                    .next()
                    .and_then(|s| if s.is_empty() { None } else { s.parse::<usize>().ok() })
                    .unwrap_or(1);
                self.cur_row = r.clamp(1, self.term_rows);
                self.cur_col = c.clamp(1, self.term_cols);
                self.pending_wrap = false;
            }
            b'J' => {
                let mode = first_param(0);
                // `clear` / `Ctrl+L` (`\x1b[2J` or `\x1b[3J`) clears the whole viewport:
                // stop animating naturally, just like fastfetch disappears on clear.
                if mode == 2 || mode == 3 {
                    self.banner_active = false;
                } else if mode == 1 && self.banner_active {
                    // Erase from top to cursor: if cursor is below banner, banner was erased
                    if (self.cur_row as isize) >= self.banner_top {
                        self.banner_active = false;
                    }
                }
            }
            b'S' => {
                // Scroll Up (SU)
                let n = first_param(1).max(1);
                if self.banner_active {
                    self.banner_top -= n as isize;
                    self.check_scrolled_off();
                }
            }
            b'T' => {
                // Scroll Down (SD)
                let n = first_param(1).max(1);
                if self.banner_active {
                    self.banner_top += n as isize;
                }
            }
            b's' if params.is_empty() => {
                self.saw_save_cursor = true;
            }
            b'u' if params.is_empty() => {
                self.saw_save_cursor = false;
            }
            _ => {}
        }
    }
}

struct OuterRawGuard {
    orig_termios: Option<libc::termios>,
}

impl OuterRawGuard {
    fn enter() -> io::Result<Self> {
        let mut orig_termios = None;
        let mut tio: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut tio) } == 0 {
            orig_termios = Some(tio);
            let mut raw = tio;
            unsafe { libc::cfmakeraw(&mut raw) };
            let _ = unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &raw) };
        }
        Ok(Self { orig_termios })
    }
}

impl Drop for OuterRawGuard {
    fn drop(&mut self) {
        let mut stdout = io::stdout().lock();
        // Clean restore without jumping anywhere on screen!
        let _ = stdout.write_all(b"\x1b[0m\x1b[?25h");
        let _ = stdout.flush();
        if let Some(orig) = self.orig_termios {
            let _ = unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &orig) };
        }
    }
}

/// Queries current terminal cursor `(row, col)` (1-based) via DSR `ESC[6n` with a short timeout.
/// Any unrelated user keystrokes that arrived before the CPR reply are preserved in `pending_stdin`.
fn query_cursor_pos(pending_stdin: &mut Vec<u8>) -> Option<(usize, usize)> {
    let _ = write_all_fd(libc::STDOUT_FILENO, b"\x1b[6n");

    let deadline = Instant::now() + Duration::from_millis(65);
    let mut buf = Vec::with_capacity(64);
    let mut tmp = [0u8; 64];

    while Instant::now() < deadline {
        let rem = deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as libc::c_int;
        let mut pfd = libc::pollfd {
            fd: libc::STDIN_FILENO,
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut pfd, 1, rem.max(1)) };
        if ready <= 0 || (pfd.revents & libc::POLLIN) == 0 {
            break;
        }
        let n = unsafe {
            libc::read(
                libc::STDIN_FILENO,
                tmp.as_mut_ptr() as *mut libc::c_void,
                tmp.len(),
            )
        };
        if n <= 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n as usize]);

        if let Some((start, end, row, col)) = parse_cpr(&buf) {
            // Preserve any non-CPR keystrokes typed before the reply
            pending_stdin.extend_from_slice(&buf[..start]);
            pending_stdin.extend_from_slice(&buf[end..]);
            return Some((row, col));
        }
    }

    pending_stdin.extend_from_slice(&buf);
    None
}

fn parse_cpr(buf: &[u8]) -> Option<(usize, usize, usize, usize)> {
    let mut i = 0;
    while i + 4 < buf.len() {
        if buf[i] == 0x1b && buf[i + 1] == b'[' {
            let mut j = i + 2;
            while j < buf.len() && (buf[j].is_ascii_digit() || buf[j] == b';') {
                j += 1;
            }
            if j < buf.len() && buf[j] == b'R' {
                if let Ok(params) = std::str::from_utf8(&buf[i + 2..j]) {
                    if let Some((r_s, c_s)) = params.split_once(';') {
                        if let (Ok(r), Ok(c)) = (r_s.parse::<usize>(), c_s.parse::<usize>()) {
                            return Some((i, j + 1, r, c));
                        }
                    }
                }
            }
        }
        i += 1;
    }
    None
}

fn open_pty_pair(rows: usize, cols: usize) -> io::Result<(RawFd, RawFd)> {
    let master = unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY) };
    if master < 0 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::grantpt(master) } != 0 || unsafe { libc::unlockpt(master) } != 0 {
        let err = io::Error::last_os_error();
        unsafe { libc::close(master) };
        return Err(err);
    }

    let name_ptr = unsafe { libc::ptsname(master) };
    if name_ptr.is_null() {
        let err = io::Error::last_os_error();
        unsafe { libc::close(master) };
        return Err(err);
    }
    let slave_name = unsafe { CStr::from_ptr(name_ptr) }.to_owned();
    let slave = unsafe { libc::open(slave_name.as_ptr(), libc::O_RDWR | libc::O_NOCTTY) };
    if slave < 0 {
        let err = io::Error::last_os_error();
        unsafe { libc::close(master) };
        return Err(err);
    }

    set_pty_winsize(master, rows, cols);
    Ok((master, slave))
}

fn set_pty_winsize(fd: RawFd, rows: usize, cols: usize) {
    let ws = libc::winsize {
        ws_row: rows.clamp(1, u16::MAX as usize) as u16,
        ws_col: cols.clamp(1, u16::MAX as usize) as u16,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let _ = unsafe { libc::ioctl(fd, libc::TIOCSWINSZ, &ws) };
}

fn spawn_child_shell(
    slave_fd: RawFd,
    master_fd: RawFd,
    shell_override: Option<&str>,
    login_shell: bool,
) -> io::Result<libc::pid_t> {
    let shell_path = shell_override
        .map(|s| s.to_string())
        .or_else(|| std::env::var("SHELL").ok())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/bin/bash".to_string());

    let c_shell = CString::new(shell_path.as_str())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid shell path"))?;
    let c_arg0 = CString::new(shell_path.as_str()).unwrap();
    let c_l = CString::new("-l").unwrap();
    let c_i = CString::new("-i").unwrap();

    let c_env_banner = CString::new("XMAS_TREE_BANNER=1").unwrap();
    let c_env_shown = CString::new("XMAS_TREE_SHOWN=1").unwrap();

    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err(io::Error::last_os_error());
    }

    if pid == 0 {
        unsafe {
            libc::close(master_fd);
            libc::setsid();
            libc::ioctl(slave_fd, libc::TIOCSCTTY as _, 0);
            libc::dup2(slave_fd, libc::STDIN_FILENO);
            libc::dup2(slave_fd, libc::STDOUT_FILENO);
            libc::dup2(slave_fd, libc::STDERR_FILENO);
            if slave_fd > libc::STDERR_FILENO {
                libc::close(slave_fd);
            }

            libc::signal(libc::SIGINT, libc::SIG_DFL);
            libc::signal(libc::SIGQUIT, libc::SIG_DFL);
            libc::signal(libc::SIGTSTP, libc::SIG_DFL);
            libc::signal(libc::SIGWINCH, libc::SIG_DFL);
            libc::signal(libc::SIGCHLD, libc::SIG_DFL);
            libc::signal(libc::SIGTERM, libc::SIG_DFL);

            libc::putenv(c_env_banner.into_raw());
            libc::putenv(c_env_shown.into_raw());

            if login_shell {
                let argv = [c_arg0.as_ptr(), c_l.as_ptr(), c_i.as_ptr(), std::ptr::null()];
                libc::execvp(c_shell.as_ptr(), argv.as_ptr());
            } else {
                let argv = [c_arg0.as_ptr(), c_i.as_ptr(), std::ptr::null()];
                libc::execvp(c_shell.as_ptr(), argv.as_ptr());
            }
            libc::_exit(127);
        }
    }

    Ok(pid)
}

struct InlineBannerLayout {
    canvas_rows: usize,
    tree_cols: usize,
    panel_cols: usize,
    gap_cols: usize,
    show_panel: bool,
}

fn compute_inline_layout(
    term_cols: usize,
    term_rows: usize,
    fixed_canvas_rows: usize,
    want_panel: bool,
) -> InlineBannerLayout {
    let total_cols = term_cols.max(20);
    let canvas_rows = fixed_canvas_rows.min(term_rows.saturating_sub(2).max(1));

    let show_panel = want_panel && total_cols >= 66 && canvas_rows >= 10;
    if !show_panel {
        return InlineBannerLayout {
            canvas_rows,
            tree_cols: total_cols,
            panel_cols: 0,
            gap_cols: 0,
            show_panel: false,
        };
    }

    let gap_cols = 3usize;
    let ideal_tree = ((canvas_rows as f32) * 1.85).round() as usize;
    let max_tree = total_cols.saturating_sub(36 + gap_cols).max(24);
    let tree_cols = ideal_tree.clamp(24, max_tree.max(24));
    let panel_cols = total_cols.saturating_sub(tree_cols + gap_cols).clamp(24, 62);

    InlineBannerLayout {
        canvas_rows,
        tree_cols,
        panel_cols,
        gap_cols,
        show_panel: true,
    }
}

fn compose_visible_banner(
    renderer: &Renderer,
    layout: &InlineBannerLayout,
    panel_lines: &[String],
    first_tree_row: usize,
    first_screen_row: usize,
    row_count: usize,
    cursor_visible: bool,
    out: &mut Vec<u8>,
) {
    out.clear();
    if row_count == 0 {
        return;
    }

    // Begin synchronized output, save shell cursor, hide cursor, jump only to visible greeting rows
    let _ = write!(
        out,
        "\x1b[?2026h\x1b7\x1b[?25l\x1b[{};1H",
        first_screen_row
    );

    let panel_offset = if layout.show_panel && panel_lines.len() < layout.canvas_rows {
        (layout.canvas_rows - panel_lines.len()) / 2
    } else {
        0
    };

    for i in 0..row_count {
        let row = first_tree_row + i;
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
        out.extend_from_slice(b"\x1b[0m\x1b[K");
        if i + 1 < row_count {
            out.extend_from_slice(b"\r\n");
        }
    }

    // Restore shell cursor exactly where the user is typing — no divider bar, no jump!
    out.extend_from_slice(b"\x1b8");
    if cursor_visible {
        out.extend_from_slice(b"\x1b[?25h");
    }
    out.extend_from_slice(b"\x1b[?2026l");
}

fn write_all_fd(fd: RawFd, mut data: &[u8]) -> io::Result<()> {
    while !data.is_empty() {
        let n = unsafe { libc::write(fd, data.as_ptr() as *const libc::c_void, data.len()) };
        if n < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        data = &data[n as usize..];
    }
    Ok(())
}

/// Runs `xmas-tree` inline right where the terminal cursor currently is (no screen clear,
/// no sticky top jump, no divider line), keeping the 3D tree animating smoothly while you
/// type below and naturally letting it scroll off into scrollback as your output grows.
pub fn run_banner(cfg: Config) -> u8 {
    unsafe {
        libc::signal(libc::SIGWINCH, on_winch as *const () as libc::sighandler_t);
        libc::signal(libc::SIGCHLD, on_chld as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, on_term as *const () as libc::sighandler_t);
        libc::signal(libc::SIGHUP, on_term as *const () as libc::sighandler_t);
    }

    let (mut term_cols, mut term_rows) = query_terminal_size().unwrap_or((100, 32));
    if let Some(c) = cfg.force_cols {
        term_cols = c;
    }
    if let Some(r) = cfg.force_rows {
        term_rows = r;
    }

    let tree = TreeModel::generate(cfg.points);
    let mut snow = SnowField::new(cfg.snow_flakes);
    let lang = cfg.lang;
    let theme = cfg.theme.palette();
    let mut welcome = WelcomeContent::load(&cfg.welcome_source, lang, cfg.show_ip);
    let want_panel = !welcome.is_none();

    // Choose comfortable inline greeting height leaving room for prompt below
    let initial_canvas_rows = if term_rows < 15 {
        0
    } else {
        let auto_h = welcome
            .fastfetch_rows()
            .map_or_else(|| ((term_rows * 52) / 100).clamp(14, 18), |rows| rows.max(14))
            .min(term_rows.saturating_sub(3));
        cfg.height
            .map(|h| h.clamp(10, term_rows.saturating_sub(2).max(10)))
            .unwrap_or(auto_h)
    };

    let mut layout = compute_inline_layout(term_cols, term_rows, initial_canvas_rows.max(1), want_panel);

    // Child shell gets 100% FULL terminal dimensions (no sticky half-screen scroll region!)
    let (master_fd, slave_fd) = match open_pty_pair(term_rows, term_cols) {
        Ok(pair) => pair,
        Err(err) => {
            eprintln!("xmas-tree --banner: PTY error: {}", err);
            return BANNER_SETUP_FAILED_CODE;
        }
    };

    let _raw_guard = match OuterRawGuard::enter() {
        Ok(g) => g,
        Err(_) => {
            unsafe {
                libc::close(slave_fd);
                libc::close(master_fd);
            }
            return BANNER_SETUP_FAILED_CODE;
        }
    };

    // Query current cursor row BEFORE spawning shell so we paint inline without wiping screen or jumping to top
    let mut pending_stdin = Vec::new();
    let (mut start_row, start_col) = query_cursor_pos(&mut pending_stdin).unwrap_or((1, 1));
    start_row = start_row.clamp(1, term_rows);

    let (banner_top, prompt_row) = if initial_canvas_rows > 0 {
        let mut reserve = Vec::with_capacity(initial_canvas_rows * 2 + 8);
        if start_col > 1 {
            reserve.extend_from_slice(b"\r\n");
            start_row = (start_row + 1).min(term_rows);
        }
        // Reserve `initial_canvas_rows` for the 3D tree + 1 clean empty line before the shell prompt
        let lines_to_advance = initial_canvas_rows + 1;
        for _ in 0..lines_to_advance {
            reserve.extend_from_slice(b"\r\n");
        }
        let _ = write_all_fd(libc::STDOUT_FILENO, &reserve);

        let end_unclamped = start_row + lines_to_advance;
        let overflow = end_unclamped.saturating_sub(term_rows);
        let top = (start_row as isize) - (overflow as isize);
        let prompt_r = end_unclamped.min(term_rows);
        (top, prompt_r)
    } else {
        (1, start_row)
    };

    let mut renderer = Renderer::new(
        layout.tree_cols.max(1),
        layout.canvas_rows.max(1),
        cfg.render_mode,
    );
    let mut panel_lines = if layout.show_panel && initial_canvas_rows > 0 {
        welcome.render_lines(
            theme,
            lang,
            layout.panel_cols,
            layout.canvas_rows,
            cfg.title.as_deref(),
            &cfg.motd_extra,
        )
    } else {
        Vec::new()
    };

    let mut tracker = TerminalTracker::new(
        term_rows,
        term_cols,
        banner_top,
        initial_canvas_rows,
        prompt_row,
        1,
    );

    // Paint initial frame immediately so the 3D tree is visible right as the prompt appears below it
    let mut banner_buf = Vec::with_capacity(64 * 1024);
    if let Some((first_row, screen_row, count)) = tracker.visible_slice() {
        renderer.render_scene(
            &tree,
            if cfg.snow { Some(&snow) } else { None },
            theme,
            cfg.initial_angle,
            0.0,
        );
        compose_visible_banner(
            &renderer,
            &layout,
            &panel_lines,
            first_row,
            screen_row,
            count,
            true,
            &mut banner_buf,
        );
        let _ = write_all_fd(libc::STDOUT_FILENO, &banner_buf);
    }

    let child_pid = match spawn_child_shell(
        slave_fd,
        master_fd,
        cfg.banner_shell.as_deref(),
        cfg.banner_login_shell,
    ) {
        Ok(pid) => pid,
        Err(err) => {
            unsafe {
                libc::close(slave_fd);
                libc::close(master_fd);
            }
            eprintln!("xmas-tree --banner: spawn shell error: {}", err);
            return BANNER_SETUP_FAILED_CODE;
        }
    };
    unsafe { libc::close(slave_fd) };

    // Forward any keystrokes typed during startup DSR query
    if !pending_stdin.is_empty() {
        let _ = write_all_fd(master_fd, &pending_stdin);
    }

    let frame_period = Duration::from_secs_f64(1.0 / (cfg.fps as f64));
    let start_time = Instant::now();
    let mut last_frame = start_time;
    let mut last_tick = start_time;
    let mut last_stats_refresh = start_time;
    let mut angle = cfg.initial_angle;

    let mut raw_buf = [0u8; 8192];
    let mut save_cursor_since: Option<Instant> = None;
    let mut force_repaint = false;
    let mut child_exited = false;
    let mut exit_code: u8 = 0;

    while !child_exited {
        if BANNER_TERM.load(Ordering::Relaxed) {
            unsafe { libc::kill(child_pid, libc::SIGTERM) };
            break;
        }

        // Live terminal resize -> forward FULL size cleanly to child shell and adapt banner width
        let winch = BANNER_WINCH.swap(false, Ordering::Relaxed);
        let (now_c, now_r) = query_terminal_size().unwrap_or((term_cols, term_rows));
        let eff_c = cfg.force_cols.unwrap_or(now_c);
        let eff_r = cfg.force_rows.unwrap_or(now_r);
        if winch || eff_c != term_cols || eff_r != term_rows {
            term_cols = eff_c;
            term_rows = eff_r;
            set_pty_winsize(master_fd, term_rows, term_cols);
            tracker.update_term_size(term_rows, term_cols);

            if tracker.banner_active {
                layout = compute_inline_layout(
                    term_cols,
                    term_rows,
                    tracker.banner_rows,
                    want_panel,
                );
                renderer.resize(
                    layout.tree_cols.max(1),
                    layout.canvas_rows.max(1),
                    cfg.render_mode,
                );
                panel_lines = if layout.show_panel {
                    welcome.render_lines(
                        theme,
                        lang,
                        layout.panel_cols,
                        layout.canvas_rows,
                        cfg.title.as_deref(),
                        &cfg.motd_extra,
                    )
                } else {
                    Vec::new()
                };
                force_repaint = true;
            }
        }

        let defer_for_saved_cursor = if tracker.saw_save_cursor {
            let since = *save_cursor_since.get_or_insert(Instant::now());
            if since.elapsed() < Duration::from_millis(50) {
                true
            } else {
                tracker.saw_save_cursor = false;
                save_cursor_since = None;
                false
            }
        } else {
            save_cursor_since = None;
            false
        };

        // Animate visible portion of the inline 3D tree at configured FPS (stops automatically once scrolled off!)
        let now = Instant::now();
        if !defer_for_saved_cursor {
            if let Some((first_row, screen_row, count)) = tracker.visible_slice() {
                if force_repaint || now.duration_since(last_frame) >= frame_period {
                    let dt = (now - last_tick).as_secs_f32().min(0.25);
                    last_tick = now;
                    let elapsed = (now - start_time).as_secs_f32();

                    if now.duration_since(last_stats_refresh) >= Duration::from_secs(2) {
                        welcome.refresh_dynamic();
                        last_stats_refresh = now;
                        if layout.show_panel {
                            panel_lines = welcome.render_lines(
                                theme,
                                lang,
                                layout.panel_cols,
                                layout.canvas_rows,
                                cfg.title.as_deref(),
                                &cfg.motd_extra,
                            );
                        }
                    }

                    angle = (angle + cfg.speed * dt) % std::f32::consts::TAU;
                    if cfg.snow {
                        snow.update(dt, elapsed);
                    }

                    renderer.render_scene(
                        &tree,
                        if cfg.snow { Some(&snow) } else { None },
                        theme,
                        angle,
                        elapsed,
                    );
                    compose_visible_banner(
                        &renderer,
                        &layout,
                        &panel_lines,
                        first_row,
                        screen_row,
                        count,
                        tracker.cursor_visible,
                        &mut banner_buf,
                    );
                    let _ = write_all_fd(libc::STDOUT_FILENO, &banner_buf);

                    last_frame = now;
                    force_repaint = false;
                }
            }
        }

        // Sleep cleanly when banner has scrolled off or is inside alt-screen (0% idle CPU!)
        let timeout_ms = if tracker.visible_slice().is_none() {
            250
        } else {
            let next_due = last_frame + frame_period;
            let rem = next_due.saturating_duration_since(Instant::now());
            (rem.as_millis() as libc::c_int).clamp(1, 50)
        };

        let mut pfds = [
            libc::pollfd {
                fd: libc::STDIN_FILENO,
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: master_fd,
                events: libc::POLLIN,
                revents: 0,
            },
        ];

        let ready = unsafe { libc::poll(pfds.as_mut_ptr(), 2, timeout_ms) };
        if ready > 0 {
            // 1. User keystrokes -> pass straight through 100% unmodified to child shell
            if (pfds[0].revents & libc::POLLIN) != 0 {
                let n = unsafe {
                    libc::read(
                        libc::STDIN_FILENO,
                        raw_buf.as_mut_ptr() as *mut libc::c_void,
                        raw_buf.len(),
                    )
                };
                if n > 0 {
                    if write_all_fd(master_fd, &raw_buf[..n as usize]).is_err() {
                        child_exited = true;
                    }
                } else if n == 0 {
                    child_exited = true;
                }
            }

            // 2. Child shell output -> pass through verbatim AND update cursor/scroll tracker
            if (pfds[1].revents & libc::POLLIN) != 0 {
                let n = unsafe {
                    libc::read(
                        master_fd,
                        raw_buf.as_mut_ptr() as *mut libc::c_void,
                        raw_buf.len(),
                    )
                };
                if n > 0 {
                    let chunk = &raw_buf[..n as usize];
                    tracker.feed(chunk);
                    let _ = write_all_fd(libc::STDOUT_FILENO, chunk);
                    if tracker.alt_screen_exited && tracker.banner_active {
                        force_repaint = true;
                    }
                } else {
                    child_exited = true;
                }
            }

            if (pfds[1].revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL)) != 0
                && (pfds[1].revents & libc::POLLIN) == 0
            {
                child_exited = true;
            }
        }

        if BANNER_CHLD.swap(false, Ordering::Relaxed) || child_exited {
            let mut status: libc::c_int = 0;
            let res = unsafe { libc::waitpid(child_pid, &mut status, libc::WNOHANG) };
            if res == child_pid {
                child_exited = true;
                exit_code = if libc::WIFEXITED(status) {
                    libc::WEXITSTATUS(status) as u8
                } else if libc::WIFSIGNALED(status) {
                    (128 + libc::WTERMSIG(status)) as u8
                } else {
                    0
                };
            }
        }
    }

    let mut status: libc::c_int = 0;
    let res = unsafe { libc::waitpid(child_pid, &mut status, 0) };
    if res == child_pid && libc::WIFEXITED(status) {
        exit_code = libc::WEXITSTATUS(status) as u8;
    }

    unsafe { libc::close(master_fd) };
    exit_code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_scrolls_banner_naturally_into_scrollback_and_stops() {
        // 24-row terminal, banner at rows 1..=14 (14 rows), prompt starts at row 16
        let mut tr = TerminalTracker::new(24, 80, 1, 14, 16, 1);
        assert_eq!(tr.visible_slice(), Some((0, 1, 14)));

        // Print 8 lines (rows 16 -> 24): hasn't scrolled screen yet!
        tr.feed(b"\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n");
        assert_eq!(tr.cur_row, 24);
        assert_eq!(tr.visible_slice(), Some((0, 1, 14)));

        // Print 4 more lines -> terminal scrolls up 4 lines: top 4 tree rows scroll off!
        tr.feed(b"\r\n\r\n\r\n\r\n");
        assert_eq!(tr.banner_top, -3);
        assert_eq!(tr.visible_slice(), Some((4, 1, 10)));

        // Print 10 more lines -> entire 14-row banner scrolls cleanly off top and stops animating
        tr.feed(b"\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n");
        assert!(!tr.banner_active);
        assert_eq!(tr.visible_slice(), None);
    }

    #[test]
    fn tracker_ignores_osc_window_titles_and_handles_clear_and_alt_screen() {
        let mut tr = TerminalTracker::new(30, 80, 1, 15, 17, 1);
        // OSC window title should NOT advance cursor column or trigger line wrap
        tr.feed(b"\x1b]0;user@host: /very/long/path/that/exceeds/eighty/columns/easily/12345678901234567890\x07hi");
        assert_eq!(tr.cur_row, 17);
        assert_eq!(tr.cur_col, 3);
        assert!(tr.banner_active);

        // Entering alt-screen pauses banner; exiting resumes it
        tr.feed(b"\x1b[?1049hfull screen tui\n\n\n");
        assert!(tr.in_alt_screen);
        assert_eq!(tr.visible_slice(), None);

        tr.feed(b"\x1b[?1049l");
        assert!(!tr.in_alt_screen);
        assert!(tr.alt_screen_exited);
        assert_eq!(tr.visible_slice(), Some((0, 1, 15)));

        // `clear` (\x1b[2J) stops banner cleanly
        tr.feed(b"\x1b[H\x1b[2J");
        assert!(!tr.banner_active);
        assert_eq!(tr.visible_slice(), None);
    }

    #[test]
    fn parses_cpr_reply_preserving_surrounding_keystrokes() {
        let data = b"ab\x1b[12;1Rcd";
        let (start, end, r, c) = parse_cpr(data).expect("should parse CPR");
        assert_eq!((r, c), (12, 1));
        assert_eq!(&data[..start], b"ab");
        assert_eq!(&data[end..], b"cd");
    }
}
