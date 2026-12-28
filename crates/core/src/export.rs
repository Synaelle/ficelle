// SPDX-License-Identifier: AGPL-3.0-or-later

//! Export to a plain folder of markdown files that any editor can open.
//!
//! - The tag tree becomes directories. A note goes in the directory of its
//!   first tag, with all its tags in its front matter.
//! - Each note becomes `<title>.md`, with YAML front matter for the id,
//!   title, tags, pin and dates.
//! - Attachments go to an `attachments/` directory next to their note, so a
//!   body link like `attachments/vines.png` keeps working without rewriting.
//! - Notes and folders in the trash are left out.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::clock::{Timestamp, to_rfc3339};
use crate::error::{Error, Result};
use crate::model::{Attachment, Note, NoteScope, NoteSort};
use crate::store::{Store, called, tag_key};

/// Where attachment content comes from, by SHA-256.
pub trait AttachmentSource {
    /// Reads a file, `None` when it is not available on this device.
    ///
    /// # Errors
    ///
    /// Fails on read errors.
    fn read(&self, sha256: &str) -> Result<Option<Vec<u8>>>;
}

/// No attachment content, only notes are exported.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoAttachments;

impl AttachmentSource for NoAttachments {
    fn read(&self, _sha256: &str) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
}

/// The notes an export reads, each call for a moment: an app that shares them
/// with its windows lets go of them in between.
pub trait Notes {
    /// Reads something of the store.
    ///
    /// # Errors
    ///
    /// Those of `read`, and any of getting at the store.
    fn read<T>(&self, read: impl FnOnce(&Store) -> Result<T>) -> Result<T>;
}

impl Notes for Store {
    fn read<T>(&self, read: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
        read(self)
    }
}

/// What an export wrote.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReport {
    /// Notes written.
    pub notes: usize,
    /// Directories created for folders.
    pub folders: usize,
    /// Attachment files written.
    pub attachments: usize,
    /// Attachments that could not be found, as `note title: file name`.
    pub missing_attachments: Vec<String>,
}

/// Exports every live note and folder into `out`, which must be missing or empty.
///
/// # Errors
///
/// Fails when `out` is not empty, or on database and file errors.
pub fn export_markdown(
    store: &Store,
    out: &Path,
    files: &dyn AttachmentSource,
) -> Result<ExportReport> {
    if out.exists() && std::fs::read_dir(out)?.next().is_some() {
        return Err(Error::Invalid(
            "choose an empty folder for the export".into(),
        ));
    }
    std::fs::create_dir_all(out)?;
    export_into(store, out, &mut FolderOut, files)
}

/// One note as the export writes it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct NoteFile {
    /// The file's name, from the title.
    pub name: String,
    /// Front matter then body.
    pub text: String,
}

/// One note as [`export_markdown`] writes it. Its attached files stay out,
/// one file has no folder beside it for them.
#[must_use]
pub fn note_file(note: &Note) -> NoteFile {
    NoteFile {
        name: format!("{}.md", safe_name(&note.title)),
        text: render_note(note, &note.body),
    }
}

/// Where an export writes: a folder, or straight into a zip.
trait Out {
    /// A directory, the ones above it made already.
    fn dir(&mut self, path: &Path) -> Result<()>;
    /// A file, dated `at`.
    fn file(&mut self, path: &Path, bytes: &[u8], at: Timestamp) -> Result<()>;
}

/// Files and directories on this device.
struct FolderOut;

impl Out for FolderOut {
    fn dir(&mut self, path: &Path) -> Result<()> {
        Ok(std::fs::create_dir_all(path)?)
    }

    fn file(&mut self, path: &Path, bytes: &[u8], at: Timestamp) -> Result<()> {
        std::fs::write(path, bytes)?;
        set_modified(path, at)
    }
}

/// Entries of a zip, written as they come: nothing of the notes is put
/// anywhere else in plain text, and no folder is needed.
struct ZipOut<W: Write> {
    zip: zip::ZipWriter<zip::write::StreamWriter<W>>,
    options: zip::write::SimpleFileOptions,
}

