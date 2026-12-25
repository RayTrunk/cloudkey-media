//! The home screen.
//!
//! Without a desktop only one program can use the display. The screen therefore runs
//! until a TV channel is chosen and then ends; the caller starts mpv and shows the
//! screen again afterwards. Radio plays in the background meanwhile.

use std::cell::{Cell, RefCell};
use std::process::Child;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, Timelike};
use slint::{Color, ComponentHandle, ModelRc, Timer, TimerMode};

use crate::catalog::{self, Channel};
use crate::config::{self, Config};
use crate::language::{self, tr};
use crate::news::{self, Article};
use crate::player::Player;
use crate::remote::{self, Learner, Progress};
use crate::say;
use crate::setup::Server;
use crate::sky::sky;
use crate::volume::{self, Output};
use crate::weather::{self, Weather, format_degrees};
use crate::youtube;

slint::include_modules!();

/// Put before the address of a video that has been chosen.
pub const VIDEO: &str = "video:";
/// Returned after the settings have been changed.
pub const CHANGED: &str = "changed:";
/// Put before the output that has been chosen for the sound.
pub const SOUND: &str = "sound:";
/// Put before the language that has been chosen.
pub const LANGUAGE: &str = "language:";

/// Cards from left to right, as in `ui/home.slint`.
const TV: usize = 0;
pub const YOUTUBE: usize = 1;
const RADIO: usize = 2;
pub const NEWS: usize = 3;
const WEATHER: usize = 4;
const CARDS: usize = 5;
const VISIBLE_ROWS: usize = 3;
/// Rows of the overview.
const OVERVIEW_ROWS: usize = 11;

const WEEKDAYS: [[&str; 2]; 7] = [
    ["Montag", "Monday"],
    ["Dienstag", "Tuesday"],
    ["Mittwoch", "Wednesday"],
    ["Donnerstag", "Thursday"],
    ["Freitag", "Friday"],
    ["Samstag", "Saturday"],
    ["Sonntag", "Sunday"],
];
const MONTHS: [[&str; 2]; 12] = [
    ["Januar", "January"],
    ["Februar", "February"],
    ["März", "March"],
    ["April", "April"],
    ["Mai", "May"],
    ["Juni", "June"],
    ["Juli", "July"],
    ["August", "August"],
    ["September", "September"],
    ["Oktober", "October"],
    ["November", "November"],
    ["Dezember", "December"],
];

/// `Mittwoch, 23. Dezember` or `Wednesday, 23 December`
fn day(date: &impl Datelike) -> String {
    let word = |[german, english]: [&'static str; 2]| tr(german, english);
    say!(
        "{}, {}. {}",
        "{}, {} {}",
        word(WEEKDAYS[date.weekday().num_days_from_monday() as usize]),
        date.day(),
        word(MONTHS[date.month0() as usize])
    )
}

/// The rows of the settings.
#[derive(Clone, Copy, PartialEq)]
enum Setting {
    Setup,
    Sound,
    Learn,
    Forget,
    Language,
    Quit,
}

impl Setting {
    fn name(self) -> &'static str {
        match self {
            Self::Setup => tr("Vom Handy einrichten", "Set up from your phone"),
            Self::Sound => tr("Tonausgabe", "Sound output"),
            Self::Learn => tr("Fernbedienung anlernen", "Teach a remote control"),
            Self::Forget => tr("Angelernte Tasten löschen", "Delete taught keys"),
            // In both languages, to be found by everyone.
            Self::Language => "Sprache / Language",
            Self::Quit => tr("Oberfläche beenden", "Leave the TV interface"),
        }
    }
}

/// What is open on top of the screen.
#[derive(Default)]
pub enum Panel {
    #[default]
    Closed,
    /// The settings with the selected row.
    Settings(usize),
    /// The outputs for the sound with the selected row.
    Sound(usize),
    Learning(Learner, Option<remote::Receiver>),
    /// Shows the address of the page for setting up the box.
    Setup(String, Option<Server>),
    /// The selected article.
    News,
    /// All channels of the card by groups, with the selected group and the row in it.
    Overview(usize, usize),
}

/// Everything the screen shows apart from the time.
#[derive(Default)]
pub struct State {
    pub tv: Vec<Channel>,
    pub radio: Vec<Channel>,
    pub weather: Option<Weather>,
    pub news: Vec<Article>,
    pub place: String,
    /// Id of the TV channel watched last.
    pub last_tv: String,
    /// Id of the radio station that is playing.
    pub playing: Option<String>,
    pub message: String,
    pub card: usize,
    /// Selected row of each card.
    pub rows: [usize; CARDS],
    /// Whether the gear is selected instead of the card.
    pub gear: bool,
    pub panel: Panel,
    /// Number of learned keys of remote controls.
    pub learned: usize,
    /// Where the sound goes, if there is a choice.
    pub sound: Option<Output>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Now {
    /// `2026-12-23`
    pub date: String,
    /// `Mittwoch, 23. Dezember` or `Wednesday, 23 December`
    pub day: String,
    pub hour: u32,
    pub minute: u32,
}

impl Now {
    fn local() -> Self {
        let now = Local::now();
        Now {
            date: now.format("%Y-%m-%d").to_string(),
            day: day(&now),
            hour: now.hour(),
            minute: now.minute(),
        }
    }
}

impl State {
    /// Shows new TV channels and keeps the selected one.
    pub fn set_tv(&mut self, channels: Vec<Channel>) {
        let selected = self.tv.get(self.rows[TV]).map_or(&self.last_tv, |c| &c.id);
        self.rows[TV] = channels.iter().position(|c| c.id == *selected).unwrap_or(0);
        self.tv = channels;
        self.refresh_overview();
    }

