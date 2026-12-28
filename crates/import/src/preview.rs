// SPDX-License-Identifier: AGPL-3.0-or-later

//! An export read and settled, shown before anything is written, then
//! written a batch at a time into a folder of its own.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};

use app_core::blobs::BlobStore;
use app_core::error::{Error, Result};
use app_core::id::FolderId;
use app_core::store::{ImportBatch, ImportFile, ImportFolder, ImportNote, ImportPlace, Store};
use app_protocol::files::{FilesPolicy, allows};

use crate::apps::Importer;
use crate::export::Export;
use crate::model::{Content, File, Folder, Model, Note, Report, Warning, WarningKind};
use crate::settle::{key_with_text, settle, snippet};
use crate::single::place;

/// Notes written at once: each batch is one transaction.
const BATCH: usize = 100;
/// Keys asked for at once.
const KEYS: usize = 1000;
/// Notes looked into at once, to tell whether they are the same.
const LOOKED_INTO: usize = 50;
/// Notes shown before the import, and how much of each.
const SHOWN: usize = 3;
const SHOWN_LETTERS: usize = 160;

/// The notes an import goes into, held for one short step at a time: the
/// window reads the same ones meanwhile.
pub trait Notes {
    /// What a step fails with.
    type Error: From<Error>;

    /// Does one step with the notes and the store of their files.
    ///
    /// # Errors
    ///
    /// Those of `step`, and any of getting at the notes.
    fn with<T>(
        &self,
        step: impl FnOnce(&mut Store, &BlobStore) -> Result<T>,
    ) -> std::result::Result<T, Self::Error>;

    /// Runs `store`, which stores a file and gives its hash and size. No
    /// note refers to the file before its batch is written: an app that
    /// cleans up files no note uses keeps that hash from the cleanup here.
    ///
    /// # Errors
    ///
    /// Those of `store`.
    fn keep(&self, store: impl FnOnce() -> Result<(String, u64)>) -> Result<(String, u64)> {
        store()
    }
}

/// How much an import would bring in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Notes that are not here yet.
    pub notes: usize,
    /// Folders made for them.
    pub folders: usize,
    /// Their files.
    pub files: usize,
    /// Tags written over the text of notes, each counted once.
    pub tags: usize,
    /// Notes an earlier import brought in, left as they are.
    pub skipped: usize,
}

/// A note as the preview shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstNote {
    /// Its title, empty when it has none.
    pub title: String,
    /// The start of its text, as plain words.
    pub start: String,
}

/// An export read and ready to be written.
#[derive(Debug)]
pub struct Preview {
    /// The importer that read it.
    pub importer: &'static Importer,
    /// How much it would bring in.
    pub counts: Counts,
    /// The oldest and the newest date of its notes, unix milliseconds.
    pub dates: Option<(i64, i64)>,
    /// The names of the folders at the top.
    pub folders: Vec<String>,
    /// The first notes.
    pub first: Vec<FirstNote>,
    /// What does not come in as it was.
    pub warnings: Vec<Warning>,
    export: Export,
    /// The folders still to make, parents first.
    new_folders: Vec<Folder>,
    /// The notes still to write.
    new_notes: Vec<Note>,
}

/// How an import went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    /// The folder it went in, `None` when it was stopped before any note.
    pub folder: Option<FolderId>,
    /// Notes written.
    pub notes: usize,
    /// Notes that were here already.
    pub skipped: usize,
    /// Stopped before the end. What was written stays.
    pub stopped: bool,
    /// What did not come in as it was.
    pub warnings: Vec<Warning>,
}

/// How many warnings there are of each kind, those with none left out.
pub fn count_warnings(warnings: &[Warning]) -> Vec<(WarningKind, usize)> {
    let count = |kind| {
        warnings
            .iter()
            .filter(|warning| warning.kind == kind)
            .count()
    };
    let counts = WarningKind::ALL.map(|kind| (kind, count(kind)));
    counts.into_iter().filter(|(_, count)| *count > 0).collect()
}

/// An export read by its importer and settled.
pub(crate) struct Settled {
    pub model: Model,
    /// Of each note, the key an older version of the app knew it by.
    pub old_keys: Vec<String>,
    pub warnings: Vec<Warning>,
}

