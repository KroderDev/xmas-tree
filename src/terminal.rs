use std::io::{self, Write};
use std::os::fd::RawFd;
use std::sync::atomic::{AtomicBool, Ordering};

static SIGWINCH_FLAG: AtomicBool = AtomicBool::new(false);
static SHUTDOWN_FLAG: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_sigwinch(_sig: libc::c_int) {
    SIGWINCH_FLAG.store(true, Ordering::Relaxed);
}

extern "C" fn handle_shutdown(_sig: libc::c_int) {
    SHUTDOWN_FLAG.store(true, Ordering::Relaxed);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    Char(char),
    Esc,
    Enter,
    CtrlC,
    Other,
}

pub fn is_stdout_tty() -> bool {
    unsafe { libc::isatty(libc::STDOUT_FILENO) == 1 }
}

pub fn query_terminal_size() -> Option<(usize, usize)> {
    // Check stdout first, then stderr, then stdin, then /dev/tty
    for fd in [libc::STDOUT_FILENO, libc::STDERR_FILENO, libc::STDIN_FILENO] {
        if let Some(sz) = ioctl_winsize(fd) {
            return Some(sz);
        }
    }
    let tty_fd = open_dev_tty_rdonly();
    if tty_fd >= 0 {
        let sz = ioctl_winsize(tty_fd);
        unsafe { libc::close(tty_fd) };
        if sz.is_some() {
            return sz;
        }
    }
    None
}

fn ioctl_winsize(fd: RawFd) -> Option<(usize, usize)> {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) };
    if rc == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
        Some((ws.ws_col as usize, ws.ws_row as usize))
    } else {
        None
    }
}

fn open_dev_tty_rdonly() -> RawFd {
    unsafe { libc::open(c"/dev/tty".as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK) }
}

/// RAII controller for raw input, signals, alternate screen or inline region, and guaranteed restoration.
pub struct TerminalGuard {
    input_fd: RawFd,
    owns_input_fd: bool,
    orig_termios: Option<libc::termios>,
    fullscreen: bool,
    interactive: bool,
    inline_drawn_rows: usize,
    cursor_hidden: bool,
}

impl TerminalGuard {
    pub fn enter(fullscreen: bool, interactive: bool) -> io::Result<Self> {
        // Install lightweight signal handlers for resize and graceful shutdown
        unsafe {
            libc::signal(libc::SIGWINCH, handle_sigwinch as *const () as libc::sighandler_t);
            libc::signal(libc::SIGINT, handle_shutdown as *const () as libc::sighandler_t);
            libc::signal(libc::SIGTERM, handle_shutdown as *const () as libc::sighandler_t);
        }

        let mut input_fd: RawFd = -1;
        let mut owns_input_fd = false;
        let mut orig_termios = None;

        if interactive {
            // Use stdin when it is a TTY; only fall back to /dev/tty when stdin is piped
            // (e.g. `fastfetch --logo none | xmas-tree --stdin`).
            if unsafe { libc::isatty(libc::STDIN_FILENO) == 1 } {
                input_fd = libc::STDIN_FILENO;
            } else {
                let tty_fd = open_dev_tty_rdonly();
                if tty_fd >= 0 {
                    input_fd = tty_fd;
                    owns_input_fd = true;
                }
            }

            if input_fd >= 0 {
                let mut tio: libc::termios = unsafe { std::mem::zeroed() };
                if unsafe { libc::tcgetattr(input_fd, &mut tio) } == 0 {
                    orig_termios = Some(tio);
                    let mut raw = tio;
                    // Disable canonical buffering & echo, keep ISIG off so we handle Ctrl+C cleanly
                    raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::IEXTEN);
                    raw.c_iflag &= !(libc::IXON | libc::ICRNL);
                    raw.c_cc[libc::VMIN] = 0;
                    raw.c_cc[libc::VTIME] = 0;
                    let _ = unsafe { libc::tcsetattr(input_fd, libc::TCSANOW, &raw) };
                }
            }
        }

        let mut guard = Self {
            input_fd,
            owns_input_fd,
            orig_termios,
            fullscreen,
            interactive,
            inline_drawn_rows: 0,
            cursor_hidden: false,
        };

        if interactive {
            let mut stdout = io::stdout().lock();
            if fullscreen {
                // Enter alternate screen, hide cursor, clear screen
                stdout.write_all(b"\x1b[?1049h\x1b[?25l\x1b[2J\x1b[H")?;
            } else {
                // Inline mode: keep scrollback intact, simply hide cursor while animating
                stdout.write_all(b"\x1b[?25l")?;
            }
            stdout.flush()?;
            guard.cursor_hidden = true;
        }

