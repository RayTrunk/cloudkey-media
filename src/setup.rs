//! A page for setting up the box from a phone or PC in the same network.
//!
//! It is only served while the settings show its address, which contains a secret code.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use crate::catalog;
use crate::config::{self, Config};
use crate::language::tr;
use crate::{m3u, say};

/// Values are written as `{{name}}`, texts as `{{German|English}}`.
const PAGE: &str = include_str!("../data/setup.html");
const PORT: u16 = 8080;
const LARGEST_HEAD: usize = 16 * 1024;
const LARGEST_BODY: usize = 5 * 1024 * 1024;

pub struct Server {
    pub address: String,
    stop: Arc<AtomicBool>,
    saved: Arc<AtomicBool>,
}

impl Server {
    pub fn start() -> io::Result<Self> {
        // Another program may use the usual port.
        let listener =
            TcpListener::bind(("0.0.0.0", PORT)).or_else(|_| TcpListener::bind(("0.0.0.0", 0)))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let code = code();
        let server = Server {
            address: format!("http://{}:{port}/{code}", own_address()?),
            stop: Arc::default(),
            saved: Arc::default(),
        };
        let (stop, saved) = (server.stop.clone(), server.saved.clone());
        thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => match serve(&stream, &code) {
                        Ok(true) => saved.store(true, Ordering::Relaxed),
                        Ok(false) => {}
                        // Phones open connections they do not use.
                        Err(_) => {}
                    },
                    Err(_) => thread::sleep(Duration::from_millis(100)),
                }
            }
        });
        Ok(server)
    }

    /// Whether settings have been saved.
    pub fn saved(&self) -> bool {
        self.saved.load(Ordering::Relaxed)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Six characters without those that look alike.
fn code() -> String {
    use std::hash::{BuildHasher, Hasher, RandomState};
    const LETTERS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
    // Its keys are random numbers from the system.
    let mut number = RandomState::new().build_hasher().finish();
    (0..6)
        .map(|_| {
            let letter = LETTERS[(number % LETTERS.len() as u64) as usize];
            number /= LETTERS.len() as u64;
            letter as char
        })
        .collect()
}

/// Address of this box in its network. Nothing is sent for this.
fn own_address() -> io::Result<String> {
    let socket = UdpSocket::bind(("0.0.0.0", 0))?;
    socket.connect(("192.0.2.1", 9))?;
    Ok(socket.local_addr()?.ip().to_string())
}

struct Request {
    method: String,
    path: String,
    query: String,
    body: Vec<u8>,
}

fn read(mut stream: &TcpStream) -> io::Result<Request> {
    let bad = |text| io::Error::new(io::ErrorKind::InvalidData, text);
    let mut data = Vec::new();
    let mut block = [0; 8192];
    let end = loop {
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break end;
        }
        let count = stream.read(&mut block)?;
        if count == 0 || data.len() > LARGEST_HEAD {
            return Err(bad("no request"));
        }
        data.extend(&block[..count]);
    };
    let head = String::from_utf8_lossy(&data[..end]).into_owned();
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, target) = (first.next(), first.next());
    let (Some(method), Some(target)) = (method, target) else {
        return Err(bad("no request"));
    };
    let length = lines
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .map_or(Ok(0), |(_, value)| value.trim().parse())
        .map_err(|_| bad("wrong length"))?;
    if length > LARGEST_BODY {
        return Err(bad("too large"));
    }
    let mut body = data.split_off(end + 4);
    while body.len() < length {
        let count = stream.read(&mut block)?;
        if count == 0 {
            return Err(bad("incomplete request"));
        }
        body.extend(&block[..count]);
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Ok(Request {
        method: method.into(),
        path: path.into(),
        query: query.into(),
        body,
    })
}

