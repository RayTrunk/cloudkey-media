//! Channel lists and playback for the cloudkey-media TV interface.

pub mod catalog;
pub mod config;
pub mod console;
pub mod fetch;
#[cfg(feature = "ui")]
pub mod home;
pub mod language;
pub mod m3u;
#[cfg(feature = "ui")]
pub mod news;
pub mod player;
pub mod remote;
pub mod screen;
#[cfg(feature = "ui")]
pub mod setup;
pub mod sky;
pub mod volume;
pub mod weather;
pub mod youtube;
