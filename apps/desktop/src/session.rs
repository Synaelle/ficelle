// SPDX-License-Identifier: AGPL-3.0-or-later

//! The notes on this device: where they are, held by one copy of the app at
//! a time, and open.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
    TryLockError,
};

use app_core::blobs::BlobStore;
use app_core::commands;
use app_core::commands::vault::Keys;
use app_core::disk::NativeDisk;
use app_core::store::{PeerDevice, Store};
use app_core::vault::{Encryption, Vault};

use crate::portable::beside_exe;
use crate::unlocking;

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

/// Notes that are open.
pub struct Session {
    pub vault: Vault,
    pub store: Store,
    pub blobs: BlobStore,
    /// The trash past its time waits for a sync to find this device's clock
    /// right, see [`Notes::clock_checked`].
    trash_waits: bool,
}

struct Inner {
    dir: PathBuf,
    /// `None` while they are locked.
    session: Mutex<Option<Session>>,
    /// See [`Notes::copying`].
    copying: RwLock<()>,
    /// Told after each use of the notes: what was written may go to a server.
    used: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Kept as long as the app runs, see [`hold`].
    _held: Option<File>,
}

/// The notes of this device, open or locked, for every window and the threads
/// that save, search and sync.
#[derive(Clone)]
pub struct Notes(Arc<Inner>);

/// How the notes are when the app starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Open {
        /// They were just made.
        first: bool,
        /// A crash cut their encryption short: they are still unencrypted.
        undone: bool,
    },
    Locked,
    /// Notes from before every vault had a password: they are open, and get
    /// one before they show.
    NeedsPassword,
}

/// What opens locked notes.
pub enum Key {
    Password(String),
    Pin(String),
    /// Windows Hello asks.
    Guarded,
}

impl Notes {
    /// Holds the notes in `data` for this copy of the app.
    pub fn find(data: &Path) -> Result<Self, Failure> {
        let dir = data.join("vault");
        std::fs::create_dir_all(data)?;
        let held = hold(&dir)?;
        Ok(Self(Arc::new(Inner {
            dir,
            session: Mutex::new(None),
            copying: RwLock::new(()),
            used: OnceLock::new(),
            _held: held,
        })))
    }

    /// The folder they are in.
    pub fn dir(&self) -> &Path {
        &self.0.dir
    }

    /// Has `told` called after each use of the notes. The first one stays.
    pub fn on_use(&self, told: impl Fn() + Send + Sync + 'static) {
        let _ = self.0.used.set(Box::new(told));
    }

    /// The open notes, or `None`. Held for a moment only, a window may wait.
    pub fn session(&self) -> MutexGuard<'_, Option<Session>> {
        // every write is a transaction: a call that panicked left it whole
        self.0
            .session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Kept by what reads or writes files of the notes without holding them:
    /// they are not encrypted meanwhile, and a file that no note has yet is not
    /// cleaned up. Waits while they are, so never on
    /// the window's thread.
    pub fn copying(&self) -> RwLockReadGuard<'_, ()> {
        // it guards nothing that a call that panicked could leave broken
        self.0
            .copying
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether anything is copying.
    pub fn copies(&self) -> bool {
        matches!(self.0.copying.try_write(), Err(TryLockError::WouldBlock))
    }

    /// Once nothing is copying, and nothing begins to.
    pub fn alone(&self) -> RwLockWriteGuard<'_, ()> {
        self.0
            .copying
            .write()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_open(&self) -> bool {
        self.session().is_some()
    }

    /// Does something with the notes, and tells who listens.
    pub fn with<T>(
        &self,
        run: impl FnOnce(&mut Session) -> app_core::Result<T>,
    ) -> Result<T, Failure> {
        let done = self.quietly(run);
        if let Some(told) = self.0.used.get() {
            told();
        }
        done
    }

    /// The same without telling anyone, for the threads that listen.
    pub fn quietly<T>(
        &self,
        run: impl FnOnce(&mut Session) -> app_core::Result<T>,
    ) -> Result<T, Failure> {
        let mut session = self.session();
        let session = session.as_mut().ok_or_else(locked)?;
        Ok(run(session)?)
    }

