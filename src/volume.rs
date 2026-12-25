//! One volume for everything: TV, radio, videos and YouTube.
//!
//! The HDMI output has no volume of its own. ALSA therefore gets a default device with a
//! control in software, which all programs started from here use. The keys are read here,
//! whatever program is running.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use crate::language::tr;
use crate::{config, remote, say};

const CONTROL: &str = "cloudkey-media";
/// OUTPUT is replaced by the device to play on, CARD by the sound card that gets the control.
const DEVICE: &str = "</usr/share/alsa/alsa.conf>
pcm.!default {
	type plug
	slave.pcm \"cloudkey_volume\"
}
pcm.cloudkey_volume {
	type softvol
	slave.pcm \"OUTPUT\"
	control { name \"cloudkey-media Playback Volume\" card CARD }
	min_dB -50.0
	max_dB 0.0
	resolution 101
}
";
/// Plays on two cards at once, for boxes where the audio jack has a card of its own.
const BOTH: &str = "pcm.cloudkey_both {
	type plug
	slave { pcm \"cloudkey_cards\" channels 4 rate 48000 }
	ttable { 0.0 1 1.1 1 0.2 1 1.3 1 }
}
pcm.cloudkey_cards {
	type multi
	slaves {
		a { pcm \"hw:CARD\" channels 2 }
		b { pcm \"hw:JACK\" channels 2 }
	}
	bindings {
		0 { slave a channel 0 }
		1 { slave a channel 1 }
		2 { slave b channel 0 }
		3 { slave b channel 1 }
	}
}
";
/// `hdmi`, `aux` or `both`, written by the settings and by the command `cloudkey-audio` of the boxes.
/// `cloudkey-media@.service` makes it writable.
const CHOICE: &str = "/etc/cloudkey/audio";
/// Percent per key press.
const STEP: u32 = 5;

/// Contains what is shown after a key press.
fn file() -> PathBuf {
    config::cache_dir().join("volume")
}

/// `Volume 70%` or `Muted` in the language of the user
pub fn text() -> String {
    std::fs::read_to_string(file()).unwrap_or_default()
}

/// Where the sound goes on boxes with separate sound cards for HDMI and the audio jack.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Output {
    Both,
    Hdmi,
    Aux,
}

impl Output {
    pub const ALL: [Self; 3] = [Self::Both, Self::Hdmi, Self::Aux];

    /// As in the file `CHOICE`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Both => "both",
            Self::Hdmi => "hdmi",
            Self::Aux => "aux",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Both => tr("HDMI und AUX", "HDMI and AUX"),
            Self::Hdmi => "HDMI",
            Self::Aux => "AUX",
        }
    }

    /// Normally both are used.
    fn read(word: &str) -> Self {
        let known = Self::ALL.into_iter().find(|o| o.word() == word.trim());
        known.unwrap_or(Self::Both)
    }
}

/// What the volume keys change.
struct Control {
    card: String,
    level: u32,
    muted: bool,
}

impl Control {
    fn apply(&self) {
        let now = if self.muted { 0 } else { self.level };
        amixer(&self.card, &["sset", CONTROL, &format!("{now}%")]);
    }
}

/// Empty if the sound card gets no volume keys.
static CONTROL_NOW: Mutex<Option<Control>> = Mutex::new(None);

fn control() -> MutexGuard<'static, Option<Control>> {
    CONTROL_NOW.lock().unwrap_or_else(|e| e.into_inner())
}

fn cards() -> String {
    std::fs::read_to_string("/proc/asound/cards").unwrap_or_default()
}

fn choice() -> Output {
    Output::read(&std::fs::read_to_string(CHOICE).unwrap_or_default())
}

/// Where the sound goes, or `None` if the box has nothing to choose from.
pub fn output() -> Option<Output> {
    let cards = cards();
    (find(&cards, HDMI).is_some() && find(&cards, JACK).is_some()).then(choice)
}

