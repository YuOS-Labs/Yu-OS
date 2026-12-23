// The App's language and its translated text.
//
// As on macOS, the system decides the language and the App ships its
// translations. Put them in `locales/<language>.json` beside `app.json`; each
// file maps the English text written in the code to that language:
//
//   { "Save": "保存", "{count} files selected": "已选择 {count} 个文件" }
//
//   localized("Save");
//   localized("{count} files selected", { count: 3 });
//
// Text without a translation stays in English. A change of the system language
// applies the next time the App starts.

import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";

interface Catalog {
  readonly language: string;
  readonly messages: ReadonlyMap<string, string>;
}

let loaded: Catalog | undefined;

function catalog(): Catalog {
  if (loaded) return loaded;
  const directory = join(dirname(process.env.YUOS_APP_MANIFEST || "app.json"), "locales");
  const files = existsSync(directory) ? readdirSync(directory) : [];
  const available = ["en", ...files.filter((file) => file.endsWith(".json")).map((file) => file.slice(0, -5))].sort();
  const base = (tag: string) => tag.toLowerCase().split("-")[0];
  const language = preferredLanguages()
    .map((wanted) => available.find((tag) => tag.toLowerCase() === wanted.toLowerCase())
      ?? available.find((tag) => base(tag) === base(wanted)))
    .find((tag) => tag !== undefined) ?? "en";
  const file = join(directory, `${language}.json`);
  const messages: Record<string, string> = existsSync(file) ? JSON.parse(readFileSync(file, "utf8")) : {};
  loaded = { language, messages: new Map(Object.entries(messages)) };
  return loaded;
}

/** The user's languages as BCP 47 tags such as `zh-CN`, most wanted first. */
export function preferredLanguages(): string[] {
  const { LANGUAGE, LC_ALL, LC_MESSAGES, LANG } = process.env;
  return (LANGUAGE || LC_ALL || LC_MESSAGES || LANG || "")
    .split(":")
    .map((tag) => tag.split(/[.@]/)[0].replace(/_/g, "-"))
    .filter((tag) => !["", "C", "POSIX"].includes(tag));
}

/**
 * The language the App is shown in: the first of the user's languages the App
 * has a translation for, otherwise `en`.
 */
export function language(): string {
  return catalog().language;
}

/** `text` in the App's language, with its `{name}` placeholders filled in. */
export function localized(text: string, values: Readonly<Record<string, unknown>> = {}): string {
  return (catalog().messages.get(text) ?? text)
    .replace(/\{(\w+)\}/g, (placeholder, name) => (name in values ? String(values[name]) : placeholder));
}