    /// Shows new radio stations and keeps the selected one.
    pub fn set_radio(&mut self, stations: Vec<Channel>) {
        let selected = self.radio.get(self.rows[RADIO]);
        let place = selected.and_then(|s| stations.iter().position(|c| c.id == s.id));
        self.rows[RADIO] = place.unwrap_or(0);
        self.radio = stations;
        self.refresh_overview();
    }

    /// Groups of the card with the places of their channels in the list.
    fn groups(&self) -> Vec<(&str, Vec<usize>)> {
        let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
        for (index, channel) in self.list().iter().enumerate() {
            match groups.iter_mut().find(|(name, _)| *name == channel.group) {
                Some((_, places)) => places.push(index),
                None => groups.push((&channel.group, vec![index])),
            }
        }
        groups
    }

    /// Opens the overview at the selected channel.
    fn open_overview(&mut self) {
        let selected = self.rows[self.card];
        let place = self
            .groups()
            .iter()
            .enumerate()
            .find_map(|(group, (_, places))| {
                let row = places.iter().position(|&place| place == selected)?;
                Some((group, row))
            });
        self.panel = match place {
            Some((group, row)) => Panel::Overview(group, row),
            None => Panel::Closed,
        };
    }

    /// Channels may have changed their places.
    fn refresh_overview(&mut self) {
        if matches!(self.panel, Panel::Overview(..)) {
            self.open_overview();
        }
    }

    /// Moves in the overview; the card follows.
    fn move_overview(&mut self, group_step: i32, row_step: i32) {
        let Panel::Overview(group, row) = self.panel else {
            return;
        };
        let groups = self.groups();
        let next = moved(group, group_step, groups.len());
        let row = match next == group {
            true => moved(row, row_step, groups[group].1.len()),
            false => 0,
        };
        let place = groups[next].1[row];
        self.rows[self.card] = place;
        self.panel = Panel::Overview(next, row);
    }

    fn list(&self) -> &[Channel] {
        match self.card {
            TV => &self.tv,
            RADIO => &self.radio,
            _ => &[],
        }
    }

    /// The gear comes after the last card.
    pub fn move_card(&mut self, step: i32) {
        if !matches!(self.panel, Panel::Closed) {
            return self.move_overview(step, 0);
        }
        if self.gear {
            self.gear = step > 0;
        } else if step > 0 && self.card == CARDS - 1 {
            self.gear = true;
        } else {
            self.card = moved(self.card, step, CARDS);
        }
    }

    /// The gear is also above the first row.
    pub fn move_row(&mut self, step: i32) {
        match &mut self.panel {
            Panel::Settings(row) => {
                let row = moved(*row, step, self.settings().len());
                self.panel = Panel::Settings(row);
                return;
            }
            Panel::Sound(row) => {
                *row = moved(*row, step, Output::ALL.len());
                return;
            }
            Panel::Learning(..) | Panel::Setup(..) => return,
            Panel::Overview(..) => return self.move_overview(0, step),
            // Leaves out the video, which has nothing to read.
            Panel::News => {
                let next = moved(self.rows[NEWS], step, self.news.len());
                if self.news[next].video.is_none() {
                    self.rows[NEWS] = next;
                }
                return;
            }
            Panel::Closed => {}
        }
        if self.gear {
            self.gear = step < 0;
            return;
        }
        if step < 0 && self.rows[self.card] == 0 {
            self.gear = true;
            return;
        }
        self.rows[self.card] = moved(self.rows[self.card], step, self.count());
    }

    /// Number of rows of the open card.
    fn count(&self) -> usize {
        match self.card {
            NEWS => self.news.len(),
            _ => self.list().len(),
        }
    }

    /// Shows new articles and keeps the selected one.
    pub fn set_news(&mut self, articles: Vec<Article>) {
        let selected = self.news.get(self.rows[NEWS]);
        let place = selected.and_then(|s| articles.iter().position(|a| a.title == s.title));
        if place.is_none() && matches!(self.panel, Panel::News) {
            self.panel = Panel::Closed;
        }
        self.rows[NEWS] = place.unwrap_or(0);
        self.news = articles;
    }

    pub fn selected(&self) -> Option<&Channel> {
        self.list().get(self.rows[self.card])
    }

    fn visible_rows(&self, now: &Now) -> Vec<Row> {
        if self.card == WEATHER {
            return self.weather_rows(now);
        }
        let (count, selected) = (self.count(), self.rows[self.card]);
        let first = first_row(selected, count, VISIBLE_ROWS);
        let row = |index: usize| {
            let (name, note) = match self.card {
                NEWS => (&self.news[index].title, ""),
                _ => (&self.list()[index].name, self.note(&self.list()[index])),
            };
            Row {
                name: name.as_str().into(),
                note: note.into(),
                selected: index == selected && !self.gear,
            }
        };
        (first..count.min(first + VISIBLE_ROWS)).map(row).collect()
    }

