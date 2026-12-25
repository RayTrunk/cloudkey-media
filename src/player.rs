//! Plays a channel with mpv.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use crate::catalog::Channel;
use crate::config::{self, Config};
use crate::console;
use crate::language;
use crate::m3u::Entry;

/// mpv from the cloudkey-media-arm64 package, built with the hardware decoders of the boxes.
const BUNDLED_MPV: &str = "/opt/cloudkey-media/bin/mpv";
/// Exit code of mpv if a file could not be played.
const NOT_PLAYABLE: i32 = 2;
/// Switches channels inside mpv.
const ZAP: &str = include_str!("../data/zap.lua");

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Tv,
    Radio,
}

pub struct Player {
    mpv: PathBuf,
    hwdec: Option<String>,
    audio_device: Option<String>,
    /// Arguments for the planes of the display controller.
    planes: &'static [&'static str],
}

impl Player {
    pub fn new(config: &Config) -> Self {
        let bundled = Path::new(BUNDLED_MPV);
        let default = if bundled.exists() {
            bundled
        } else {
            Path::new("mpv")
        };
        let board = std::fs::read("/proc/device-tree/compatible").unwrap_or_default();
        let board = String::from_utf8_lossy(&board);
        Player {
            mpv: config.mpv.clone().unwrap_or(default.into()),
            hwdec: config.hwdec.clone().or(hwdec_for(&board).map(String::from)),
            audio_device: config.audio_device.clone(),
            planes: planes_for(&board),
        }
    }

    /// Plays the channel until the user quits; a stream that cannot be opened is
    /// replaced by the next one.
    pub fn play(&self, channel: &Channel, kind: Kind) -> Result<(), String> {
        for stream in &channel.streams {
            let status = Command::new(&self.mpv)
                .args(self.arguments(stream, &channel.name, kind))
                .status()
                .map_err(|e| format!("cannot start {}: {e}", self.mpv.display()))?;
            match status.code() {
                Some(NOT_PLAYABLE) => eprintln!("{}: {} does not play", channel.name, stream.url),
                Some(1) => return Err("mpv could not start, see its messages above".into()),
                _ => return Ok(()),
            }
        }
        Err(format!("{}: no stream plays at the moment", channel.name))
    }

    /// Shows the channel with the id `first` and lets the user switch to the others,
    /// until they leave.
    pub fn watch(&self, channels: &[Channel], first: &str) -> Result<(), String> {
        self.show(channels, first, false)
    }

    /// Plays a video to its end.
    pub fn play_video(&self, name: &str, url: &str) -> Result<(), String> {
        let stream = Entry {
            url: url.into(),
            ..Entry::default()
        };
        let video = Channel {
            id: "video".into(),
            name: name.into(),
            group: String::new(),
            streams: vec![stream],
        };
        self.show(&[video], "video", true)
    }

