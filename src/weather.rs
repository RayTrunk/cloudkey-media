//! Forecast from Open-Meteo.

use std::path::Path;
use std::time::Duration;

use crate::fetch;
use crate::language::tr;

pub const MAX_AGE: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, PartialEq)]
pub struct Weather {
    pub temperature: i32,
    /// WMO weather code.
    pub code: u32,
    /// Start of the hour as `2026-12-23T16` and its temperature.
    hours: Vec<(String, i32)>,
    days: Vec<Day>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Day {
    date: String,
    /// `08:15`
    pub sunrise: String,
    pub sunset: String,
    pub low: i32,
    pub high: i32,
}

pub fn load((latitude, longitude): (f64, f64), cache: &Path) -> Result<Weather, String> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={latitude}&longitude={longitude}\
         &current=temperature_2m,weather_code&hourly=temperature_2m\
         &daily=sunrise,sunset,temperature_2m_min,temperature_2m_max\
         &forecast_days=2&timezone=auto&format=csv"
    );
    let text = fetch::text(&url, cache, MAX_AGE, |text| parse(text).is_some())?;
    parse(&text).ok_or("unexpected weather data".into())
}

/// The answer has one table per kind of data, separated by empty lines.
pub fn parse(text: &str) -> Option<Weather> {
    let text = text.replace("\r\n", "\n");
    let (mut current, mut hours, mut days) = (None, Vec::new(), Vec::new());
    for table in text.split("\n\n") {
        let mut lines = table.trim().lines();
        let header = lines.next().unwrap_or("");
        let rows = lines.map(|line| line.split(',').collect::<Vec<_>>());
        if header.contains("weather_code") {
            for row in rows {
                current = Some((degrees(row.get(1)?)?, row.get(2)?.parse().ok()?));
            }
        } else if header.contains("sunrise") {
            for row in rows {
                days.push(Day {
                    date: row.first()?.to_string(),
                    sunrise: row.get(1)?.split_once('T')?.1.to_string(),
                    sunset: row.get(2)?.split_once('T')?.1.to_string(),
                    low: degrees(row.get(3)?)?,
                    high: degrees(row.get(4)?)?,
                });
            }
        } else if header.starts_with("time,temperature") {
            for row in rows {
                let hour = row.first()?.split_once(':')?.0.to_string();
                hours.push((hour, degrees(row.get(1)?)?));
            }
        }
    }
    let (temperature, code) = current?;
    Some(Weather {
        temperature,
        code,
        hours,
        days,
    })
}

impl Weather {
    pub fn day(&self, date: &str) -> Option<&Day> {
        self.days.iter().find(|day| day.date == date)
    }

    /// Up to five temperatures at even hours after the current one.
    pub fn next_hours(&self, date: &str, hour: u32) -> Vec<(u32, i32)> {
        let now = format!("{date}T{hour:02}");
        let Some(start) = self.hours.iter().position(|(time, _)| *time == now) else {
            return Vec::new();
        };
        let first = 2 - hour % 2;
        (0..5)
            .filter_map(|step| {
                let ahead = first + 2 * step;
                let (_, degrees) = self.hours.get(start + ahead as usize)?;
                Some(((hour + ahead) % 24, *degrees))
            })
            .collect()
    }

    pub fn is_wet(&self) -> bool {
        self.code >= 45
    }

    pub fn description(&self) -> &'static str {
        match self.code {
            0 => tr("klar", "clear"),
            1 => tr("überwiegend klar", "mostly clear"),
            2 => tr("leicht bewölkt", "partly cloudy"),
            3 => tr("bedeckt", "overcast"),
            45 | 48 => tr("Nebel", "fog"),
            51..=57 => tr("Nieselregen", "drizzle"),
            61..=67 => tr("Regen", "rain"),
            71..=77 => tr("Schnee", "snow"),
            80..=82 => tr("Regenschauer", "rain showers"),
            85 | 86 => tr("Schneeschauer", "snow showers"),
            95..=99 => tr("Gewitter", "thunderstorm"),
            _ => "",
        }
    }
}

fn degrees(text: &str) -> Option<i32> {
    text.trim()
        .parse::<f64>()
        .ok()
        .map(|value| value.round() as i32)
}

/// `-1` becomes `−1°`.
pub fn format_degrees(value: i32) -> String {
    let sign = if value < 0 { "−" } else { "" };
    format!("{sign}{}°", value.abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = include_str!("../data/weather-sample.csv");

    #[test]
    fn reads_an_answer() {
        let weather = parse(ANSWER).unwrap();
        assert_eq!((weather.temperature, weather.code), (3, 2));
        assert_eq!(weather.hours.len(), 48);
        let day = weather.day("2026-12-23").unwrap();
        assert_eq!(
            (day.sunrise.as_str(), day.sunset.as_str()),
            ("08:15", "15:55")
        );
        assert_eq!((day.low, day.high), (-1, 4));
        assert!(weather.day("2026-12-25").is_none());
    }

    #[test]
    fn next_hours_are_even_and_cross_midnight() {
        let weather = parse(ANSWER).unwrap();
        let expected = [(18, 2), (20, 1), (22, 0), (0, -1), (2, -1)];
        assert_eq!(weather.next_hours("2026-12-23", 16), expected);
        assert_eq!(weather.next_hours("2026-12-23", 17), expected);
        assert_eq!(weather.next_hours("2026-12-24", 21).len(), 1);
        assert!(weather.next_hours("2026-12-30", 1).is_empty());
    }

    #[test]
    fn rejects_other_answers() {
        assert_eq!(parse("{\"error\":true}"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn formats_degrees() {
        assert_eq!(format_degrees(-1), "−1°");
        assert_eq!(degrees("-0.2").map(format_degrees).unwrap(), "0°");
    }
}
