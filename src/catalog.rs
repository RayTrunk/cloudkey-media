//! Turns playlist entries into channels with one or more streams, best first.

use crate::config::{self, Config};
use crate::fetch;
use crate::language::tr;
use crate::m3u::{self, Entry};

/// iptv-org list for Germany.
pub const TV_LIST_URL: &str = "https://iptv-org.github.io/iptv/countries/de.m3u";

/// Curated list of radio stations, one file each. Those in DEMOTED have gone or are not
/// recommended any more. The list has no license, so it is not part of this program.
const RADIO_LIST_URL: &str =
    "https://github.com/mikepierce/internet-radio-streams/archive/refs/heads/main.tar.gz";

/// Streams of the broadcasters themselves that are missing from the iptv-org list.
const TV_BUILTIN: &str = include_str!("../data/tv-de.m3u");
const RADIO_BUILTIN: &str = include_str!("../data/radio-de.m3u");

/// Channels shown without any configuration: German public broadcasters.
const TV_DEFAULT: &[(&str, &str)] = &[
    ("DasErste.de", "Das Erste"),
    ("ZDF.de", "ZDF"),
    ("arte.de", "arte"),
    ("3sat.de", "3sat"),
    ("tagesschau24.de", "tagesschau24"),
    ("phoenix.de", "phoenix"),
    ("ZDFneo.de", "ZDFneo"),
    ("ZDFinfo.de", "ZDFinfo"),
    ("KiKA.de", "KiKA"),
    ("ARDalpha.de", "ARD alpha"),
    ("SWRFernsehenBadenWurttemberg.de", "SWR BW"),
    ("SWRFernsehenRheinlandPfalz.de", "SWR RP"),
    ("BRFernsehen.de", "BR"),
    ("hrfernsehen.de", "hr"),
    ("MDRFernsehen.de", "MDR"),
    ("NDRFernsehen.de", "NDR"),
    ("rbbFernsehen.de", "rbb"),
    ("SRFernsehen.de", "SR"),
    ("WDRFernsehen.de", "WDR"),
];

fn public() -> &'static str {
    tr("Öffentlich-rechtliche", "Public broadcasters")
}

fn other() -> &'static str {
    tr("Weitere", "Other")
}

/// Group of the channels a user has added, as it is written to the file.
pub const OWN: &str = "Eigene";

/// Hosts used by the public broadcasters. The iptv-org list also names third parties
/// that pass the same channels on; those are only a fallback.
const BROADCASTER_HOSTS: &[&str] = &["akamaized.net", "ard-mcdn.de", "br.de", "ndr.de"];

#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    pub id: String,
    pub name: String,
    /// Heading in the channel list.
    pub group: String,
    /// Never empty, best stream first.
    pub streams: Vec<Entry>,
}

/// The default channels, followed by the ids in `extra`. Channels without a stream are left out.
pub fn tv(downloaded: &str, extra: &[String]) -> Vec<Channel> {
    let mut entries = m3u::parse(TV_BUILTIN);
    entries.extend(m3u::parse(downloaded));
    let defaults = TV_DEFAULT.iter().map(|&(id, name)| (id, Some(name)));
    let extra = extra
        .iter()
        .map(|id| (id.as_str(), None))
        .filter(|(id, _)| !TV_DEFAULT.iter().any(|(known, _)| known == id));
    defaults
        .chain(extra)
        .filter_map(|(id, name)| channel(&entries, id, name))
        .collect()
}

/// TV channels from the list in the cache, or from an up-to-date list if `online`.
/// Without any list the built-in channels are still available.
pub fn load_tv(config: &Config, online: bool) -> Vec<Channel> {
    let cache = config::cache_dir().join("tv-de.m3u");
    let list = if online {
        fetch::playlist(TV_LIST_URL, &cache).unwrap_or_else(|error| {
            eprintln!("cloudkey-media: {error}");
            String::new()
        })
    } else {
        std::fs::read_to_string(&cache).unwrap_or_default()
    };
    let mut channels = tv(&list, &config.channels);
    add_sources(&mut channels, "tv", &config.playlists, online);
    channels
}

/// Adds the lists and the single channels of the user.
fn add_sources(channels: &mut Vec<Channel>, kind: &str, lists: &[String], online: bool) {
    for list in lists {
        match source(list, online) {
            Ok(text) => add_all(channels, &text),
            Err(error) => eprintln!("cloudkey-media: {error}"),
        }
    }
    // Missing if the user has not added any.
    if let Ok(text) = std::fs::read_to_string(config::own_file(kind)) {
        add_all(channels, &text);
    }
}

