// SPDX-License-Identifier: AGPL-3.0-or-later

//! The files of the notes. Large ones are read and written in another
//! thread, and never while the notes are held.

use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use app_core::id::{AttachmentId, NoteId};
use app_core::model::{Attachment, NoteAttachment};
use app_core::store::NoteChange;
use gpui_kit::{App, Context, Task};

use super::{Toast, Workspace, WorkspaceEvent};
use crate::errors::shown;
use crate::hub::hub;
use crate::session::{Failure, Notes, opened_dir};
use crate::text::{fill, t};

/// What comes before a file's name where the text points at it.
pub const PREFIX: &str = "attachments/";

/// Copies opened in other apps longer ago than this go when the app starts:
/// a copy is kept no longer than the app that shows it needs to read it.
const OPENED_KEEP: Duration = Duration::from_mins(2);

/// Larger than any picture worth showing in a text.
const PICTURE_MAX: u64 = 64 * 1024 * 1024;

/// A file to attach.
pub enum Source {
    Path(PathBuf),
    Bytes {
        name: String,
        mime: &'static str,
        bytes: Vec<u8>,
    },
}

impl Source {
    fn name(&self) -> String {
        match self {
            Self::Path(path) => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
            Self::Bytes { name, .. } => name.clone(),
        }
    }
}

/// A file of a note, and where it stands on this device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteFileHere {
    pub file: Attachment,
    pub here: bool,
    /// Why the server refused it, as the language files name it.
    pub refused: Option<String>,
}

/// What a file is, by its name. Unknown ones are only bytes.
fn mime_of(path: &Path) -> &'static str {
    let end = path.extension().and_then(|end| end.to_str()).unwrap_or("");
    match end.to_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "tif" | "tiff" => "image/tiff",
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        "md" | "markdown" => "text/markdown",
        "csv" => "text/csv",
        "html" | "htm" => "text/html",
        "json" => "application/json",
        "zip" => "application/zip",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "epub" => "application/epub+zip",
        _ => "application/octet-stream",
    }
}