    fn note(&self, channel: &Channel) -> &'static str {
        if self.card == TV && channel.id == self.last_tv {
            tr("zuletzt gesehen", "last watched")
        } else if self.card == RADIO && self.playing.as_ref() == Some(&channel.id) {
            tr("läuft", "playing")
        } else {
            ""
        }
    }

    fn weather_rows(&self, now: &Now) -> Vec<Row> {
        let Some(day) = self.weather.as_ref().and_then(|w| w.day(&now.date)) else {
            return Vec::new();
        };
        let range = say!(
            "{} bis {}",
            "{} to {}",
            format_degrees(day.low),
            format_degrees(day.high)
        );
        [
            (tr("Heute", "Today"), range),
            (
                tr("Sonnenaufgang", "Sunrise"),
                say!("{} Uhr", "{}", day.sunrise),
            ),
            (
                tr("Sonnenuntergang", "Sunset"),
                say!("{} Uhr", "{}", day.sunset),
            ),
        ]
        .map(|(name, note)| Row {
            name: name.into(),
            note: note.into(),
            selected: false,
        })
        .into()
    }

    fn settings(&self) -> Vec<Setting> {
        use Setting::*;
        let mut all = vec![Setup, Sound, Learn, Forget, Language, Quit];
        all.retain(|setting| *setting != Sound || self.sound.is_some());
        all
    }

    fn setting(&self, wanted: Setting) -> Panel {
        let row = self.settings().iter().position(|s| *s == wanted);
        Panel::Settings(row.unwrap_or(0))
    }

    /// Closes what is on top; returns whether there was something.
    fn close(&mut self) -> bool {
        self.panel = match self.panel {
            Panel::Closed => return std::mem::take(&mut self.gear),
            Panel::Settings(_) | Panel::News | Panel::Overview(..) => Panel::Closed,
            Panel::Setup(..) => self.setting(Setting::Setup),
            Panel::Sound(_) => self.setting(Setting::Sound),
            Panel::Learning(..) => self.setting(Setting::Learn),
        };
        true
    }

    fn start_setup(&mut self) {
        match Server::start() {
            Ok(server) => self.panel = Panel::Setup(server.address.clone(), Some(server)),
            Err(error) => {
                eprintln!("cloudkey-media: setup page: {error}");
                self.panel = Panel::Closed;
                self.gear = false;
                self.message = tr(
                    "Zum Einrichten braucht die Box eine Verbindung zum Netzwerk.",
                    "Setting up needs a connection to the network.",
                )
                .into();
            }
        }
    }

    /// Whether the page for setting up the box is open and has been used.
    fn changed(&self) -> bool {
        matches!(&self.panel, Panel::Setup(_, Some(server)) if server.saved())
    }

    fn start_learning(&mut self) {
        match remote::Receiver::open() {
            Ok(receiver) => {
                self.panel = Panel::Learning(Learner::new(Instant::now()), Some(receiver));
            }
            Err(error) => {
                eprintln!("cloudkey-media: infrared receiver: {error}");
                self.end_learning(tr(
                    "Der Infrarot-Empfänger ist nicht verfügbar.",
                    "The infrared receiver is not available.",
                ));
            }
        }
    }

    fn end_learning(&mut self, message: &str) {
        // Closes the receiver, which puts all keys into effect.
        self.panel = Panel::Closed;
        self.gear = false;
        self.learned = remote::learned().len();
        self.message = message.into();
    }

    /// Takes new codes from the receiver; returns whether something has changed.
    fn learn(&mut self) -> bool {
        let Panel::Learning(learner, Some(receiver)) = &mut self.panel else {
            return false;
        };
        let (now, before) = (
            Instant::now(),
            (learner.wanted().map(|w| w.0), learner.taken),
        );
        for code in receiver.codes() {
            learner.received(code, now);
        }
        match learner.progress(now) {
            Progress::Waiting => return before != (learner.wanted().map(|w| w.0), learner.taken),
            Progress::Finished => {
                let message = match remote::learn(&learner.codes) {
                    Ok(()) => say!(
                        "{} Tasten angelernt.",
                        "{} keys taught.",
                        learner.codes.len()
                    ),
                    Err(error) => say!(
                        "Die Tasten lassen sich nicht speichern: {error}",
                        "The keys cannot be saved: {error}"
                    ),
                };
                self.end_learning(&message);
            }
            Progress::GaveUp => self.end_learning(tr(
                "Anlernen abgebrochen, es kam kein Signal an.",
                "Stopped, because no signal arrived.",
            )),
        }
        true
    }

    fn hint(&self) -> &'static str {
        match self.card {
            TV | RADIO => tr("Keine Sender gefunden.", "No channels found."),
            YOUTUBE => tr(
                "OK: starten. Mit der Home-Taste geht es zurück.",
                "OK: start. The Home key leads back.",
            ),
            NEWS => tr(
                "Die Nachrichten sind gerade nicht abrufbar.",
                "The news are not available at the moment.",
            ),
            WEATHER if self.place.is_empty() => tr(
                "Wähle deinen Ort in den Einstellungen unter „Vom Handy einrichten“.",
                "Choose your place in the settings under \"Set up from your phone\".",
            ),
            _ => tr(
                "Das Wetter ist gerade nicht abrufbar.",
                "The weather is not available at the moment.",
            ),
        }
    }
}

/// First of the visible rows, so that the selected one is in the middle if possible.
fn first_row(selected: usize, count: usize, visible: usize) -> usize {
    selected
        .saturating_sub(visible / 2)
        .min(count.saturating_sub(visible))
}

