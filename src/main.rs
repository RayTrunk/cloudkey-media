use std::process::ExitCode;

use cloudkey_media::player::{Kind, Player};
use cloudkey_media::{catalog, config, language};

const USAGE: &str = "usage: cloudkey-media [tv|radio [CHANNEL]]

Without arguments the home screen is shown. tv and radio list the channels
or play CHANNEL. While watching TV, the up and down keys switch channels;
Esc or q stops playback.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cloudkey-media: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let config = config::load()?;
    language::choose(config.language);
    let (kind, channels) = match args.first().map(String::as_str) {
        #[cfg(feature = "ui")]
        None => return show_home(config),
        #[cfg(feature = "ui")]
        Some("home") => {
            let message = args.get(1).cloned().unwrap_or_default();
            let card = args.get(2).and_then(|card| card.parse().ok());
            let chosen = cloudkey_media::home::run(config, message, card.unwrap_or_default())
                .map_err(|e| e.to_string())?;
            print!("{}", chosen.unwrap_or_default());
            return Ok(());
        }
        // For cloudkey-media@.service.
        #[cfg(target_os = "linux")]
        Some("console") => {
            let number = args.get(1).and_then(|n| n.parse().ok()).ok_or(USAGE)?;
            return cloudkey_media::console::show(number)
                .map_err(|e| format!("cannot switch to console {number}: {e}"));
        }
        Some("tv") => (Kind::Tv, catalog::load_tv(&config, true)),
        Some("radio") => (Kind::Radio, catalog::load_radio(&config, true)),
        Some("-h" | "--help") => {
            println!("{USAGE}");
            return Ok(());
        }
        _ => return Err(USAGE.into()),
    };
    if args.len() == 1 {
        for channel in &channels {
            println!("{}", channel.name);
        }
        return Ok(());
    }
    let query = args[1..].join(" ");
    let channel = catalog::find(&channels, &query).ok_or(format!("no channel named {query}"))?;
    let player = Player::new(&config);
    match kind {
        Kind::Tv => player.watch(&channels, &channel.id),
        Kind::Radio => player.play(channel, kind),
    }
}

/// Alternates between the home screen and mpv. The screen runs in a process of its own,
/// so that the display is free for mpv when it ends.
#[cfg(feature = "ui")]
fn show_home(mut config: config::Config) -> Result<(), String> {
    use std::fs::File;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use cloudkey_media::language::tr;
    use cloudkey_media::{console, home, news, say, screen};

    if cfg!(target_os = "linux") && !console::is_screen() {
        return Err(
            "the home screen needs the console of the TV. Start it there, or from here with\n\
             sudo systemctl start cloudkey-media@$USER"
                .into(),
        );
    }
    // Messages would show up on the TV when the home screen ends.
    let log = config::cache_dir().join("home.log");
    std::fs::create_dir_all(config::cache_dir())
        .map_err(|e| format!("cannot write to {}: {e}", config::cache_dir().display()))?;
    cloudkey_media::volume::start();
    let _black = console::Black::start();
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut message = String::new();
    let mut crashes = 0;
    // The card that is open, so that the user returns to it.
    let mut card = 0;
    loop {
        screen::wait_for_tv();
        let started = Instant::now();
        // Also after a crash while learning, when no key has an effect.
        if let Err(error) = cloudkey_media::remote::apply() {
            eprintln!("cloudkey-media: cannot set the keys of the remote control: {error}");
        }
        let errors =
            File::create(&log).map_err(|e| format!("cannot write {}: {e}", log.display()))?;
        let mut command = Command::new(&program);
        console::keep_core(&mut command);
        if let Some(mode) = screen::small_mode() {
            command
                .env("SLINT_DRM_MODE", mode)
                .env("SLINT_SCALE_FACTOR", screen::SMALL_SCALE);
        }
        let ended = command
            .current_dir(config::cache_dir())
            .args(["home", &message, &card.to_string()])
            .stdin(Stdio::inherit())
            .stderr(errors)
            .output()
            .map_err(|e| format!("cannot start the home screen: {e}"))?;
        if !ended.status.success() {
            let error = format!("home screen: {}, see {}", ended.status, log.display());
            // The screen comes back, unless it fails again and again.
            crashes = match started.elapsed() < Duration::from_secs(10) {
                true => crashes + 1,
                false => 1,
            };
            if crashes > 3 {
                return Err(error);
            }
            eprintln!("cloudkey-media: {error}");
            std::thread::sleep(Duration::from_secs(1));
            message = tr(
                "Der Startbildschirm wurde nach einem Fehler neu gestartet.",
                "The home screen was started again after an error.",
            )
            .into();
            continue;
        }
        let id = String::from_utf8_lossy(&ended.stdout);
        if id.is_empty() {
            return Ok(());
        }
        if id == cloudkey_media::youtube::ID {
            card = home::YOUTUBE;
            message = cloudkey_media::youtube::run().err().unwrap_or_default();
            continue;
        }
        if let Some(video) = id.strip_prefix(home::VIDEO) {
            card = home::NEWS;
            let played = Player::new(&config).play_video(news::source().video_name, video);
            message = played.err().unwrap_or_default();
            continue;
        }
        card = 0;
        if let Some(output) = id.strip_prefix(home::SOUND) {
            message = cloudkey_media::volume::select(output);
            continue;
        }
        if let Some(code) = id.strip_prefix(home::LANGUAGE) {
            let saved = config::save(&[("language", vec![code.into()])]);
            // Without the file the next home screen would be in the old language again.
            message = match saved.and_then(|()| config::load()) {
                Ok(new) => {
                    config = new;
                    language::choose(config.language);
                    let name = language::now().name();
                    say!("Sprache: {name}", "Language: {name}")
                }
                Err(error) => error,
            };
            continue;
        }
        if id == home::CHANGED {
            message = match config::load() {
                Ok(new) => {
                    config = new;
                    tr(
                        "Die Einstellungen sind übernommen.",
                        "The settings are in effect.",
                    )
                    .into()
                }
                Err(error) => error,
            };
            continue;
        }
        let channels = catalog::load_tv(&config, false);
        let watched = Player::new(&config).watch(&channels, &id);
        message = watched.err().unwrap_or_default();
    }
}
