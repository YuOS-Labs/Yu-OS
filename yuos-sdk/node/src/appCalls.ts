// Controlled App→App calls through the Yu OS App Gateway.

import { DEFAULT_TIMEOUT_MS, yuCallJson } from "./transport";

export const MAX_REQUEST_BYTES = 256 * 1024;

export interface AppCallOptions {
  assertions?: Record<string, string>;
  timeoutMs?: number;
  binary?: string;
}

export function call(
  appId: string,
  tool: string,
  argumentsObj: Record<string, unknown> = {},
  options: AppCallOptions = {},
): Record<string, unknown> {
  const payload: Record<string, unknown> = {
    app_id: appId,
    tool,
    arguments: argumentsObj,
  };
  if (options.assertions && Object.keys(options.assertions).length > 0) {
    payload.assertions = options.assertions;
  }
  const encoded = JSON.stringify(payload);
  if (Buffer.byteLength(encoded, "utf8") > MAX_REQUEST_BYTES) {
    throw new Error("App call request exceeds 256 KiB");
  }
  return yuCallJson(
    "yu __app_call",
    ["__app_call"],
    options.timeoutMs ?? 120_000,
    encoded,
    options.binary,
  ) as Record<string, unknown>;
}
