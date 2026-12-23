//! One volume for everything: TV, radio, videos and YouTube.
//!
//! The HDMI output has no volume of its own. ALSA therefore gets a default device with a
//! control in software, which all programs started from here use. The keys are read here,
//! whatever program is running.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use crate::{config, remote};

const CONTROL: &str = "cloudkey-media";
const DEVICE: &str = "</usr/share/alsa/alsa.conf>
pcm.!default {
	type plug
	slave.pcm \"cloudkey_volume\"
}
pcm.cloudkey_volume {
	type softvol
	slave.pcm \"sysdefault\"
	control { name \"cloudkey-media Playback Volume\" card 0 }
	min_dB -50.0
	max_dB 0.0
	resolution 101
}
";
/// Percent per key press.
const STEP: u32 = 5;

/// Contains what is shown after a key press.
fn file() -> PathBuf {
    config::cache_dir().join("volume")
}

/// `Lautstärke 70 %` or `Ton aus`
pub fn text() -> String {
    std::fs::read_to_string(file()).unwrap_or_default()
}

/// Sets up the control and watches the keys from now on. Without it the sound works as before.
pub fn start() {
    let path = config::cache_dir().join("alsa.conf");
    if let Err(error) = std::fs::write(&path, DEVICE) {
        eprintln!("cloudkey-media: volume: {error}");
        return;
    }
    // The control appears when the device is opened for the first time.
    let silence = Command::new("aplay")
        .args([
            "-q",
            "-f",
            "S16_LE",
            "-r",
            "48000",
            "-c",
            "2",
            "-s",
            "4800",
            "/dev/zero",
        ])
        .env("ALSA_CONFIG_PATH", &path)
        .stdin(Stdio::null())
        .status();
    let Some(mut level) = silence
        .is_ok_and(|status| status.success())
        .then(|| amixer(&["sget", CONTROL]))
        .flatten()
    else {
        eprintln!("cloudkey-media: this sound card gets no volume keys");
        return;
    };
    // SAFETY: called before any other thread has been started.
    unsafe { std::env::set_var("ALSA_CONFIG_PATH", &path) };

    thread::spawn(move || {
        let mut keys = remote::Keys::open();
        let mut muted = false;
        loop {
            for key in keys.pressed() {
                match key {
                    remote::MUTE => muted = !muted,
                    remote::LOUDER => (level, muted) = ((level + STEP).min(100), false),
                    remote::QUIETER => (level, muted) = (level.saturating_sub(STEP), false),
                    _ => continue,
                }
                let now = if muted { 0 } else { level };
                amixer(&["sset", CONTROL, &format!("{now}%")]);
                let text = match muted {
                    true => "Ton aus".into(),
                    false => format!("Lautstärke {level} %"),
                };
                if let Err(error) = std::fs::write(file(), text) {
                    eprintln!("cloudkey-media: volume: {error}");
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
    });
}

/// Runs amixer and returns the volume in percent.
fn amixer(arguments: &[&str]) -> Option<u32> {
    let output = Command::new("amixer")
        .args(["-c", "0"])
        .args(arguments)
        .output()
        .ok()?;
    percent(&String::from_utf8_lossy(&output.stdout))
}

fn percent(output: &str) -> Option<u32> {
    let (before, _) = output.split_once("%]")?;
    before.rsplit_once('[')?.1.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_answer_of_amixer() {
        let answer = "  Front Left: 85 [85%] [-7.50dB]\n  Front Right: 85 [85%] [-7.50dB]\n";
        assert_eq!(percent(answer), Some(85));
        assert_eq!(percent("amixer: Unable to find simple control"), None);
    }
}
