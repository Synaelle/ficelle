// SPDX-License-Identifier: AGPL-3.0-or-later

//! What every export is read into, whatever app it is from, and what is said
//! of it. Links between notes and to files are marks in the text until the
//! final titles and names are known.

use std::fmt::Write as _;

use crate::text::re;

/// A folder of an export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Folder {
    pub key: String,
    /// The key of the folder it is in, `None` for the top.
    pub parent: Option<String>,
    pub name: String,
}

/// Where the bytes of a file are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Content {
    /// An entry of the export, by its path.
    Entry(String),
    /// Written in a note itself, read already.
    Bytes(Vec<u8>),
}

/// A file of a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct File {
    /// The name the text has for it, see [`file_ref`].
    pub name: String,
    pub mime: String,
    pub content: Content,
}

/// A note of an export.
#[derive(Debug, Clone, Default)]
pub(crate) struct Note {
    /// The same each time the same export is read: what is here already is
    /// known by it.
    pub key: String,
    pub folder: Option<String>,
    pub title: String,
    pub body: String,
    pub tags: Vec<String>,
    /// Unix milliseconds, as `updated`.
    pub created: Option<i64>,
    pub updated: Option<i64>,
    pub pinned: bool,
    pub trashed: bool,
    pub files: Vec<File>,
}

/// An export, read.
#[derive(Debug, Clone, Default)]
pub(crate) struct Model {
    pub folders: Vec<Folder>,
    pub notes: Vec<Note>,
}

/// What did not come in as it was, by kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WarningKind {
    /// A link to a note the export does not have.
    LinkMissing,
    /// A file a note uses that the export does not have.
    FileMissing,
    /// A file no note uses, or one that could not be taken.
    FileLeftOut,
    /// Content with no equivalent here, left out.
    Dropped,
    /// Encrypted content, which cannot be opened here.
    Encrypted,
    /// Kept in a simpler form.
    Simplified,
    /// Something that could not be read at all.
    Unreadable,
    /// Text with damaged letters, shown as `�`.
    Damaged,
}

impl WarningKind {
    /// Every kind, in the order they are told.
    pub const ALL: [Self; 8] = [
        Self::LinkMissing,
        Self::FileMissing,
        Self::FileLeftOut,
        Self::Dropped,
        Self::Encrypted,
        Self::Simplified,
        Self::Unreadable,
        Self::Damaged,
    ];

    /// Its name in the language files, under `import.kind`.
    pub fn key(self) -> &'static str {
        match self {
            Self::LinkMissing => "linkMissing",
            Self::FileMissing => "fileMissing",
            Self::FileLeftOut => "fileLeftOut",
            Self::Dropped => "dropped",
            Self::Encrypted => "encrypted",
            Self::Simplified => "simplified",
            Self::Unreadable => "unreadable",
            Self::Damaged => "damaged",
        }
    }
}

/// One thing that did not come in as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// What happened to it.
    pub kind: WarningKind,
    /// The title of the note it is in, when it is in one.
    pub note: Option<String>,
    /// What it is: a file, the note a link was to, an element. Empty when
    /// there is nothing to name.
    pub detail: String,
    /// Why a file was left out, when it was in the export: `tooLarge`,
    /// `typeRefused`, `tooManyFiles`, `missing` or `unreadable`.
    pub why: Option<&'static str>,
}

/// Collects the warnings of an import and tells how far it is.
pub(crate) struct Report<'a> {
    pub warnings: Vec<Warning>,
    progress: &'a mut dyn FnMut(usize, usize),
}

impl<'a> Report<'a> {
    pub fn new(progress: &'a mut dyn FnMut(usize, usize)) -> Self {
        Self {
            warnings: Vec::new(),
            progress,
        }
    }

    /// Something of the export itself.
    pub fn add(&mut self, kind: WarningKind, detail: impl Into<String>) {
        self.push(kind, None, detail.into());
    }

    /// Something of a note.
    pub fn of(&mut self, note: &str, kind: WarningKind, detail: impl Into<String>) {
        self.push(kind, Some(note.to_owned()), detail.into());
    }

    fn push(&mut self, kind: WarningKind, note: Option<String>, detail: String) {
        self.warnings.push(Warning {
            kind,
            note,
            detail,
            why: None,
        });
    }

    pub fn progress(&mut self, done: usize, total: usize) {
        (self.progress)(done, total);
    }
}

// letters of the private use area, which no text has a meaning for
const NOTE: char = '\u{e000}';
const FALLBACK: char = '\u{e001}';
const NOTE_END: char = '\u{e002}';
const FILE: char = '\u{e003}';
const FILE_END: char = '\u{e004}';

/// Matches [`note_ref`], its key and its fallback.
pub(crate) const NOTE_REF: &str = "\u{e000}([^\u{e001}]*)\u{e001}([^\u{e002}]*)\u{e002}";
/// Matches [`file_ref`], its name.
pub(crate) const FILE_REF: &str = "\u{e003}([^\u{e004}]*)\u{e004}";

/// Whether a letter is one of those the marks are made of.
pub(crate) fn is_mark(letter: char) -> bool {
    (NOTE..=FILE_END).contains(&letter)
}

/// Stands for the title of another note inside `[[…]]`. `fallback` is what
/// is left when the export has no such note.
pub(crate) fn note_ref(key: &str, fallback: &str) -> String {
    let (key, fallback) = (key.replace(is_mark, ""), fallback.replace(is_mark, ""));
    format!("{NOTE}{key}{FALLBACK}{fallback}{NOTE_END}")
}

/// Stands for the address of a file of the note.
pub(crate) fn file_ref(name: &str) -> String {
    format!("{FILE}{}{FILE_END}", name.replace(is_mark, ""))
}

/// Text of an export with letters that are marks here written as Markdown's
/// numbers for them, which show the same.
pub(crate) fn without_marks(text: String) -> String {
    if !text.contains(is_mark) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        if is_mark(letter) {
            // writing to a string cannot fail
            let _ = write!(out, "&#x{:X};", u32::from(letter));
        } else {
            out.push(letter);
        }
    }
    out
}

/// `body` with every note it points to by another key.
pub(crate) fn with_keys(body: &str, key_of: impl Fn(&str) -> Option<String>) -> String {
    let changed = re!(NOTE_REF).replace_all(body, |found: &regex::Captures| {
        note_ref(
            &key_of(&found[1]).unwrap_or_else(|| found[1].to_owned()),
            &found[2],
        )
    });
    changed.into_owned()
}