fn moved(position: usize, step: i32, count: usize) -> usize {
    position
        .saturating_add_signed(step as isize)
        .min(count.saturating_sub(1))
}

fn tv_title() -> &'static str {
    tr("Live-TV", "Live TV")
}

fn news_title() -> &'static str {
    tr("Nachrichten", "News")
}

/// Puts state and time on the screen.
pub fn render(home: &Home, state: &State, now: &Now) {
    home.set_titles(ModelRc::from(
        [
            tv_title(),
            "YouTube",
            "Radio",
            news_title(),
            tr("Wetter", "Weather"),
        ]
        .map(slint::SharedString::from)
        .as_slice(),
    ));
    home.set_keys_hint(
        tr(
            "Pfeile: auswählen      OK: öffnen",
            "Arrows: select      OK: open",
        )
        .into(),
    );
    home.set_overview_hint(
        tr(
            "Links/Rechts: Rubrik    Hoch/Runter: Sender    OK: starten    Zurück: schließen",
            "Left/Right: group    Up/Down: channel    OK: start    Back: close",
        )
        .into(),
    );
    home.set_time(format!("{:02}:{:02}", now.hour, now.minute).into());
    home.set_date(now.day.as_str().into());
    home.set_card(state.card as i32);
    home.set_rows(ModelRc::from(state.visible_rows(now).as_slice()));
    home.set_hint(state.hint().into());
    home.set_message(state.message.as_str().into());

    home.set_gear(state.gear);
    render_panel(home, state);
    render_overview(home, state);

    let (mut sunrise, mut sunset, mut wet) = (7 * 60, 19 * 60, false);
    let mut hours = Vec::new();
    if let Some(weather) = &state.weather {
        let temperature = format_degrees(weather.temperature);
        home.set_temperature(temperature.as_str().into());
        home.set_weather(match weather.description() {
            "" => state.place.as_str().into(),
            text => slint::format!("{}, {text}", state.place),
        });
        hours.push(Hour {
            label: tr("Jetzt", "Now").into(),
            value: temperature.into(),
        });
        for (hour, degrees) in weather.next_hours(&now.date, now.hour) {
            hours.push(Hour {
                label: say!("{hour} Uhr", "{hour:02}:00").into(),
                value: format_degrees(degrees).into(),
            });
        }
        wet = weather.is_wet();
        if let Some(day) = weather.day(&now.date) {
            sunrise = minutes(&day.sunrise).unwrap_or(sunrise);
            sunset = minutes(&day.sunset).unwrap_or(sunset);
        }
    }
    home.set_hours(ModelRc::from(hours.as_slice()));

    let sky = sky(now.hour * 60 + now.minute, sunrise, sunset, wet);
    let colour = |rgb: u32| Color::from_argb_encoded(0xff00_0000 | rgb);
    home.set_colours(Colours {
        air0: colour(sky.air[0]),
        air1: colour(sky.air[1]),
        air2: colour(sky.air[2]),
        air3: colour(sky.air[3]),
        air4: colour(sky.air[4]),
        hill0: colour(sky.hills[0]),
        hill1: colour(sky.hills[1]),
        hill2: colour(sky.hills[2]),
    });
}

fn render_overview(home: &Home, state: &State) {
    let Panel::Overview(group, row) = state.panel else {
        home.set_overview(false);
        return;
    };
    let groups = state.groups();
    let first = first_row(group, groups.len(), OVERVIEW_ROWS);
    let names: Vec<_> = (first..groups.len().min(first + OVERVIEW_ROWS))
        .map(|index| Row {
            name: groups[index].0.into(),
            note: "".into(),
            selected: index == group,
        })
        .collect();
    let places = &groups[group].1;
    let first = first_row(row, places.len(), OVERVIEW_ROWS);
    let stations: Vec<_> = (first..places.len().min(first + OVERVIEW_ROWS))
        .map(|index| {
            let channel = &state.list()[places[index]];
            Station {
                number: slint::format!("{}", places[index] + 1),
                name: channel.name.as_str().into(),
                note: state.note(channel).into(),
                selected: index == row,
            }
        })
        .collect();
    home.set_overview_title(match state.card {
        TV => tv_title().into(),
        _ => "Radio".into(),
    });
    home.set_overview_groups(ModelRc::from(names.as_slice()));
    home.set_overview_stations(ModelRc::from(stations.as_slice()));
    home.set_overview(true);
}