pub(crate) fn settled(
    export: &mut Export,
    importer: &Importer,
    progress: &mut dyn FnMut(usize, usize),
) -> Settled {
    let mut report = Report::new(progress);
    for name in export.left_out() {
        report.add(WarningKind::FileLeftOut, name);
    }
    let model = (importer.read)(export, &mut report);
    let paths: HashSet<&str> = export.paths().iter().map(String::as_str).collect();
    let has = |path: &str| paths.contains(path);
    let mut model = settle(model, &has, &mut report);
    let old_keys = model.notes.iter().map(|note| note.key.clone()).collect();
    if importer.path_keys {
        for note in &mut model.notes {
            note.key = key_with_text(note);
        }
    }
    Settled {
        model,
        old_keys,
        warnings: report.warnings,
    }
}

/// The notes that an earlier import brought in, by their place in `settled`.
fn known<N: Notes>(
    settled: &Settled,
    importer: &Importer,
    notes: &N,
) -> std::result::Result<Vec<bool>, N::Error> {
    let own = settled.model.notes.iter().map(|note| &note.key);
    let keys: HashSet<&String> = own.chain(&settled.old_keys).collect();
    let keys: Vec<String> = keys.into_iter().cloned().collect();
    let mut found = HashSet::new();
    for keys in keys.chunks(KEYS) {
        found.extend(notes.with(|store, _| store.imported(importer.id, keys))?);
    }
    let own = settled.model.notes.iter().zip(&settled.old_keys);
    let mut known: Vec<bool> = own
        .map(|(note, old)| found.contains(&note.key) || found.contains(old))
        .collect();
    if importer.from_html {
        // the text in their keys was written by another version of the app,
        // which made other Markdown of the same page
        let own = settled.model.notes.iter().zip(&settled.old_keys);
        let left = own.zip(&mut known).filter(|(_, known)| !**known);
        let mut left: Vec<_> = left.collect();
        for some in left.chunks_mut(LOOKED_INTO) {
            notes.with(|store, _| {
                for ((note, path), known) in some {
                    **known = is_here(store, importer, note, path)?;
                }
                Ok(())
            })?;
        }
    }
    Ok(known)
}

