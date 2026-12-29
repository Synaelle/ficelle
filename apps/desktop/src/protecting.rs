// SPDX-License-Identifier: AGPL-3.0-or-later

//! What encrypts the notes and changes how they open. All of it hashes a
//! password, writes the whole database again or waits for a person, so none
//! of it is for the window's thread.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use app_core::clock::{Clock, SystemClock};
use app_core::commands::vault::{self, Keys, VaultStatus, Way};
use app_core::crypto::KdfParams;
use app_core::disk::NativeDisk;
use app_core::vault::Vault;

use crate::session::{Failure, Notes};

/// One of these at a time: the vault read while it is being encrypted would
/// be taken for one that a crash cut short.
static CHANGING: Mutex<()> = Mutex::new(());

fn changing() -> MutexGuard<'static, ()> {
    // it guards files, which a call that panicked leaves as a crash would
    CHANGING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How the notes open, and what this device can do.
pub fn status(notes: &Notes, keys: &Keys<'_>) -> Result<VaultStatus, Failure> {
    let _changing = changing();
    let vault = Vault::open(notes.dir())?;
    Ok(VaultStatus::of(&vault, notes.is_open(), keys))
}

/// The open notes read how they are kept again, after it changed.
fn refresh(notes: &Notes) -> Result<(), Failure> {
    let read = notes.quietly(|s| {
        s.vault = s.vault.reopen()?;
        Ok(())
    });
    match read {
        // they locked meanwhile, and read it as they open
        Err(failure) if failure.kind == "locked" => Ok(()),
        read => read,
    }
}

/// Encrypts the open notes with `password`. One that fails leaves them open
/// as they were.
pub fn encrypt(notes: &Notes, password: &str) -> Result<(), Failure> {
    let _changing = changing();
    // a file on its way into the notes would land in them unencrypted
    let _alone = notes.alone();
    let session = notes
        .close()
        .ok_or_else(|| Failure::new("locked", "the notes are locked"))?;
    drop(session.blobs);
    match vault::encrypt(session.vault, session.store, Some(password), None) {
        Ok((vault, store)) => notes.open(vault, store)?,
        Err(failed) => {
            if let Some((vault, store)) = failed.open {
                notes.open(vault, store)?;
            }
            return Err(failed.error.into());
        }
    }
    // a backup that cannot take it says so by itself at its next run
    let _ = to_backups(notes, password);
    Ok(())
}

/// What proves the right to change how the notes open: their password, or
/// `None` when Windows Hello asks.
pub type Proof<'a> = Option<&'a str>;

/// Changes how the notes open day to day. The password stays when the quick
/// way fails.
pub fn set_way(
    notes: &Notes,
    way: Way,
    proof: Proof<'_>,
    pin: Option<&str>,
    keys: &Keys<'_>,
) -> Result<(), Failure> {
    let _changing = changing();
    let mut vault = Vault::open(notes.dir())?;
    let (_, kept) = vault::set_way(&mut vault, way, proof, None, pin, keys)?;
    refresh(notes)?;
    Ok(kept?)
}

/// Forgets what Windows Hello opened the notes with, once it answers no more:
/// it changed on this device.
pub fn forget_hello(notes: &Notes, keys: &Keys<'_>) -> Result<(), Failure> {
    let _changing = changing();
    let vault = Vault::open(notes.dir())?;
    match &keys.guarded {
        Some(guarded) => Ok(vault.forget_on_device(guarded)?),
        None => Ok(()),
    }
}

/// Gives notes from before every vault had a password their first one. What
/// comes of forgetting the ways before it is apart: the password is in force
/// all the same.
pub fn give_password(
    notes: &Notes,
    password: &str,
    keys: &Keys<'_>,
) -> Result<Result<(), Failure>, Failure> {
    let _changing = changing();
    let mut vault = Vault::open(notes.dir())?;
    let new = Some(password.to_owned());
    let (_, kept) = vault::set_way(&mut vault, Way::Password, None, new, None, keys)?;
    refresh(notes)?;
    let _ = to_backups(notes, password);
    Ok(kept.map_err(Failure::from))
}

