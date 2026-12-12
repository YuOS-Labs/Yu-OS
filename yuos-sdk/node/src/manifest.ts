/** Coarse permission validation for Yu OS App manifests. */

export const VALID_PERMISSIONS: ReadonlySet<string> = new Set([
  "network",
  "background",
  "usb",
  "printing",
  "files",
  "camera",
  "microphone",
  "location",
  "bluetooth",
  "contacts",
  "calendar",
  "calendar-invitations",
  "calendar-write",
  "screen",
  "notifications",
  "apps",
  "clipboard",
  "ai",
  "browser",
  "full-disk",
  "accessibility",
  "input-monitoring",
]);

export function validate_permissions(manifest: unknown): void {
  if (typeof manifest !== "object" || manifest === null || Array.isArray(manifest)) {
    throw new Error("App manifest must be a JSON object");
  }
  if (!Object.hasOwnProperty.call(manifest, "permissions")) return;
  const perms = (manifest as Record<string, unknown>).permissions;
  if (!Array.isArray(perms)) throw new Error("App manifest `permissions` must be an array");
  const seen = new Set<string>();
  for (const entry of perms) {
    if (typeof entry !== "string" || !VALID_PERMISSIONS.has(entry)) {
      throw new Error(`unknown or invalid permission \`${String(entry)}\``);
    }
    if (seen.has(entry)) throw new Error(`permission \`${entry}\` is declared twice`);
    seen.add(entry);
  }
}
