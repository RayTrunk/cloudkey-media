//! Keys of infrared remote controls: which code stands for which key, and learning new ones.
//!
//! The kernel turns codes into key presses. This module tells it the codes, so that both
//! the home screen and mpv see an ordinary keyboard.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::config;
use crate::language::tr;

pub struct Key {
    /// Name in the file with learned keys.
    id: &'static str,
    /// Name on the screen in German and English.
    names: [&'static str; 2],
    /// Key code from linux/input-event-codes.h. mpv reads its keys from the text console,
    /// which has no keys such as OK or volume, hence Enter, Esc and F8 to F10.
    code: u32,
    /// Code on the remote control of the X96 Max, which many boxes share.
    default: u64,
    /// The box cannot be used without it.
    pub needed: bool,
}

impl Key {
    pub fn name(&self) -> &'static str {
        let [german, english] = self.names;
        tr(german, english)
    }
}

const fn key(
    id: &'static str,
    names: [&'static str; 2],
    code: u32,
    default: u64,
    needed: bool,
) -> Key {
    Key {
        id,
        names,
        code,
        default,
        needed,
    }
}

pub const HOME: u16 = 102;
pub const MUTE: u16 = 66;
pub const QUIETER: u16 = 67;
pub const LOUDER: u16 = 68;

/// In the order in which they are learned.
pub const KEYS: [Key; 11] = [
    key("up", ["Hoch", "Up"], 103, 0x116, true),
    key("down", ["Runter", "Down"], 108, 0x11a, true),
    key("left", ["Links", "Left"], 105, 0x151, true),
    key("right", ["Rechts", "Right"], 106, 0x150, true),
    key("ok", ["OK", "OK"], 28, 0x113, true),
    key("back", ["Zurück", "Back"], 1, 0x119, true),
    key("menu", ["Menü", "Menu"], 15, 0x14c, false),
    key("home", ["Home", "Home"], 102, 0x111, false),
    key("volume-up", ["Lauter", "Volume +"], 68, 0x118, false),
    key("volume-down", ["Leiser", "Volume −"], 67, 0x110, false),
    key("mute", ["Stumm", "Mute"], 66, 0x143, false),
];

/// Codes and the index of their key in `KEYS`.
pub type Codes = BTreeMap<u64, usize>;

fn file() -> PathBuf {
    config::home()
        .unwrap_or_default()
        .join(".config/cloudkey-media-remote.conf")
}

fn parse(text: &str) -> Codes {
    let line = |line: &str| {
        let (id, code) = line.split_once('=')?;
        let key = KEYS.iter().position(|key| key.id == id.trim())?;
        let code = code.trim().strip_prefix("0x")?;
        Some((u64::from_str_radix(code, 16).ok()?, key))
    };
    text.lines().filter_map(line).collect()
}

/// Keys the user has taught.
pub fn learned() -> Codes {
    parse(&std::fs::read_to_string(file()).unwrap_or_default())
}

/// Adds the codes to the learned ones. A code that was known before changes its key.
pub fn learn(codes: &Codes) -> std::io::Result<()> {
    let mut all = learned();
    all.extend(codes);
    let mut text = String::from("# Learned in the settings of cloudkey-media.\n");
    for (code, &key) in &all {
        text += &format!("{} = {code:#x}\n", KEYS[key].id);
    }
    let file = file();
    if let Some(directory) = file.parent() {
        std::fs::create_dir_all(directory)?;
    }
    std::fs::write(file, text)
}

pub fn forget() -> std::io::Result<()> {
    match std::fs::remove_file(file()) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// All codes in use: the built-in ones and the learned ones, which come first.
fn all(learned: Codes) -> Codes {
    let mut codes: Codes = KEYS
        .iter()
        .enumerate()
        .map(|(index, key)| (key.default, index))
        .collect();
    codes.extend(learned);
    codes
}

#[derive(Debug, PartialEq)]
pub enum Progress {
    Waiting,
    Finished,
    /// A needed key was not pressed in time.
    GaveUp,
}

/// Asks for one key after the other.
pub struct Learner {
    pub codes: Codes,
    step: usize,
    /// When the current key was asked for.
    since: Instant,
    last: Option<u64>,
    last_at: Instant,
    /// The key pressed last already stands for something else.
    pub taken: bool,
}

impl Learner {
    /// A held key repeats its code more often than this.
    const PAUSE: Duration = Duration::from_millis(600);

    pub fn new(now: Instant) -> Self {
        Learner {
            codes: Codes::new(),
            step: 0,
            since: now,
            last: None,
            last_at: now,
            taken: false,
        }
    }

    /// The key to be pressed and its number.
    pub fn wanted(&self) -> Option<(usize, &'static Key)> {
        KEYS.get(self.step).map(|key| (self.step + 1, key))
    }

    pub fn received(&mut self, code: u64, now: Instant) {
        let quiet = now.duration_since(self.last_at) > Self::PAUSE;
        // At first the key that has started learning may still be held.
        let held = !quiet && self.last.is_none_or(|last| last == code);
        self.last = Some(code);
        self.last_at = now;
        if held || self.step == KEYS.len() {
            return;
        }
        self.taken = self.codes.contains_key(&code);
        self.since = now;
        if !self.taken {
            self.codes.insert(code, self.step);
            self.step += 1;
        }
    }

    /// Moves on if a key is missing.
    pub fn progress(&mut self, now: Instant) -> Progress {
        let Some((_, key)) = self.wanted() else {
            return Progress::Finished;
        };
        let patience = Duration::from_secs(if key.needed { 30 } else { 8 });
        if now.duration_since(self.since) < patience {
            return Progress::Waiting;
        }
        if key.needed {
            return Progress::GaveUp;
        }
        self.step += 1;
        self.since = now;
        self.taken = false;
        match self.wanted() {
            Some(_) => Progress::Waiting,
            None => Progress::Finished,
        }
    }
}

/// Tells the kernel all codes. Without a receiver there is nothing to do.
pub fn apply() -> std::io::Result<()> {
    device::set(&all(learned()), |key| key.code)
}

pub use device::{Keys, Receiver};

#[cfg(target_os = "linux")]
mod device {
    use std::fs::{self, File, OpenOptions};
    use std::io::{Error, ErrorKind, Read, Result};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    use super::{Codes, KEYS, Key};

    /// Directories of the infrared receivers, leaving out HDMI-CEC.
    fn receivers() -> Vec<PathBuf> {
        let Ok(entries) = fs::read_dir("/sys/class/rc") else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                fs::read_to_string(path.join("uevent"))
                    .is_ok_and(|text| !text.lines().any(|line| line == "DRV_NAME=cec"))
            })
            .collect()
    }

    /// Name of the first entry that is `prefix` followed by a number.
    fn child(directory: &Path, prefix: &str) -> Option<String> {
        let entries = fs::read_dir(directory).ok()?.flatten();
        let mut names = entries.filter_map(|entry| entry.file_name().into_string().ok());
        names.find(|name| {
            name.strip_prefix(prefix)
                .is_some_and(|number| number.parse::<u32>().is_ok())
        })
    }

    fn ioctl<T>(file: &File, request: u32, argument: &T) -> Result<()> {
        // SAFETY: each request below is used with the type it expects, and only read by the kernel.
        match unsafe { libc::ioctl(file.as_raw_fd(), request as _, argument) } {
            -1 => Err(Error::last_os_error()),
            _ => Ok(()),
        }
    }

    /// struct input_keymap_entry from linux/input.h
    #[repr(C)]
    #[derive(Default)]
    struct Entry {
        flags: u8,
        len: u8,
        index: u16,
        keycode: u32,
        scancode: [u8; 32],
    }
    const EVIOCSKEYCODE_V2: u32 = 0x4028_4504;
    const BY_INDEX: u8 = 1;

    pub(super) fn set(codes: &Codes, code_of: fn(&Key) -> u32) -> Result<()> {
        for receiver in receivers() {
            let Some(event) =
                child(&receiver, "input").and_then(|input| child(&receiver.join(input), "event"))
            else {
                continue;
            };
            let device = File::open(Path::new("/dev/input").join(event))?;
            // Key 0 removes an entry; the others move up until none is left.
            let first = Entry {
                flags: BY_INDEX,
                ..Entry::default()
            };
            while ioctl(&device, EVIOCSKEYCODE_V2, &first).is_ok() {}
            for (&code, &key) in codes {
                let mut entry = Entry {
                    len: 8,
                    keycode: code_of(&KEYS[key]),
                    ..Entry::default()
                };
                entry.scancode[..8].copy_from_slice(&code.to_ne_bytes());
                ioctl(&device, EVIOCSKEYCODE_V2, &entry)?;
            }
        }
        Ok(())
    }

    /// Reads codes while the keys have no effect, until dropped.
    pub struct Receiver(File);

    impl Receiver {
        pub fn open() -> Result<Self> {
            const LIRC_SET_REC_MODE: u32 = 0x4004_6912;
            const LIRC_MODE_SCANCODE: u32 = 8;
            let name = receivers()
                .iter()
                .find_map(|receiver| child(receiver, "lirc"))
                .ok_or(ErrorKind::NotFound)?;
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(Path::new("/dev").join(name))?;
            ioctl(&file, LIRC_SET_REC_MODE, &LIRC_MODE_SCANCODE)?;
            set(&Codes::new(), |key| key.code)?;
            Ok(Receiver(file))
        }

        /// The codes received since the last call.
        pub fn codes(&mut self) -> Vec<u64> {
            // struct lirc_scancode from linux/lirc.h, the code is in the last 8 bytes
            let mut events = [0; 24 * 32];
            // Fails with WouldBlock if there are none.
            let length = self.0.read(&mut events).unwrap_or(0);
            events[..length]
                .chunks_exact(24)
                .map(|event| u64::from_ne_bytes(event[16..].try_into().expect("8 bytes")))
                .collect()
        }
    }

    /// Notices keys of remote controls and keyboards, whatever program is running.
    pub struct Keys(Vec<File>);

    impl Keys {
        pub fn open() -> Self {
            let entries = fs::read_dir("/dev/input").into_iter().flatten().flatten();
            let events = entries.filter(|entry| {
                let name = entry.file_name();
                name.to_string_lossy().starts_with("event")
            });
            let open = |path| {
                OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(path)
            };
            Keys(events.filter_map(|entry| open(entry.path()).ok()).collect())
        }

        /// Codes of the keys pressed or repeated since the last call.
        pub fn pressed(&mut self) -> Vec<u16> {
            // struct input_event: time, type, code and value
            const SIZE: usize = std::mem::size_of::<libc::input_event>();
            const KEY: u16 = 1;
            let mut pressed = Vec::new();
            for device in &mut self.0 {
                let mut events = [0; SIZE * 64];
                while let Ok(length @ 1..) = device.read(&mut events) {
                    for event in events[..length].chunks_exact(SIZE) {
                        let event = &event[SIZE - 8..];
                        let number = |at| u16::from_ne_bytes([event[at], event[at + 1]]);
                        // The value is 0 when a key is released.
                        if number(0) == KEY && number(4) != 0 {
                            pressed.push(number(2));
                        }
                    }
                }
            }
            pressed
        }
    }

    impl Drop for Receiver {
        fn drop(&mut self) {
            if let Err(error) = super::apply() {
                eprintln!("cloudkey-media: cannot set the keys of the remote control: {error}");
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod device {
    use std::io::{ErrorKind, Result};

    pub(super) fn set(_: &super::Codes, _: fn(&super::Key) -> u32) -> Result<()> {
        Ok(())
    }

    pub struct Keys;

    impl Keys {
        pub fn open() -> Self {
            Keys
        }

        pub fn pressed(&mut self) -> Vec<u16> {
            Vec::new()
        }
    }

    pub struct Receiver;

    impl Receiver {
        pub fn open() -> Result<Self> {
            Err(ErrorKind::NotFound.into())
        }

        pub fn codes(&mut self) -> Vec<u64> {
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(start: Instant, milliseconds: u64) -> Instant {
        start + Duration::from_millis(milliseconds)
    }

    #[test]
    fn learned_codes_replace_the_built_in_ones() {
        let learned = parse("# x\nup = 0x99\nok = 0x116\nfoo = 0x1\ndown = 12\n");
        assert_eq!(learned, Codes::from([(0x99, 0), (0x116, 4)]));
        let all = all(learned);
        assert_eq!((all[&0x99], all[&0x116], all[&0x11a]), (0, 4, 1));
        assert_eq!(all.len(), KEYS.len() + 1);
    }

    #[test]
    fn learns_all_keys_once_each() {
        let start = Instant::now();
        let mut learner = Learner::new(start);
        for step in 0..KEYS.len() as u64 {
            let time = 1000 * (step + 1);
            learner.received(0x40 + step, after(start, time));
            learner.received(0x40 + step, after(start, time + 100));
            assert_eq!(learner.codes.len() as u64, step + 1);
        }
        let end = after(start, 12_000);
        assert_eq!(learner.progress(end), Progress::Finished);
        assert_eq!(learner.codes[&0x44], 4);
    }

    #[test]
    fn ignores_the_key_held_at_the_start() {
        let start = Instant::now();
        let mut learner = Learner::new(start);
        for time in [50, 150, 700, 1200] {
            learner.received(0x113, after(start, time));
        }
        assert!(learner.codes.is_empty());
        learner.received(0x116, after(start, 1300));
        assert_eq!(learner.codes, Codes::from([(0x116, 0)]));
    }

    #[test]
    fn refuses_a_key_that_is_taken() {
        let start = Instant::now();
        let mut learner = Learner::new(start);
        learner.received(1, after(start, 1000));
        learner.received(1, after(start, 3000));
        assert!(learner.taken);
        assert_eq!(learner.wanted().unwrap().1.id, "down");
        learner.received(2, after(start, 5000));
        assert!(!learner.taken);
        assert_eq!(learner.wanted().unwrap().1.id, "left");
    }

    #[test]
    fn skips_missing_keys_unless_they_are_needed() {
        let start = Instant::now();
        let mut learner = Learner::new(start);
        assert_eq!(learner.progress(after(start, 29_000)), Progress::Waiting);
        assert_eq!(learner.progress(after(start, 31_000)), Progress::GaveUp);
        let mut learner = Learner::new(start);
        for step in 0..6 {
            learner.received(step, after(start, 1000 * (step + 1)));
        }
        assert_eq!(learner.wanted().unwrap().1.id, "menu");
        assert_eq!(learner.progress(after(start, 15_000)), Progress::Waiting);
        assert_eq!(learner.wanted().unwrap().1.id, "home");
        for seconds in [24, 33, 42] {
            learner.progress(after(start, seconds * 1000));
        }
        assert_eq!(learner.progress(after(start, 51_000)), Progress::Finished);
        assert_eq!(learner.codes.len(), 6);
    }
}
