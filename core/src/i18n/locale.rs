//! The languages Yu OS renders text in, and the one in effect.
//!
//! As on macOS, text follows the system language. The enum is intentionally
//! closed: Yu OS supports exactly these languages, and any other system
//! language shows English.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::sync::RwLock;

/// Languages Yu OS knows how to render UI strings in.
#[derive(Copy, Clone, Eq, PartialEq, Debug, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Locale {
    /// English (the canonical fallback).
    En,
    /// Simplified Chinese.
    #[serde(rename = "zh-CN")]
    ZhCn,
}

impl Locale {
    /// Used when no supported language is set and when a text has no
    /// translation for the active locale.
    pub const DEFAULT: Locale = Locale::En;

    /// BCP 47 code, also the key of this language in App manifests.
    pub fn code(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::ZhCn => "zh-CN",
        }
    }

    /// The supported language of a BCP 47 or POSIX tag (`en`, `en-US`,
    /// `zh_CN.UTF-8`, …). `None` for every other language and for `C` and
    /// `POSIX`, which name no language.
    pub fn parse(tag: &str) -> Option<Self> {
        let language = tag.trim().split(['-', '_', '.', '@']).next()?;
        if language.eq_ignore_ascii_case("en") {
            Some(Locale::En)
        } else if language.eq_ignore_ascii_case("zh") {
            Some(Locale::ZhCn)
        } else {
            None
        }
    }

    /// The one of two translations that is in this language.
    pub fn pick<T>(self, en: T, zh: T) -> T {
        match self {
            Locale::En => en,
            Locale::ZhCn => zh,
        }
    }
}

impl Default for Locale {
    fn default() -> Self {
        Self::DEFAULT
    }
}

// ---------------------------------------------------------------------------
// Global current-locale cell
// ---------------------------------------------------------------------------

static FOLLOW_SYSTEM: AtomicBool = AtomicBool::new(false);

fn cell() -> &'static RwLock<Locale> {
    static CELL: OnceLock<RwLock<Locale>> = OnceLock::new();
    CELL.get_or_init(|| RwLock::new(Locale::DEFAULT))
}

/// The language of text that this process shows to a person.
///
/// English unless the program chose [`init_locale_from_env`] or
/// [`follow_system_language`] at start.
pub fn current_locale() -> Locale {
    if FOLLOW_SYSTEM.load(Ordering::Relaxed) {
        return system_language()
            .and_then(|tag| Locale::parse(&tag))
            .unwrap_or_default();
    }
    cell().read().map(|g| *g).unwrap_or(Locale::DEFAULT)
}

/// Override the global locale. Normally called once at start by
/// [`init_locale_from_env`]; tests may also use it.
pub fn set_locale(loc: Locale) {
    if let Ok(mut g) = cell().write() {
        *g = loc;
    }
}

/// Use the language of the user's session. A program that draws UI as the
/// user calls this once at start. The `yu` command line and the terminal
/// Agent do not: they stay English.
///
/// The language comes from the first nonempty one of `LANGUAGE` (a colon
/// separated list, most wanted first), `LC_ALL`, `LC_MESSAGES` and `LANG`.
pub fn init_locale_from_env() -> Locale {
    let locale = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .and_then(|value| value.split(':').find_map(Locale::parse))
        .unwrap_or_default();
    set_locale(locale);
    locale
}

/// Use the system language as it is each time text is produced. A service that
/// outlives a change of the language calls this at start: `yuosd`, Agent Web
/// and the phone connector.
pub fn follow_system_language() {
    FOLLOW_SYSTEM.store(true, Ordering::Relaxed);
}

/// The system language chosen in Settings, such as `zh_CN.UTF-8`: `LANG` in
/// `/etc/locale.conf`. `None` when the system has none.
pub fn system_language() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        yuos_display_control::locale::system_language()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// The one of two translations that is in the current language, for text that
/// contains values or is used only once.
pub fn tr<T>(en: T, zh: T) -> T {
    current_locale().pick(en, zh)
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/i18n/locale.rs"
    ));
}
