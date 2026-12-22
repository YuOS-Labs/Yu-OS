import DOMPurify from "dompurify";
import { marked, type Token } from "marked";

const MARKDOWN_TAGS = [
  "a",
  "blockquote",
  "br",
  "code",
  "del",
  "em",
  "h1",
  "h2",
  "h3",
  "h4",
  "h5",
  "h6",
  "hr",
  "img",
  "li",
  "ol",
  "p",
  "pre",
  "strong",
  "table",
  "tbody",
  "td",
  "th",
  "thead",
  "tr",
  "ul",
];

const MARKDOWN_ATTRIBUTES = [
  "align",
  "alt",
  "checked",
  "class",
  "disabled",
  "href",
  "src",
  "start",
  "title",
  "type",
];

const SAFE_URI = /^(?:(?:https?|mailto):|[^a-z]|[a-z+.-]+(?:[^a-z+.\-:]|$))/i;

const SANITIZE_OPTIONS = {
  ALLOWED_ATTR: MARKDOWN_ATTRIBUTES,
  ALLOWED_TAGS: MARKDOWN_TAGS,
  ALLOWED_URI_REGEXP: SAFE_URI,
  ALLOW_ARIA_ATTR: false,
  ALLOW_DATA_ATTR: false,
};

type Sanitizer = Pick<typeof DOMPurify, "sanitize">;

const escapeHtml = (value: string) => value.replace(/&/g, "&amp;").replace(/</g, "&lt;");

// Drawing a remote image tells its server what the reply put in the address,
// with nobody clicking. Show a link instead; the page policy blocks the rest.
function linkRemoteImages(token: Token) {
  const inLink = token.type === "link";
  for (const image of inLink ? token.tokens ?? [] : [token]) {
    if (image.type !== "image" || image.href.startsWith("data:")) continue;
    const text = image.text || escapeHtml(image.href);
    Object.assign(
      image,
      inLink
        ? { type: "text", text }
        : { type: "link", tokens: [{ type: "text", raw: text, text }] },
    );
  }
}

export function renderSafeMarkdown(
  markdown: string,
  sanitizer: Sanitizer = DOMPurify,
): string {
  const renderer = new marked.Renderer();
  renderer.checkbox = ({ checked }) => checked ? "&#9745;" : "&#9744;";
  const html = marked.parse(markdown, {
    async: false,
    renderer,
    walkTokens: linkRemoteImages,
  }) as string;
  return sanitizer.sanitize(html, SANITIZE_OPTIONS);
}