/// Answers one request; returns whether settings have been saved.
fn serve(stream: &TcpStream, code: &str) -> io::Result<bool> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let request = read(stream)?;
    let path = request.path.strip_prefix('/').unwrap_or_default();
    let Some(path) = path.strip_prefix(code) else {
        // Makes trying out codes slow, as there is one request at a time.
        thread::sleep(Duration::from_millis(300));
        answer(
            stream,
            "404 Not Found",
            tr(
                "Diese Adresse gilt nicht mehr.",
                "This address is no longer valid.",
            ),
        )?;
        return Ok(false);
    };
    let form = |text: &[u8]| parse_form(&String::from_utf8_lossy(text));
    match (request.method.as_str(), path) {
        ("GET", "" | "/") => {
            let page = page(code, &config::load().unwrap_or_default(), "");
            answer(stream, "200 OK", &page)?;
            Ok(false)
        }
        ("POST", "/upload") => {
            let query = form(request.query.as_bytes());
            let (status, text) = match upload(&config::sources_dir(), &query, &request.body) {
                Ok(path) => ("200 OK", path),
                Err(error) => ("400 Bad Request", error),
            };
            answer(stream, status, &text)?;
            Ok(false)
        }
        ("POST", "/save") => {
            let result = save(&form(&request.body));
            let saved = result.is_ok();
            let text = result
                .unwrap_or_else(|error| say!("Nicht gespeichert.\n{error}", "Not saved.\n{error}"));
            let page = page(code, &config::load().unwrap_or_default(), &text);
            answer(stream, "200 OK", &page)?;
            Ok(saved)
        }
        _ => {
            answer(
                stream,
                "404 Not Found",
                tr("Diese Seite gibt es nicht.", "There is no such page."),
            )?;
            Ok(false)
        }
    }
}

fn answer(mut stream: &TcpStream, status: &str, text: &str) -> io::Result<()> {
    let kind = match text.starts_with('<') {
        true => "html",
        false => "plain",
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/{kind}; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\
         X-Frame-Options: DENY\r\n\r\n{text}",
        text.len()
    )
}

fn parse_form(text: &str) -> HashMap<String, String> {
    text.split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (decode(name), decode(value)))
        .collect()
}