fn render_panel(home: &Home, state: &State) {
    let (mut title, mut rows, mut key, mut text) = ("", Vec::new(), "", String::new());
    let mut article = Article::default();
    match &state.panel {
        Panel::Closed | Panel::Overview(..) => {}
        Panel::Settings(selected) => {
            title = tr("Einstellungen", "Settings");
            text = tr(
                "OK: auswählen      Zurück: schließen",
                "OK: select      Back: close",
            )
            .into();
            for (index, setting) in state.settings().into_iter().enumerate() {
                let note = match (setting, state.learned) {
                    (Setting::Setup, _) => tr("Ort, TV, Radio", "place, TV, radio").into(),
                    (Setting::Sound, _) => state.sound.map_or("", Output::name).into(),
                    (Setting::Forget, 0) => tr("keine", "none").into(),
                    (Setting::Language, _) => language::now().name().into(),
                    (Setting::Forget, count) => slint::format!("{count}"),
                    _ => "".into(),
                };
                rows.push(Row {
                    name: setting.name().into(),
                    note,
                    selected: index == *selected,
                });
            }
        }
        Panel::Sound(selected) => {
            title = Setting::Sound.name();
            text = tr(
                "OK: umschalten      Zurück: abbrechen",
                "OK: switch      Back: cancel",
            )
            .into();
            for (index, output) in Output::ALL.into_iter().enumerate() {
                rows.push(Row {
                    name: output.name().into(),
                    note: if state.sound == Some(output) {
                        tr("eingestellt", "in use").into()
                    } else {
                        "".into()
                    },
                    selected: index == *selected,
                });
            }
        }
        Panel::Setup(address, _) => {
            title = Setting::Setup.name();
            article.title = address.clone();
            article.text = tr(
                "Öffne diese Adresse am Handy oder PC im selben Netzwerk, oder scanne \
                 den Code.\n\nDie Seite ist nur erreichbar, solange dieses Fenster offen ist.",
                "Open this address on a phone or PC in the same network, or scan the \
                 code.\n\nThe page can only be reached while this window is open.",
            )
            .into();
            text = tr("Zurück: fertig", "Back: done").into();
            home.set_panel_code(qr_code(address));
        }
        Panel::News => {
            title = news_title();
            article = state.news[state.rows[NEWS]].clone();
            text = say!(
                "{} Uhr, {}      Hoch/Runter: blättern",
                "{}, {}      Up/Down: next article",
                article.time,
                news::source().name
            );
        }
        Panel::Learning(learner, _) => {
            title = Setting::Learn.name();
            if let Some((number, wanted)) = learner.wanted() {
                key = wanted.name();
                text = match (learner.taken, wanted.needed) {
                    (true, _) => tr(
                        "Diese Taste ist schon vergeben, bitte eine andere drücken.",
                        "This key is already in use, please press another one.",
                    ),
                    (_, true) => tr(
                        "Drücke diese Taste einmal kurz.",
                        "Press this key once, briefly.",
                    ),
                    (_, false) => tr(
                        "Drücke diese Taste, oder warte kurz, wenn sie fehlt.",
                        "Press this key, or wait a moment if there is none.",
                    ),
                }
                .into();
                text += &say!(
                    "      {number} von {}",
                    "      {number} of {}",
                    remote::KEYS.len()
                );
            }
        }
    }
    home.set_panel_has_code(matches!(state.panel, Panel::Setup(..)));
    home.set_panel(!title.is_empty());
    home.set_panel_title(title.into());
    home.set_panel_rows(ModelRc::from(rows.as_slice()));
    home.set_panel_key(key.into());
    home.set_article_title(article.title.into());
    home.set_article_text(article.text.into());
    home.set_panel_text(text.into());
}

/// Draws the address as black squares on white, one pixel each.
fn qr_code(address: &str) -> slint::Image {
    let Ok(code) = qrcode::QrCode::new(address) else {
        return slint::Image::default();
    };
    let width = code.width() as u32;
    let mut picture = slint::SharedPixelBuffer::<slint::Rgb8Pixel>::new(width, width);
    for (pixel, colour) in picture.make_mut_slice().iter_mut().zip(code.to_colors()) {
        *pixel = match colour {
            qrcode::Color::Dark => slint::Rgb8Pixel::new(0, 0, 0),
            qrcode::Color::Light => slint::Rgb8Pixel::new(255, 255, 255),
        };
    }
    slint::Image::from_rgb8(picture)
}

fn minutes(time: &str) -> Option<u32> {
    let (hour, minute) = time.split_once(':')?;
    Some(hour.parse::<u32>().ok()? * 60 + minute.parse::<u32>().ok()?)
}

enum Loaded {
    Tv(Vec<Channel>),
    Radio(Vec<Channel>),
    Weather(Weather),
    News(Vec<Article>),
}

/// Radio in the background, stopped when dropped.
struct Radio(Child);