/// Text of a list in a file, or at an address, of which a copy is used unless `online`.
pub fn source(list: &str, online: bool) -> Result<String, String> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if !m3u::is_stream_url(list) {
        return std::fs::read_to_string(list).map_err(|error| format!("{list}: {error}"));
    }
    let mut hasher = DefaultHasher::new();
    list.hash(&mut hasher);
    let cache = config::cache_dir().join(format!("list-{:016x}.m3u", hasher.finish()));
    match online {
        true => fetch::playlist(list, &cache),
        false => Ok(std::fs::read_to_string(&cache).unwrap_or_default()),
    }
}

/// Adds every channel of a list; several entries with the same id are streams of one channel.
fn add_all(channels: &mut Vec<Channel>, list: &str) {
    for mut entry in m3u::parse(list) {
        if entry.id.is_empty() {
            entry.id = entry.name.clone();
        }
        match channels.iter_mut().find(|c| c.id == entry.id) {
            Some(channel) => channel.streams.push(entry),
            None => channels.push(Channel {
                id: entry.id.clone(),
                name: entry.name.clone(),
                group: heading(&entry.group),
                streams: vec![entry],
            }),
        }
    }
}

/// Makes a readable heading of a group such as `crime_&_mystery`. Of several groups
/// separated by semicolons the first one counts.
fn heading(group: &str) -> String {
    let group = group.split(';').next().unwrap_or("").trim();
    if group.is_empty() {
        return other().into();
    }
    if group == OWN {
        return tr(OWN, "My channels").into();
    }
    if group.chars().any(char::is_uppercase) {
        return group.into();
    }
    let mut result = String::new();
    for word in group.replace('_', " ").split_inclusive([' ', '-']) {
        let mut letters = word.chars();
        match letters.next() {
            Some(_) if word.trim_end_matches([' ', '-']) == "tv" => result += &word.to_uppercase(),
            Some(first) => {
                result.extend(first.to_uppercase());
                result += letters.as_str();
            }
            None => {}
        }
    }
    result
}

pub fn radio() -> Vec<Channel> {
    m3u::parse(RADIO_BUILTIN)
        .into_iter()
        .map(|entry| Channel {
            id: entry.id.clone(),
            name: entry.name.clone(),
            group: tr("Deutschland", "Germany").into(),
            streams: vec![entry],
        })
        .collect()
}

/// The built-in stations, followed by those of the list in the cache, or of an up-to-date
/// list if `online`.
pub fn load_radio(config: &Config, online: bool) -> Vec<Channel> {
    let cache = config::cache_dir().join("radio.m3u");
    let list = if online {
        fetch::archive(RADIO_LIST_URL, "*/DEMOTED/*", &cache).unwrap_or_else(|error| {
            eprintln!("cloudkey-media: {error}");
            String::new()
        })
    } else {
        std::fs::read_to_string(&cache).unwrap_or_default()
    };
    let mut stations = radio();
    let own = stations.len();
    add_all(&mut stations, &list);
    group_by_family(&mut stations[own..]);
    add_sources(&mut stations, "radio", &config.radio_playlists, online);
    stations
}

/// The radio list has no groups. Stations of a family start with the same word; those of
/// small families are put together.
fn group_by_family(stations: &mut [Channel]) {
    const LARGE: usize = 4;
    let family = |station: &Channel| {
        let word = station.name.split_whitespace().next();
        word.unwrap_or_default().to_string()
    };
    let families: Vec<_> = stations.iter().map(family).collect();
    for (station, family) in stations.iter_mut().zip(&families) {
        let size = families.iter().filter(|other| *other == family).count();
        station.group = match size >= LARGE && family != "Radio" {
            true => family.clone(),
            false => "International".into(),
        };
    }
}

/// Finds a channel by id or name, ignoring case; the start of a name is enough.
pub fn find<'a>(channels: &'a [Channel], query: &str) -> Option<&'a Channel> {
    let query = query.to_lowercase();
    channels
        .iter()
        .find(|c| c.id.to_lowercase() == query || c.name.to_lowercase() == query)
        .or_else(|| {
            channels
                .iter()
                .find(|c| c.name.to_lowercase().starts_with(&query))
        })
}

fn channel(entries: &[Entry], id: &str, name: Option<&str>) -> Option<Channel> {
    let mut streams: Vec<Entry> = entries.iter().filter(|e| e.id == id).cloned().collect();
    let known = name.is_some();
    let name = name.unwrap_or(&streams.first()?.name).to_string();
    streams.sort_by_key(|e| std::cmp::Reverse((from_broadcaster(&e.url), !e.part_time, e.height)));
    (!streams.is_empty()).then(|| Channel {
        id: id.to_string(),
        name,
        group: if known { public() } else { other() }.into(),
        streams,
    })
}

