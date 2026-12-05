//! Drag-and-drop and arbitrary file/folder attachment support for Yu Agent UI.

use std::borrow::Cow;
use std::error::Error;
use std::path::{Path, PathBuf};

use cosmic::iced::clipboard::mime::AllowedMimeTypes;
use tokio::io::AsyncReadExt;
use url::Url;

use crate::bridge::{ChatAttachment, MAX_CHAT_ATTACHMENT_BYTES};

pub(crate) const CHAT_DND_ID: u64 = 0x7975_6167_656e_7401;
const MAX_ATTACHED_PATHS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachedPath {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone)]
pub enum ChatDrop {
    Paths(Vec<PathBuf>),
    Image { name: String, bytes: Vec<u8> },
    Text(String),
}

impl AllowedMimeTypes for ChatDrop {
    fn allowed() -> Cow<'static, [String]> {
        Cow::from(vec![
            "text/uri-list".to_string(),
            "x-special/gnome-copied-files".to_string(),
            "image/png".to_string(),
            "image/jpeg".to_string(),
            "image/webp".to_string(),
            "image/gif".to_string(),
            "text/plain;charset=utf-8".to_string(),
            "text/plain".to_string(),
            "UTF8_STRING".to_string(),
        ])
    }
}

fn parse_uri_lines<'a>(lines: impl Iterator<Item = &'a str>) -> (Vec<PathBuf>, Vec<String>) {
    let mut paths = Vec::new();
    let mut urls = Vec::new();
    for raw in lines {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Ok(url) = Url::parse(line) {
            if url.scheme() == "file" {
                if let Ok(path) = url.to_file_path() {
                    paths.push(path);
                }
            } else {
                urls.push(line.to_string());
            }
        } else if Path::new(line).exists() {
            paths.push(PathBuf::from(line));
        }
    }
    (paths, urls)
}

impl TryFrom<(Vec<u8>, String)> for ChatDrop {
    type Error = Box<dyn Error>;

    fn try_from(value: (Vec<u8>, String)) -> Result<Self, Self::Error> {
        let (data, mime) = value;
        match mime.as_str() {
            "text/uri-list" => {
                let text = std::str::from_utf8(&data)?;
                let (paths, urls) = parse_uri_lines(text.lines());
                if !paths.is_empty() {
                    Ok(Self::Paths(paths))
                } else if !urls.is_empty() {
                    Ok(Self::Text(urls.join("\n")))
                } else {
                    Err("no valid URIs in drop payload".into())
                }
            }
            "x-special/gnome-copied-files" => {
                let text = std::str::from_utf8(&data)?;
                let mut lines = text.lines();
                let first = lines.next().unwrap_or("").trim();
                let (paths, urls) = if matches!(first, "copy" | "cut") {
                    parse_uri_lines(lines)
                } else {
                    parse_uri_lines(text.lines())
                };
                if !paths.is_empty() {
                    Ok(Self::Paths(paths))
                } else if !urls.is_empty() {
                    Ok(Self::Text(urls.join("\n")))
                } else {
                    Err("no valid paths in gnome-copied-files payload".into())
                }
            }
            "image/png" | "image/jpeg" | "image/webp" | "image/gif" => {
                if data.is_empty() {
                    return Err("empty dropped image".into());
                }
                let ext = match mime.as_str() {
                    "image/jpeg" => "jpg",
                    "image/webp" => "webp",
                    "image/gif" => "gif",
                    _ => "png",
                };
                let stamp = crate::session::now_ms();
                Ok(Self::Image {
                    name: format!("dropped-{stamp}.{ext}"),
                    bytes: data,
                })
            }
            "text/plain;charset=utf-8" | "text/plain" | "UTF8_STRING" => {
                let text = std::str::from_utf8(&data)?.trim().to_string();
                if text.is_empty() {
                    return Err("empty dropped text".into());
                }
                let non_empty: Vec<&str> = text
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect();
                let (paths, _) = parse_uri_lines(non_empty.iter().copied());
                if !paths.is_empty() && paths.len() == non_empty.len() {
                    Ok(Self::Paths(paths))
                } else {
                    Ok(Self::Text(text))
                }
            }
            other => Err(format!("unsupported drop mime type: {other}").into()),
        }
    }
}

pub(crate) async fn load_dropped_paths(
    paths: Vec<PathBuf>,
) -> (Vec<ChatAttachment>, Vec<AttachedPath>, Vec<String>) {
    let mut images = Vec::new();
    let mut attached = Vec::new();
    let mut errors = Vec::new();

    for path in paths.into_iter().take(MAX_ATTACHED_PATHS) {
        let meta = match tokio::fs::metadata(&path).await {
            Ok(meta) => meta,
            Err(err) => {
                errors.push(format!("{}: {err}", path.display()));
                continue;
            }
        };
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| path.display().to_string());

        if meta.is_dir() {
            attached.push(AttachedPath {
                path,
                name,
                is_dir: true,
            });
            continue;
        }

        if meta.is_file() && meta.len() > 0 && meta.len() <= MAX_CHAT_ATTACHMENT_BYTES as u64 {
            if let Ok(file) = tokio::fs::File::open(&path).await {
                let mut bytes = Vec::new();
                if file
                    .take(MAX_CHAT_ATTACHMENT_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
                    .await
                    .is_ok()
                    && let Ok(image) = ChatAttachment::from_bytes(name.clone(), &bytes)
                {
                    images.push(image);
                    continue;
                }
            }
        }

        attached.push(AttachedPath {
            path,
            name,
            is_dir: false,
        });
    }

    (images, attached, errors)
}

pub(crate) fn format_prompt_with_paths(prompt: String, paths: &[AttachedPath]) -> String {
    if paths.is_empty() {
        return prompt;
    }
    let lines: Vec<String> = paths
        .iter()
        .map(|item| {
            let display = item.path.display().to_string();
            if item.is_dir && !display.ends_with('/') {
                format!("{display}/")
            } else {
                display
            }
        })
        .collect();
    let block = lines.join("\n");
    if prompt.is_empty() {
        format!("Please inspect:\n{block}")
    } else {
        format!("{prompt}\n\n{block}")
    }
}
