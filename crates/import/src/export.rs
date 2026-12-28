// SPDX-License-Identifier: AGPL-3.0-or-later

//! An export opened for reading, its paths and its text.

use std::collections::HashMap;
use std::path::Path;

use app_core::blobs::BlobStore;
use app_core::error::{Error, Result};
use app_core::import::source::Source;

use crate::dates;
use crate::model::{Report, WarningKind};
use crate::text::{percent_decoded, re};

/// The export of another app, opened: a folder, an archive or one file.
#[derive(Debug)]
pub struct Export {
    name: String,
    source: Source,
    paths: Vec<String>,
    /// When each entry last changed, by its path.
    modified: HashMap<String, i64>,
}

impl Export {
    /// Opens a folder, an archive or a file. Nothing of it is read yet.
    ///
    /// # Errors
    ///
    /// It cannot be read, or the archive is damaged.
    pub fn open(path: &Path) -> Result<Self> {
        let name = path.file_name().unwrap_or(path.as_os_str());
        Ok(Self::of(Source::open(path)?, &name.to_string_lossy()))
    }

    /// An export opened already, `name` being that of its file or folder.
    pub(crate) fn of(source: Source, name: &str) -> Self {
        let entries = source.entries();
        let modified = entries.iter().filter_map(|entry| {
            let at = entry.modified?;
            let at = if entry.wall_clock {
                dates::here(at)
            } else {
                at
            };
            Some((entry.path.clone(), at))
        });
        Self {
            name: name.to_owned(),
            paths: entries.iter().map(|entry| entry.path.clone()).collect(),
            modified: modified.collect(),
            source,
        }
    }

    /// The name of the file or folder that was picked.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The paths of its files, in the order found.
    pub(crate) fn paths(&self) -> &[String] {
        &self.paths
    }

    pub(crate) fn dirs(&self) -> &[String] {
        self.source.dirs()
    }

    pub(crate) fn left_out(&self) -> &[String] {
        self.source.left_out()
    }

    pub(crate) fn modified(&self, path: &str) -> Option<i64> {
        self.modified.get(path).copied()
    }

    /// Puts a file of the export in the notes' files. Its hash and size.
    pub(crate) fn store(&mut self, path: &str, blobs: &BlobStore) -> Result<(String, u64)> {
        self.source.store(path, blobs)
    }

    /// An entry as text. A few damaged letters are told in `report`.
    pub(crate) fn text(&mut self, path: &str, report: Option<&mut Report>) -> Result<String> {
        let bytes = self.source.read(path)?;
        if is_binary(&bytes) {
            return Err(Error::Invalid(format!("{path} is not text")));
        }
        let text = match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(err) => {
                let (text, damaged) = older(err.as_bytes());
                if damaged && let Some(report) = report {
                    report.add(WarningKind::Damaged, path);
                }
                text
            }
        };
        Ok(match text.strip_prefix('\u{feff}') {
            Some(rest) => rest.to_owned(),
            None => text,
        })
    }
}

/// Bytes that are no text: a zero, or many other control characters.
fn is_binary(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(8192)];
    let control = |byte: &&u8| **byte < 32 && !matches!(**byte, 9 | 10 | 12 | 13);
    head.contains(&0) || head.iter().filter(control).count() * 20 > head.len()
}

/// Text that is not UTF-8 all through: UTF-8 with damage, and then `true`,
/// or the older encoding of Windows.
fn older(bytes: &[u8]) -> (String, bool) {
    /// Good letters past ASCII for each bad one, at least: in the older
    /// encoding nearly every accent is a bad one, and good ones all but absent.
    const GOOD_PER_BAD: usize = 4;
    let text = String::from_utf8_lossy(bytes);
    let bad = text.matches(char::REPLACEMENT_CHARACTER).count();
    let good = text.chars().filter(|c| !c.is_ascii()).count() - bad;
    if good < bad * GOOD_PER_BAD {
        return (bytes.iter().copied().map(windows_1252).collect(), false);
    }
    (text.into_owned(), true)
}