impl Drop for Radio {
    fn drop(&mut self) {
        // Fails only if mpv has ended by itself.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Shows the screen with a card open until a TV channel, a video or YouTube is chosen.
/// Returns the id of the channel, `VIDEO` with the address, or the id of YouTube, or `None` if the user leaves.
pub fn run(
    config: Config,
    message: String,
    card: usize,
) -> Result<Option<String>, slint::PlatformError> {
    let home = Home::new()?;
    let mut state = State {
        radio: catalog::load_radio(&config, false),
        place: config.place.clone(),
        last_tv: config::last_tv(),
        message,
        card: card.min(CARDS - 1),
        learned: remote::learned().len(),
        sound: volume::output(),
        ..State::default()
    };
    state.set_tv(catalog::load_tv(&config, false));

    let state = Rc::new(RefCell::new(state));
    let radio: Rc<RefCell<Option<Radio>>> = Rc::default();
    let player = Player::new(&config);
    let chosen: Rc<RefCell<Option<String>>> = Rc::default();
    render(&home, &state.borrow(), &Now::local());

    // Runs a change of the state and shows the result.
    let changing = |change: Box<dyn Fn(&mut State)>| {
        let (home, state) = (home.as_weak(), state.clone());
        move || {
            let mut state = state.borrow_mut();
            change(&mut state);
            if let Some(home) = home.upgrade() {
                render(&home, &state, &Now::local());
            }
        }
    };
    let (left, right) = (
        changing(Box::new(|s| s.move_card(-1))),
        changing(Box::new(|s| s.move_card(1))),
    );
    home.on_move_card(move |step| if step < 0 { left() } else { right() });
    let (up, down) = (
        changing(Box::new(|s| s.move_row(-1))),
        changing(Box::new(|s| s.move_row(1))),
    );
    home.on_move_row(move |step| if step < 0 { up() } else { down() });

    let activate = {
        let (radio, chosen) = (radio.clone(), chosen.clone());
        changing(Box::new(move |state| {
            match state.panel {
                Panel::Learning(..) | Panel::News | Panel::Setup(..) => return,
                Panel::Settings(row) => match state.settings()[row] {
                    Setting::Setup => return state.start_setup(),
                    Setting::Sound => {
                        let now = Output::ALL.iter().position(|o| Some(*o) == state.sound);
                        state.panel = Panel::Sound(now.unwrap_or(0));
                        return;
                    }
                    Setting::Learn => return state.start_learning(),
                    Setting::Forget => {
                        let error = remote::forget().and_then(|()| remote::apply()).err();
                        let message = error.map_or(
                            tr("Angelernte Tasten gelöscht.", "Taught keys deleted.").into(),
                            |error| {
                                say!(
                                    "Das Löschen hat nicht geklappt: {error}",
                                    "The keys could not be deleted: {error}"
                                )
                            },
                        );
                        return state.end_learning(&message);
                    }
                    // Lists and news differ, so the screen starts again.
                    Setting::Language => {
                        let wanted = language::now().other().code();
                        *chosen.borrow_mut() = Some(format!("{LANGUAGE}{wanted}"));
                        return quit();
                    }
                    Setting::Quit => return quit(),
                },
                // The caller switches, when the radio has released the sound card.
                Panel::Sound(row) => {
                    *chosen.borrow_mut() = Some(format!("{SOUND}{}", Output::ALL[row].word()));
                    return quit();
                }
                Panel::Closed if state.gear => {
                    state.panel = Panel::Settings(0);
                    return;
                }
                Panel::Closed | Panel::Overview(..) => {}
            }
            if state.card == YOUTUBE {
                *chosen.borrow_mut() = Some(youtube::ID.into());
                return quit();
            }
            if state.card == NEWS {
                let selected = state.news.get(state.rows[NEWS]);
                match selected.map(|article| &article.video) {
                    Some(Some(video)) => {
                        *chosen.borrow_mut() = Some(format!("{VIDEO}{video}"));
                        quit();
                    }
                    Some(None) => state.panel = Panel::News,
                    None => {}
                }
                return;
            }
            if matches!(state.panel, Panel::Closed) {
                state.message.clear();
                return state.open_overview();
            }
            let Some(channel) = state.selected().cloned() else {
                return;
            };
            state.message.clear();
            if state.card == TV {
                *chosen.borrow_mut() = Some(channel.id);
                quit();
                return;
            }
            let was_playing = state.playing.take() == Some(channel.id.clone());
            *radio.borrow_mut() = None;
            if was_playing {
                return;
            }
            match player.start_radio(&channel) {
                Ok(child) => {
                    *radio.borrow_mut() = Some(Radio(child));
                    state.playing = Some(channel.id);
                }
                Err(error) => state.message = error,
            }
        }))
    };
    home.on_activate(activate);
    // As a service the screen stays, since there is nothing behind it but the login.
    let service = std::env::var_os("INVOCATION_ID").is_some();
    let leave_changed = {
        let chosen = chosen.clone();
        move |state: &State| {
            let changed = state.changed();
            if changed {
                *chosen.borrow_mut() = Some(CHANGED.into());
                quit();
            }
            changed
        }
    };
    let changed = leave_changed.clone();
    home.on_leave(changing(Box::new(move |state| {
        if !changed(state) && !state.close() && !service {
            quit();
        }
    })));
    home.on_menu(changing(Box::new(move |state| {
        if !leave_changed(state) && !state.close() {
            state.panel = Panel::Settings(0);
        }
    })));

    // The volume is changed outside this process, a moment after the key press.
    home.on_volume({
        let change = Rc::new(changing(Box::new(|state| state.message = volume::text())));
        move || {
            let change = change.clone();
            Timer::single_shot(Duration::from_millis(150), move || change());
        }
    });

    let loaded = start_loading(config);
    let shown = Cell::new(u32::MAX);
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_millis(100), {
        let home = home.as_weak();
        move || {
            let mut state = state.borrow_mut();
            let now = Now::local();
            let mut changed = shown.replace(now.minute) != now.minute;
            changed |= state.learn();
            for item in loaded.try_iter() {
                changed = true;
                match item {
                    Loaded::Tv(channels) => state.set_tv(channels),
                    Loaded::Radio(stations) => state.set_radio(stations),
                    Loaded::Weather(weather) => state.weather = Some(weather),
                    Loaded::News(articles) => state.set_news(articles),
                }
            }
            let ended = match radio.borrow_mut().as_mut() {
                Some(Radio(child)) => child.try_wait().is_ok_and(|status| status.is_some()),
                None => false,
            };
            if ended {
                changed = true;
                *radio.borrow_mut() = None;
                state.playing = None;
                state.message = tr(
                    "Der Radiosender ist gerade nicht erreichbar.",
                    "The radio station is not available at the moment.",
                )
                .into();
            }
            if changed && let Some(home) = home.upgrade() {
                render(&home, &state, &now);
            }
        }
    });
    home.run()?;
    Ok(chosen.take())
}

fn quit() {
    slint::quit_event_loop().expect("called from the event loop");
}

/// The home screen is shown before the network is up. A download at that time would fail, and the next
/// one follows only much later.
fn wait_for_network() {
    for _ in 0..80 {
        match std::fs::read_to_string("/proc/net/route") {
            Ok(routes) if !has_default_route(&routes) => thread::sleep(Duration::from_millis(250)),
            _ => return,
        }
    }
}

/// `routes` is the text of `/proc/net/route`: name, destination, gateway and more, in hexadecimal.
fn has_default_route(routes: &str) -> bool {
    let mut lines = routes.lines().skip(1).map(str::split_whitespace);
    lines.any(|mut fields| fields.nth(1) == Some("00000000"))
}

/// Loads channels, news and weather without holding up the screen.
fn start_loading(config: Config) -> Receiver<Loaded> {
    let (sender, receiver) = channel();
    if let Some(location) = config.location {
        let sender: Sender<Loaded> = sender.clone();
        thread::spawn(move || {
            wait_for_network();
            loop {
                match weather::load(location, &config::cache_dir().join("weather.csv")) {
                    Ok(weather) => {
                        if sender.send(Loaded::Weather(weather)).is_err() {
                            return;
                        }
                    }
                    Err(error) => eprintln!("cloudkey-media: {error}"),
                }
                thread::sleep(weather::MAX_AGE);
            }
        });
    }
    let news_sender = sender.clone();
    thread::spawn(move || {
        wait_for_network();
        loop {
            match news::load(&config::cache_dir()) {
                Ok(articles) => {
                    if news_sender.send(Loaded::News(articles)).is_err() {
                        return;
                    }
                }
                Err(error) => eprintln!("cloudkey-media: {error}"),
            }
            thread::sleep(news::MAX_AGE);
        }
    });
    thread::spawn(move || {
        wait_for_network();
        // The receiver is gone if the screen has been left meanwhile.
        let _ = sender.send(Loaded::Tv(catalog::load_tv(&config, true)));
        let _ = sender.send(Loaded::Radio(catalog::load_radio(&config, true)));
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::language::Language;
    use crate::m3u::Entry;

    #[test]
    fn finds_the_default_route() {
        let head = "Iface\tDestination\tGateway \tFlags\n";
        let local = format!("{head}end0\t0002A8C0\t00000000\t0001\n");
        assert!(!has_default_route(head));
        assert!(!has_default_route(&local));
        assert!(has_default_route(&format!(
            "{local}end0\t00000000\t0102A8C0\t0003\n"
        )));
    }

    fn channels(ids: &[&str]) -> Vec<Channel> {
        ids.iter()
            .map(|id| Channel {
                id: id.to_string(),
                name: id.to_uppercase(),
                group: String::new(),
                streams: vec![Entry::default()],
            })
            .collect()
    }

    fn now() -> Now {
        Now {
            date: "2026-12-23".into(),
            day: "Mittwoch, 23. Dezember".into(),
            hour: 16,
            minute: 5,
        }
    }

    fn names(state: &State) -> Vec<String> {
        let rows = state.visible_rows(&now()).into_iter();
        rows.map(|r| format!("{}{}{}", if r.selected { ">" } else { "" }, r.name, r.note))
            .collect()
    }

    #[test]
    fn rows_scroll_with_the_selection() {
        let mut state = State::default();
        state.set_tv(channels(&["a", "b", "c", "d", "e"]));
        assert_eq!(names(&state), [">A", "B", "C"]);
        state.move_row(1);
        state.move_row(1);
        assert_eq!(names(&state), ["B", ">C", "D"]);
        for _ in 0..9 {
            state.move_row(1);
        }
        assert_eq!(names(&state), ["C", "D", ">E"]);
    }

    #[test]
    fn starts_at_the_channel_watched_last_and_keeps_the_selection() {
        let mut state = State {
            last_tv: "b".into(),
            ..State::default()
        };
        state.set_tv(channels(&["a", "b"]));
        assert_eq!(names(&state), ["A", ">Blast watched"]);
        state.set_tv(channels(&["x", "a", "b"]));
        assert_eq!(state.selected().unwrap().id, "b");
        state.set_tv(channels(&["x"]));
        assert_eq!(state.selected().unwrap().id, "x");
    }

    #[test]
    fn cards_stop_at_the_ends_and_remember_their_rows() {
        let mut state = State {
            radio: channels(&["r1", "r2"]),
            playing: Some("r2".into()),
            ..State::default()
        };
        state.set_tv(channels(&["a", "b"]));
        state.move_card(-1);
        assert_eq!(state.card, TV);
        state.move_row(1);
        assert_eq!(state.rows[TV], 1);
        state.move_card(1);
        state.move_card(1);
        assert_eq!(names(&state), [">R1", "R2playing"]);
        state.move_card(-1);
        state.move_row(1);
        assert!(state.selected().is_none());
        state.move_card(-1);
        assert_eq!(state.selected().unwrap().id, "b");
        for _ in 0..9 {
            state.move_card(1);
        }
        assert_eq!((state.card, state.gear), (WEATHER, true));
    }

    #[test]
    fn the_gear_is_reached_from_two_sides_and_opens_the_settings() {
        let mut state = State::default();
        state.set_tv(channels(&["a", "b"]));
        state.move_row(-1);
        assert!(state.gear);
        assert_eq!(names(&state), ["A", "B"]);
        state.move_row(1);
        assert_eq!(
            (state.gear, names(&state)),
            (false, vec![">A".into(), "B".into()])
        );
        state.card = WEATHER;
        state.move_card(1);
        assert!(state.gear);
        state.move_card(-1);
        assert_eq!((state.card, state.gear), (WEATHER, false));

        state.panel = Panel::Settings(0);
        state.move_card(-1);
        state.move_row(1);
        assert_eq!(state.card, WEATHER);
        assert!(matches!(state.panel, Panel::Settings(1)));
        state.panel = Panel::Learning(Learner::new(Instant::now()), None);
        assert!(state.close());
        assert!(state.close());
        assert!(!state.close());
    }

    #[test]
    fn the_sound_can_be_chosen_if_there_are_two_outputs() {
        let mut state = State::default();
        assert_eq!(state.settings().len(), 5);
        state.sound = Some(Output::Aux);
        state.panel = Panel::Settings(0);
        state.move_row(1);
        let Panel::Settings(row) = state.panel else {
            panic!("the settings are closed");
        };
        assert!(state.settings()[row] == Setting::Sound);
        state.panel = Panel::Sound(0);
        for _ in 0..5 {
            state.move_row(1);
        }
        assert!(matches!(state.panel, Panel::Sound(2)));
        assert!(state.close());
        assert!(matches!(state.panel, Panel::Settings(r) if r == row));
        for _ in 0..5 {
            state.move_row(1);
        }
        assert!(matches!(state.panel, Panel::Settings(5)));
    }

    #[test]
    fn the_overview_shows_all_groups() {
        let mut list = channels(&["a", "b", "c", "d"]);
        for (channel, group) in list.iter_mut().zip(["x", "y", "x", "y"]) {
            channel.group = group.into();
        }
        let mut state = State::default();
        state.open_overview();
        assert!(matches!(state.panel, Panel::Closed));

        state.set_tv(list.clone());
        state.move_row(1);
        state.move_row(1);
        state.open_overview();
        assert!(matches!(state.panel, Panel::Overview(0, 1)));
        let groups = state.groups();
        assert_eq!(groups, [("x", vec![0, 2]), ("y", vec![1, 3])]);
        state.move_card(1);
        assert_eq!((state.card, state.rows[TV]), (TV, 1));
        state.move_row(1);
        state.move_row(1);
        assert!(matches!(state.panel, Panel::Overview(1, 1)));
        assert_eq!(state.selected().unwrap().id, "d");

        // The selected channel stays selected when the list changes.
        state.set_tv(list[2..].to_vec());
        assert!(matches!(state.panel, Panel::Overview(1, 0)));
        assert_eq!(state.selected().unwrap().id, "d");
        assert!(state.close());
        assert!(!state.gear);
        state.open_overview();
        state.set_tv(Vec::new());
        assert!(matches!(state.panel, Panel::Closed));
    }

    #[test]
    fn news_can_be_read_and_keep_their_place() {
        let articles = |titles: &[&str]| -> Vec<Article> {
            let article = |title: &&str| Article {
                title: title.to_string(),
                video: title.starts_with('v').then(|| "https://a.example/".into()),
                ..Article::default()
            };
            titles.iter().map(article).collect()
        };
        let mut state = State {
            card: NEWS,
            ..State::default()
        };
        state.move_row(1);
        assert_eq!(names(&state), [""; 0]);
        state.set_news(articles(&["v", "a", "b"]));
        state.move_row(1);
        state.panel = Panel::News;
        state.move_row(-1);
        assert_eq!(names(&state), ["v", ">a", "b"]);
        state.move_row(1);
        assert_eq!(names(&state), ["v", "a", ">b"]);
        state.set_news(articles(&["v", "new", "a", "b"]));
        assert_eq!(names(&state), ["new", "a", ">b"]);
        assert!(matches!(state.panel, Panel::News));
        state.set_news(articles(&["v", "a"]));
        assert!(matches!(state.panel, Panel::Closed));
        assert_eq!(names(&state), [">v", "a"]);
    }

    #[test]
    fn everything_is_german_on_request() {
        let friday = chrono::NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        assert_eq!(day(&friday), "Friday, 25 December");
        language::IN_TEST.set(Some(Language::German));
        assert_eq!(day(&friday), "Freitag, 25. Dezember");
        let state = State {
            weather: weather::parse(include_str!("../data/weather-sample.csv")),
            card: WEATHER,
            ..State::default()
        };
        assert_eq!(
            names(&state),
            [
                "Heute−1° bis 4°",
                "Sonnenaufgang08:15 Uhr",
                "Sonnenuntergang15:55 Uhr"
            ]
        );
        assert_eq!(state.weather.unwrap().description(), "leicht bewölkt");
        language::IN_TEST.set(None);
    }

    #[test]
    fn weather_card_shows_the_day() {
        let weather = weather::parse(include_str!("../data/weather-sample.csv"));
        let state = State {
            weather,
            card: WEATHER,
            ..State::default()
        };
        assert_eq!(names(&state)[0], "Today−1° to 4°");
        assert_eq!(names(&state)[1], "Sunrise08:15");
    }
}
