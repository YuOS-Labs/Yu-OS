//! A compile-time, locale-aware string.
//!
//! [`LocalizedStr`] is the primitive for fixed text that is displayed to a
//! human. It always carries the English text (`Locale::DEFAULT`) and usually
//! its Simplified Chinese translation.
//!
//! ```ignore
//! use crate::i18n::LocalizedStr;
//!
//! pub const FS_READ_LABEL: LocalizedStr =
//!     LocalizedStr::new("View your files").zh("查看你的文件");
//!
//! let text = FS_READ_LABEL.current(); // honours the global current_locale()
//! ```
//!
//! The struct is `const`-constructible so every cap, role, error kind,
//! etc. can declare its translations as a `static` and pay zero
//! per-call cost.

use super::locale::{current_locale, Locale};

#[derive(Copy, Clone, Debug)]
pub struct LocalizedStr {
    /// English text. Always present: it is shown when a translation is
    /// missing, and it is the stable text for logs and the model.
    en: &'static str,
    zh: Option<&'static str>,
}

impl LocalizedStr {
    /// Build a `LocalizedStr` with only the English text. Add the
    /// translation with [`zh`](Self::zh).
    pub const fn new(en: &'static str) -> Self {
        Self { en, zh: None }
    }

    /// Add the Simplified Chinese translation.
    pub const fn zh(self, zh: &'static str) -> Self {
        Self {
            en: self.en,
            zh: Some(zh),
        }
    }

    /// Translation for `locale`, falling back to English.
    pub fn get(&self, locale: Locale) -> &'static str {
        match locale {
            Locale::En => self.en,
            Locale::ZhCn => self.zh.unwrap_or(self.en),
        }
    }

    /// Translation for the process-wide
    /// [`current_locale`](super::locale::current_locale). Only for text that
    /// is shown to a person in a GUI; everything else uses [`en`](Self::en).
    pub fn current(&self) -> &'static str {
        self.get(current_locale())
    }

    /// Always return the English string regardless of the current
    /// locale. For the language model, command-line output, log lines,
    /// audit records and digests, which must not change when the user
    /// switches languages.
    pub fn en(&self) -> &'static str {
        self.en
    }
}

/// The translation of `text` when it is the English of one of `known`,
/// otherwise `text` itself. For a message that travels in English because it
/// is also compared, logged or read by the model.
pub fn translate<'a>(text: &'a str, known: &[LocalizedStr], locale: Locale) -> &'a str {
    known
        .iter()
        .find(|known| known.en == text)
        .map_or(text, |known| known.get(locale))
}

impl std::fmt::Display for LocalizedStr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.current())
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/i18n/string.rs"
    ));
}
