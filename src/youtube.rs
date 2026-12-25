//! YouTube in its version for TVs, shown by the browser Cog (WPE WebKit).

use std::fs::{self, DirBuilder, File};
use std::io;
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
/// Keeps the volume keys from the page, see `browser/keys.c`.
const KEY_FILTER: &str = "/usr/lib/cloudkey-media/browser-keys.so";
/// Without these decoders YouTube sends H.264. The hardware decoder of the Amlogic boxes shows
/// errors in VP9, that of the RK3528 a green strip below the picture, because it adds up to 63 rows,
/// and the processor is too slow for VP9 and AV1. GStreamer calls decoders `v4l2sl` that need no
/// firmware, as on Rockchip and Allwinner.
const OTHER_DECODERS: [&str; 16] = [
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
];

/// Shows YouTube until it is closed or the Home key is pressed.
pub fn run() -> Result<(), String> {
    let directory = config::cache_dir();
    let log = directory.join("youtube.log");
    let runtime = directory.join("run");
    let failed = |error: io::Error| format!("YouTube: {error}");
    make_private(&runtime).map_err(failed)?;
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
    let mut browser = browser
        .args(["--platform=drm", "--platform-params=renderer=gles"])
        .arg(format!(
            "--cookie-jar=sqlite:{}",
            account.join("cookies.sqlite").display()
        ))
        .arg(ADDRESS)
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("GST_PLUGIN_FEATURE_RANK", h264_only())
        .env("GST_PLUGIN_PATH", PLUGINS)
        .env("LD_PRELOAD", KEY_FILTER)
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

fn h264_only() -> String {
    OTHER_DECODERS.map(|name| format!("{name}:NONE")).join(",")
}

/// Cog keeps sockets there, which must not be accessible for others.
fn make_private(directory: &std::path::Path) -> io::Result<()> {
    if directory.is_dir() {
        fs::remove_dir_all(directory)?;
    }
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(directory)
}
