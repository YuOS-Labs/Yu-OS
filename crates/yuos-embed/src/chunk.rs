//! Text chunker whose cuts survive edits.
//!
//! Splits a document's plain text into chunks of whole lines, up to
//! `chunk_chars` long. We chunk on Unicode codepoint boundaries rather
//! than raw byte offsets so we don't slice multibyte characters.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// A document chunk waiting to be embedded.
///
/// We chunk before embedding because:
/// 1. Most embedding models have a 512–8K-token context cap.
/// 2. Fine-grained chunks let us return precise snippets in search hits
///    instead of just "this 80-page PDF is relevant".
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chunk {
    /// Absolute path to the source file.
    pub path: String,
    /// 0-based ordinal within the file. Two chunks with the same `(path,
    /// chunk_id)` represent the same logical span across reindex cycles.
    pub chunk_id: u32,
    /// Plain UTF-8 text of this chunk, after extraction.
    pub text: String,
}

/// Produce the chunks of one document.
///
/// The line itself decides whether a chunk ends after it, not its position. An
/// edit therefore changes the chunks around it and leaves the others as they
/// were, so their vectors stay valid. A line longer than `chunk_chars` is cut
/// into windows that overlap by `overlap_chars`.
///
/// Returns an empty Vec for empty or whitespace-only input.
pub fn chunks_for(
    path: &str,
    text: &str,
    chunk_chars: usize,
    overlap_chars: usize,
) -> Vec<Chunk> {
    let chunk_chars = chunk_chars.max(64);
    let overlap_chars = overlap_chars.min(chunk_chars / 2);

    let mut parts = Vec::new();
    let mut part = String::new();
    let mut length = 0;
    for line in text.split_inclusive('\n') {
        let line_length = line.chars().count();
        if length + line_length > chunk_chars {
            parts.push(std::mem::take(&mut part));
            length = 0;
        }
        if line_length > chunk_chars {
            parts.extend(windows(line, chunk_chars, overlap_chars));
            continue;
        }
        part.push_str(line);
        length += line_length;
        if length >= chunk_chars / 4 && ends_chunk(line, line_length, chunk_chars) {
            parts.push(std::mem::take(&mut part));
            length = 0;
        }
    }
    parts.push(part);
    parts
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .zip(0..)
        .map(|(text, chunk_id)| Chunk {
            path: path.to_string(),
            chunk_id,
            text,
        })
        .collect()
}

/// True for one in `chunk_chars` characters on average, whatever the length of
/// the lines.
fn ends_chunk(line: &str, line_length: usize, chunk_chars: usize) -> bool {
    let hash = Sha256::digest(line.as_bytes());
    usize::from(u16::from_be_bytes([hash[0], hash[1]])) * chunk_chars < line_length << 16
}

fn windows(line: &str, chunk_chars: usize, overlap_chars: usize) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    loop {
        let end = (start + chunk_chars).min(chars.len());
        out.push(chars[start..end].iter().collect());
        if end == chars.len() {
            return out;
        }
        start += chunk_chars - overlap_chars;
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/chunk.rs"
    ));
}
