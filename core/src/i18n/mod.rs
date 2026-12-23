//! System text in English and Simplified Chinese.
//!
//! Yu OS supports exactly these two languages, the way macOS does it: text
//! follows the system language, and nothing has its own language setting.
//!
//! 1. **The program decides once at start which language it uses.** A program
//!    that draws UI as the user calls [`init_locale_from_env`]; a service that
//!    outlives a change of the language, such as `yuosd`, calls
//!    [`follow_system_language`]. Every other program, such as the `yu`
//!    command line and the terminal Agent, stays English.
//!
//! 2. **Only text shown to a person is translated.** Text for the language
//!    model, logs, audit records, command-line output, wire values, digests
//!    and dedupe keys uses [`LocalizedStr::en`] or [`LocalizedText::en_str`].
//!    No decision may depend on the display language.
//!
//! 3. **Strings live with the thing they describe.** There is no message
//!    catalog: each subsystem writes both texts next to the data they label.
//!
//! 4. **Three forms:**
//!     - [`LocalizedStr`] is `&'static str`-backed, for labels and other
//!       fixed text.
//!     - [`tr`] picks one of two texts, for a sentence with values or one
//!       that is used only once.
//!     - [`LocalizedText`] is owned and deserialized, for manifest text.
//!
//! ```ignore
//! use crate::i18n::{tr, LocalizedStr};
//!
//! static GREETING: LocalizedStr = LocalizedStr::new("Hello").zh("你好");
//!
//! fn greet(name: &str) -> String {
//!     tr(format!("Hello, {name}"), format!("你好，{name}"))
//! }
//! ```

pub mod locale;
pub mod string;
pub mod text;

pub use locale::{
    current_locale, follow_system_language, init_locale_from_env, set_locale, system_language, tr,
    Locale,
};
pub use string::{translate, LocalizedStr};
pub use text::LocalizedText;