    fn show(&self, channels: &[Channel], first: &str, once: bool) -> Result<(), String> {
        let dir = config::cache_dir();
        let (script, list) = (dir.join("zap.lua"), dir.join("channels.tsv"));
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&script, ZAP))
            .and_then(|()| std::fs::write(&list, stream_list(channels)))
            .map_err(|e| format!("cannot write to {}: {e}", dir.display()))?;

        let mut command = Command::new(&self.mpv);
        command
            .args(["--ytdl=no", "--idle=yes", "--force-window=immediate"])
            .arg("--network-timeout=10")
            // The playlist is a local file, for which mpv reads only one second ahead; any
            // slower download would stop the picture.
            .arg("--cache=yes")
            // Only the keys of the script: others would take screenshots or turn on filters.
            .arg("--input-default-bindings=no")
            .args(["--osc=no", "--osd-font=Open Sans", "--osd-font-size=36"])
            .arg(format!("--script={}", script.display()))
            .args(self.device_arguments(Kind::Tv))
            .env("CLOUDKEY_CHANNELS", &list)
            .env("CLOUDKEY_CHANNEL", first)
            .env("CLOUDKEY_LANGUAGE", language::now().code())
            .env("CLOUDKEY_LAST", config::last_tv_file())
            .env("CLOUDKEY_PLAYLIST", dir.join("stream.m3u8"))
            .env("CLOUDKEY_VOLUME", dir.join("volume"))
            // The playlist is a local file that names streams on the internet.
            .arg("--demuxer-lavf-o=protocol_whitelist=[file,crypto,data,http,https,tcp,tls]");
        if once {
            command.env("CLOUDKEY_ONCE", "1");
        }
        if console::is_screen() {
            // Text would show up on the TV between the home screen and the picture.
            command
                .arg("--really-quiet")
                .env("CLOUDKEY_LOG", dir.join("mpv.log"));
        }
        let status = command
            .status()
            .map_err(|e| format!("cannot start {}: {e}", self.mpv.display()))?;
        match status.code() {
            Some(1 | NOT_PLAYABLE) => Err("mpv could not start".into()),
            _ => Ok(()),
        }
    }

    /// Starts a radio station in the background.
    pub fn start_radio(&self, channel: &Channel) -> Result<Child, String> {
        Command::new(&self.mpv)
            .arg("--no-terminal")
            .args(self.arguments(&channel.streams[0], &channel.name, Kind::Radio))
            // mpv goes on to the next one if a stream does not open or ends.
            .args(channel.streams[1..].iter().map(|stream| &stream.url))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", self.mpv.display()))
    }

    fn arguments(&self, stream: &Entry, title: &str, kind: Kind) -> Vec<String> {
        let mut args = vec![
            "--ytdl=no".to_string(),
            format!("--force-media-title={title}"),
        ];
        args.extend(self.device_arguments(kind));
        if let Some(agent) = &stream.user_agent {
            args.push(format!("--user-agent={agent}"));
        }
        args.push("--".into());
        args.push(stream.url.clone());
        args
    }

    fn device_arguments(&self, kind: Kind) -> Vec<String> {
        let mut args = Vec::new();
        match (kind, &self.hwdec) {
            (Kind::Radio, _) => args.push("--no-video".into()),
            (Kind::Tv, Some(hwdec)) => args.push(format!("--hwdec={hwdec}")),
            (Kind::Tv, None) => {}
        }
        if kind == Kind::Tv {
            args.extend(self.planes.iter().map(|plane| plane.to_string()));
        }
        if let Some(device) = &self.audio_device {
            args.push(format!("--audio-device={device}"));
        }
        args
    }
}

/// The channels in the format of `zap.lua`.
fn stream_list(channels: &[Channel]) -> String {
    let mut list = String::new();
    for channel in channels {
        for stream in &channel.streams {
            let agent = stream.user_agent.as_deref().unwrap_or_default();
            let fields = [
                &channel.id,
                &channel.name,
                &channel.group,
                agent,
                &stream.url,
            ];
            list += &fields.map(|field| field.replace('\t', " ")).join("\t");
            list.push('\n');
        }
    }
    list
}

/// The bundled mpv.conf is made for stateless decoders, as on Allwinner, Rockchip and the Amlogic S4;
/// the older Amlogic chips have a stateful one.
fn hwdec_for(compatible: &str) -> Option<&'static str> {
    let stateful = compatible.contains("amlogic,") && !compatible.contains("amlogic,s4\0");
    stateful.then_some("v4l2m2m-copy")
}

