// SPDX-License-Identifier: AGPL-3.0-or-later

//! The files of the notes: the pass with the server after each round (see
//! [`app_core::sync::files`]), a file fetched when a note needs it, from the
//! server or a paired device, and those no note has any more taken away.

use std::time::{Duration, Instant};

use app_core::sync::engine::{RemoteError, SyncError};
use app_core::sync::files::{FileError, FilePart};
use app_protocol::files::{FileState, encode_name};

use super::http::{Answer, HttpError};
use super::progress::Shown;
use super::{News, Sync, Vault, wire};
use crate::session::Failure;

/// Files up to this size come with the rounds, larger ones when opened.
pub const AUTO_FETCH: u64 = 10 * 1024 * 1024;
/// Removed files are cleaned up here this often.
const CLEAN_EVERY: Duration = Duration::from_hours(6);
/// How long a removed file is kept here without a server to say.
const KEEP_DAYS: u32 = 30;

/// A file call's failure, sorted for the transfer: the network as for the
/// notes, the file missing, or refused with the server's code.
pub(super) fn file_error(err: HttpError) -> FileError {
    match err {
        HttpError::Offline(why) | HttpError::Certificate(why) => {
            FileError::Remote(RemoteError::Offline(why))
        }
        HttpError::Api { status: 401, .. } => FileError::Remote(RemoteError::SignedOut),
        HttpError::Api { status: 404, .. } => FileError::Missing,
        HttpError::Api { status, body } if status >= 500 || status == 429 => {
            FileError::Remote(RemoteError::Offline(format!("{status} {}", body.error)))
        }
        HttpError::Api { body, .. } => FileError::Refused(body.error),
    }
}

pub(super) fn answer(result: Result<Answer, HttpError>) -> Result<FileState, FileError> {
    result
        .map_err(file_error)?
        .parse()
        .map_err(|e| FileError::Refused(e.to_string()))
}

pub(super) fn part_headers(part: &FilePart<'_>) -> Vec<(&'static str, String)> {
    let range = if part.total == 0 {
        "bytes */0".to_owned()
    } else {
        format!(
            "bytes {}-{}/{}",
            part.start,
            part.start + part.bytes.len() as u64 - 1,
            part.total
        )
    };
    let mut headers = vec![("content-range", range)];
    if let Some((name, mime)) = part.declared {
        headers.push(("x-file-name", encode_name(name)));
        headers.push(("x-file-type", mime.to_owned()));
    }
    headers
}

/// A pass at least this often, files a round of the notes did not ask for.
const PASS_EVERY: Duration = Duration::from_mins(5);
/// After a pass that failed (offline, signed out), the next one waits.
const AFTER_FAILURE: Duration = Duration::from_secs(20);
/// With no server, the first look for files to clean up waits this long: the
/// app has better to do as it opens.
const FIRST_LOOK: Duration = Duration::from_secs(30);

/// The files thread: a pass after each round of the notes (and every few
/// minutes), on its own, so a large file never holds up the notes. Uploads
/// resume where they stopped, so a pass cut off loses little.
pub(super) fn run(sync: &Sync) {
    let mut longest = FIRST_LOOK;
    loop {
        {
            let mut shared = sync.lock();
            let since = Instant::now();
            while !shared.files_wanted && since.elapsed() < longest {
                shared = sync
                    .shared
                    .1
                    .wait_timeout(shared, longest)
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .0;
            }
            shared.files_wanted = false;
        }
        longest = PASS_EVERY;
        // paired devices send each other their files by themselves
        let server = sync.notes.quietly(|s| s.store.server_linked());
        if matches!(server, Ok(false)) {
            if !sync.notes.waits_for_clock() {
                clean_when_due(sync);
            }
            continue;
        }
        let linked = sync
            .notes
            .quietly(|s| Ok(s.store.sync_link()?.is_some_and(|l| l.tokens.is_some())))
            .unwrap_or(false);
        // a device whose clock is off does not sync files either
        if !linked || sync.clock_off() {
            continue;
        }
        let done = wire(sync).and_then(|mut remote| after_round(sync, &mut remote));
        match done {
            Ok(fetched) => {
                sync.tell(News::FilesPassed);
                if fetched {
                    sync.tell(News::FilesArrived);
                }
            }
            Err(err) => {
                eprintln!("files: {err}");
                std::thread::sleep(AFTER_FAILURE);
            }
        }
    }
}