/// A path inside the export as a zip entry name.
fn entry_name(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

impl<W: Write> Out for ZipOut<W> {
    fn dir(&mut self, path: &Path) -> Result<()> {
        // every folder has its entry, so an empty one is kept
        let dated = match zip_time(crate::clock::Clock::now(&crate::clock::SystemClock)) {
            Some(time) => self.options.last_modified_time(time),
            None => self.options,
        };
        self.zip
            .add_directory(entry_name(path), dated)
            .map_err(|e| Error::Invalid(e.to_string()))
    }

    fn file(&mut self, path: &Path, bytes: &[u8], at: Timestamp) -> Result<()> {
        let dated = match zip_time(at) {
            Some(time) => self.options.last_modified_time(time),
            None => self.options,
        };
        self.zip
            .start_file(entry_name(path), dated)
            .map_err(|e| Error::Invalid(e.to_string()))?;
        Ok(self.zip.write_all(bytes)?)
    }
}

/// The export of every live note under `out`, through `to`.
fn export_into(
    notes: &impl Notes,
    out: &Path,
    to: &mut dyn Out,
    files: &dyn AttachmentSource,
) -> Result<ExportReport> {
    let mut report = ExportReport::default();
    let mut names = UsedNames::default();
    let (tags, listed) = notes.read(|store| {
        Ok((
            store.list_tags()?,
            store.list_notes(NoteScope::All, NoteSort::TitleAsc)?,
        ))
    })?;
    let tags = tags.into_iter().map(|t| t.name).collect();
    let tag_dirs = create_tag_dirs(tags, out, to, &mut names, &mut report)?;

    for summary in listed {
        let read =
            notes.read(|store| Ok((store.note(summary.id)?, store.list_attachments(summary.id)?)));
        let (note, attachments) = match read {
            // deleted since it was listed
            Err(Error::NotFound(_)) => continue,
            read => read?,
        };
        let dir = note
            .tags
            .first()
            .and_then(|t| tag_dirs.get(&tag_key(t)))
            .cloned()
            .unwrap_or_else(|| out.to_owned());
        let file = names.claim(
            &dir,
            &format!("{}.md", safe_name(called(&note.title, &note.first_line))),
        );
        // files first: one renamed on disk (a name taken by another note of
        // the folder, a character the system refuses) is renamed in the text
        let renamed =
            export_attachments(attachments, &note, &dir, to, files, &mut names, &mut report)?;
        let text = render_note(&note, &relink(&note.body, &renamed));
        to.file(&file, text.as_bytes(), note.updated_at)?;
        report.notes += 1;
    }
    Ok(report)
}

/// The directory a note's attached files go in, beside the note.
const ATTACHMENTS: &str = "attachments";

/// Dates a written file, so another app or an import sees when it changed.
fn set_modified(path: &Path, at: Timestamp) -> Result<()> {
    let time = std::time::UNIX_EPOCH
        + std::time::Duration::from_millis(u64::try_from(at).unwrap_or_default());
    std::fs::File::options()
        .write(true)
        .open(path)?
        .set_modified(time)?;
    Ok(())
}

/// A date as a zip entry holds it (no time zone, to the two seconds).
fn zip_time(at: Timestamp) -> Option<zip::DateTime> {
    let day = crate::clock::utc(at);
    zip::DateTime::from_date_and_time(
        u16::try_from(day.year).ok()?,
        day.month,
        day.day,
        day.hour,
        day.minute,
        day.second,
    )
    .ok()
}

/// A directory for every tag, by its lowercased path. Tags come parents
/// first, so a tag's directory goes in its parent's.
fn create_tag_dirs(
    mut tags: Vec<String>,
    out: &Path,
    to: &mut dyn Out,
    names: &mut UsedNames,
    report: &mut ExportReport,
) -> Result<HashMap<String, PathBuf>> {
    tags.sort_by_key(|t| t.matches('/').count());
    let mut dirs: HashMap<String, PathBuf> = HashMap::new();
    for tag in tags {
        let (parent, name) = tag.rsplit_once('/').unwrap_or(("", &tag));
        let parent = dirs
            .get(&tag_key(parent))
            .cloned()
            .unwrap_or_else(|| out.to_owned());
        let dir = names.claim(&parent, &safe_name(name));
        to.dir(&dir)?;
        report.folders += 1;
        dirs.insert(tag_key(&tag), dir);
    }
    Ok(dirs)
}

fn export_attachments(
    attachments: Vec<Attachment>,
    note: &Note,
    dir: &Path,
    to: &mut dyn Out,
    files: &dyn AttachmentSource,
    names: &mut UsedNames,
    report: &mut ExportReport,
) -> Result<Vec<(String, String)>> {
    let mut renamed = Vec::new();
    if attachments.is_empty() {
        return Ok(renamed);
    }
    let target = dir.join(ATTACHMENTS);
    to.dir(&target)?;
    for attachment in attachments {
        match files.read(&attachment.sha256)? {
            Some(bytes) => {
                let path = names.claim(&target, &safe_name(&attachment.file_name));
                let written = path
                    .file_name()
                    .map_or_default(|n| n.to_string_lossy().into_owned());
                if written != attachment.file_name {
                    renamed.push((attachment.file_name.clone(), written));
                }
                to.file(&path, &bytes, attachment.created_at)?;
                report.attachments += 1;
            }
            None => report
                .missing_attachments
                .push(format!("{}: {}", note.title, attachment.file_name)),
        }
    }
    Ok(renamed)
}

/// A file name as the editor writes it in a link (`encodeURI`).
fn encode_uri(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b";,/?:@&=+$-_.!~*'()#".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// The body with its links to renamed files pointing at their new names.
fn relink(body: &str, renamed: &[(String, String)]) -> String {
    let mut out = body.to_owned();
    for (from, to) in renamed {
        let new = format!(
            "](attachments/{})",
            encode_uri(to).replace('(', "%28").replace(')', "%29")
        );
        for old in [encode_uri(from), from.clone()] {
            out = out.replace(&format!("](attachments/{old})"), &new);
        }
    }
    out
}

/// Front matter then body.
fn render_note(note: &Note, body: &str) -> String {
    let mut text = String::from("---\n");
    let _ = writeln!(text, "id: {}", note.id);
    let _ = writeln!(text, "title: {}", yaml_string(&note.title));
    let tags = note
        .tags
        .iter()
        .map(|t| yaml_string(t))
        .collect::<Vec<_>>()
        .join(", ");
    let _ = writeln!(text, "tags: [{tags}]");
    let _ = writeln!(text, "pinned: {}", note.pinned);
    let _ = writeln!(text, "created: {}", to_rfc3339(note.created_at));
    let _ = writeln!(text, "updated: {}", to_rfc3339(note.updated_at));
    text.push_str("---\n\n");
    text.push_str(body);
    if !body.ends_with('\n') {
        text.push('\n');
    }
    text
}

/// A double quoted YAML scalar. Quoting everything avoids YAML surprises such
/// as `no` turning into false or `1.0` into a number.
fn yaml_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            // YAML allows neither control characters nor the last two, and
            // its readers take the line and paragraph separators for line
            // breaks, dropping a space before them
            c if c.is_control()
                || matches!(c, '\u{2028}' | '\u{2029}' | '\u{fffe}' | '\u{ffff}') =>
            {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A file or directory name that is valid on Windows, macOS and Linux.
fn safe_name(raw: &str) -> String {
    const MAX_CHARS: usize = 100;
    // most file systems allow 255 bytes, and Chinese, Japanese or emoji take
    // 3 or 4 each: room is left for " (2)" and ".md"
    const MAX_BYTES: usize = 200;
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut bytes = 0;
    let name: String = cleaned
        .chars()
        .take(MAX_CHARS)
        .take_while(|c| {
            bytes += c.len_utf8();
            bytes <= MAX_BYTES
        })
        .collect();
    // Windows drops trailing dots and spaces, which would make names collide,
    // and a leading dot hides a name: importers skip it as an app's own
    let mut name = name
        .trim_end_matches(['.', ' '])
        .trim_start_matches(['.', ' '])
        .to_owned();
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if name.is_empty() || RESERVED.contains(&stem.as_str()) {
        name.insert_str(0, "Untitled ");
        name.truncate(name.trim_end().len());
    }
    name
}

/// Remembers names already used per directory, ignoring case because the
/// default macOS and Windows file systems do.
#[derive(Default)]
struct UsedNames(HashMap<PathBuf, HashSet<String>>);

impl UsedNames {
    /// Returns a free path for `name` in `dir`, adding ` 2`, ` 3`, ... before
    /// the extension when needed.
    fn claim(&mut self, dir: &Path, name: &str) -> PathBuf {
        // each directory's attached files go to `attachments/`: a folder or
        // a file of that name would be mixed with them
        let used = self
            .0
            .entry(dir.to_owned())
            .or_insert_with(|| HashSet::from([ATTACHMENTS.to_owned()]));
        let (stem, ext) = match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => (stem.to_owned(), format!(".{ext}")),
            _ => (name.to_owned(), String::new()),
        };
        let mut candidate = name.to_owned();
        let mut n = 2;
        while !used.insert(candidate.to_lowercase()) {
            candidate = format!("{stem} {n}{ext}");
            n += 1;
        }
        dir.join(candidate)
    }
}

/// The same export in one zip file, written beside `out` and moved in place
/// once whole.
///
/// # Errors
///
/// As [`export_markdown`], and zip errors.
pub fn export_markdown_zip(
    notes: &impl Notes,
    out: &Path,
    files: &dyn AttachmentSource,
) -> Result<ExportReport> {
    let partial = out.with_extension("partial");
    let done = std::fs::File::create(&partial)
        .map_err(Error::from)
        .and_then(|file| {
            let report = export_markdown_zip_to(notes, &file, files)?;
            // on the disk before it takes the name, as a backup
            file.sync_all()?;
            Ok(report)
        });
    match done {
        Ok(report) => {
            std::fs::rename(&partial, out)?;
            crate::disk::sync_folder_of(out)?;
            Ok(report)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            Err(e)
        }
    }
}

/// The zip export into a file already open (an Android document), or any
/// other place bytes go (the web version's download).
///
/// # Errors
///
/// As [`export_markdown_zip`].
pub fn export_markdown_zip_to(
    notes: &impl Notes,
    file: impl Write,
    files: &dyn AttachmentSource,
) -> Result<ExportReport> {
    let mut out = ZipOut {
        zip: zip::ZipWriter::new_stream(file),
        options: zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .large_file(true),
    };
    let report = export_into(notes, Path::new(""), &mut out, files)?;
    out.zip
        .finish()
        .map_err(|e| Error::Invalid(e.to_string()))?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::NewNote;
    use crate::store::test_support::store;

    struct OneFile;
    impl AttachmentSource for OneFile {
        fn read(&self, sha256: &str) -> Result<Option<Vec<u8>>> {
            Ok(sha256.starts_with('a').then(|| b"png bytes".to_vec()))
        }
    }

    #[test]
    fn names_are_safe_everywhere() {
        assert_eq!(safe_name("a/b:c*d?"), "a b c d");
        assert_eq!(safe_name("  trailing dots... "), "trailing dots");
        assert_eq!(safe_name(""), "Untitled");
        assert_eq!(safe_name("con"), "Untitled con");
        assert_eq!(safe_name("CON.txt"), "Untitled CON.txt");
        assert_eq!(safe_name(&"x".repeat(300)).len(), 100);
        // three bytes each: cut by bytes, never inside a character
        let wide = safe_name(&"日本語".repeat(40));
        assert_eq!(wide.len(), 198);
        assert!(safe_name(&"🌱".repeat(100)).len() <= 200);
    }

    #[test]
    fn yaml_strings_are_escaped() {
        assert_eq!(yaml_string("say \"no\"\n\\"), r#""say \"no\"\n\\""#);
        assert_eq!(yaml_string("no"), "\"no\"");
    }

    #[test]
    fn yaml_strings_escape_line_separators() {
        assert_eq!(
            yaml_string("Seeds \u{2028}\u{2029}"),
            r#""Seeds \u2028\u2029""#
        );
    }

    #[test]
    fn yaml_strings_escape_the_characters_yaml_refuses() {
        assert_eq!(
            yaml_string("Seeds\u{ffff}\u{fffe}\u{7}"),
            r#""Seeds\uffff\ufffe\u0007""#
        );
    }

    #[test]
    fn duplicate_names_get_numbers_ignoring_case() {
        let mut names = UsedNames::default();
        let dir = Path::new("out");
        assert_eq!(names.claim(dir, "Note.md"), dir.join("Note.md"));
        assert_eq!(names.claim(dir, "note.md"), dir.join("note 2.md"));
        assert_eq!(names.claim(dir, "Note.md"), dir.join("Note 3.md"));
        assert_eq!(names.claim(dir, "Folder"), dir.join("Folder"));
        assert_eq!(names.claim(dir, "Folder"), dir.join("Folder 2"));
    }

    /// Files whose content is their name, for the export to write.
    struct NamedFiles;
    impl AttachmentSource for NamedFiles {
        fn read(&self, sha256: &str) -> Result<Option<Vec<u8>>> {
            Ok(Some(sha256.as_bytes().to_vec()))
        }
    }

    #[test]
    fn one_note_is_written_as_in_the_export() {
        let (mut store, _) = store();
        let note = store
            .create_note(&NewNote {
                title: "Plan: week 2?".into(),
                body: "Some *text*".into(),
                tags: vec!["Home".into()],
                ..NewNote::default()
            })
            .unwrap();
        let file = note_file(&note);
        assert_eq!(file.name, "Plan week 2.md");
        assert!(file.text.starts_with("---\nid: "));
        assert!(
            file.text
                .contains("title: \"Plan: week 2?\"\ntags: [\"Home\"]\n")
        );
        assert!(file.text.ends_with("---\n\nSome *text*\n"));
        let dir = tempfile::tempdir().unwrap();
        export_markdown(&store, dir.path(), &NoAttachments).unwrap();
        let exported = std::fs::read_to_string(dir.path().join("Home").join(&file.name)).unwrap();
        assert_eq!(exported, file.text);
    }

    #[test]
    fn files_renamed_on_disk_are_renamed_in_the_text() {
        let (mut store, _) = store();
        let mut write = |title: &str, file: &str, sha: &str| {
            let note = store
                .create_note(&NewNote {
                    title: title.into(),
                    ..NewNote::default()
                })
                .unwrap();
            let a = store
                .add_attachment(note.id, file, "image/png", 1, sha)
                .unwrap();
            let link = format!("![x](attachments/{}){{width=10}}", encode_uri(&a.file_name));
            store
                .update_note(
                    note.id,
                    crate::store::NoteChange {
                        body: Some(link),
                        ..Default::default()
                    },
                )
                .unwrap();
        };
        // two notes of one folder with a file of the same name, and a name
        // the system refuses
        write("A", "photo one.png", &"a".repeat(64));
        write("B", "photo one.png", &"b".repeat(64));
        write("C", "what: now?.png", &"c".repeat(64));
        let dir = tempfile::tempdir().unwrap();
        export_markdown(&store, dir.path(), &NamedFiles).unwrap();
        for (note, sha) in [("A", "a"), ("B", "b"), ("C", "c")] {
            let text = std::fs::read_to_string(dir.path().join(format!("{note}.md"))).unwrap();
            let link = text
                .split("](attachments/")
                .nth(1)
                .and_then(|rest| rest.split(')').next())
                .unwrap()
                .replace("%20", " ")
                .replace("%28", "(")
                .replace("%29", ")");
            let bytes = std::fs::read(dir.path().join("attachments").join(&link)).unwrap();
            assert_eq!(bytes, sha.repeat(64).into_bytes(), "{note} links to {link}");
            assert!(text.contains("){width=10}"), "{text}");
        }
    }

    #[test]
    fn exports_into_one_zip_without_leaving_files_behind() {
        let (mut store, _) = store();
        store
            .create_note(&NewNote {
                tags: vec!["Garden".into()],
                title: "Beds".into(),
                body: "dig".into(),
                ..NewNote::default()
            })
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("notes.zip");
        let report = export_markdown_zip(&store, &out, &NoAttachments).unwrap();
        assert_eq!(report.notes, 1);
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        let mut text = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("Garden/Beds.md").unwrap(), &mut text)
            .unwrap();
        assert!(text.ends_with("dig\n"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn no_name_starts_with_a_dot_an_import_would_skip() {
        let (mut store, _) = store();
        store
            .create_note(&NewNote {
                tags: vec![".net/.config".into()],
                title: ".hidden plan".into(),
                ..NewNote::default()
            })
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("notes.zip");
        export_markdown_zip(&store, &out, &NoAttachments).unwrap();
        let zip = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        let names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        assert!(
            names.contains(&"net/config/hidden plan.md".to_owned()),
            "{names:?}"
        );
        assert!(
            names
                .iter()
                .all(|n| n.split('/').all(|part| !part.starts_with('.'))),
            "{names:?}"
        );
    }

    #[test]
    fn a_zip_keeps_empty_folders_dates_and_attachments_apart() {
        let (mut store, _) = store();
        store.create_tag("a/b").unwrap();
        store
            .create_note(&NewNote {
                tags: vec!["attachments".into()],
                title: "Inside".into(),
                ..NewNote::default()
            })
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("notes.zip");
        export_markdown_zip(&store, &out, &NoAttachments).unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        let names: Vec<String> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        assert!(names.contains(&"a/b/".to_owned()), "{names:?}");
        assert!(
            names.contains(&"attachments 2/Inside.md".to_owned()),
            "{names:?}"
        );
        let note = zip.by_name("attachments 2/Inside.md").unwrap();
        assert!(
            note.last_modified().unwrap().year() > 1980,
            "the note's own date"
        );
    }

    #[test]
    fn exports_tree_front_matter_and_attachments() {
        let (mut store, _) = store();
        let note = store
            .create_note(&NewNote {
                title: "Tomato trellis plan".into(),
                body: "![vines](attachments/vines.png)".into(),
                tags: vec!["Projects/Garden".into(), "Seeds".into()],
                pinned: true,
                ..NewNote::default()
            })
            .unwrap();
        store
            .create_note(&NewNote {
                title: "Tomato trellis plan".into(),
                tags: vec!["Projects/Garden".into()],
                ..NewNote::default()
            })
            .unwrap();
        store
            .create_note(&NewNote {
                title: "Top level".into(),
                ..NewNote::default()
            })
            .unwrap();
        let gone = store
            .create_note(&NewNote {
                title: "Deleted".into(),
                ..NewNote::default()
            })
            .unwrap();
        store.trash_note(gone.id).unwrap();
        store
            .add_attachment(note.id, "vines.png", "image/png", 9, &"a".repeat(64))
            .unwrap();
        store
            .add_attachment(note.id, "lost.pdf", "application/pdf", 9, &"b".repeat(64))
            .unwrap();

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("export");
        let report = export_markdown(&store, &out, &OneFile).unwrap();
        assert_eq!(report.notes, 3);
        assert_eq!(report.folders, 3);
        assert_eq!(report.attachments, 1);
        assert_eq!(
            report.missing_attachments,
            vec!["Tomato trellis plan: lost.pdf"]
        );

        let garden_dir = out.join("Projects").join("Garden");
        let text = std::fs::read_to_string(garden_dir.join("Tomato trellis plan.md")).unwrap();
        assert!(text.starts_with(&format!(
            "---\nid: {}\ntitle: \"Tomato trellis plan\"\ntags: [\"Projects/Garden\", \"Seeds\"]\npinned: true\n",
            note.id
        )));
        assert!(text.ends_with("---\n\n![vines](attachments/vines.png)\n"));
        assert!(garden_dir.join("Tomato trellis plan 2.md").is_file());
        assert_eq!(
            std::fs::read(garden_dir.join("attachments").join("vines.png")).unwrap(),
            b"png bytes"
        );
        assert!(out.join("Top level.md").is_file());
        assert!(!out.join("Deleted.md").exists());

        assert!(
            export_markdown(&store, &out, &NoAttachments).is_err(),
            "refuses a non empty folder"
        );
    }
}
