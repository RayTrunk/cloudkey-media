//! The resolution for what the GPU draws. Video of live TV does not depend on it.

use std::path::Path;

/// The GPUs with this driver (Mali-400 and 450) are too slow for the home screen and the browser in 1080p.
const SLOW_GPU: &str = "lima";
const SMALL: &str = "1280x720";
/// The home screen is laid out for 1920x1080.
pub const SMALL_SCALE: &str = "0.6666667";

/// Waits until a TV is switched on, as nothing can be shown before.
pub fn wait_for_tv() {
    if no_tv(&outputs()) {
        eprintln!("cloudkey-media: waiting for the TV");
        while no_tv(&outputs()) {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        // It needs a moment until its modes can be read.
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// States of all outputs, like `connected`.
fn outputs() -> Vec<String> {
    let entries = std::fs::read_dir("/sys/class/drm").into_iter().flatten();
    entries
        .filter_map(|entry| std::fs::read_to_string(entry.ok()?.path().join("status")).ok())
        .collect()
}

/// Only if all outputs are known to be unused. Without outputs there is nothing to wait for.
fn no_tv(outputs: &[String]) -> bool {
    !outputs.is_empty() && outputs.iter().all(|state| state.trim() == "disconnected")
}

/// The mode to use if the usual one is too large for the GPU. The TV then scales the picture.
pub fn small_mode() -> Option<&'static str> {
    let modes = std::fs::read_dir("/sys/class/drm")
        .ok()?
        .filter_map(|entry| std::fs::read_to_string(entry.ok()?.path().join("modes")).ok())
        .collect::<String>();
    choose(&gpu_driver()?, &modes)
}

/// Name of the driver of the GPU, like `panfrost`.
fn gpu_driver() -> Option<String> {
    let driver = Path::new("/sys/class/drm/renderD128/device/driver");
    let driver = driver.canonicalize().ok()?;
    Some(driver.file_name()?.to_string_lossy().into_owned())
}

fn choose(gpu_driver: &str, modes: &str) -> Option<&'static str> {
    (gpu_driver == SLOW_GPU && modes.lines().any(|mode| mode == SMALL)).then_some(SMALL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_720p_with_a_slow_gpu() {
        let modes = "1920x1080\n1920x1080\n1280x720\n720x576\n";
        assert_eq!(choose("lima", modes), Some("1280x720"));
        assert_eq!(choose("panfrost", modes), None);
        assert_eq!(choose("lima", "1920x1080\n1024x768\n"), None);
        assert_eq!(choose("lima", ""), None);
    }

    #[test]
    fn waits_only_if_no_output_has_a_tv() {
        let states = |all: &[&str]| all.iter().map(|s| format!("{s}\n")).collect::<Vec<_>>();
        assert!(no_tv(&states(&["disconnected"])));
        assert!(!no_tv(&states(&["disconnected", "connected"])));
        assert!(!no_tv(&states(&["unknown"])));
        assert!(!no_tv(&[]));
    }
}