fn from_broadcaster(url: &str) -> bool {
    let host = m3u::host(url);
    BROADCASTER_HOSTS.iter().any(|known| {
        host.strip_suffix(known)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "#EXTM3U
#EXTINF:-1 tvg-id=\"ZDF.de@HD\",ZDF HD (1080p)
https://dash.reseller.example/zdf.m3u8
#EXTINF:-1 tvg-id=\"NDRFernsehen.de@A\",NDR A (720p) [Not 24/7]
https://mcdn.ndr.de/a.m3u8
#EXTINF:-1 tvg-id=\"NDRFernsehen.de@B\",NDR B (720p)
https://mcdn.ndr.de/b.m3u8
#EXTINF:-1 tvg-id=\"Extra.de@SD\",Extra TV (576p)
https://extra.example/x.m3u8
";

    #[test]
    fn broadcaster_streams_come_first() {
        let channels = tv(LIST, &[]);
        let zdf = find(&channels, "zdf").unwrap();
        assert_eq!(m3u::host(&zdf.streams[0].url), "zdf-hls-15.akamaized.net");
        assert_eq!(zdf.streams.len(), 2);
    }

    #[test]
    fn permanent_streams_beat_part_time_ones() {
        let channels = tv(LIST, &[]);
        assert_eq!(find(&channels, "NDR").unwrap().streams[0].variant, "B");
    }

    #[test]
    fn other_channels_only_on_request() {
        assert!(find(&tv(LIST, &[]), "Extra TV").is_none());
        let channels = tv(
            LIST,
            &["Extra.de".into(), "ZDF.de".into(), "Missing.de".into()],
        );
        assert_eq!(channels.last().unwrap().name, "Extra TV");
        assert_eq!(channels.iter().filter(|c| c.id == "ZDF.de").count(), 1);
    }

    #[test]
    fn own_lists_are_added_completely() {
        let mut channels = tv(LIST, &[]);
        let count = channels.len();
        add_all(&mut channels, LIST);
        add_all(
            &mut channels,
            "#EXTM3U\n#EXTINF:-1 group-title=\"x\",No id\nhttps://a.example/1\n",
        );
        let names: Vec<_> = channels[count..].iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Extra TV", "No id"]);
        assert_eq!(find(&channels, "zdf").unwrap().streams.len(), 3);
    }

    #[test]
    fn groups_become_headings() {
        assert_eq!(heading("crime_&_mystery"), "Crime & Mystery");
        assert_eq!(heading("tv-shows"), "TV-Shows");
        assert_eq!(heading("News;Sports"), "News");
        assert_eq!(heading("RTL plus"), "RTL plus");
        assert_eq!(heading(""), other());
        assert_eq!(tv("", &[])[0].group, public());
    }

    #[test]
    fn works_without_a_download() {
        let names: Vec<_> = tv("", &[]).into_iter().map(|c| c.name).collect();
        assert_eq!(names, ["ZDF", "3sat", "ZDFneo", "ZDFinfo"]);
    }

    #[test]
    fn similar_host_names_are_not_trusted() {
        assert!(from_broadcaster("https://mcdn.br.de/x"));
        assert!(!from_broadcaster("https://notbr.de/x"));
        assert!(!from_broadcaster("https://br.de.evil.example/x"));
    }

    #[test]
    fn large_families_of_radio_stations_get_a_group() {
        let names = ["BBC 1", "BBC 2", "BBC 3", "BBC 4", "FIP", "FIP Jazz"];
        let names = names.into_iter().chain(["Radio A"; 5]);
        let mut stations: Vec<_> = names
            .map(|name| Channel {
                id: name.into(),
                name: name.into(),
                group: other().into(),
                streams: Vec::new(),
            })
            .collect();
        group_by_family(&mut stations);
        let groups: Vec<_> = stations.iter().map(|s| s.group.as_str()).collect();
        assert_eq!(groups[..4], ["BBC"; 4]);
        assert_eq!(groups[4..], ["International"; 7]);
    }

    #[test]
    fn radio_list_is_complete_and_unique() {
        let radio = radio();
        assert_eq!(radio.len(), 13);
        let ids: std::collections::HashSet<_> = radio.iter().map(|c| &c.id).collect();
        assert_eq!(ids.len(), radio.len());
        assert_eq!(find(&radio, "deutsch").unwrap().id, "dlf");
    }
}
