//! YouTube in its version for TVs, shown by the browser Cog (WPE WebKit).

use std::fs::{self, DirBuilder, File};
use std::io;
use std::path::Path;
use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::language::tr;
use crate::{config, console, remote, say, screen};

/// Returned by the home screen instead of a TV channel.
pub const ID: &str = "youtube:";

const ADDRESS: &str = "https://www.youtube.com/tv";
/// Contains the V4L2 plugins with fixes, see `patches`. With those of Debian the browser now and
/// then freezes when it stops a video, or does not start one.
const PLUGINS: &str = "/usr/lib/cloudkey-media/gstreamer-1.0";
const DEBIAN_PLUGINS: &str = "/usr/lib/aarch64-linux-gnu/gstreamer-1.0";
/// Keeps the volume keys from the page, see `browser/keys.c`.
const KEY_FILTER: &str = "/usr/lib/cloudkey-media/browser-keys.so";
/// Makes the decoder of FFmpeg fast enough for boxes without a hardware decoder, see `browser/decoder.c`.
const SOFTWARE_DECODER: &str = "/usr/lib/cloudkey-media/browser-decoder.so";
/// Without these decoders YouTube sends H.264. The hardware decoder of the Amlogic boxes shows
/// errors in VP9, that of the RK3528 a green strip below the picture, because it adds up to 63 rows,
/// and the processor is too slow for VP9 and AV1. GStreamer calls decoders `v4l2sl` that need no
/// firmware, as on Rockchip and Allwinner.
const OTHER_DECODERS: [&str; 22] = [
    "v4l2vp9dec",
    "v4l2slvp9dec",
    "vp9dec",
    "v4l2vp8dec",
    "v4l2slvp8dec",
    "vp8dec",
    "v4l2h265dec",
    "v4l2slh265dec",
    "v4l2slav1dec",
    "av1dec",
    "dav1ddec",
    // Each of them alone makes the browser promise the format, which then does not play.
    "v4l2slvp9alphadecodebin",
    "vp9alphadecodebin",
    "v4l2slvp8alphadecodebin",
    "vp8alphadecodebin",
    "libde265dec",
    // Those of the package gstreamer1.0-libav.
    "avdec_vp8",
    "avdec_vp9",
    "avdec_av1",
    "avdec_h265",
    "avdec_libdav1d",
    "avdec_libaom_av1",
];

/// Shows YouTube until it is closed or the Home key is pressed.
pub fn run() -> Result<(), String> {
    let directory = config::cache_dir();
    let log = directory.join("youtube.log");
    let runtime = directory.join("run");
    let failed = |error: io::Error| format!("YouTube: {error}");
    make_private(&runtime).map_err(failed)?;
    let plugins = directory.join("plugins");
    link_plugins(&plugins, Path::new(PLUGINS), Path::new(DEBIAN_PLUGINS)).map_err(failed)?;
    // Keeps the user signed in.
    let account = config::home()
        .unwrap_or_default()
        .join(".local/share/cloudkey-media");
    if !account.is_dir() {
        make_private(&account).map_err(failed)?;
    }
    let output = File::create(&log).map_err(failed)?;

    let _silent = console::Silent::start();
    let mut keys = remote::Keys::open();
    let mut browser = Command::new("cog");
    if let Some(mode) = screen::small_mode() {
        browser.env("COG_PLATFORM_DRM_VIDEO_MODE", mode);
    }
    let software = !has_video_decoder(Path::new("/sys/class/video4linux"));
    if software {
        browser.envs(SOFTWARE_SETTINGS);
    }
    let mut browser = browser
        .args(["--platform=drm", "--platform-params=renderer=gles"])
        .arg(format!(
            "--cookie-jar=sqlite:{}",
            account.join("cookies.sqlite").display()
        ))
        .arg(ADDRESS)
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("GST_PLUGIN_FEATURE_RANK", h264_only())
        .env_remove("GST_PLUGIN_PATH")
        .env("GST_PLUGIN_SYSTEM_PATH", &plugins)
        .env("LD_PRELOAD", preload(software))
        .env("GST_DEBUG", "2,v4l2videodec:4")
        .env("GST_DEBUG_NO_COLOR", "1")
        .stdout(output.try_clone().map_err(failed)?)
        .stderr(output)
        .spawn()
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => tr(
                "Für YouTube fehlt das Paket cog.",
                "YouTube needs the package cog.",
            )
            .into(),
            _ => failed(error),
        })?;
    let result = loop {
        if let Some(status) = browser.try_wait().map_err(failed)? {
            break match status.success() {
                true => Ok(()),
                false => Err(say!(
                    "YouTube: {status}, siehe {}",
                    "YouTube: {status}, see {}",
                    log.display()
                )),
            };
        }
        if keys.pressed().contains(&remote::HOME) {
            // Its other processes end with it.
            browser
                .kill()
                .and_then(|()| browser.wait())
                .map_err(failed)?;
            break Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    };
    console::wait_for_display();
    result
}

