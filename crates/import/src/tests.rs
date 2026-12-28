// SPDX-License-Identifier: AGPL-3.0-or-later

//! Exports as each app writes them, cut down to what matters, read as the
//! app would read them. The exports are made here, in a folder of their own
//! or as an archive.

mod family;
mod pages;
mod writing;

use std::io::{Cursor, Write as _};
use std::sync::Mutex;

use app_core::blobs::BlobStore;
use app_core::import::source::Source;
use app_core::store::Store;
use app_core::vault::{Encryption, Vault};

use crate::model::{Note, Warning};
use crate::preview::{Settled, settled};
use crate::{Export, Notes, detect};

/// When the files of the exports last changed, 2025-01-01.
const CHANGED: i64 = 1_735_689_600_000;

/// An export named `name`, of files by their path.
fn export(name: &str, files: &[(&str, &[u8])]) -> Export {
    let mut tar = tar::Builder::new(Vec::new());
    for (path, bytes) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(bytes.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(u64::try_from(CHANGED / 1000).unwrap());
        tar.append_data(&mut header, path, *bytes).unwrap();
    }
    let bytes = tar.into_inner().unwrap();
    Export::of(
        Source::open_file(Cursor::new(bytes), "export.tar").unwrap(),
        name,
    )
}

/// The same as a zip, which can have folders (they end with a `/`) and
/// paths that lead out of it.
fn zipped(files: &[(&str, &[u8])]) -> Export {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    for (path, bytes) in files {
        if path.ends_with('/') {
            zip.add_directory(*path, options).unwrap();
        } else {
            zip.start_file(*path, options).unwrap();
            zip.write_all(bytes).unwrap();
        }
    }
    let bytes = zip.finish().unwrap().into_inner();
    Export::of(
        Source::open_file(Cursor::new(bytes), "export.zip").unwrap(),
        "export.zip",
    )
}

/// Reads an export that is known as one of `app`.
fn read(mut export: Export, app: &str) -> Settled {
    let importer = detect(&export).unwrap();
    assert_eq!(importer.id, app);
    settled(&mut export, importer, &mut |_, _| {})
}

fn note<'a>(read: &'a Settled, title: &str) -> &'a Note {
    let notes = &read.model.notes;
    let titles = || notes.iter().map(|note| &note.title).collect::<Vec<_>>();
    let found = notes.iter().find(|note| note.title == title);
    found.unwrap_or_else(|| panic!("no note {title}, only {:?}", titles()))
}

fn titles(read: &Settled) -> Vec<&str> {
    let mut titles: Vec<_> = read.model.notes.iter().map(|n| n.title.as_str()).collect();
    titles.sort_unstable();
    titles
}

fn folder_names(read: &Settled) -> Vec<&str> {
    read.model.folders.iter().map(|f| f.name.as_str()).collect()
}

fn files(note: &Note) -> Vec<&str> {
    note.files.iter().map(|file| file.name.as_str()).collect()
}

/// The warnings as `kind detail`, sorted.
fn told(warnings: &[Warning]) -> Vec<String> {
    let mut told: Vec<_> = warnings
        .iter()
        .map(|warning| {
            let line = format!("{} {}", warning.kind.key(), warning.detail);
            line.trim_end().to_owned()
        })
        .collect();
    told.sort_unstable();
    told
}

/// Notes of a test, in a folder that goes with it.
struct Vaulted {
    open: Mutex<(Store, BlobStore)>,
    _dir: tempfile::TempDir,
}

impl Vaulted {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (vault, mut store) = Vault::create(dir.path(), Encryption::Off).unwrap();
        let blobs = vault.blobs(&mut store).unwrap();
        Self {
            open: Mutex::new((store, blobs)),
            _dir: dir,
        }
    }
}

impl Notes for Vaulted {
    type Error = app_core::Error;

    fn with<T>(
        &self,
        step: impl FnOnce(&mut Store, &BlobStore) -> app_core::Result<T>,
    ) -> app_core::Result<T> {
        let mut open = self.open.lock().unwrap();
        let (store, blobs) = &mut *open;
        step(store, blobs)
    }
}