/// The files pass, and now and then the clean up of files removed long
/// enough ago. Returns whether files arrived.
fn after_round(sync: &Sync, wire: &mut super::Wire<'_>) -> Result<bool, SyncError> {
    let blobs = sync
        .notes
        .quietly(|s| Ok(s.blobs.clone()))
        .map_err(|_| RemoteError::Offline("the notes are locked".into()))?;
    let done = app_core::sync::files::transfer(
        &Vault(sync),
        &blobs,
        wire,
        AUTO_FETCH,
        &mut Shown::new(sync),
    )?;
    // or the clean up takes the last file for one still on its way
    wire.copying = None;
    clean_when_due(sync);
    Ok(done.fetched > 0)
}

/// Forgets attachments removed longer ago than the account keeps them, then
/// the files nothing refers to any more, once in a while.
fn clean_when_due(sync: &Sync) {
    let days = {
        let shared = sync.lock();
        if shared.cleaned.is_some_and(|t| t.elapsed() < CLEAN_EVERY) {
            return;
        }
        shared
            .files
            .as_ref()
            .map_or(KEEP_DAYS, |info| info.policy.retention_days)
    };
    let keep = i64::from(days) * 24 * 60 * 60 * 1000;
    match sync.notes.clean_files(keep) {
        // something is being attached: the next pass looks again
        Ok(false) => {}
        Ok(true) => sync.lock().cleaned = Some(Instant::now()),
        Err(err) => eprintln!("cleaning up files: {} ({})", err.detail, err.kind),
    }
}

/// Fetches a file a note uses from the server, now.
pub(super) fn fetch(sync: &Sync, sha256: &str) -> Result<(), Failure> {
    let mut remote = wire(sync).map_err(|e| match e {
        SyncError::Remote(RemoteError::SignedOut) => Failure::new("signedOut", "sign in again"),
        e => Failure::new("offline", e.to_string()),
    })?;
    // after the wire: it tells whether they were encrypted since
    let blobs = sync.notes.quietly(|s| Ok(s.blobs.clone()))?;
    let mut shown = Shown::new(sync);
    app_core::sync::files::fetch(&Vault(sync), &blobs, &mut remote, sha256, &mut shown).map_err(
        |e| match e {
            FileError::Missing => {
                Failure::new("notSynced", "the server does not have this file yet")
            }
            FileError::Remote(RemoteError::SignedOut) => Failure::new("signedOut", "sign in again"),
            FileError::Remote(other) => Failure::new("offline", other.to_string()),
            FileError::Refused(why) => Failure::new("refused", why),
        },
    )
}

#[cfg(test)]
mod tests {
    use app_core::store::{NewLink, Tokens};
    use app_core::sync::engine::Remote;
    use app_protocol::e2ee::AccountKind;

    use super::*;
    use crate::protecting::encrypt;
    use crate::session::open;

    #[test]
    fn a_pass_ends_when_the_notes_are_encrypted_under_it() {
        let dir = tempfile::tempdir().unwrap();
        let notes = open(dir.path()).unwrap();
        let link = NewLink {
            // nothing listens there
            server: "http://127.0.0.1:9".into(),
            account_id: "a".into(),
            username: "ann".into(),
            kind: AccountKind::Standard,
            master_key: None,
            device_id: "d".into(),
            tokens: Tokens {
                access: "a".into(),
                access_expires_at: i64::MAX,
                refresh: "r".into(),
                refresh_expires_at: i64::MAX,
            },
        };
        notes.with(|s| s.store.sync_set_link(&link)).unwrap();
        let sync = Sync::new(notes.clone(), async_channel::unbounded().0);
        let mut remote = wire(&sync).unwrap();
        let sent = |remote: &mut super::super::Wire<'_>| {
            let part = FilePart {
                start: 0,
                total: 1,
                bytes: b"a",
                declared: None,
            };
            let sent = remote.put_file("a", part).unwrap_err().to_string();
            let fetched = remote.get_file("a").err().unwrap().to_string();
            remote.copying = None;
            [sent, fetched].map(|why| why.contains("encrypted meanwhile"))
        };
        assert_eq!(sent(&mut remote), [false, false]);
        encrypt(&notes, "cedar").unwrap();
        assert_eq!(sent(&mut remote), [true, true]);
        // the next one has them as they are
        assert_eq!(sent(&mut wire(&sync).unwrap()), [false, false]);
    }
}