        Ok(guard)
    }

    pub fn take_resized(&self) -> bool {
        SIGWINCH_FLAG.swap(false, Ordering::Relaxed)
    }

    pub fn should_shutdown(&self) -> bool {
        SHUTDOWN_FLAG.load(Ordering::Relaxed)
    }

    /// Writes the composed frame atomically using DEC synchronized output (`?2026h` / `?2026l`).
    pub fn present_frame(&mut self, frame_body: &[u8], row_count: usize) -> io::Result<()> {
        let mut stdout = io::stdout().lock();
        let mut packet = Vec::with_capacity(frame_body.len() + 64);

        if !self.interactive {
            stdout.write_all(frame_body)?;
            stdout.write_all(b"\x1b[0m\n")?;
            return stdout.flush();
        }

        // Begin synchronized update (zero flicker on modern terminals)
        packet.extend_from_slice(b"\x1b[?2026h");

        if self.fullscreen {
            packet.extend_from_slice(b"\x1b[H");
            packet.extend_from_slice(frame_body);
            packet.extend_from_slice(b"\x1b[0m\x1b[J");
        } else {
            if self.inline_drawn_rows == 0 {
                // First inline frame: reserve rows naturally so terminal scrolls if near bottom
                if row_count > 1 {
                    for _ in 0..(row_count - 1) {
                        packet.push(b'\n');
                    }
                    push_cursor_up(&mut packet, row_count - 1);
                }
                packet.push(b'\r');
            } else {
                // Return to top of our inline block
                packet.push(b'\r');
                if self.inline_drawn_rows > 1 {
                    push_cursor_up(&mut packet, self.inline_drawn_rows - 1);
                }
                if row_count != self.inline_drawn_rows {
                    // Height changed on resize: wipe stale lower lines and re-reserve cleanly
                    packet.extend_from_slice(b"\x1b[J");
                    if row_count > 1 {
                        for _ in 0..(row_count - 1) {
                            packet.push(b'\n');
                        }
                        push_cursor_up(&mut packet, row_count - 1);
                    }
                    packet.push(b'\r');
                }
            }

            packet.extend_from_slice(frame_body);
            packet.extend_from_slice(b"\x1b[0m");
            self.inline_drawn_rows = row_count;
        }

        // End synchronized update
        packet.extend_from_slice(b"\x1b[?2026l");
        stdout.write_all(&packet)?;
        stdout.flush()
    }

    /// Non-blocking poll for user key events.
    pub fn poll_key(&self) -> Option<KeyEvent> {
        if self.input_fd < 0 {
            return None;
        }
        let mut pfd = libc::pollfd {
            fd: self.input_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut pfd, 1, 0) };
        if ready <= 0 || (pfd.revents & libc::POLLIN) == 0 {
            return None;
        }

        let mut byte = 0u8;
        let n = unsafe {
            libc::read(
                self.input_fd,
                (&mut byte as *mut u8) as *mut libc::c_void,
                1,
            )
        };
        if n <= 0 {
            return None;
        }
        match byte {
            0x03 => Some(KeyEvent::CtrlC),
            b'\r' | b'\n' => Some(KeyEvent::Enter),
            0x1b => {
                // Distinguish standalone Esc from multi-byte escape sequences (e.g. arrow keys)
                let mut extra = [0u8; 8];
                if unsafe { libc::poll(&mut pfd, 1, 0) } > 0 && (pfd.revents & libc::POLLIN) != 0 {
                    let _ = unsafe {
                        libc::read(
                            self.input_fd,
                            extra.as_mut_ptr() as *mut libc::c_void,
                            extra.len(),
                        )
                    };
                    Some(KeyEvent::Other)
                } else {
                    Some(KeyEvent::Esc)
                }
            }
            b if b.is_ascii() => Some(KeyEvent::Char(b as char)),
            _ => Some(KeyEvent::Other),
        }
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        if let Some(orig) = self.orig_termios {
            if self.input_fd >= 0 {
                let _ = unsafe { libc::tcsetattr(self.input_fd, libc::TCSANOW, &orig) };
            }
        }
        if self.owns_input_fd && self.input_fd >= 0 {
            unsafe { libc::close(self.input_fd) };
        }
        if self.interactive {
            let mut stdout = io::stdout().lock();
            if self.fullscreen {
                let _ = stdout.write_all(b"\x1b[0m\x1b[?25h\x1b[?1049l");
            } else {
                // Leave the final crisp tree + welcome frame intact above the new shell prompt!
                let mut tail = Vec::with_capacity(24);
                tail.extend_from_slice(b"\x1b[0m");
                if self.inline_drawn_rows > 0 {
                    tail.extend_from_slice(b"\r\n");
                }
                if self.cursor_hidden {
                    tail.extend_from_slice(b"\x1b[?25h");
                }
                let _ = stdout.write_all(&tail);
            }
            let _ = stdout.flush();
        }
    }
}

fn push_cursor_up(buf: &mut Vec<u8>, lines: usize) {
    if lines == 0 {
        return;
    }
    buf.extend_from_slice(b"\x1b[");
    buf.extend_from_slice(lines.to_string().as_bytes());
    buf.push(b'A');
}
