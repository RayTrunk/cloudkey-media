//! Headlines and the short news video of tagesschau.de, or the headlines of Deutsche Welle in English.

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Local, TimeZone};

use crate::language::tr;
use crate::{fetch, m3u};

pub struct Source {
    /// Shown with every article.
    pub name: &'static str,
    headlines: &'static str,
    /// Name of the copy in the cache.
    file: &'static str,
    /// Feed with the short news video, empty if there is none.
    video: &'static str,
    pub video_name: &'static str,
}

const GERMAN: &Source = &Source {
    name: "tagesschau.de",
    headlines: "https://www.tagesschau.de/index~rss2.xml",
    file: "news.xml",
    video: "https://www.tagesschau.de/multimedia/sendung/\
        tagesschau_in_100_sekunden/podcast-ts100-video-100~podcast.xml",
    video_name: "tagesschau in 100 Sekunden",
};
const ENGLISH: &Source = &Source {
    name: "Deutsche Welle (dw.com)",
    headlines: "https://rss.dw.com/xml/rss-en-top",
    file: "news-en.xml",
    video: "",
    video_name: "",
};

/// The source in the current language.
pub fn source() -> &'static Source {
    tr(GERMAN, ENGLISH)
}

pub const MAX_AGE: Duration = Duration::from_secs(10 * 60);
const MOST: usize = 30;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Article {
    pub title: String,
    pub text: String,
    /// `15:16`
    pub time: String,
    /// Address of a video; an article has none.
    pub video: Option<String>,
}

/// The video, if there is one, followed by the headlines.
pub fn load(directory: &Path) -> Result<Vec<Article>, String> {
    let source = source();
    let feed = |address, name| {
        let text = fetch::text(address, &directory.join(name), MAX_AGE, |text| {
            text.contains("<item>")
        })?;
        Ok(parse(&text, &Local))
    };
    let mut articles: Vec<Article> = feed(source.headlines, source.file)?;
    articles.truncate(MOST);
    if source.video.is_empty() {
        return Ok(articles);
    }
    match feed(source.video, "news-video.xml") {
        Ok(videos) => {
            let video = videos.into_iter().find(|article| article.video.is_some());
            articles.splice(..0, video);
        }
        Err(error) => {
            let _: String = error;
            eprintln!("cloudkey-media: {error}");
        }
    }
    Ok(articles)
}

fn parse<Zone: TimeZone>(feed: &str, zone: &Zone) -> Vec<Article>
where
    Zone::Offset: std::fmt::Display,
{
    let items = feed.split("<item>").skip(1);
    let article = |item: &str| {
        let item = item.split("</item>").next()?;
        let title = element(item, "title")?;
        let time = element(item, "pubDate")
            .and_then(|date| DateTime::parse_from_rfc2822(&date).ok())
            .map(|date| date.with_timezone(zone).format("%H:%M").to_string());
        let video = item
            .split_once("<enclosure ")
            .and_then(|(_, rest)| rest.split_once("url=\"")?.1.split_once('"'))
            .map(|(address, _)| plain(address))
            .filter(|address| m3u::is_stream_url(address));
        Some(Article {
            title,
            text: element(item, "description").unwrap_or_default(),
            time: time.unwrap_or_default(),
            video,
        })
    };
    items.filter_map(article).collect()
}

/// Text of an element, `None` if it is missing or empty.
fn element(item: &str, name: &str) -> Option<String> {
    let rest = item.split_once(&format!("<{name}>"))?.1;
    let text = rest.split_once(&format!("</{name}>"))?.0.trim();
    let text = match text.strip_prefix("<![CDATA[") {
        Some(data) => without_tags(data.strip_suffix("]]>")?),
        None => without_tags(&plain(text)),
    };
    (!text.is_empty()).then_some(text)
}

fn without_tags(text: &str) -> String {
    let mut result = String::new();
    for (index, part) in text.split('<').enumerate() {
        result += match index {
            0 => part,
            _ => part.split_once('>').map_or("", |(_, after)| after),
        };
    }
    let words: Vec<_> = result.split_whitespace().collect();
    plain(&words.join(" "))
}

/// Replaces entities such as `&amp;` and `&#252;`.
fn plain(text: &str) -> String {
    let mut parts = text.split('&');
    let mut result = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let known = part.split_once(';').and_then(|(name, rest)| {
            let letter = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                _ => {
                    let number = name.strip_prefix('#')?;
                    let number = match number.strip_prefix(['x', 'X']) {
                        Some(number) => u32::from_str_radix(number, 16),
                        None => number.parse(),
                    };
                    char::from_u32(number.ok()?).filter(|letter| !letter.is_control())?
                }
            };
            Some((letter, rest))
        });
        match known {
            Some((letter, rest)) => {
                result.push(letter);
                result += rest;
            }
            None => {
                result.push('&');
                result += part;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    #[test]
    fn reads_articles_and_videos() {
        let feed = "<rss><channel><title>x</title>
<item> <title>Wahl &amp; Umfrage: &#8222;Klar&#8220;</title><description><![CDATA[<p>Ein <b>Text</b> &amp;
 mehr</p>]]></description><pubDate>Wed, 23 Dec 2026 14:16:50 +0000</pubDate></item>
<item><title>100 Sekunden</title><pubDate>falsch</pubDate>
<enclosure url=\"https://a.example/v.mp4\" type=\"video/mp4\" length=\"9\"/></item>
<item><title></title></item>
<item><title>Datei</title><enclosure url=\"file:///etc/passwd\"/></item>";
        let articles = parse(feed, &FixedOffset::east_opt(3600).unwrap());
        assert_eq!(
            articles[0],
            Article {
                title: "Wahl & Umfrage: \u{201e}Klar\u{201c}".into(),
                text: "Ein Text & mehr".into(),
                time: "15:16".into(),
                video: None,
            }
        );
        assert_eq!(
            articles[1].video.as_deref(),
            Some("https://a.example/v.mp4")
        );
        assert_eq!(articles[1].time, "");
        assert_eq!(articles[2].title, "Datei");
        assert_eq!(articles[2].video, None);
        assert_eq!(articles.len(), 3);
    }

    #[test]
    fn leaves_unknown_entities_alone() {
        assert_eq!(plain("A & B &foo; &#x41;&#7;"), "A & B &foo; A&#7;");
    }
}
