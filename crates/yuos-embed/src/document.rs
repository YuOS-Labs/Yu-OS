//! Text of the personal files that the file index and Workspace reads support:
//! UTF-8 text, Word documents and PDFs with a text layer.
//!
//! PDFs often come from the internet and their parser is written in C++, so
//! `pdftotext` runs in a sandbox without network that sees nothing but `/usr`.

use std::{
    io::{Cursor, Read, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{ensure, Context, Result};
use quick_xml::{escape::resolve_predefined_entity, events::Event, Reader};

use crate::TextExtractor;

const MAX_EXTRACTED_BYTES: u64 = 64 * 1024 * 1024;
const NOBODY: u32 = 65534;

pub fn supports(path: &Path) -> bool {
    // Word and WPS keep a lock file of the same type next to an open document.
    let lock_file = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_none_or(|name| name.starts_with("~$") || name.starts_with(".~"));
    !lock_file
        && (TextExtractor::supports(path) || matches!(extension(path).as_str(), "docx" | "pdf"))
}

/// The text of a file that was read into memory, or `None` if a text file is
/// not UTF-8.
pub fn text(path: &Path, bytes: Vec<u8>) -> Result<Option<String>> {
    match extension(path).as_str() {
        "docx" => docx(&bytes).map(Some),
        "pdf" => pdf(&bytes).map(Some),
        _ => Ok(String::from_utf8(bytes).ok()),
    }
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn pdf(bytes: &[u8]) -> Result<String> {
    let mut command = Command::new("/usr/bin/timeout");
    command
        .args(["--signal=KILL", "60", "/usr/bin/bwrap"])
        .args(["--unshare-all", "--die-with-parent", "--new-session"])
        .args(["--ro-bind", "/usr", "/usr"])
        .args(["--symlink", "usr/lib", "/lib"])
        .args(["--symlink", "usr/lib64", "/lib64"])
        .args(["/usr/bin/prlimit", "--as=2147483648"])
        .args(["/usr/bin/pdftotext", "-q", "-nopgbrk", "-enc", "UTF-8", "-", "-"])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if unsafe { libc::geteuid() } == 0 {
        command.uid(NOBODY).gid(NOBODY);
    }
    let mut child = command.spawn().context("start pdftotext")?;
    let mut input = child.stdin.take().context("pdftotext has no input")?;
    let output = child.stdout.take().context("pdftotext has no output")?;
    let mut text = Vec::new();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let _ = input.write_all(bytes);
        });
        output.take(MAX_EXTRACTED_BYTES + 1).read_to_end(&mut text)
    })?;
    let status = child.wait()?;
    ensure!(
        text.len() as u64 <= MAX_EXTRACTED_BYTES,
        "PDF text exceeds its size limit"
    );
    ensure!(status.success(), "pdftotext cannot read the PDF: {status}");
    Ok(String::from_utf8(text)?)
}

fn docx(bytes: &[u8]) -> Result<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
    // Word for the web names it document2.xml.
    let name = archive
        .file_names()
        .find(|name| name.starts_with("word/document") && name.ends_with(".xml"))
        .context("Word file has no document")?
        .to_string();
    let mut xml = String::new();
    archive
        .by_name(&name)?
        .take(MAX_EXTRACTED_BYTES + 1)
        .read_to_string(&mut xml)?;
    ensure!(
        xml.len() as u64 <= MAX_EXTRACTED_BYTES,
        "Word document exceeds its size limit"
    );

    let mut reader = Reader::from_str(&xml);
    let mut text = String::new();
    let (mut in_run, mut in_text, mut cells) = (false, false, 0usize);
    loop {
        match reader.read_event()? {
            Event::Eof => return Ok(text),
            Event::Start(element) => match element.local_name().as_ref() {
                // A second copy of a text box, for old versions of Word.
                b"Fallback" => {
                    let end = element.to_end().into_owned();
                    reader.read_to_end(end.name())?;
                }
                b"r" => in_run = true,
                b"t" => in_text = true,
                b"tc" => cells += 1,
                _ => {}
            },
            Event::End(element) => match element.local_name().as_ref() {
                b"r" => in_run = false,
                b"t" => in_text = false,
                b"p" => text.push(if cells > 0 { ' ' } else { '\n' }),
                b"tc" => {
                    cells -= 1;
                    text.push('\t');
                }
                b"tr" => text.push('\n'),
                _ => {}
            },
            Event::Empty(element) if in_run => match element.local_name().as_ref() {
                b"tab" => text.push('\t'),
                b"br" | b"cr" => text.push('\n'),
                _ => {}
            },
            Event::Text(part) if in_text => text.push_str(&part.decode()?),
            Event::GeneralRef(entity) if in_text => {
                if let Some(character) = entity.resolve_char_ref()? {
                    text.push(character);
                } else if let Some(value) = resolve_predefined_entity(&entity.decode()?) {
                    text.push_str(value);
                }
            }
            _ => {}
        }
    }
}
