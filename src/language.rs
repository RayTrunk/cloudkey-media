//! German or English texts. Both stand side by side where they are used.

use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Language {
    German,
    English,
}

impl Language {
    /// As in the settings file and in `CLOUDKEY_LANGUAGE`.
    pub fn code(self) -> &'static str {
        match self {
            Self::German => "de",
            Self::English => "en",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        [Self::German, Self::English]
            .into_iter()
            .find(|language| language.code() == code)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::German => "Deutsch",
            Self::English => "English",
        }
    }

    pub fn other(self) -> Self {
        match self {
            Self::German => Self::English,
            Self::English => Self::German,
        }
    }
}

static GERMAN: AtomicBool = AtomicBool::new(false);

/// Chooses the language of all texts from now on, English if none has been set.
pub fn choose(language: Option<Language>) {
    let german = language == Some(Language::German);
    GERMAN.store(german, Ordering::Relaxed);
}

pub fn now() -> Language {
    #[cfg(test)]
    if let Some(language) = IN_TEST.get() {
        return language;
    }
    match GERMAN.load(Ordering::Relaxed) {
        true => Language::German,
        false => Language::English,
    }
}

#[cfg(test)]
thread_local! {
    /// Tests run at the same time and must not change the language of each other.
    pub static IN_TEST: std::cell::Cell<Option<Language>> = const { std::cell::Cell::new(None) };
}

/// The text in the current language.
pub fn tr<Text>(german: Text, english: Text) -> Text {
    match now() {
        Language::German => german,
        Language::English => english,
    }
}

/// Like `format!`, with the pattern in both languages.
#[macro_export]
macro_rules! say {
    ($german:literal, $english:literal $(, $value:expr)* $(,)?) => {
        match $crate::language::now() {
            $crate::language::Language::German => format!($german $(, $value)*),
            $crate::language::Language::English => format!($english $(, $value)*),
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_change_with_the_language() {
        let count = 3;
        IN_TEST.set(Some(Language::German));
        assert_eq!(say!("{count} Tasten", "{count} keys"), "3 Tasten");
        IN_TEST.set(None);
        assert_eq!(say!("{count} Tasten", "{count} keys"), "3 keys");
        assert_eq!(tr("Wetter", "Weather"), "Weather");
    }
}