/// `encodeURI`, as every app writes the address of a file.
fn encoded(name: &str) -> String {
    const PLAIN: &[u8] = b";,/?:@&=+$-_.!~*'()#";
    let mut out = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || PLAIN.contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// The address of a file in the text of its note. A parenthesis would end it
/// there, for some of the apps that read it.
pub fn address(name: &str) -> String {
    let name = encoded(name).replace('(', "%28").replace(')', "%29");
    format!("{PREFIX}{name}")
}

/// Whether the text of a note shows or links a file.
pub fn mentioned(body: &str, name: &str) -> bool {
    [
        address(name),
        PREFIX.to_owned() + &encoded(name),
        PREFIX.to_owned() + name,
    ]
    .iter()
    .any(|address| body.contains(address))
}

/// What puts a file in the text: a picture, or a link to it.
pub fn mention(file: &Attachment) -> String {
    let escaped = |text: &str| {
        let mut out = String::new();
        for letter in text.chars() {
            if "\\[]*_`<".contains(letter) {
                out.push('\\');
            }
            out.push(letter);
        }
        out
    };
    let address = address(&file.file_name);
    let name = &file.file_name;
    if file.mime_type.starts_with("image/") {
        let stem = name
            .rsplit_once('.')
            .map_or(name.as_str(), |(stem, _)| stem);
        format!("![{}]({address})", escaped(stem))
    } else {
        format!("[{}]({address})", escaped(name))
    }
}

fn attach_one(notes: &Notes, note: NoteId, source: &Source) -> Result<Attachment, Failure> {
    let _copying = notes.copying();
    // a copy of the shelf: the notes are not held while a film is copied
    let blobs = notes.quietly(|s| Ok(s.blobs.clone()))?;
    let (mime, size, sha) = match source {
        Source::Path(path) => {
            let about = path.metadata()?;
            if !about.is_file() {
                return Err(Failure::new("file", "a folder cannot be attached"));
            }
            let sha = blobs.put_path(path)?;
            (mime_of(path), about.len(), sha)
        }
        Source::Bytes { mime, bytes, .. } => {
            let sha = blobs.put(bytes)?;
            (*mime, bytes.len() as u64, sha)
        }
    };
    let size = i64::try_from(size).unwrap_or(i64::MAX);
    notes.with(|s| {
        s.store
            .add_attachment(note, &source.name(), mime, size, &sha)
    })
}

fn read_blob(notes: &Notes, sha: &str) -> Result<app_core::blobs::BlobReader, Failure> {
    notes
        .quietly(|s| s.blobs.open(sha))?
        .ok_or_else(|| Failure::new("notFound", "the file is not on this device yet"))
}

/// Writes a file beside its place first: one cut short never has its name.
fn write_copy(notes: &Notes, sha: &str, path: &Path) -> Result<(), Failure> {
    let mut reader = read_blob(notes, sha)?;
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let mut out = std::fs::File::create(&part)?;
    std::io::copy(&mut reader, &mut out)?;
    out.sync_all()?;
    drop(out);
    Ok(std::fs::rename(&part, path)?)
}

/// Files the system runs and does not show: opening one from a note would
/// start a program that someone attached.
fn runs_as_program(name: &Path) -> bool {
    const PROGRAMS: [&str; 19] = [
        "exe", "msi", "bat", "cmd", "com", "scr", "pif", "ps1", "vbs", "js", "jse", "wsf", "hta",
        "lnk", "jar", "sh", "appimage", "desktop", "run",
    ];
    name.extension()
        .and_then(|end| end.to_str())
        .is_some_and(|end| PROGRAMS.contains(&end.to_ascii_lowercase().as_str()))
}

/// Makes the copy of a file that another app opens, named as in its note: a
/// folder for each keeps two of one name apart.
fn copy_to_open(notes: &Notes, sha: &str, name: &str) -> Result<PathBuf, Failure> {
    let name = Path::new(name)
        .file_name()
        .ok_or_else(|| Failure::new("invalid", "no file name"))?;
    if runs_as_program(Path::new(name)) {
        return Err(Failure::new("program", "a program is not opened"));
    }
    let folder = sha
        .get(..16)
        .ok_or_else(|| Failure::new("invalid", "not a file"))?;
    let dir = opened_dir().join(folder);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    match write_copy(notes, sha, &path) {
        // still open in the other app, which shows it again
        Err(_) if path.is_file() => Ok(path),
        done => done.map(|()| path),
    }
}

/// Takes away the copies opened a while ago. One still open in another app
/// stays for the next time.
pub fn clean_opened() {
    let Ok(entries) = std::fs::read_dir(opened_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let changed = entry.metadata().and_then(|about| about.modified());
        let old = changed.is_ok_and(|at| at.elapsed().is_ok_and(|age| age > OPENED_KEEP));
        if old {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Says which files did not get in the notes, with no window left to.
fn lost(stored: &[(String, Result<Attachment, Failure>)], cx: &mut App) {
    for (name, failure) in stored {
        let Err(failure) = failure else {
            continue;
        };
        let why = shown(failure, "ATTACH");
        let toast = Toast {
            from: t("files.allTitle"),
            text: fill(
                "files.notAttached",
                &[("name", name), ("error", &why.reason)],
            ),
            code: why.code,
            undo: None,
        };
        hub(cx).update(cx, |hub, cx| hub.say(toast, cx));
    }
}

impl Workspace {
    /// The files of a note.
    pub fn files_of(&mut self, note: NoteId, cx: &mut Context<Self>) -> Vec<NoteFileHere> {
        let listed = self.notes_here.quietly(|s| {
            let refused = s.store.files_refused()?;
            let files = s.store.list_attachments(note)?;
            files
                .into_iter()
                .map(|file| {
                    let why = refused.iter().find(|(sha, _)| *sha == file.sha256);
                    Ok(NoteFileHere {
                        here: s.blobs.has(&file.sha256)?,
                        refused: why.map(|(_, code)| code.clone()),
                        file,
                    })
                })
                .collect()
        });
        listed.unwrap_or_else(|err| {
            self.report(&err, "FILES", cx);
            Vec::new()
        })
    }

    /// The files of every note not in the trash, the newest first.
    pub fn all_files(&mut self, cx: &mut Context<Self>) -> Vec<NoteAttachment> {
        let listed = self.notes_here.quietly(|s| s.store.all_attachments());
        listed.unwrap_or_else(|err| {
            self.report(&err, "FILES", cx);
            Vec::new()
        })
    }

    /// Attaches files to a note, one after the other. One that fails is said,
    /// and the others go on.
    pub fn attach(
        &mut self,
        note: NoteId,
        sources: Vec<Source>,
        cx: &mut Context<Self>,
    ) -> Task<Vec<Attachment>> {
        let notes = self.notes_here.clone();
        let stored = cx.background_executor().spawn(async move {
            let stored = |source: Source| (source.name(), attach_one(&notes, note, &source));
            sources.into_iter().map(stored).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let stored = stored.await;
            let mut attached = Vec::new();
            if this.upgrade().is_none() {
                // the notes locked meanwhile: it is said once they are back
                cx.update(|cx| lost(&stored, cx));
                return attached;
            }
            let _ = this.update(cx, |this, cx| {
                for (_, file) in stored {
                    match file {
                        Ok(file) => attached.push(file),
                        Err(err) => this.report(&err, "ATTACH", cx),
                    }
                }
                cx.emit(WorkspaceEvent::Wrote);
                cx.emit(WorkspaceEvent::FilesChanged);
            });
            attached
        })
    }

    /// Takes a file off its note. It is kept a while, for the other devices.
    pub fn remove_file(&mut self, id: AttachmentId, cx: &mut Context<Self>) {
        if let Err(err) = self.write(cx, |s| s.store.remove_attachment(id)) {
            self.report(&err, "FILES", cx);
        }
        cx.emit(WorkspaceEvent::FilesChanged);
    }

    /// Opens a file in the system's app for it.
    pub fn open_file(&mut self, file: &Attachment, cx: &mut Context<Self>) {
        let (notes, sha, name) = (
            self.notes_here.clone(),
            file.sha256.clone(),
            file.file_name.clone(),
        );
        let copied = cx
            .background_executor()
            .spawn(async move { copy_to_open(&notes, &sha, &name) });
        cx.spawn(async move |this, cx| {
            let copied = copied.await;
            let _ = this.update(cx, |this, cx| match copied {
                Ok(path) => cx.open_with_system(&path),
                Err(err) => this.report(&err, "FILES", cx),
            });
        })
        .detach();
    }

    /// Writes a copy of a file where the person chose.
    pub fn save_file(&mut self, file: &Attachment, path: PathBuf, cx: &mut Context<Self>) {
        let (notes, sha) = (self.notes_here.clone(), file.sha256.clone());
        let saved = cx
            .background_executor()
            .spawn(async move { write_copy(&notes, &sha, &path) });
        cx.spawn(async move |this, cx| {
            if let Err(err) = saved.await {
                let _ = this.update(cx, |this, cx| this.report(&err, "FILES", cx));
            }
        })
        .detach();
    }

    /// Reads a picture of a note, in another thread.
    pub fn picture(&self, sha: &str, cx: &Context<Self>) -> Task<Result<Vec<u8>, Failure>> {
        let (notes, sha) = (self.notes_here.clone(), sha.to_owned());
        cx.background_executor().spawn(async move {
            let mut bytes = Vec::new();
            read_blob(&notes, &sha)?
                .take(PICTURE_MAX + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() as u64 > PICTURE_MAX {
                return Err(Failure::new("tooLarge", "the picture is too large"));
            }
            Ok(bytes)
        })
    }

    /// Gives a note without a title the name of its first file. True when it
    /// has one now.
    pub(super) fn name_after_file(
        &self,
        id: NoteId,
        cx: &mut Context<Self>,
    ) -> Result<bool, Failure> {
        self.write(cx, |s| {
            let files = s.store.list_attachments(id)?;
            let first = files.iter().min_by_key(|file| file.created_at);
            let name = first.map(|file| {
                let name = &file.file_name;
                let stem = name
                    .rsplit_once('.')
                    .map_or(name.as_str(), |(stem, _)| stem);
                stem.trim().to_owned()
            });
            let Some(title) = name.filter(|name| !name.is_empty()) else {
                return Ok(false);
            };
            s.store.update_note(
                id,
                NoteChange {
                    title: Some(title),
                    base_title: Some(String::new()),
                    ..NoteChange::default()
                },
            )?;
            Ok(true)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_not_opened() {
        for name in ["setup.EXE", "run.sh", "Ficelle.AppImage", "notes.lnk"] {
            assert!(runs_as_program(Path::new(name)), "{name}");
        }
        for name in ["report.pdf", "photo.png", "notes.txt", "noextension"] {
            assert!(!runs_as_program(Path::new(name)), "{name}");
        }
    }

    #[test]
    fn a_file_is_found_in_the_text_that_mentions_it() {
        assert_eq!(
            address("vigne été.png"),
            "attachments/vigne%20%C3%A9t%C3%A9.png"
        );
        assert!(mentioned(
            "![a](attachments/vigne%20%C3%A9t%C3%A9.png)",
            "vigne été.png"
        ));
        assert!(mentioned(
            "![a](<attachments/vigne été.png>)",
            "vigne été.png"
        ));
        assert!(!mentioned("text", "vigne été.png"));
        for body in ["attachments/a%20(1).png", "attachments/a%20%281%29.png"] {
            assert!(mentioned(body, "a (1).png"), "{body}");
        }
    }
}
