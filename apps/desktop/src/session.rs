// SPDX-License-Identifier: AGPL-3.0-or-later

//! The notes on this device: where they are, held by one copy of the app at
//! a time, and open.

use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use app_core::blobs::BlobStore;
use app_core::disk::NativeDisk;
use app_core::store::{PeerDevice, Store};
use app_core::vault::{Encryption, Vault};

/// A failure as the app says it: its kind, and the words of what failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// Names the reason in the language files.
    pub kind: &'static str,
    pub detail: String,
}

impl Failure {
    pub fn new(kind: &'static str, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }
}

impl From<app_core::Error> for Failure {
    fn from(err: app_core::Error) -> Self {
        Self::new(err.kind(), err.to_string())
    }
}

impl From<std::io::Error> for Failure {
    fn from(err: std::io::Error) -> Self {
        app_core::Error::from(err).into()
    }
}

/// The open notes.
pub struct Session {
    pub store: Store,
    pub blobs: BlobStore,
}

/// The open notes, for the threads that save and search while the window
/// goes on.
#[derive(Clone)]
pub struct Notes {
    session: Arc<Mutex<Session>>,
    /// Kept as long as the notes are open, see [`hold`].
    _held: Arc<Option<File>>,
}

impl Notes {
    /// Does something with the notes.
    pub fn with<T>(
        &self,
        run: impl FnOnce(&mut Session) -> app_core::Result<T>,
    ) -> Result<T, Failure> {
        // every write is a transaction: a call that panicked left it whole
        let mut session = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(run(&mut session)?)
    }
}

/// The folder this build keeps everything in, one for each identity: a build
/// for tests never opens someone's notes. It is the one the app before had.
pub fn data_dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| Some(std::env::home_dir()?.join(".local/share")))
    };
    // tests run on notes of their own
    let given = std::env::var_os("APP_DATA_DIR").filter(|_| cfg!(debug_assertions) || driven());
    given
        .map(PathBuf::from)
        .or_else(|| Some(base?.join(app_brand::IDENTIFIER)))
}

/// A build that a script can use.
fn driven() -> bool {
    cfg!(feature = "driver")
}

/// Where copies of files opened in other apps go.
pub fn opened_dir() -> PathBuf {
    let cache = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| Some(std::env::home_dir()?.join(".cache")))
    };
    cache
        .unwrap_or_else(std::env::temp_dir)
        .join(app_brand::IDENTIFIER)
        .join("opened")
}

/// Holds the notes for this process: two copies of the app on the same notes
/// write over each other's changes. The file is beside the notes' folder,
/// which a reset deletes. Where the system cannot lock files at all, the app
/// runs without it.
fn hold(dir: &Path) -> Result<Option<File>, Failure> {
    let path = dir.with_extension("lock");
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path);
    let Ok(file) = file else { return Ok(None) };
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Err(Failure::new(
            "openElsewhere",
            "the notes are open in another copy of the app",
        )),
        Err(TryLockError::Error(_)) => Ok(None),
    }
}

/// Whether the folder can be written in: notes on a disk that is read-only
/// or full would open and then lose what is typed.
fn writable(dir: &Path) -> bool {
    let probe = dir.join(".write-check");
    let made = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    made
}

/// Opens the notes in `data`, made there when there are none yet.
///
/// Nothing is ever made in the place of notes that are damaged, missing a
/// part or encrypted: those are a failure that says which.
pub fn open(data: &Path) -> Result<Notes, Failure> {
    let dir = data.join("vault");
    std::fs::create_dir_all(data)?;
    let held = hold(&dir)?;
    let place = || dir.display().to_string();
    if Vault::meta_missing(&dir) {
        return Err(Failure::new("vaultMissing", place()));
    }
    let (vault, mut store) = if Vault::exists(&dir) {
        let vault = Vault::open(&dir).map_err(|err| match err {
            app_core::Error::Corrupt(_) => Failure::new("vaultDamaged", place()),
            err => err.into(),
        })?;
        if vault.notes_missing() {
            return Err(Failure::new("notesMissing", place()));
        }
        if !writable(&dir) {
            return Err(Failure::new("readOnly", place()));
        }
        if vault.is_encrypted() {
            return Err(Failure::new("encrypted", place()));
        }
        let store = vault.unlock_plain()?;
        (vault, store)
    } else {
        Vault::create_on(Arc::new(NativeDisk), &dir, Encryption::Off)?
    };
    // a clock set ahead would empty the trash early, and pass that on to the
    // other devices: with some, only a sync that found the clock right does
    let syncs = store.server_linked()? || store.peer_devices()?.iter().any(PeerDevice::active);
    if !syncs {
        store.purge_expired_trash()?;
    }
    store.discard_blank_notes()?;
    store.discard_left_imports()?;
    let blobs = vault.blobs(&mut store)?;
    Ok(Notes {
        session: Arc::new(Mutex::new(Session { store, blobs })),
        _held: Arc::new(held),
    })
}

#[cfg(test)]
mod tests {
    use app_core::store::NewNote;

    use super::*;

    #[test]
    fn notes_are_made_once_and_open_again() {
        let data = tempfile::tempdir().unwrap();
        let notes = open(data.path()).unwrap();
        let made = NewNote {
            title: "Weekly plan".into(),
            ..NewNote::default()
        };
        let id = notes.with(|s| s.store.create_note(&made)).unwrap().id;
        drop(notes);
        let notes = open(data.path()).unwrap();
        assert_eq!(
            notes.with(|s| s.store.note(id)).unwrap().title,
            "Weekly plan"
        );
    }

    #[test]
    fn a_second_copy_of_the_app_is_told_so() {
        let data = tempfile::tempdir().unwrap();
        let notes = open(data.path()).unwrap();
        assert_eq!(open(data.path()).err().unwrap().kind, "openElsewhere");
        drop(notes);
        assert!(open(data.path()).is_ok());
    }

    #[test]
    fn nothing_is_made_in_the_place_of_damaged_notes() {
        let data = tempfile::tempdir().unwrap();
        drop(open(data.path()).unwrap());
        let vault = data.path().join("vault");
        let file = vault.join("notes.db");
        assert!(file.is_file());
        std::fs::remove_file(&file).unwrap();
        assert_eq!(open(data.path()).err().unwrap().kind, "notesMissing");
        assert!(!file.exists());
        std::fs::write(vault.join("vault.json"), "{").unwrap();
        assert_eq!(open(data.path()).err().unwrap().kind, "vaultDamaged");
    }
}