    /// The same as the app ends by an error, which may have come while the
    /// notes were in use: it is left then, and waits for another thread a
    /// moment only.
    pub fn at_the_end(&self, run: impl FnOnce(&mut Session) -> app_core::Result<()>) {
        for _ in 0..50 {
            let mut session = match self.0.session.try_lock() {
                Ok(session) => session,
                Err(TryLockError::Poisoned(session)) => session.into_inner(),
                Err(TryLockError::WouldBlock) => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    continue;
                }
            };
            if let Some(session) = session.as_mut() {
                // nobody is left to hear of a failure
                let _ = run(session);
            }
            return;
        }
    }

    fn place(&self) -> String {
        self.dir().display().to_string()
    }

    /// The vault, before anything opens it.
    ///
    /// Nothing is ever made in the place of notes that are damaged or missing
    /// a part: those are a failure that says which.
    pub fn vault(&self) -> Result<Vault, Failure> {
        if Vault::meta_missing(self.dir()) {
            return Err(Failure::new("vaultMissing", self.place()));
        }
        let vault = Vault::open(self.dir()).map_err(|err| match err {
            app_core::Error::Corrupt(_) => Failure::new("vaultDamaged", self.place()),
            err => err.into(),
        })?;
        if vault.notes_missing() {
            return Err(Failure::new("notesMissing", self.place()));
        }
        if !writable(self.dir()) {
            return Err(Failure::new("readOnly", self.place()));
        }
        Ok(vault)
    }

    /// Opens the notes that need no password, made here when there are none.
    pub fn start(&self) -> Result<Start, Failure> {
        if !Vault::exists(self.dir()) && !Vault::meta_missing(self.dir()) {
            let (vault, store) =
                Vault::create_on(Arc::new(NativeDisk), self.dir(), Encryption::Off)?;
            self.open(vault, store)?;
            return Ok(Start::Open {
                first: true,
                undone: false,
            });
        }
        let vault = self.vault()?;
        if !vault.is_encrypted() {
            let undone = vault.encryption_undone();
            let store = vault.unlock_plain()?;
            self.open(vault, store)?;
            return Ok(Start::Open {
                first: false,
                undone,
            });
        }
        if vault.has_password() {
            return Ok(Start::Locked);
        }
        let store = commands::vault::unlock(&vault, None, &unlocking::keys())?;
        self.open(vault, store)?;
        Ok(Start::NeedsPassword)
    }

    /// Opens locked notes. It takes a moment, or waits for someone: never on
    /// the window's thread.
    pub fn unlock(&self, key: &Key) -> Result<(), Failure> {
        self.unlock_with(key, &unlocking::keys())
    }

    /// The same with what `keys` has kept for them.
    pub fn unlock_with(&self, key: &Key, keys: &Keys<'_>) -> Result<(), Failure> {
        let vault = self.vault()?;
        let store = match key {
            Key::Password(password) => commands::vault::unlock(&vault, Some(password), keys)?,
            Key::Pin(pin) => commands::vault::unlock_with_pin(&vault, pin, keys)?,
            Key::Guarded => {
                let guarded = keys
                    .guarded
                    .as_ref()
                    .ok_or_else(|| Failure::new("unsupported", "no Windows Hello here"))?;
                vault.unlock_with_device(guarded)?
            }
        };
        self.open(vault, store)
    }

    /// Takes in an unlocked store, without what a last run left behind.
    pub fn open(&self, vault: Vault, mut store: Store) -> Result<(), Failure> {
        // a clock set ahead would empty the trash early, and pass that on to
        // the other devices: with some, only a sync that found the clock
        // right does
        let syncs = store.server_linked()? || store.peer_devices()?.iter().any(PeerDevice::active);
        if !syncs {
            store.purge_expired_trash()?;
        }
        store.discard_blank_notes()?;
        store.discard_left_imports()?;
        let blobs = vault.blobs(&mut store)?;
        *self.session() = Some(Session {
            vault,
            store,
            blobs,
            trash_waits: syncs,
        });
        if let Some(told) = self.0.used.get() {
            told();
        }
        Ok(())
    }

    /// Closes the notes, and with them every key in the memory.
    pub fn close(&self) -> Option<Session> {
        self.session().take()
    }

    /// Forgets the files taken off their note more than `keep` milliseconds
    /// ago, and deletes what no note has any more. False when a file is
    /// copied, which no note may have yet: another time will do.
    pub fn clean_files(&self, keep: i64) -> Result<bool, Failure> {
        // held to the end: storing one waits meanwhile
        let _alone = match self.0.copying.try_write() {
            Ok(alone) => alone,
            Err(TryLockError::Poisoned(alone)) => alone.into_inner(),
            Err(TryLockError::WouldBlock) => return Ok(false),
        };
        self.quietly(|s| {
            s.store.forget_removed_files(keep)?;
            s.blobs.remove_unreferenced(&s.store.referenced_blobs()?)?;
            Ok(true)
        })
    }

    /// No sync found this device's clock right yet, and one has to.
    pub fn waits_for_clock(&self) -> bool {
        self.session().as_ref().is_some_and(|s| s.trash_waits)
    }

    /// A sync found this device's clock right: the trash past its time that
    /// waited for it goes. How many notes went.
    pub fn clock_checked(&self) -> Result<usize, Failure> {
        self.quietly(|s| {
            if std::mem::take(&mut s.trash_waits) {
                s.store.purge_expired_trash()
            } else {
                Ok(0)
            }
        })
    }
}

