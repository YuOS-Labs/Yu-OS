import { t } from "./i18n";

export const MAX_IMAGE_ATTACHMENTS = 4;
export const MAX_IMAGE_ATTACHMENT_BYTES = 20 * 1024 * 1024;

const SUPPORTED_IMAGE_TYPES = new Set([
  "image/png",
  "image/jpeg",
  "image/gif",
  "image/webp",
]);

export type PendingImageAttachment = {
  id: string;
  name: string;
  mediaType: string;
  data: string;
  bytes: number;
  dataUrl: string;
};

export async function readImageAttachments(
  files: File[],
  existing: PendingImageAttachment[],
): Promise<PendingImageAttachment[]> {
  if (existing.length + files.length > MAX_IMAGE_ATTACHMENTS) {
    throw new Error(t("Attach at most {count} images.", { count: MAX_IMAGE_ATTACHMENTS }));
  }
  let total = existing.reduce((sum, attachment) => sum + attachment.bytes, 0);
  const attachments: PendingImageAttachment[] = [];
  for (const file of files) {
    if (!SUPPORTED_IMAGE_TYPES.has(file.type)) {
      throw new Error(t("{name} has an unsupported image type.", { name: file.name || t("Image") }));
    }
    if (file.size <= 0) {
      throw new Error(t("{name} is empty.", { name: file.name || t("Image") }));
    }
    total += file.size;
    if (total > MAX_IMAGE_ATTACHMENT_BYTES) {
      throw new Error(
        t("Attached images may total at most {size}.", { size: formatAttachmentBytes(MAX_IMAGE_ATTACHMENT_BYTES) }),
      );
    }
    const bytes = new Uint8Array(await file.arrayBuffer());
    const data = bytesToBase64(bytes);
    attachments.push({
      id: `${Date.now()}-${Math.random().toString(36).slice(2, 9)}`,
      name: file.name || "image",
      mediaType: file.type,
      data,
      bytes: file.size,
      dataUrl: `data:${file.type};base64,${data}`,
    });
  }
  return attachments;
}

export function formatAttachmentBytes(bytes: number): string {
  if (bytes < 1_024) return `${bytes} B`;
  if (bytes >= 1_024 * 1_024) return `${(bytes / (1_024 * 1_024)).toFixed(1)} MiB`;
  return `${(bytes / 1_024).toFixed(bytes < 10 * 1_024 ? 1 : 0)} KiB`;
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  const chunk = 0x8000;
  for (let offset = 0; offset < bytes.length; offset += chunk) {
    binary += String.fromCharCode(...bytes.subarray(offset, offset + chunk));
  }
  return btoa(binary);
}
