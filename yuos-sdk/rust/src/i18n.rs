//! The App's language and its translated text.
//!
//! As on macOS, the system decides the language and the App ships its
//! translations. Put them in `locales/<language>.json` beside `app.json`; each
//! file maps the English text written in the code to that language:
//!
//! ```json
//! { "Save": "保存", "{count} files selected": "已选择 {count} 个文件" }
//! ```
//!
//! ```no_run
//! use yuos_sdk::i18n::localized;
//!
//! let button = localized("Save");
//! let status = localized!("{count} files selected", count = 3);
//! ```
//!
//! Text without a translation stays in English. A change of the system
//! language applies the next time the App starts.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub use crate::localized;

struct Catalog {
    language: String,
    messages: HashMap<String, String>,
}

impl Catalog {
    fn load(directory: &Path, preferred: &[String]) -> Self {
        let mut available: Vec<String> = std::fs::read_dir(directory)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| Some(entry.file_name().to_str()?.strip_suffix(".json")?.into()))
            .chain(["en".to_string()])
            .collect();
        available.sort();
        let language = choose(&available, preferred);
        let path = directory.join(format!("{language}.json"));
        let messages = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display())),
            Err(_) => HashMap::new(),
        };
        Self { language, messages }
    }
}

fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let manifest = std::env::var_os("YUOS_APP_MANIFEST").map_or("app.json".into(), PathBuf::from);
        Catalog::load(&manifest.with_file_name("locales"), &preferred_languages())
    })
}

fn choose(available: &[String], preferred: &[String]) -> String {
    let base = |tag: &str| tag.split('-').next().unwrap_or_default().to_ascii_lowercase();
    preferred
        .iter()
        .find_map(|wanted| {
            available
                .iter()
                .find(|have| have.eq_ignore_ascii_case(wanted))
                .or_else(|| available.iter().find(|have| base(have) == base(wanted)))
        })
        .cloned()
        .unwrap_or_else(|| "en".into())
}

/// The user's languages as BCP 47 tags such as `zh-CN`, most wanted first.
///
/// Use this to pick a language when the App keeps its translations in another
/// format, such as Fluent.
pub fn preferred_languages() -> Vec<String> {
    ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .unwrap_or_default()
        .split(':')
        .filter_map(|tag| tag.split(['.', '@']).next())
        .filter(|tag| !matches!(*tag, "" | "C" | "POSIX"))
        .map(|tag| tag.replace('_', "-"))
        .collect()
}

/// The language the App is shown in: the first of the user's languages the App
/// has a translation for, otherwise `en`.
pub fn language() -> &'static str {
    &catalog().language
}

/// `text` in the App's [`language`]. The macro of the same name also fills
/// `{name}` placeholders: `localized!("{count} files", count = n)`.
pub fn localized(text: &str) -> &str {
    catalog().messages.get(text).map_or(text, String::as_str)
}

#[doc(hidden)]
pub fn fill(text: &str, values: &[(&str, String)]) -> String {
    let mut filled = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        filled.push_str(before);
        let value = after.split_once('}').and_then(|(name, tail)| {
            let (_, value) = values.iter().find(|(key, _)| *key == name)?;
            Some((value, tail))
        });
        rest = match value {
            Some((value, tail)) => {
                filled.push_str(value);
                tail
            }
            None => {
                filled.push('{');
                after
            }
        };
    }
    filled + rest
}

/// [`i18n::localized`](crate::i18n::localized) with its `{name}` placeholders
/// filled in.
#[macro_export]
macro_rules! localized {
    ($text:expr $(, $name:ident = $value:expr)* $(,)?) => {
        $crate::i18n::fill(
            $crate::i18n::localized($text),
            &[$((stringify!($name), ($value).to_string())),*],
        )
    };
}