fn decode(text: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let [first, tail @ ..] = rest {
        rest = tail;
        let hex = |byte: u8| (byte as char).to_digit(16);
        match (first, tail) {
            (b'+', _) => bytes.push(b' '),
            (b'%', [high, low, after @ ..]) if hex(*high).is_some() && hex(*low).is_some() => {
                bytes.push((hex(*high).unwrap_or(0) * 16 + hex(*low).unwrap_or(0)) as u8);
                rest = after;
            }
            _ => bytes.push(*first),
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn page(code: &str, config: &Config, result: &str) -> String {
    let location = config
        .location
        .map(|(latitude, longitude)| format!("{latitude}, {longitude}"));
    let own = |kind| {
        let text = std::fs::read_to_string(config::own_file(kind)).unwrap_or_default();
        let lines = m3u::parse(&text);
        let lines = lines.iter().map(|e| format!("{} = {}", e.name, e.url));
        lines.collect::<Vec<_>>().join("\n")
    };
    let result = match result {
        "" => String::new(),
        text => format!(
            "<div class=\"result\" role=\"status\">{}</div>",
            escape(text)
        ),
    };
    let values = [
        ("place", escape(&config.place)),
        ("location", location.unwrap_or_default()),
        ("tv_lists", escape(&config.playlists.join("\n"))),
        ("radio_lists", escape(&config.radio_playlists.join("\n"))),
        ("tv_own", escape(&own("tv"))),
        ("radio_own", escape(&own("radio"))),
        ("result", result),
        ("token", code.to_string()),
    ];
    let mut page = String::new();
    for (index, part) in PAGE.split("{{").enumerate() {
        let known = part.split_once("}}").and_then(|(name, rest)| {
            if let Some((german, english)) = name.split_once('|') {
                return Some((tr(german, english), rest));
            }
            let (_, value) = values.iter().find(|(known, _)| *known == name)?;
            Some((value.as_str(), rest))
        });
        match known {
            Some((value, rest)) => page.extend([value, rest]),
            None if index == 0 => page += part,
            None => page.extend(["{{", part]),
        }
    }
    page
}

/// Keeps a playlist sent from the phone and returns its path.
fn upload(
    directory: &Path,
    query: &HashMap<String, String>,
    content: &[u8],
) -> Result<String, String> {
    let get = |name: &str| query.get(name).map(String::as_str).unwrap_or_default();
    let kind = match get("kind") {
        "radio" => "radio",
        _ => "tv",
    };
    let text = String::from_utf8_lossy(content);
    if m3u::parse(&text).is_empty() {
        return Err(tr(
            "In dieser Datei sind keine Sender (M3U mit http-Adressen).",
            "This file contains no channels (M3U with http addresses).",
        )
        .into());
    }
    let name = get("name");
    let name = name.rsplit_once('.').map_or(name, |(name, _)| name);
    let name: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(40)
        .collect();
    let path = directory.join(format!("{kind}-{name}.m3u"));
    std::fs::create_dir_all(directory)
        .and_then(|()| std::fs::write(&path, text.as_bytes()))
        .map_err(|error| {
            say!(
                "Die Datei lässt sich nicht speichern: {error}",
                "The file cannot be saved: {error}"
            )
        })?;
    Ok(path.display().to_string())
}

/// Checks and stores the form. Returns what has been found.
fn save(form: &HashMap<String, String>) -> Result<String, String> {
    let get = |name: &str| form.get(name).map(|text| text.trim()).unwrap_or_default();
    let old = config::load()?;
    let known: Vec<_> = old.playlists.iter().chain(&old.radio_playlists).collect();
    let directory = config::sources_dir();
    let lists = |name| -> Result<Vec<String>, String> {
        let lines = get(name)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty());
        lines
            .map(|line| {
                let line = line.replace(',', "%2C");
                let uploaded = Path::new(&line).parent() == Some(&directory);
                match m3u::is_stream_url(&line) || uploaded || known.contains(&&line) {
                    true => Ok(line),
                    false => Err(say!(
                        "Das ist keine Adresse: {line}",
                        "This is not an address: {line}"
                    )),
                }
            })
            .collect()
    };
    let (tv, radio) = (lists("tv_lists")?, lists("radio_lists")?);
    let (tv_own, radio_own) = (own(get("tv_own"))?, own(get("radio_own"))?);
    let one = |name| match get(name) {
        "" => Vec::new(),
        text => vec![text.lines().next().unwrap_or_default().trim().to_string()],
    };
    let (place, location) = (one("place"), one("location"));
    if place.is_empty() != location.is_empty() {
        return Err(tr(
            "Bitte den Ort über die Suche auswählen.",
            "Please choose the place with the search.",
        )
        .into());
    }

    config::save(&[
        ("place", place.clone()),
        ("location", location),
        ("playlists", tv.clone()),
        ("radio_playlists", radio.clone()),
    ])?;
    let store = |path: PathBuf, text: &str| {
        std::fs::create_dir_all(&directory)
            .and_then(|()| std::fs::write(&path, text))
            .map_err(|error| format!("{}: {error}", path.display()))
    };
    store(config::own_file("tv"), &tv_own)?;
    store(config::own_file("radio"), &radio_own)?;

    let mut result = String::from(tr(
        "Gespeichert. Am Fernseher „Zurück“ drücken, dann gilt es.",
        "Saved. Press \"Back\" at the TV to put it into effect.",
    ));
    if let Some(place) = place.first() {
        result += &say!("\nOrt: {place}", "\nPlace: {place}");
    }
    for list in tv.iter().chain(&radio) {
        result += &match catalog::source(list, true) {
            Ok(text) => {
                let count = m3u::parse(&text).len();
                say!("\n{list}: {count} Adressen", "\n{list}: {count} addresses")
            }
            Err(error) => say!("\nNicht lesbar: {error}", "\nNot readable: {error}"),
        };
    }
    Ok(result)
}

/// Turns lines such as `Name = https://…` into a playlist.
fn own(text: &str) -> Result<String, String> {
    let mut list = String::from("#EXTM3U\n");
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let start = line.find("http://").or_else(|| line.find("https://"));
        let (name, address) = line.split_at(start.unwrap_or(line.len()));
        let name = name.trim().trim_end_matches('=').trim();
        if name.is_empty() || !m3u::is_stream_url(address) {
            return Err(say!(
                "Bitte „Name = Adresse“ schreiben: {line}",
                "Please write \"name = address\": {line}"
            ));
        }
        list += &format!(
            "#EXTINF:-1 group-title=\"{}\",{name}\n{address}\n",
            catalog::OWN
        );
    }
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(code: &str, request: String) -> (io::Result<bool>, String) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        client.write_all(request.as_bytes()).unwrap();
        let (stream, _) = listener.accept().unwrap();
        let result = serve(&stream, code);
        drop(stream);
        let mut answer = String::new();
        // The connection is reset if a refused request has not been read to its end.
        let _ = client.read_to_string(&mut answer);
        (result, answer)
    }

    #[test]
    fn only_the_code_opens_the_page() {
        let get = |path: &str| format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n");
        let (saved, answer) = ask("abc234", get("/abc234"));
        assert!(!saved.unwrap());
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
        assert!(answer.contains("action=\"/abc234/save\""));
        assert!(!answer.contains("{{"));
        for path in ["/", "/abc", "/abc235", "/favicon.ico"] {
            let (_, answer) = ask("abc234", get(path));
            assert!(answer.starts_with("HTTP/1.1 404"), "{path}");
            assert!(!answer.contains("abc234"));
        }
        let post = "POST /abc235/save HTTP/1.1\r\nContent-Length: 7\r\n\r\nplace=x";
        assert!(ask("abc234", post.into()).1.starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn refuses_what_is_too_large() {
        let head = format!(
            "POST /a/save HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            LARGEST_BODY + 1
        );
        assert!(ask("a", head).0.is_err());
        assert!(
            ask("a", format!("GET /{} HTTP/1.1", "a".repeat(40_000)))
                .0
                .is_err()
        );
    }

    #[test]
    fn reads_forms() {
        let form = parse_form("place=K%C3%B6ln&tv=a%0D%0Ab+c&x=100%&y=%zz");
        assert_eq!(form["place"], "Köln");
        assert_eq!(form["tv"], "a\r\nb c");
        assert_eq!((&*form["x"], &*form["y"]), ("100%", "%zz"));
    }

    #[test]
    fn own_channels_become_a_playlist() {
        let list = own("Mein TV = https://a.example/x?b=1,2\n\n Zwei http://b.example/ ").unwrap();
        let entries = m3u::parse(&list);
        let found: Vec<_> = entries
            .iter()
            .map(|e| (&*e.name, &*e.url, &*e.group))
            .collect();
        let expected = [
            ("Mein TV", "https://a.example/x?b=1,2", catalog::OWN),
            ("Zwei", "http://b.example/", catalog::OWN),
        ];
        assert_eq!(found, expected);
        for wrong in [
            "https://a.example/",
            "Name",
            "Name = ftp://a.example/",
            "A = https://",
        ] {
            assert!(own(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn uploads_stay_in_their_directory() {
        let directory = std::env::temp_dir().join(format!("cloudkey-setup-{}", std::process::id()));
        let query = |name: &str| HashMap::from([("name".to_string(), name.to_string())]);
        let list = b"#EXTM3U\n#EXTINF:-1,A\nhttps://a.example/\n";
        let path = upload(&directory, &query("../../etc/pass wd.m3u"), list).unwrap();
        assert_eq!(Path::new(&path).parent(), Some(&*directory));
        assert!(path.ends_with("tv-------etc-pass-wd.m3u"), "{path}");
        assert!(upload(&directory, &query("x.m3u"), b"<html>").is_err());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn values_are_escaped() {
        let config = Config {
            place: "\"><script>".into(),
            ..Config::default()
        };
        let page = page("a", &config, "<b>{{token}}");
        assert!(page.contains("value=\"&quot;&gt;&lt;script&gt;\""));
        assert!(page.contains("&lt;b&gt;{{token}}</div>"));
    }

    #[test]
    fn the_page_is_available_in_both_languages() {
        use crate::language::{IN_TEST, Language};
        let english = page("a", &Config::default(), "");
        IN_TEST.set(Some(Language::German));
        let german = page("a", &Config::default(), "");
        IN_TEST.set(None);
        assert!(german.contains("<html lang=\"de\">") && german.contains("<h2>Fernsehen</h2>"));
        assert!(english.contains("<html lang=\"en\">") && english.contains("<h2>TV</h2>"));
        assert!(english.contains("language: 'en'"));
        for page in [german, english] {
            assert!(!page.contains("{{") && !page.contains("}}"), "{page}");
        }
        assert_eq!(PAGE.matches("{{").count(), PAGE.matches("}}").count());
    }

    #[test]
    fn codes_are_long_and_differ() {
        let codes: std::collections::HashSet<_> = (0..50).map(|_| code()).collect();
        assert_eq!(codes.len(), 50);
        assert!(codes.iter().all(|code| code.len() == 6));
    }
}