/// Changes the password. What comes of telling the backups is apart: the new
/// password is in force all the same.
pub fn change_password(
    notes: &Notes,
    old: &str,
    new: &str,
) -> Result<Result<(), Failure>, Failure> {
    let _changing = changing();
    let mut vault = Vault::open(notes.dir())?;
    vault.change_password(old, new, KdfParams::DEFAULT)?;
    refresh(notes)?;
    Ok(to_backups(notes, new))
}

/// Makes a recovery key, to be shown once. An earlier one opens nothing any
/// more.
pub fn create_recovery(
    notes: &Notes,
    proof: Proof<'_>,
    keys: &Keys<'_>,
) -> Result<String, Failure> {
    let _changing = changing();
    let mut vault = Vault::open(notes.dir())?;
    let code = vault::create_recovery(&mut vault, proof, keys)?;
    refresh(notes)?;
    Ok(code)
}

pub fn remove_recovery(notes: &Notes, proof: Proof<'_>, keys: &Keys<'_>) -> Result<(), Failure> {
    let _changing = changing();
    let mut vault = Vault::open(notes.dir())?;
    vault::remove_recovery(&mut vault, proof, keys)?;
    refresh(notes)
}

/// Opens locked notes with their recovery key, and gives them another
/// password.
pub fn recover(notes: &Notes, code: &str, new: &str, keys: &Keys<'_>) -> Result<(), Failure> {
    let _changing = changing();
    let mut vault = notes.vault()?;
    let store = vault::recover(&mut vault, code, new, keys)?;
    notes.open(vault, store)?;
    let _ = to_backups(notes, new);
    Ok(())
}

/// Moves the notes to a folder beside, which it gives back, so that new ones
/// can be made. Nothing is deleted: a damaged database still has most notes
/// for whoever can read it. The keys kept for them stay, they open them if
/// they are put back.
pub fn set_aside(notes: &Notes) -> Result<PathBuf, Failure> {
    let _changing = changing();
    drop(notes.close());
    Ok(Vault::set_aside_on(
        &NativeDisk,
        notes.dir(),
        SystemClock.now(),
    )?)
}

/// The next backups are sealed with the new password.
fn to_backups(notes: &Notes, password: &str) -> Result<(), Failure> {
    crate::backups::protect(notes, password)
}

#[cfg(test)]
mod tests {
    use app_core::error::{Error, Result as Done};
    use app_core::keystore::{Authenticator, GuardedKeyStore, KeyStore, MemoryKeyStore};
    use app_core::model::{NoteScope, NoteSort};
    use app_core::store::NewNote;
    use zeroize::Zeroizing;

    use super::*;
    use crate::session::{Key, Start, open};

    /// Says yes, in the place of Windows Hello.
    struct Agrees;

    impl Authenticator for Agrees {
        fn available(&self) -> bool {
            true
        }
        fn seal(&self, _: &str, secret: &[u8]) -> Done<Vec<u8>> {
            Ok(secret.iter().map(|byte| byte ^ 0x5a).collect())
        }
        fn open(&self, _: &str, sealed: &[u8]) -> Done<Zeroizing<Vec<u8>>> {
            Ok(Zeroizing::new(
                sealed.iter().map(|byte| byte ^ 0x5a).collect(),
            ))
        }
        fn remove(&self, _: &str) -> Done<()> {
            Ok(())
        }
    }

    /// Says no: the person closed the question.
    struct Refuses;

    impl Authenticator for Refuses {
        fn available(&self) -> bool {
            true
        }
        fn seal(&self, _: &str, _: &[u8]) -> Done<Vec<u8>> {
            Err(Error::Cancelled)
        }
        fn open(&self, _: &str, _: &[u8]) -> Done<Zeroizing<Vec<u8>>> {
            Err(Error::Cancelled)
        }
        fn remove(&self, _: &str) -> Done<()> {
            Ok(())
        }
    }

