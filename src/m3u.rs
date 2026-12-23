//! Reader for extended M3U lists as published by iptv-org and radio-browser.info.

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    /// Channel id without the variant, e.g. `NDRFernsehen.de`.
    pub id: String,
    /// Part of the id after `@`, e.g. `Hamburg`.
    pub variant: String,
    pub name: String,
    /// Heading of the channel in a list, from `group-title`.
    pub group: String,
    /// Picture height from the title, 0 if unknown.
    pub height: u32,
    pub geo_blocked: bool,
    pub part_time: bool,
    pub user_agent: Option<String>,
    pub url: String,
}

/// Further addresses below an entry are other streams of the same channel.
/// Entries without a usable http(s) address are skipped: the lists come from the
/// internet, and mpv would also open local files and other protocols.
pub fn parse(text: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut current: Option<Entry> = None;
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            current = Some(parse_info(info));
        } else if let Some(agent) = line.strip_prefix("#EXTVLCOPT:http-user-agent=") {
            if let Some(entry) = &mut current {
                entry.user_agent = Some(agent.to_string());
            }
        } else if !line.is_empty() && !line.starts_with('#') {
            // Nothing below an address that is not allowed gets its title.
            current = current.filter(|_| is_stream_url(line));
            entries.extend(current.clone().map(|entry| Entry {
                url: line.to_string(),
                ..entry
            }));
        }
    }
    entries
}

pub fn is_stream_url(url: &str) -> bool {
    !host(url).is_empty() && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Host name of an http(s) address, empty for anything else.
pub fn host(url: &str) -> &str {
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return "";
    };
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or("");
    host.split(':').next().unwrap_or("")
}

fn parse_info(info: &str) -> Entry {
    let mut quoted = false;
    let comma = info.find(|c| {
        if c == '"' {
            quoted = !quoted;
        }
        c == ',' && !quoted
    });
    let (attributes, title) = match comma {
        Some(pos) => (&info[..pos], &info[pos + 1..]),
        None => (info, ""),
    };
    let full_id = attribute(attributes, "tvg-id").unwrap_or("");
    let (id, variant) = full_id.split_once('@').unwrap_or((full_id, ""));
    let mut entry = Entry {
        id: id.into(),
        variant: variant.into(),
        group: attribute(attributes, "group-title").unwrap_or("").into(),
        ..Entry::default()
    };
    entry.name = strip_tags(title.trim(), &mut entry).to_string();
    entry
}

fn attribute<'a>(attributes: &'a str, key: &str) -> Option<&'a str> {
    let start = attributes.find(&format!("{key}=\""))? + key.len() + 2;
    attributes[start..].split('"').next()
}

/// Removes trailing notes such as `(1080p) [Geo-blocked]` from a title.
fn strip_tags<'a>(mut title: &'a str, entry: &mut Entry) -> &'a str {
    loop {
        let open = match title.chars().last() {
            Some(']') => title.rfind('['),
            Some(')') => title.rfind('('),
            _ => None,
        };
        let Some(open) = open else { return title };
        let tag = &title[open + 1..title.len() - 1];
        if tag == "Geo-blocked" {
            entry.geo_blocked = true;
        } else if tag == "Not 24/7" {
            entry.part_time = true;
        } else if let Some(height) = tag.strip_suffix(['p', 'i']).and_then(|h| h.parse().ok()) {
            entry.height = height;
        } else {
            return title;
        }
        title = title[..open].trim_end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_attributes_tags_and_user_agent() {
        let list = "#EXTM3U\r\n#EXTINF:-1 tvg-id=\"A.de@Nord\" group-title=\"News, Talk\",Kanal A, Nord (1080p) [Geo-blocked] [Not 24/7]\r\n#EXTVLCOPT:http-user-agent=Test/1, x\r\nhttps://a.example/live.m3u8\r\n";
        let entries = parse(list);
        assert_eq!(
            entries,
            [Entry {
                id: "A.de".into(),
                variant: "Nord".into(),
                name: "Kanal A, Nord".into(),
                group: "News, Talk".into(),
                height: 1080,
                geo_blocked: true,
                part_time: true,
                user_agent: Some("Test/1, x".into()),
                url: "https://a.example/live.m3u8".into(),
            }]
        );
    }

    #[test]
    fn further_addresses_belong_to_the_same_channel() {
        let list = "#EXTM3U\nhttp://a.example/0\n#EXTINF:-1, A\n#EXTGENRE: x\nhttp://a.example/1\n\
                    \nhttps://a.example/2\n#EXTINF:-1,B\nhttp://b.example/\n";
        let entries = parse(list);
        let found: Vec<_> = entries.iter().map(|e| (&*e.name, &*e.url)).collect();
        let expected = [
            ("A", "http://a.example/1"),
            ("A", "https://a.example/2"),
            ("B", "http://b.example/"),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn reads_radio_browser_lists() {
        let list =
            "#EXTM3U\n#RADIOBROWSERUUID:1\n#EXTINF:1,Sender (Berlin)\nhttp://r.example/x\n\n";
        let entries = parse(list);
        assert_eq!(entries[0].name, "Sender (Berlin)");
        assert_eq!(entries[0].id, "");
    }

    #[test]
    fn skips_addresses_that_are_not_http() {
        for url in [
            "file:///etc/passwd",
            "--script=x",
            "rtmp://a/b",
            "https://",
            "https://a b/",
        ] {
            assert!(parse(&format!("#EXTINF:-1,X\n{url}\n")).is_empty(), "{url}");
        }
    }

    #[test]
    fn a_skipped_address_does_not_leak_its_title() {
        let entries = parse("#EXTINF:-1,X\nfile:///a\nhttps://b.example/\n");
        assert!(entries.is_empty());
    }

    #[test]
    fn host_ignores_user_info_and_port() {
        assert_eq!(
            host("https://ard-mcdn.de@evil.example:8080/x"),
            "evil.example"
        );
        assert_eq!(host("https://evil.example?x=.br.de"), "evil.example");
    }
}