/// Whether a note an earlier import made of the same path is this one: made
/// at the same time and called the same, or with the same words.
fn is_here(store: &Store, importer: &Importer, note: &Note, path: &str) -> Result<bool> {
    let words = |text: &str| -> String { text.chars().filter(|c| c.is_alphanumeric()).collect() };
    for id in store.imported_at(importer.id, path)? {
        let here = store.note(id)?;
        let same_time = note.created == Some(here.created_at) && note.title == here.title;
        // a line of tags can be over the one that is here
        let own = words(&note.body);
        if same_time || !own.is_empty() && words(&here.body).ends_with(&own) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The folders of an export by their paths, and new ones for the tags of
/// notes that are in none.
struct Folders {
    all: Vec<Folder>,
    /// The path of each folder, by its key.
    paths: HashMap<String, String>,
    /// The key of each path in small letters.
    keys: HashMap<String, String>,
}

impl Folders {
    /// `folders` has parents before what is in them.
    fn new(folders: Vec<Folder>) -> Self {
        let mut own = Self {
            all: Vec::with_capacity(folders.len()),
            paths: HashMap::new(),
            keys: HashMap::new(),
        };
        for folder in folders {
            let above = folder.parent.as_ref().and_then(|key| own.paths.get(key));
            let path = above.map_or_else(
                || folder.name.clone(),
                |above| format!("{above}/{}", folder.name),
            );
            own.keys.insert(path.to_lowercase(), folder.key.clone());
            own.paths.insert(folder.key.clone(), path);
            own.all.push(folder);
        }
        own
    }

    fn path(&self, key: Option<&String>) -> Option<&str> {
        let path = self.paths.get(key?)?;
        (!path.is_empty()).then_some(path)
    }

    /// The folder a tag names, made with those above it when there is none.
    fn for_tag(&mut self, tag: &str) -> Option<String> {
        let mut parent = None;
        let mut path = String::new();
        for name in tag.split('/').map(crate::text::trim) {
            if name.is_empty() {
                continue;
            }
            if !path.is_empty() {
                path.push('/');
            }
            path.push_str(name);
            let small = path.to_lowercase();
            let key = self.keys.get(&small).cloned().unwrap_or_else(|| {
                let key = format!("tag:{small}");
                self.all.push(Folder {
                    key: key.clone(),
                    parent: parent.take(),
                    name: name.to_owned(),
                });
                self.keys.insert(small, key.clone());
                self.paths.insert(key.clone(), path.clone());
                key
            });
            parent = Some(key);
        }
        parent
    }

    /// Those that hold one of `notes`, or a folder that does. `empty` are
    /// the keys of others to make.
    fn needed(self, notes: &[Note], empty: &HashSet<String>) -> Vec<Folder> {
        let parents: HashMap<&String, Option<&String>> = self
            .all
            .iter()
            .map(|folder| (&folder.key, folder.parent.as_ref()))
            .collect();
        let mut needed: HashSet<String> = HashSet::new();
        for start in notes
            .iter()
            .filter_map(|note| note.folder.as_ref())
            .chain(empty)
        {
            let mut key = Some(start);
            while let Some(own) = key.filter(|own| parents.contains_key(own)) {
                if !needed.insert(own.clone()) {
                    break;
                }
                key = parents.get(own).copied().flatten();
            }
        }
        let mut folders = self.all;
        folders.retain(|folder| needed.contains(&folder.key));
        folders
    }
}

/// The folders of `model` that hold no note, not even below them.
fn empty_folders(model: &Model) -> HashSet<String> {
    let mut holds: HashSet<&String> = model
        .notes
        .iter()
        .filter_map(|n| n.folder.as_ref())
        .collect();
    // parents come first, so from the end each has heard of all below it
    for folder in model.folders.iter().rev() {
        if holds.contains(&folder.key) {
            holds.extend(&folder.parent);
        }
    }
    let empty = model
        .folders
        .iter()
        .filter(|folder| !holds.contains(&folder.key));
    empty.map(|folder| folder.key.clone()).collect()
}

impl Preview {
    /// Reads an export with an importer, writing nothing. `tags_line` is
    /// what is put over a note for the tags that are no folder, in the app's
    /// language, with `{tags}` where they go (`import.tagsLine`). `progress`
    /// is told how much is read, of how much.
    ///
    /// # Errors
    ///
    /// Looking for the notes that are here already. What cannot be read of
    /// the export is told in the warnings.
    pub fn read<N: Notes>(
        mut export: Export,
        importer: &'static Importer,
        tags_line: &str,
        notes: &N,
        progress: &mut dyn FnMut(usize, usize),
    ) -> std::result::Result<Self, N::Error> {
        let settled = settled(&mut export, importer, progress);
        let known = known(&settled, importer, notes)?;
        let skipped = known.iter().filter(|known| **known).count();
        let Settled {
            mut model,
            warnings,
            ..
        } = settled;
        // made with the rest, once: a later import has only what is new
        let empty = if importer.empty_folders && skipped == 0 {
            empty_folders(&model)
        } else {
            HashSet::new()
        };
        let mut known = known.into_iter();
        model.notes.retain(|_| !known.next().unwrap_or(false));

        let times = model
            .notes
            .iter()
            .flat_map(|note| [note.created, note.updated]);
        let times = times.flatten().filter(|at| *at != 0);
        let dates = times.clone().min().zip(times.max());
        let first = model.notes.iter().take(SHOWN).map(|note| FirstNote {
            title: note.title.clone(),
            start: snippet(&note.body, SHOWN_LETTERS),
        });
        let first = first.collect();

        let mut folders = Folders::new(model.folders);
        let mut said = HashSet::new();
        for note in &mut model.notes {
            let own = folders.path(note.folder.as_ref());
            let placed = place(own, &note.tags, &note.body, tags_line);
            said.extend(placed.kept.iter().map(|tag| tag.to_lowercase()));
            if note.folder.is_none()
                && let Some(tag) = &placed.folder
            {
                note.folder = folders.for_tag(tag);
            }
            note.body = placed.body;
            note.tags.clear();
        }
        let new_folders = if model.notes.is_empty() {
            Vec::new()
        } else {
            folders.needed(&model.notes, &empty)
        };
        let top = new_folders.iter().filter(|folder| folder.parent.is_none());
        Ok(Self {
            importer,
            counts: Counts {
                notes: model.notes.len(),
                folders: new_folders.len(),
                files: model.notes.iter().map(|note| note.files.len()).sum(),
                tags: said.len(),
                skipped,
            },
            dates,
            folders: top.map(|folder| folder.name.clone()).collect(),
            first,
            warnings,
            export,
            new_folders,
            new_notes: model.notes,
        })
    }

    /// Writes the notes into a new folder named `name`, a batch at a time.
    /// `policy` is that of the server the notes are on, whose refused files
    /// are left out. `progress` is told how many notes are written, of how
    /// many. Once `stop` is set, no other batch is started and what is
    /// written stays.
    ///
    /// # Errors
    ///
    /// Those of making the folder and of writing a batch. The batches before
    /// stay, and another call writes the rest.
    pub fn write<N: Notes>(
        &mut self,
        name: &str,
        policy: Option<&FilesPolicy>,
        notes: &N,
        progress: &mut dyn FnMut(usize, usize),
        stop: &AtomicBool,
    ) -> std::result::Result<Written, N::Error> {
        let total = self.new_notes.len();
        let (root, blobs) =
            notes.with(|store, blobs| Ok((store.begin_import(name)?, blobs.clone())))?;
        let mut place = ImportPlace::new(root);
        let folders = self.new_folders.iter().map(|folder| ImportFolder {
            key: folder.key.clone(),
            parent: folder.parent.clone(),
            name: folder.name.clone(),
        });
        let mut folders: Vec<ImportFolder> = folders.collect();
        let mut warnings = self.warnings.clone();
        let mut done = 0;
        let mut failure = None;
        while !self.new_notes.is_empty() && !stop.load(Ordering::Relaxed) {
            let count = self.new_notes.len().min(BATCH);
            let mut batch = ImportBatch {
                importer: self.importer.id.to_owned(),
                folders: std::mem::take(&mut folders),
                notes: Vec::with_capacity(count),
            };
            for note in &self.new_notes[..count] {
                let mut files = Files {
                    export: &mut self.export,
                    blobs: &blobs,
                    policy,
                    warnings: &mut warnings,
                };
                batch.notes.push(ImportNote {
                    key: note.key.clone(),
                    folder: note.folder.clone(),
                    title: note.title.clone(),
                    body: note.body.clone(),
                    tags: note.tags.clone(),
                    created: note.created,
                    updated: note.updated,
                    pinned: note.pinned,
                    trashed: note.trashed,
                    files: files.stored(note, notes),
                });
            }
            if let Err(err) = notes.with(|store, _| store.import_batch(&mut place, &batch)) {
                failure = Some(err);
                break;
            }
            self.new_notes.drain(..count);
            done += count;
            progress(done, total);
        }
        let ended = notes.with(|store, _| {
            if done == 0 {
                // still marked as under way and empty, its folder goes
                store.discard_left_imports().map(|_| ())
            } else {
                store.end_import(root)
            }
        });
        if let Some(err) = failure {
            self.counts.notes = self.new_notes.len();
            return Err(err);
        }
        ended?;
        Ok(Written {
            folder: (done > 0).then_some(root),
            notes: done,
            skipped: self.counts.skipped,
            stopped: done < total,
            warnings,
        })
    }
}

/// Stores the files of the notes being written.
struct Files<'a> {
    export: &'a mut Export,
    blobs: &'a BlobStore,
    policy: Option<&'a FilesPolicy>,
    warnings: &'a mut Vec<Warning>,
}

impl Files<'_> {
    /// The files of a note, stored. Those refused or unreadable are told.
    fn stored<N: Notes>(&mut self, note: &Note, notes: &N) -> Vec<ImportFile> {
        let mut stored = Vec::with_capacity(note.files.len());
        for file in &note.files {
            match self.store(file, stored.len(), notes) {
                Ok((sha256, size)) => stored.push(ImportFile {
                    name: file.name.clone(),
                    mime: file.mime.clone(),
                    size: i64::try_from(size).unwrap_or(i64::MAX),
                    sha256,
                }),
                Err(why) => self.warnings.push(Warning {
                    kind: WarningKind::FileLeftOut,
                    note: Some(note.title.clone()),
                    detail: file.name.clone(),
                    why: Some(why),
                }),
            }
        }
        stored
    }

    /// Stores a file, the note having `others` already, or says why not.
    fn store<N: Notes>(
        &mut self,
        file: &File,
        others: usize,
        notes: &N,
    ) -> std::result::Result<(String, u64), &'static str> {
        if let Some(policy) = self.policy {
            let most = policy.max_files_per_note;
            if most > 0 && others as u64 >= u64::from(most) {
                return Err("tooManyFiles");
            }
            if !allows(policy, &file.name, &file.mime) {
                return Err("typeRefused");
            }
        }
        let stored = notes.keep(|| match &file.content {
            Content::Entry(path) => self.export.store(path, self.blobs),
            Content::Bytes(bytes) => Ok((self.blobs.put(bytes)?, bytes.len() as u64)),
        });
        let (sha256, size) = stored.map_err(|err| match err {
            Error::NotFound(_) => "missing",
            _ => "unreadable",
        })?;
        match self.policy.map_or(0, |policy| policy.max_file_bytes) {
            0 => Ok((sha256, size)),
            most if size > most => Err("tooLarge"),
            _ => Ok((sha256, size)),
        }
    }
}
