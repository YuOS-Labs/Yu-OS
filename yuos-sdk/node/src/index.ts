// @yuos/sdk — public App, AI, tool, and GUI SDK for Yu OS, Node edition.
//
// This package is the AI-facing surface a third-party Linux developer
// uses when their Node app touches the kernel's AI features or runs as
// a desktop GUI. Transport calls are thin clients over wire protocol v1: each
// shells out to the `yu` binary, which enforces capabilities, budget,
// safety, and audit. See ../README.md and ../wire/v1/README.md.
//
// Capability gating helpers used by yuos's own bundled apps are
// deliberately NOT here — they live in the internal yuos-runtime tree.

export * as ai from "./ai";
export { chat, embed, tts, stt, imagegen, decide } from "./ai";
export * as app from "./app";
export * as appCalls from "./appCalls";
export * as calendar from "./calendar";
export * as tools from "./tools";
export * as gui from "./gui";
export * as i18n from "./i18n";
export { localized } from "./i18n";
export * as manifest from "./manifest";
export * as mcp from "./mcp";
export * as objects from "./objects";
export * as workspaces from "./workspaces";
export * as transport from "./transport";
export * from "./generated";

/** Wire protocol version this SDK targets. */
export const WIRE_VERSION = 1 as const;
