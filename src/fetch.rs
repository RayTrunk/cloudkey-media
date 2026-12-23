//! Downloads text with curl and keeps a copy.

use std::path::Path;
use std::process::Command;
use std::time::Duration;
use std::{fs, io};

const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// Returns the playlist at `url`. An old copy is used if the download fails.
pub fn playlist(url: &str, cache: &Path) -> Result<String, String> {
    text(url, cache, MAX_AGE, |text| {
        text.trim_start_matches('\u{feff}').starts_with("#EXTM3U")
    })
}

/// Returns the text at `url`, from the copy in `cache` if that is not older than `max_age`.
/// Answers that are not `valid` count as failed downloads.
pub fn text(
    url: &str,
    cache: &Path,
    max_age: Duration,
    valid: fn(&str) -> bool,
) -> Result<String, String> {
    if is_fresh(cache, max_age)
        && let Ok(text) = fs::read_to_string(cache)
    {
        return Ok(text);
    }
    download(url, cache, valid).or_else(|error| fs::read_to_string(cache).map_err(|_| error))
}

fn is_fresh(path: &Path, max_age: Duration) -> bool {
    let age = fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|time| time.elapsed().unwrap_or_default());
    age.is_ok_and(|age| age < max_age)
}

/// Returns all playlists in the tar.gz archive at `url` in one text, leaving out those whose
/// path matches `without`. An old copy is used if the download fails.
pub fn archive(url: &str, without: &str, cache: &Path) -> Result<String, String> {
    if is_fresh(cache, MAX_AGE)
        && let Ok(text) = fs::read_to_string(cache)
    {
        return Ok(text);
    }
    unpack(url, without, cache).or_else(|error| fs::read_to_string(cache).map_err(|_| error))
}

fn unpack(url: &str, without: &str, cache: &Path) -> Result<String, String> {
    let file = cache.with_extension("tar.gz");
    store(&file, &get(url)?).map_err(|e| format!("{}: {e}", file.display()))?;
    let output = Command::new("tar")
        .arg("-xzOf")
        .arg(&file)
        .args(["--wildcards", &format!("--exclude={without}"), "*.m3u"])
        .output()
        .map_err(|e| format!("cannot start tar: {e}"))?;
    // Only the text is needed from now on.
    let _ = fs::remove_file(&file);
    // The last line of a playlist may lack its end.
    let text = String::from_utf8_lossy(&output.stdout).replace("#EXTM3U", "\n#EXTM3U");
    if !output.status.success() || !text.contains("#EXTINF") {
        return Err(format!("{url}: unexpected answer"));
    }
    if let Err(e) = store(cache, text.as_bytes()) {
        eprintln!("{}: {e}", cache.display());
    }
    Ok(text)
}

fn download(url: &str, cache: &Path, valid: fn(&str) -> bool) -> Result<String, String> {
    let text = String::from_utf8_lossy(&get(url)?).into_owned();
    if !valid(&text) {
        return Err(format!("{url}: unexpected answer"));
    }
    // A missing cache only costs a download next time.
    if let Err(e) = store(cache, text.as_bytes()) {
        eprintln!("{}: {e}", cache.display());
    }
    Ok(text)
}

fn get(url: &str) -> Result<Vec<u8>, String> {
    let output = Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--max-time",
            "20",
            "--max-filesize",
            "20000000",
            "--",
            url,
        ])
        .output()
        .map_err(|e| format!("cannot start curl: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "{url}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

fn store(cache: &Path, content: &[u8]) -> io::Result<()> {
    if let Some(dir) = cache.parent() {
        fs::create_dir_all(dir)?;
    }
    let partial = cache.with_extension("part");
    fs::write(&partial, content)?;
    fs::rename(&partial, cache)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("cloudkey-media-{}-{name}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_fresh_copy_needs_no_network() {
        let dir = temp("fresh");
        let cache = dir.join("tv.m3u");
        store(&cache, b"#EXTM3U\n").unwrap();
        assert_eq!(
            playlist("https://host.invalid/x", &cache).unwrap(),
            "#EXTM3U\n"
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_old_copy_is_used_when_the_download_fails() {
        let dir = temp("old");
        let cache = dir.join("tv.m3u");
        store(&cache, b"#EXTM3U old\n").unwrap();
        let old = std::time::SystemTime::now() - MAX_AGE * 2;
        fs::File::options()
            .write(true)
            .open(&cache)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(!is_fresh(&cache, MAX_AGE));
        assert_eq!(
            playlist("https://host.invalid/x", &cache).unwrap(),
            "#EXTM3U old\n"
        );
        assert!(playlist("https://host.invalid/x", &dir.join("none.m3u")).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