/// Without a hardware decoder: all four CPUs, pictures in normal memory, at most 720p.
const SOFTWARE_SETTINGS: [(&str, &str); 3] = [
    ("CK_THREADS", "4"),
    ("CK_DIRECT", "0"),
    ("WEBKIT_GST_MAX_AVC1_RESOLUTION", "720P"),
];

fn preload(software: bool) -> String {
    match software {
        true => format!("{SOFTWARE_DECODER}:{KEY_FILTER}"),
        false => KEY_FILTER.into(),
    }
}

/// Whether one of the V4L2 devices is a video decoder, not a camera or a scaler.
fn has_video_decoder(devices: &Path) -> bool {
    let Ok(entries) = fs::read_dir(devices) else {
        return false;
    };
    entries
        .filter_map(|entry| fs::read_to_string(entry.ok()?.path().join("name")).ok())
        .any(|name| is_decoder(name.trim()))
}

fn is_decoder(name: &str) -> bool {
    // The last one is the driver of the Amlogic S4.
    name.contains("decoder")
        || name.contains("vdec")
        || name.ends_with("-dec")
        || ["cedrus", "aml_dev_drv"].contains(&name)
}

fn h264_only() -> String {
    OTHER_DECODERS.map(|name| format!("{name}:NONE")).join(",")
}

/// Cog keeps sockets there, which must not be accessible for others.
fn make_private(directory: &Path) -> io::Result<()> {
    if directory.is_dir() {
        fs::remove_dir_all(directory)?;
    }
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(directory)
}

/// Links all plugins into one directory, those in `own` instead of the ones with the same name in
/// `debian`. With both directories in GST_PLUGIN_PATH, GStreamer used those of Debian at the first
/// start after the installation, because it reads new plugins in the background and the last wins.
fn link_plugins(directory: &Path, own: &Path, debian: &Path) -> io::Result<()> {
    make_private(directory)?;
    for source in [own, debian] {
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let link = directory.join(entry.file_name());
            if link.symlink_metadata().is_err() {
                #[cfg(unix)]
                std::os::unix::fs::symlink(entry.path(), link)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn own_plugins_replace_those_of_debian() {
        let base = std::env::temp_dir().join(format!("cloudkey-plugins-{}", std::process::id()));
        let (own, debian, all) = (base.join("own"), base.join("debian"), base.join("all"));
        for (directory, names) in [(&own, vec!["a.so"]), (&debian, vec!["a.so", "b.so"])] {
            fs::create_dir_all(directory).unwrap();
            for name in names {
                fs::write(directory.join(name), "").unwrap();
            }
        }
        // The second time it exists already.
        for _ in 0..2 {
            link_plugins(&all, &own, &debian).unwrap();
            assert_eq!(fs::read_link(all.join("a.so")).unwrap(), own.join("a.so"));
            assert_eq!(fs::read_link(all.join("b.so")).unwrap(), debian.join("b.so"));
        }
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn knows_video_decoders() {
        for name in [
            "meson-video-decoder",
            "rkvdec",
            "cedrus",
            "rockchip,rk3568-vpu-dec",
        ] {
            assert!(is_decoder(name), "{name}");
        }
        for name in [
            "HD Webcam",
            "ge2d",
            "rockchip-rga",
            "rockchip,rk3568-vepu-enc",
            "sun8i-di",
        ] {
            assert!(!is_decoder(name), "{name}");
        }
        assert!(!has_video_decoder(Path::new("/does/not/exist")));
    }

    #[test]
    fn only_h264_is_offered() {
        let ranks = h264_only();
        assert!(ranks.contains("avdec_vp9:NONE") && ranks.contains("v4l2vp9dec:NONE"));
        assert!(!ranks.contains("h264"));
    }

    #[test]
    fn software_decoder_is_loaded_only_when_needed() {
        assert_eq!(preload(false), KEY_FILTER);
        assert_eq!(preload(true), format!("{SOFTWARE_DECODER}:{KEY_FILTER}"));
    }
}
