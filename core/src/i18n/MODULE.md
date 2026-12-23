# Internationalization Module

## Purpose

`i18n/` holds the English and Simplified Chinese of the text the core shows to
people, and decides which of the two is in effect.

## Responsibilities

- Know the two supported languages. Any other system language shows English.
- Take the language from the user's session (`init_locale_from_env`) in programs
  that draw UI as the user, and from `/etc/locale.conf`
  (`follow_system_language`) in services that outlive a language change:
  `yuosd`, Agent Web and the phone connector.
- Report the system language (`system_language`); `yuos-display-control` reads it
  for every OS component.
- Provide the text types. The strings themselves live next to the data they
  describe; there is no message catalog.

## Key Files

| Path | Role |
| --- | --- |
| `locale.rs` | Supported languages, the current one, and `tr` for text used once |
| `string.rs` | `LocalizedStr`, fixed text in both languages |
| `text.rs` | `LocalizedText`, manifest text loaded at run time |

## Rules

- `.current()` and `tr` are only for text shown to a person in a GUI.
- Text for the language model, logs, audit records, command-line output, wire
  values, database keys, digests and dedupe keys uses `.en()` / `.en_str()`.
- No permission decision, displayed revision or comparison depends on the
  language, so a language change cannot alter or invalidate one.
- A stored record keeps the language in effect when it was written.
- The `yu` command line and the terminal Agent stay English.

## Tests

```bash
cargo test -p yu i18n:: -- --test-threads=1
```
