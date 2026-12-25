//! Settings file with one `name = value` per line and `#` comments.

use std::path::PathBuf;

use crate::language::Language;

#[derive(Debug, Default, PartialEq)]
pub struct Config {
    /// mpv binary, found automatically if unset.
    pub mpv: Option<PathBuf>,
    /// Value for `--hwdec`, chosen by the hardware if unset.
    pub hwdec: Option<String>,
    /// Value for `--audio-device`, see `mpv --audio-device=help`.
    pub audio_device: Option<String>,
    /// Further channel ids from the iptv-org list, separated by commas.
    pub channels: Vec<String>,
    /// Files or addresses of lists with further channels, all of which are shown.
    pub playlists: Vec<String>,
    /// The same for the radio.
    pub radio_playlists: Vec<String>,
    /// Name of the place shown with the weather.
    pub place: String,
    /// Latitude and longitude for the weather; without them no forecast is loaded.
    pub location: Option<(f64, f64)>,
    /// Language of all texts, English if unset.
    pub language: Option<Language>,
}

pub fn parse(text: &str) -> Result<Config, String> {
    let mut config = Config::default();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let number = index + 1;
        let (name, value) = line
            .split_once('=')
            .ok_or(format!("line {number}: expected name = value"))?;
        let value = value.trim();
        match name.trim() {
            "mpv" => config.mpv = Some(value.into()),
            "hwdec" => config.hwdec = Some(value.into()),
            "audio_device" => config.audio_device = Some(value.into()),
            "channels" => config.channels = list(value).map(String::from).collect(),
            // May be given several times.
            "playlists" => config.playlists.extend(list(value).map(String::from)),
            "radio_playlists" => config.radio_playlists.extend(list(value).map(String::from)),
            "place" => config.place = value.into(),
            "language" => {
                config.language = Some(Language::from_code(value).ok_or(format!(
                    "line {number}: expected language = de or language = en"
                ))?)
            }
            "location" => {
                config.location = Some(location(value).ok_or(format!(
                    "line {number}: expected location = latitude, longitude"
                ))?)
            }
            other => return Err(format!("line {number}: unknown setting {other}")),
        }
    }
    Ok(config)
}

fn list(value: &str) -> impl Iterator<Item = &str> {
    value
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
}

fn location(value: &str) -> Option<(f64, f64)> {
    let (latitude, longitude) = value.split_once(',')?;
    let latitude: f64 = latitude.trim().parse().ok()?;
    let longitude: f64 = longitude.trim().parse().ok()?;
    (latitude.abs() <= 90.0 && longitude.abs() <= 180.0).then_some((latitude, longitude))
}

fn files() -> [PathBuf; 2] {
    let user = home().unwrap_or_default();
    [
        user.join(".config/cloudkey-media.conf"),
        "/etc/cloudkey-media.conf".into(),
    ]
}

/// Changes settings in `~/.config/cloudkey-media.conf`, each to one line per value.
pub fn save(changes: &[(&str, Vec<String>)]) -> Result<(), String> {
    let [file, system] = files();
    let old = std::fs::read_to_string(&file)
        .or_else(|_| std::fs::read_to_string(system))
        .unwrap_or_default();
    let new = change(&old, changes);
    parse(&new)?;
    let partial = file.with_extension("part");
    file.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&partial, new))
        .and_then(|()| std::fs::rename(&partial, &file))
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// Leaves comments and other settings as they are.
fn change(text: &str, changes: &[(&str, Vec<String>)]) -> String {
    let changed = |line: &&str| {
        let name = line.split('=').next().unwrap_or_default().trim();
        changes.iter().any(|(known, _)| *known == name)
    };
    let mut lines: Vec<_> = text
        .lines()
        .filter(|line| !changed(line))
        .map(String::from)
        .collect();
    for (name, values) in changes {
        lines.extend(values.iter().map(|value| format!("{name} = {value}")));
    }
    lines.join("\n") + "\n"
}

/// For lists and channels added in the settings.
pub fn sources_dir() -> PathBuf {
    home().unwrap_or_default().join(".config/cloudkey-media")
}

/// Single channels the user has added; `kind` is `tv` or `radio`.
pub fn own_file(kind: &str) -> PathBuf {
    sources_dir().join(format!("own-{kind}.m3u"))
}

/// Reads `~/.config/cloudkey-media.conf`, or `/etc/cloudkey-media.conf` if there is none.
pub fn load() -> Result<Config, String> {
    for path in files() {
        match std::fs::read_to_string(&path) {
            Ok(text) => return parse(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Ok(Config::default())
}

pub fn home() -> Option<PathBuf> {
    std::env::home_dir().filter(|home| !home.as_os_str().is_empty())
}

pub fn cache_dir() -> PathBuf {
    home().unwrap_or_default().join(".cache/cloudkey-media")
}

/// Id of the TV channel watched last, empty if there is none.
pub fn last_tv() -> String {
    std::fs::read_to_string(last_tv_file()).unwrap_or_default()
}

/// Written while watching TV, see `data/zap.lua`.
pub fn last_tv_file() -> PathBuf {
    cache_dir().join("last-tv")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_the_location() {
        let read = |value: &str| parse(&format!("place = Berlin\nlocation = {value}"));
        assert_eq!(read("52.52, 13.41").unwrap().location, Some((52.52, 13.41)));
        for wrong in ["", "52.52", "95, 13", "NaN, 13", "52.52, x"] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn reads_the_language() {
        assert_eq!(parse("").unwrap().language, None);
        let read = |value: &str| parse(&format!("language = {value}"));
        assert_eq!(read("en").unwrap().language, Some(Language::English));
        assert_eq!(read("de").unwrap().language, Some(Language::German));
        assert!(read("fr").is_err());
    }

    #[test]
    fn reads_all_settings() {
        let config =
            parse("# box\nmpv = /usr/bin/mpv\nhwdec=no\naudio_device = alsa/default\nchannels = A.de, B.de,\nplaylists = /a b.m3u, /c.m3u").unwrap();
        assert_eq!(config.mpv, Some("/usr/bin/mpv".into()));
        assert_eq!(config.hwdec.as_deref(), Some("no"));
        assert_eq!(config.audio_device.as_deref(), Some("alsa/default"));
        assert_eq!(config.channels, ["A.de", "B.de"]);
        assert_eq!(config.playlists, ["/a b.m3u", "/c.m3u"]);
    }

    #[test]
    fn changes_keep_everything_else() {
        let old = "# box\nplace = Berlin\nhwdec = no\nplaylists = /a, /b\nplaylists = /c\n";
        let new = change(
            old,
            &[
                ("place", vec![]),
                ("playlists", vec!["/a".into(), "https://x.example/".into()]),
            ],
        );
        let expected = "# box\nhwdec = no\nplaylists = /a\nplaylists = https://x.example/\n";
        assert_eq!(new, expected);
        assert_eq!(parse(&new).unwrap().playlists, ["/a", "https://x.example/"]);
        assert_eq!(
            change("", &[("place", vec!["Köln".into()])]),
            "place = Köln\n"
        );
    }

    #[test]
    fn names_the_faulty_line() {
        assert_eq!(
            parse("\nvolume = 5").unwrap_err(),
            "line 2: unknown setting volume"
        );
        assert_eq!(parse("mpv").unwrap_err(), "line 1: expected name = value");
    }
}