/// What the bytes 128 to 159 stand for in Windows-1252.
const WINDOWS: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";

fn windows_1252(byte: u8) -> char {
    match byte {
        128..=159 => WINDOWS
            .chars()
            .nth(usize::from(byte) - 128)
            .unwrap_or('\u{fffd}'),
        _ => char::from(byte),
    }
}

pub(crate) fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The folder a path is in, empty at the top.
pub(crate) fn dir_name(path: &str) -> &str {
    path.rfind('/').map_or("", |at| &path[..at])
}

/// The folders a path is in, the nearest first.
pub(crate) fn dirs_above(path: &str) -> impl Iterator<Item = &str> {
    let mut dir = path;
    std::iter::from_fn(move || {
        dir = dir_name(dir);
        (!dir.is_empty()).then_some(dir)
    })
}

/// Where the ending of a name starts, at its point.
fn ending(path: &str) -> Option<usize> {
    let at = path.rfind(['.', '/'])?;
    (path[at..].starts_with('.') && at + 1 < path.len()).then_some(at)
}

/// The ending of a name in small letters, without its point.
pub(crate) fn extension(path: &str) -> String {
    ending(path).map_or_else(String::new, |at| path[at + 1..].to_lowercase())
}

pub(crate) fn without_extension(name: &str) -> &str {
    ending(name).map_or(name, |at| &name[..at])
}

/// The name of a file without its folders nor its ending.
pub(crate) fn stem(path: &str) -> &str {
    without_extension(base_name(path))
}

/// An app's own files, in folders whose name starts with a point.
pub(crate) fn is_hidden(path: &str) -> bool {
    path.split('/').any(|part| part.starts_with('.'))
}

/// An address of the web or a place in the page, not a file.
pub(crate) fn is_web(target: &str) -> bool {
    target.starts_with('#') || re!(r"(?i)^[a-z][a-z0-9+.-]*:").is_match(target)
}

/// What a link leads to from the entry it is in, `../img/a%20b.png` say.
/// `None` when that is out of the export or no path.
pub(crate) fn resolve(from: &str, target: &str) -> Option<String> {
    if is_web(target) || target.starts_with("//") {
        return None;
    }
    let path = &target[..target.find(['?', '#']).unwrap_or(target.len())];
    let decoded = percent_decoded(path);
    let path = decoded.as_deref().unwrap_or(path);
    let mut parts: Vec<&str> = if path.starts_with('/') {
        Vec::new()
    } else {
        dir_name(from)
            .split('/')
            .filter(|p| !p.is_empty())
            .collect()
    };
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The media type a file name says.
pub(crate) fn mime_of(name: &str) -> &'static str {
    match extension(name).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "heic" => "image/heic",
        "avif" => "image/avif",
        "pdf" => "application/pdf",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "zip" => "application/zip",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "json" => "application/json",
        "md" => "text/markdown",
        "html" => "text/html",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_lead_to_files_of_the_export_only() {
        let found = |from, target| resolve(from, target);
        assert_eq!(
            found("a/b/note.md", "../img/x%20y.png").as_deref(),
            Some("a/img/x y.png")
        );
        assert_eq!(
            found("note.md", "./pic.png?raw#top").as_deref(),
            Some("pic.png")
        );
        assert_eq!(found("a/note.md", "/top.png").as_deref(), Some("top.png"));
        assert_eq!(found("note.md", "../../out.png"), None);
        assert_eq!(found("note.md", "https://example.com/a.png"), None);
        assert_eq!(found("note.md", "#heading"), None);
    }

    #[test]
    fn names_are_cut_at_their_last_point() {
        assert_eq!(extension("a.b/Notes.MD"), "md");
        assert_eq!(extension("a.b/notes"), "");
        assert_eq!(stem("a/b.c.md"), "b.c");
        assert_eq!(without_extension("ends."), "ends.");
        assert_eq!(dirs_above("a/b/c.md").collect::<Vec<_>>(), ["a/b", "a"]);
    }
}