/// The bundled mpv.conf puts video directly on an overlay plane of the display.
fn planes_for(compatible: &str) -> &'static [&'static str] {
    if compatible.contains("rockchip,rk3528") {
        // Only the primary plane can show video.
        &[
            "--drm-draw-plane=overlay",
            "--drm-drmprime-video-plane=primary",
        ]
    } else if ["allwinner,sun50i-h616", "allwinner,sun50i-h618", "amlogic,s4\0"]
        .iter()
        .any(|soc| compatible.contains(soc))
    {
        // The driver of the display DE33 has no video formats, and the video plane of the S4 stays
        // green, so the GPU draws the picture.
        &["--gpu-hwdec-interop=v4l2request"]
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream() -> Entry {
        Entry {
            url: "https://a.example/x".into(),
            user_agent: Some("A, b".into()),
            ..Entry::default()
        }
    }

    fn player(mpv: &str) -> Player {
        Player {
            mpv: mpv.into(),
            hwdec: Some("v4l2m2m-copy".into()),
            audio_device: Some("alsa/x".into()),
            planes: planes_for("vendor,box\0rockchip,rk3528\0"),
        }
    }

    #[test]
    fn tv_uses_the_hardware_decoder() {
        assert_eq!(
            player("mpv").arguments(&stream(), "ZDF", Kind::Tv),
            [
                "--ytdl=no",
                "--force-media-title=ZDF",
                "--hwdec=v4l2m2m-copy",
                "--drm-draw-plane=overlay",
                "--drm-drmprime-video-plane=primary",
                "--audio-device=alsa/x",
                "--user-agent=A, b",
                "--",
                "https://a.example/x"
            ]
        );
    }

    #[test]
    fn the_list_names_every_stream_of_a_channel() {
        let other = Entry {
            url: "https://b.example/\tx".into(),
            ..Entry::default()
        };
        let channel = Channel {
            id: "a".into(),
            name: "A".into(),
            group: "G".into(),
            streams: vec![stream(), other],
        };
        assert_eq!(
            stream_list(&[channel]),
            "a\tA\tG\tA, b\thttps://a.example/x\na\tA\tG\t\thttps://b.example/ x\n"
        );
    }

    #[test]
    fn radio_shows_no_video() {
        let args = player("mpv").arguments(&stream(), "SWR3", Kind::Radio);
        assert!(args.contains(&"--no-video".to_string()));
        assert!(
            !args
                .iter()
                .any(|a| a.starts_with("--hwdec") || a.starts_with("--drm"))
        );
    }

    #[test]
    fn decoder_depends_on_the_board() {
        assert_eq!(hwdec_for("vendor,box\0amlogic,sm1\0"), Some("v4l2m2m-copy"));
        assert_eq!(hwdec_for("vendor,box\0allwinner,sun50i-h618\0"), None);
        assert_eq!(hwdec_for("vendor,box\0amlogic,s905w2\0amlogic,s4\0"), None);
        assert!(planes_for("vendor,box\0amlogic,sm1\0").is_empty());
        assert_eq!(
            planes_for("vendor,box\0allwinner,sun50i-h618\0"),
            ["--gpu-hwdec-interop=v4l2request"]
        );
    }

    #[test]
    fn a_missing_mpv_is_reported() {
        let channel = Channel {
            id: "a".into(),
            name: "A".into(),
            group: "G".into(),
            streams: vec![stream()],
        };
        let error = player("/nonexistent/mpv")
            .play(&channel, Kind::Tv)
            .unwrap_err();
        assert!(error.starts_with("cannot start"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn the_next_stream_is_tried_if_one_does_not_play() {
        use std::os::unix::fs::PermissionsExt;
        let dir =
            std::env::temp_dir().join(format!("cloudkey-media-player-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mpv = dir.join("mpv");
        let script = format!(
            "#!/bin/sh\nfor url; do :; done\necho \"$url\" >> {}/log\ncase $url in *bad*) exit 2;; esac\n",
            dir.display()
        );
        std::fs::write(&mpv, script).unwrap();
        std::fs::set_permissions(&mpv, std::fs::Permissions::from_mode(0o755)).unwrap();
        let entry = |url: &str| Entry {
            url: url.into(),
            ..Entry::default()
        };
        let streams = vec![
            entry("https://bad.example/"),
            entry("https://good.example/"),
        ];
        let player = player(mpv.to_str().unwrap());
        let mut channel = Channel {
            id: "a".into(),
            name: "A".into(),
            group: "G".into(),
            streams,
        };
        player.play(&channel, Kind::Tv).unwrap();
        let log = std::fs::read_to_string(dir.join("log")).unwrap();
        assert_eq!(log, "https://bad.example/\nhttps://good.example/\n");
        channel.streams.pop();
        assert!(player.play(&channel, Kind::Tv).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