/// Sends the sound of all programs started from now on to another output and returns a message for the user.
/// Nothing may be playing meanwhile.
pub fn select(word: &str) -> String {
    let output = Output::read(word);
    let name = output.name();
    if let Err(error) = std::fs::write(CHOICE, format!("{}\n", output.word())) {
        eprintln!("cloudkey-media: {CHOICE}: {error}");
        return say!(
            "Die Tonausgabe lässt sich nicht speichern: {error}",
            "The sound output cannot be saved: {error}"
        );
    }
    let mut control = control();
    let Some(control) = control.as_mut() else {
        return say!(
            "Tonausgabe: {name}, ab dem nächsten Start der Oberfläche.",
            "Sound output: {name}, from the next start of the TV interface."
        );
    };
    let Some((place, card, _)) = open(output) else {
        return tr(
            "Der Ton lässt sich gerade nicht ausgeben.",
            "There is no sound at the moment.",
        )
        .into();
    };
    // Each card has a control of its own, so the volume is taken along.
    control.card = card;
    control.apply();
    match place {
        0 => say!("Tonausgabe: {name}", "Sound output: {name}"),
        _ => say!(
            "{name} ist gerade nicht verfügbar, der Ton kommt über {}.",
            "{name} is not available at the moment, the sound comes from {}.",
            control.card
        ),
    }
}

/// Writes the ALSA configuration for the first way to play that works. Returns its place in the list of `devices`,
/// the card with the control, and the volume.
fn open(output: Output) -> Option<(usize, String, u32)> {
    let path = file_for_alsa();
    let all = devices(&cards(), output).into_iter().enumerate();
    all.into_iter().find_map(|(place, (card, device))| {
        if let Err(error) = std::fs::write(&path, device) {
            eprintln!("cloudkey-media: volume: {error}");
            return None;
        }
        // The control appears when the device is opened for the first time.
        let silence = Command::new("aplay")
            .args(["-q", "-f", "S16_LE", "-r", "48000", "-c", "2", "-s", "4800"])
            .arg("/dev/zero")
            .env("ALSA_CONFIG_PATH", &path)
            .stdin(Stdio::null())
            .status();
        if !silence.is_ok_and(|status| status.success()) {
            return None;
        }
        let level = amixer(&card, &["sget", CONTROL])?;
        Some((place, card, level))
    })
}

fn file_for_alsa() -> PathBuf {
    config::cache_dir().join("alsa.conf")
}