    fn keys<'a>(store: &'a MemoryKeyStore, asks: &'a dyn Authenticator) -> Keys<'a> {
        Keys {
            device: Some(store),
            guarded: Some(GuardedKeyStore::new(asks, store as &dyn KeyStore)),
        }
    }

    /// Notes with one in them, encrypted with "cedar".
    fn encrypted(dir: &std::path::Path) -> Notes {
        let notes = open(dir).unwrap();
        let note = NewNote {
            title: "Weekly plan".into(),
            ..NewNote::default()
        };
        notes.with(|s| s.store.create_note(&note)).unwrap();
        encrypt(&notes, "cedar").unwrap();
        notes
    }

    fn titles(notes: &Notes) -> Vec<String> {
        notes
            .with(|s| s.store.list_notes(NoteScope::All, NoteSort::UpdatedDesc))
            .unwrap()
            .into_iter()
            .map(|note| note.title)
            .collect()
    }

    #[test]
    fn encrypted_notes_stay_open_and_open_again_with_their_password() {
        let dir = tempfile::tempdir().unwrap();
        let notes = encrypted(dir.path());
        assert_eq!(titles(&notes), ["Weekly plan"]);
        drop(notes.close());
        assert_eq!(notes.start().unwrap(), Start::Locked);
        notes.unlock(&Key::Password("cedar".into())).unwrap();
        assert_eq!(titles(&notes), ["Weekly plan"]);
    }

    #[test]
    fn windows_hello_opens_the_notes_and_the_password_still_does() {
        let dir = tempfile::tempdir().unwrap();
        let store = MemoryKeyStore::default();
        let notes = encrypted(dir.path());
        set_way(
            &notes,
            Way::Guarded,
            Some("cedar"),
            None,
            &keys(&store, &Agrees),
        )
        .unwrap();
        assert_eq!(
            status(&notes, &keys(&store, &Agrees)).unwrap().way,
            Way::Guarded
        );
        drop(notes.close());
        let refused = notes.unlock_with(&Key::Guarded, &keys(&store, &Refuses));
        assert_eq!(refused.unwrap_err().kind, "cancelled");
        notes
            .unlock_with(&Key::Guarded, &keys(&store, &Agrees))
            .unwrap();
        assert_eq!(titles(&notes), ["Weekly plan"]);
        drop(notes.close());
        notes
            .unlock_with(&Key::Password("cedar".into()), &keys(&store, &Agrees))
            .unwrap();
        // it asks in the place of the password
        let code = create_recovery(&notes, None, &keys(&store, &Agrees)).unwrap();
        assert_eq!(code.split('-').count(), 8);
        let refused = remove_recovery(&notes, None, &keys(&store, &Refuses));
        assert_eq!(refused.unwrap_err().kind, "cancelled");
        assert!(status(&notes, &keys(&store, &Agrees)).unwrap().recovery);
        // it changed on this device: another way can be chosen again
        forget_hello(&notes, &keys(&store, &Agrees)).unwrap();
        assert_eq!(
            status(&notes, &keys(&store, &Agrees)).unwrap().way,
            Way::Password
        );
    }

    #[test]
    fn notes_are_not_encrypted_while_a_file_is_on_its_way_in() {
        let dir = tempfile::tempdir().unwrap();
        let notes = open(dir.path()).unwrap();
        let copying = notes.copying();
        std::thread::scope(|scope| {
            let done = scope.spawn(|| encrypt(&notes, "cedar"));
            std::thread::sleep(std::time::Duration::from_millis(100));
            assert!(!done.is_finished());
            assert!(!notes.quietly(|s| Ok(s.vault.is_encrypted())).unwrap());
            drop(copying);
            done.join().unwrap().unwrap();
        });
        assert!(notes.quietly(|s| Ok(s.vault.is_encrypted())).unwrap());
    }