fn locked() -> Failure {
    Failure::new("locked", "the notes are locked")
}

/// The folder this build keeps everything in, one for each identity: a build
/// for tests never opens someone's notes. It is the one the app before had.
pub fn data_dir() -> Option<PathBuf> {
    // tests run on notes of their own
    if let Some(dir) = given_dir().or_else(beside_exe) {
        return Some(dir);
    }
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| Some(std::env::home_dir()?.join(".local/share")))
    };
    Some(base?.join(app_brand::IDENTIFIER))
}

/// The folder a test keeps everything in.
pub fn given_dir() -> Option<PathBuf> {
    let given = std::env::var_os("APP_DATA_DIR").filter(|_| tested());
    given.map(PathBuf::from)
}

/// A build that a script can use, which reads how to run from its
/// environment.
pub fn tested() -> bool {
    cfg!(debug_assertions) || cfg!(feature = "driver")
}

/// Where this build keeps files it can do without.
pub fn cache_dir() -> PathBuf {
    if let Some(dir) = given_dir() {
        return dir.join("cache");
    }
    if let Some(dir) = beside_exe() {
        return dir;
    }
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
}

/// Where copies of files opened in other apps go.
pub fn opened_dir() -> PathBuf {
    cache_dir().join("opened")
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
        Err(fs::TryLockError::WouldBlock) => Err(Failure::new(
            "openElsewhere",
            "the notes are open in another copy of the app",
        )),
        Err(fs::TryLockError::Error(_)) => Ok(None),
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

/// The notes in `data`, open, for the tests of what uses them.
#[cfg(test)]
pub fn open(data: &Path) -> Result<Notes, Failure> {
    let mut found = Notes::find(data);
    // on Linux a program that another test starts has every open file for a
    // moment, and with them the lock that was let go of here
    for _ in 0..20 {
        if found
            .as_ref()
            .is_err_and(|failure| failure.kind == "openElsewhere")
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
            found = Notes::find(data);
        }
    }
    let notes = found?;
    notes.start()?;
    Ok(notes)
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
    fn encrypted_notes_wait_for_their_password() {
        let data = tempfile::tempdir().unwrap();
        let notes = open(data.path()).unwrap();
        let session = notes.close().unwrap();
        drop(session.blobs);
        let encrypted = commands::vault::encrypt(session.vault, session.store, Some("cedar"), None);
        drop(encrypted.map_err(|failed| failed.error).unwrap());
        assert_eq!(notes.start().unwrap(), Start::Locked);
        assert_eq!(notes.with(|_| Ok(())).err().unwrap().kind, "locked");
        let wrong = notes.unlock(&Key::Password("oak".into()));
        assert_eq!(wrong.err().unwrap().kind, "wrongPassword");
        notes.unlock(&Key::Password("cedar".into())).unwrap();
        assert!(notes.is_open());
        drop(notes.close());
        assert!(!notes.is_open());
    }

    #[test]
    fn a_removed_file_goes_after_a_while_and_one_being_stored_stays() {
        let data = tempfile::tempdir().unwrap();
        let notes = open(data.path()).unwrap();
        let blobs = notes.with(|s| Ok(s.blobs.clone())).unwrap();
        let note = notes
            .with(|s| s.store.create_note(&NewNote::default()))
            .unwrap();
        let copying = notes.copying();
        let sha = blobs.put(b"a scan").unwrap();
        assert!(!notes.clean_files(0).unwrap());
        assert!(blobs.has(&sha).unwrap());
        let file = notes
            .with(|s| {
                s.store
                    .add_attachment(note.id, "a.pdf", "application/pdf", 6, &sha)
            })
            .unwrap();
        drop(copying);
        assert!(notes.clean_files(0).unwrap());
        assert!(blobs.has(&sha).unwrap());
        notes.with(|s| s.store.remove_attachment(file.id)).unwrap();
        // taken off a moment ago, it is kept
        assert!(notes.clean_files(60_000).unwrap());
        assert!(blobs.has(&sha).unwrap());
        assert!(notes.clean_files(-1).unwrap());
        assert!(!blobs.has(&sha).unwrap());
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