/// Sets up the control and watches the keys from now on. Without it the sound works as before.
pub fn start() {
    let Some((_, card, level)) = open(choice()) else {
        eprintln!("cloudkey-media: this sound card gets no volume keys");
        return;
    };
    // SAFETY: called before any other thread has been started.
    unsafe { std::env::set_var("ALSA_CONFIG_PATH", file_for_alsa()) };
    *control() = Some(Control {
        card,
        level,
        muted: false,
    });

    thread::spawn(move || {
        let mut keys = remote::Keys::open();
        loop {
            for key in keys.pressed() {
                let mut control = control();
                let Some(control) = control.as_mut() else {
                    continue;
                };
                let level = control.level;
                (control.level, control.muted) = match key {
                    remote::MUTE => (level, !control.muted),
                    remote::LOUDER => ((level + STEP).min(100), false),
                    remote::QUIETER => (level.saturating_sub(STEP), false),
                    _ => continue,
                };
                control.apply();
                let text = match control.muted {
                    true => tr("Ton aus", "Muted").into(),
                    false => say!("Lautstärke {} %", "Volume {}%", control.level),
                };
                if let Err(error) = std::fs::write(file(), text) {
                    eprintln!("cloudkey-media: volume: {error}");
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
    });
}

/// Parts of the names of the sound cards.
const HDMI: &str = "HDMI";
const JACK: &str = "ANALOG";

/// Finds a card by a part of its name in the content of `/proc/asound/cards`.
fn find<'a>(cards: &'a str, name: &str) -> Option<&'a str> {
    cards
        .lines()
        .filter_map(|line| Some(line.split_once('[')?.1.split_once("]:")?.0.trim()))
        .find(|id| id.to_ascii_uppercase().contains(name))
}

/// The ways to play, best first, as the card for the control and the ALSA configuration. With separate cards for HDMI
/// and the audio jack, `output` decides. Otherwise it is the card for HDMI or the first one,
/// which can be S/PDIF. `cards` is the content of `/proc/asound/cards`.
fn devices(cards: &str, output: Output) -> Vec<(String, String)> {
    let device = |card: &str, output: &str| {
        let text = DEVICE.replace("OUTPUT", output).replace("CARD", card);
        (card.to_string(), text)
    };
    let mut all = Vec::new();
    if let Some(hdmi) = find(cards, HDMI) {
        if let Some(jack) = find(cards, JACK) {
            match output {
                Output::Hdmi => {}
                Output::Aux => all.push(device(jack, "sysdefault:CARD")),
                Output::Both => {
                    let (card, text) = device(hdmi, "cloudkey_both");
                    let both = BOTH.replace("CARD", hdmi).replace("JACK", jack);
                    all.push((card, text + &both));
                }
            }
        }
        all.push(device(hdmi, "sysdefault:CARD"));
    }
    all.push(device("0", "sysdefault"));
    all
}

/// Runs amixer and returns the volume in percent.
fn amixer(card: &str, arguments: &[&str]) -> Option<u32> {
    let output = Command::new("amixer")
        .args(["-c", card])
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

    const X88: &str = " 0 [ROCKCHIPSPDIF  ]: simple-card - ROCKCHIP,SPDIF\n                      ROCKCHIP,SPDIF\n\
                        1 [Analog         ]: simple-card - Analog\n                      Analog\n\
                        2 [HDMI           ]: simple-card - HDMI\n                      HDMI\n";

    fn names(all: &[(String, String)]) -> Vec<&str> {
        all.iter().map(|(card, _)| card.as_str()).collect()
    }

    #[test]
    fn plays_on_hdmi_and_the_audio_jack() {
        for word in ["", "both\n", "x"] {
            let all = devices(X88, Output::read(word));
            assert_eq!(names(&all), ["HDMI", "HDMI", "0"]);
            assert!(all[0].1.contains("hw:HDMI") && all[0].1.contains("hw:Analog"));
            assert!(all[0].1.contains("card HDMI }"));
            assert!(all[1].1.contains("\"sysdefault:HDMI\"") && !all[1].1.contains("Analog"));
            assert!(
                all.iter()
                    .all(|(_, text)| !text.contains("CARD") && !text.contains("JACK"))
            );
        }
    }

    #[test]
    fn plays_only_where_the_user_wants() {
        let hdmi = devices(X88, Output::read("hdmi\n"));
        assert_eq!(names(&hdmi), ["HDMI", "0"]);
        assert!(!hdmi[0].1.contains("Analog"));
        let jack = devices(X88, Output::read("aux"));
        assert_eq!(names(&jack), ["Analog", "HDMI", "0"]);
        assert!(jack[0].1.contains("\"sysdefault:Analog\"") && !jack[0].1.contains("HDMI"));
    }

    #[test]
    fn keeps_a_single_card() {
        let all = devices(" 0 [BOX            ]: axg-sound-card - BOX\n", Output::Aux);
        assert_eq!(names(&all), ["0"]);
        assert!(all[0].1.contains("\"sysdefault\"") && all[0].1.contains("card 0 }"));
        assert_eq!(devices("", Output::Both).len(), 1);
    }

    #[test]
    fn knows_the_words_of_all_outputs() {
        for output in Output::ALL {
            assert_eq!(Output::read(output.word()), output);
        }
    }

    #[test]
    fn reads_the_answer_of_amixer() {
        let answer = "  Front Left: 85 [85%] [-7.50dB]\n  Front Right: 85 [85%] [-7.50dB]\n";
        assert_eq!(percent(answer), Some(85));
        assert_eq!(percent("amixer: Unable to find simple control"), None);
    }
}
