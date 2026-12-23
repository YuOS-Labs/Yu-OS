/**
 * Interface texts in the system language. The English text in the code is the
 * key and `locales/zh-CN.json` holds its Simplified Chinese. The server knows
 * the system language and puts it on `<html lang>`.
 */

import { createElement, Fragment, type ReactNode } from "react";

import zhCN from "../locales/zh-CN.json";

type Text = keyof typeof zhCN;

/** The page language, also for dates and numbers: `date.toLocaleString(language)`. */
export const language = globalThis.document?.documentElement.lang === "zh-CN" ? "zh-CN" : "en";

const translations = new Map<string, string>(language === "zh-CN" ? Object.entries(zhCN) : []);

/** A state or fixed note sent by the OS; a text without a translation is shown as received. */
export function received(text: string): string {
  return translations.get(text) ?? text;
}

export function t(text: Text, values: Record<string, string | number> = {}): string {
  return received(text).replace(/\{(\w+)\}/g, (_, name) => String(values[name]));
}

/** `t` for a sentence that contains elements, such as a link or a `<time>`. */
export function rich(text: Text, values: Record<string, ReactNode>): ReactNode {
  const parts = received(text).split(/\{(\w+)\}/);
  return createElement(Fragment, null, ...parts.map((part, index) => (index % 2 ? values[part] : part)));
}
