//! Saves pictures of the home screen: `cargo run --example snapshot -- DIRECTORY [de]`

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cloudkey_media::home::{Home, Now, Panel, State, render};
use cloudkey_media::language::{self, Language, tr};
use cloudkey_media::news::Article;
use cloudkey_media::remote::Learner;
use cloudkey_media::volume::Output;
use cloudkey_media::{catalog, weather};
use slint::{ComponentHandle, PhysicalSize, Timer, TimerMode};

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).expect("directory missing"));
    let code = std::env::args().nth(2).unwrap_or("en".into());
    language::choose(Some(Language::from_code(&code).expect("unknown language")));
    let home = Home::new().unwrap();
    home.window().set_size(PhysicalSize::new(1920, 1080));

    let sample = include_str!("../data/weather-sample.csv");
    let scene = |card: usize, hour: u32, with_weather: bool| {
        let mut state = State {
            radio: catalog::radio(),
            place: if with_weather { "Berlin" } else { "" }.into(),
            weather: weather::parse(sample).filter(|_| with_weather),
            last_tv: "3sat.de".into(),
            playing: Some("swr1bw".into()),
            card,
            ..State::default()
        };
        state.set_tv(catalog::tv("", &[]));
        let now = Now {
            date: "2026-12-23".into(),
            day: tr("Mittwoch, 23. Dezember", "Wednesday, 23 December").into(),
            hour,
            minute: 5,
        };
        (state, now)
    };
    let with = |panel: Panel, gear: bool| {
        let (state, now) = scene(0, 16, true);
        let state = State {
            panel,
            gear,
            ..state
        };
        (state, now)
    };
    let news = |panel: Panel| {
        let (state, now) = scene(3, 16, true);
        let article = |title: &str, text: &str, video: Option<&str>| Article {
            title: title.into(),
            text: text.into(),
            time: "15:16".into(),
            video: video.map(Into::into),
        };
        let mut state = State { panel, ..state };
        state.news = vec![
            article(
                tr("tagesschau in 100 Sekunden", "Example: a short video"),
                "",
                Some("https://a.example/"),
            ),
            article(
                tr(
                    "Beispiel: Eine längere Überschrift, die über zwei Zeilen der Meldung geht",
                    "Example: a longer headline that takes two lines of the article",
                ),
                tr(
                    "Hier steht der Kurztext einer Meldung. Er ist meist zwei oder drei Sätze lang und \
                     fasst zusammen, was passiert ist. Mehr liefert die Quelle nicht, deshalb passt \
                     alles auf eine Seite, ohne dass man blättern muss.",
                    "This is the summary of an article, usually two or three sentences on what has \
                     happened. The source has no more than that, so everything fits on one page.",
                ),
                None,
            ),
            article(tr("Zweite Schlagzeile", "Second headline"), "", None),
        ];
        state.move_row(1);
        (state, now)
    };
    let overview = |card: usize, group: usize, row: usize| {
        let (mut state, now) = scene(card, 16, true);
        for (index, channel) in state.radio.iter_mut().enumerate().skip(9) {
            channel.group = format!("{} {}", tr("Rubrik", "Group"), index % 3);
        }
        state.panel = Panel::Overview(group, row);
        (state, now)
    };
    let scenes = [
        ("overview-tv", overview(0, 0, 1)),
        ("overview-radio", overview(2, 0, 4)),
        ("news", {
            let (mut state, now) = news(Panel::Closed);
            state.move_row(1);
            (state, now)
        }),
        ("article", {
            let (mut state, now) = news(Panel::Closed);
            state.panel = Panel::News;
            (state, now)
        }),
        ("gear", with(Panel::Closed, true)),
        (
            "setup",
            with(
                Panel::Setup("http://192.168.0.20:8080/abc234".into(), None),
                true,
            ),
        ),
        ("settings", with(Panel::Settings(0), true)),
        ("settings-sound", {
            let (mut state, now) = with(Panel::Settings(1), true);
            state.sound = Some(Output::Both);
            (state, now)
        }),
        ("sound", {
            let (mut state, now) = with(Panel::Sound(2), true);
            state.sound = Some(Output::Both);
            (state, now)
        }),
        (
            "learning",
            with(Panel::Learning(Learner::new(Instant::now()), None), true),
        ),
        ("tv", scene(0, 16, true)),
        ("radio", scene(2, 21, true)),
        ("weather", scene(4, 12, true)),
        ("youtube-no-weather", scene(1, 12, false)),
    ];

    let mut step = 0;
    let timer = Timer::default();
    let weak = home.as_weak();
    // Every other step saves the scene drawn before, after its animations have ended.
    timer.start(TimerMode::Repeated, Duration::from_millis(400), move || {
        let home = weak.unwrap();
        let Some((name, (state, now))) = scenes.get(step / 2) else {
            slint::quit_event_loop().unwrap();
            return;
        };
        if step % 2 == 0 {
            render(&home, state, now);
        } else {
            let picture = home.window().take_snapshot().unwrap();
            let file = dir.join(format!("{name}.png"));
            let (width, height) = (picture.width(), picture.height());
            let format = image::ColorType::Rgba8;
            image::save_buffer(&file, picture.as_bytes(), width, height, format).unwrap();
            println!("{} {width}x{height}", file.display());
        }
        step += 1;
    });
    home.run().unwrap();
}