    #[test]
    fn a_pin_has_five_tries_and_then_the_password_is_needed() {
        let dir = tempfile::tempdir().unwrap();
        let store = MemoryKeyStore::default();
        let keys = keys(&store, &Agrees);
        let notes = encrypted(dir.path());
        set_way(&notes, Way::Pin, Some("cedar"), Some("482915"), &keys).unwrap();
        drop(notes.close());
        let pin = |pin: &str| notes.unlock_with(&Key::Pin(pin.into()), &keys);
        assert_eq!(pin("111111").unwrap_err().kind, "wrongPassword");
        assert_eq!(status(&notes, &keys).unwrap().pin_tries_left, Some(4));
        pin("482915").unwrap();
        drop(notes.close());
        for _ in 0..4 {
            assert_eq!(pin("111111").unwrap_err().kind, "wrongPassword");
        }
        assert_eq!(pin("111111").unwrap_err().kind, "notRemembered");
        assert_eq!(pin("482915").unwrap_err().kind, "notRemembered");
        assert_eq!(status(&notes, &keys).unwrap().way, Way::Password);
    }

    #[test]
    fn a_wrong_proof_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = MemoryKeyStore::default();
        let keys = keys(&store, &Agrees);
        let notes = encrypted(dir.path());
        let way = set_way(&notes, Way::Pin, Some("oak"), Some("482915"), &keys);
        assert_eq!(way.unwrap_err().kind, "wrongPassword");
        assert_eq!(status(&notes, &keys).unwrap().way, Way::Password);
        let changed = change_password(&notes, "oak", "birch");
        assert_eq!(changed.unwrap_err().kind, "wrongPassword");
        drop(notes.close());
        notes
            .unlock_with(&Key::Password("cedar".into()), &keys)
            .unwrap();
    }

    #[test]
    fn notes_this_device_opened_alone_get_a_password() {
        let dir = tempfile::tempdir().unwrap();
        let store = MemoryKeyStore::default();
        let keys = keys(&store, &Agrees);
        let notes = open(dir.path()).unwrap();
        let session = notes.close().unwrap();
        drop(session.blobs);
        let old = vault::encrypt(session.vault, session.store, None, Some(&store));
        let (vault, opened) = old.map_err(|failed| failed.error).unwrap();
        notes.open(vault, opened).unwrap();
        assert_eq!(status(&notes, &keys).unwrap().way, Way::Device);
        give_password(&notes, "cedar", &keys).unwrap().unwrap();
        assert_eq!(status(&notes, &keys).unwrap().way, Way::Password);
        drop(notes.close());
        notes
            .unlock_with(&Key::Password("cedar".into()), &keys)
            .unwrap();
    }

    #[test]
    fn a_forgotten_password_is_replaced_with_the_recovery_key() {
        let dir = tempfile::tempdir().unwrap();
        let store = MemoryKeyStore::default();
        let keys = keys(&store, &Agrees);
        let notes = encrypted(dir.path());
        let old = create_recovery(&notes, Some("cedar"), &keys).unwrap();
        let code = create_recovery(&notes, Some("cedar"), &keys).unwrap();
        set_way(&notes, Way::Pin, Some("cedar"), Some("482915"), &keys).unwrap();
        drop(notes.close());
        assert!(recover(&notes, &old, "birch", &keys).is_err());
        assert!(!notes.is_open());
        recover(&notes, &code.to_lowercase(), "birch", &keys).unwrap();
        assert_eq!(titles(&notes), ["Weekly plan"]);
        // the PIN belonged to whoever forgot
        assert_eq!(status(&notes, &keys).unwrap().way, Way::Password);
        drop(notes.close());
        notes
            .unlock_with(&Key::Password("birch".into()), &keys)
            .unwrap();
    }

    #[test]
    fn notes_set_aside_make_room_and_lose_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let notes = encrypted(dir.path());
        let aside = set_aside(&notes).unwrap();
        assert!(aside.join("notes.db").is_file());
        assert!(matches!(
            notes.start().unwrap(),
            Start::Open { first: true, .. }
        ));
        assert!(titles(&notes).is_empty());
        let old = Vault::open(&aside).unwrap();
        assert!(old.unlock_with_password("cedar").is_ok());
    }
}
