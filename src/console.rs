//! The text console behind the pictures on the TV.

use std::io::Write;

/// Whether this program was started on the screen of the box, not over SSH or a serial line.
/// Only then do the keys of its keyboard reach mpv.
pub fn is_screen() -> bool {
    std::fs::read_link("/proc/self/fd/0").is_ok_and(|path| is_virtual(&path.to_string_lossy()))
}

fn is_virtual(tty: &str) -> bool {
    tty.strip_prefix("/dev/tty")
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

/// Brings the console with this number to the screen; needs root.
#[cfg(target_os = "linux")]
pub fn show(number: u8) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    // From linux/vt.h.
    const VT_ACTIVATE: u32 = 0x5606;
    const VT_WAITACTIVE: u32 = 0x5607;

    let console = std::fs::File::open("/dev/tty0")?;
    for request in [VT_ACTIVATE, VT_WAITACTIVE] {
        // SAFETY: both requests take a plain number and the file is open.
        let result = unsafe {
            libc::ioctl(
                console.as_raw_fd(),
                request as _,
                libc::c_ulong::from(number),
            )
        };
        if result < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Waits until no other program of this user holds the display. The helpers of a browser
/// do so for a moment after it has ended, and nothing else can draw until then.
pub fn wait_for_display() {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    while display_is_taken() {
        if start.elapsed() > Duration::from_secs(5) {
            eprintln!("cloudkey-media: another program keeps the display");
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Never the case on systems without /proc.
fn display_is_taken() -> bool {
    let own = std::process::id().to_string();
    let processes = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    processes
        .filter(|process| process.file_name().to_string_lossy() != own)
        // Not readable for processes of other users and for those that have ended meanwhile.
        .filter_map(|process| std::fs::read_dir(process.path().join("fd")).ok())
        .flat_map(|files| files.flatten())
        .filter_map(|file| std::fs::read_link(file.path()).ok())
        .any(|target| target.to_string_lossy().starts_with("/dev/dri/card"))
}

/// Keeps keys from being written on the console, and discards them when dropped. Programs
/// that read the keyboard directly do not take them from the console.
pub struct Silent {
    #[cfg(target_os = "linux")]
    before: Option<libc::termios>,
}

impl Silent {
    #[cfg(target_os = "linux")]
    pub fn start() -> Self {
        // SAFETY: termios is plain data, filled in by tcgetattr if that succeeds.
        unsafe {
            let mut settings: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut settings) != 0 {
                return Silent { before: None };
            }
            let before = Some(settings);
            // Without ISIG no key ends the program.
            settings.c_lflag &= !(libc::ECHO | libc::ICANON | libc::ISIG);
            libc::tcsetattr(0, libc::TCSANOW, &settings);
            Silent { before }
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub fn start() -> Self {
        Silent {}
    }
}

impl Drop for Silent {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        if let Some(before) = &self.before {
            // SAFETY: the settings come from tcgetattr.
            unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, before) };
        }
    }
}

/// Lets the program leave a memory image named `core` in its directory if it crashes.
pub fn keep_core(command: &mut std::process::Command) {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let limit = libc::rlimit {
            rlim_cur: 500 << 20,
            rlim_max: 500 << 20,
        };
        // SAFETY: only calls setrlimit, which is allowed between fork and exec.
        unsafe {
            command.pre_exec(move || {
                libc::setrlimit(libc::RLIMIT_CORE, &limit);
                Ok(())
            });
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = command;
}

/// Keeps the console black until dropped, as it is visible whenever no program draws.
pub struct Black;

impl Black {
    pub fn start() -> Self {
        write("\x1b[?25l\x1b[2J\x1b[H");
        Black
    }
}

impl Drop for Black {
    fn drop(&mut self) {
        write("\x1b[2J\x1b[H\x1b[?25h");
    }
}

fn write(text: &str) {
    let mut out = std::io::stdout();
    // Without a console there is nothing to hide.
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_numbered_terminals_are_on_the_screen() {
        assert!(is_virtual("/dev/tty1"));
        for other in ["/dev/tty", "/dev/ttyAML0", "/dev/pts/1", "/dev/null"] {
            assert!(!is_virtual(other), "{other}");
        }
    }
}
