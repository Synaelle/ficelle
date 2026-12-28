// SPDX-License-Identifier: AGPL-3.0-or-later

//! Files on their way to and from the server, for the windows: those of the
//! files pass and of each fetch the person asked for, told a few times a
//! second at most.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use app_core::sync::files::{Moving, Progress};

use super::{News, Sync};

/// The windows hear of bytes moving at most this often. A file starting or
/// ending is told at once.
const TELL_EVERY: Duration = Duration::from_millis(250);

/// What each pass or fetch going on heard last.
#[derive(Default)]
pub struct Transfers {
    inner: Mutex<Heard>,
}

#[derive(Default)]
struct Heard {
    /// By the number of the pass or fetch.
    files: BTreeMap<u32, Vec<Moving>>,
    next: u32,
    told_at: Option<Instant>,
    /// How many files were told of last, so that a start or an end goes at
    /// once.
    told: usize,
}

impl Heard {
    /// Every file moving, each once: a file the pass and a fetch both move
    /// shows as the first heard.
    fn merged(&self) -> Vec<Moving> {
        let mut out: Vec<Moving> = Vec::new();
        for file in self.files.values().flatten() {
            if !out.iter().any(|f| f.sha256 == file.sha256) {
                out.push(file.clone());
            }
        }
        out
    }
}

impl Transfers {
    fn heard(&self) -> MutexGuard<'_, Heard> {
        // only progress: a panic mid update leaves numbers the next one corrects
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A pass or a fetch telling how its files go. What it told is taken back
/// when it is dropped, however the call ended.
pub struct Shown<'a> {
    sync: &'a Sync,
    id: u32,
}

impl<'a> Shown<'a> {
    pub fn new(sync: &'a Sync) -> Self {
        let mut heard = sync.transfers.heard();
        let id = heard.next;
        heard.next = heard.next.wrapping_add(1);
        heard.files.insert(id, Vec::new());
        Self { sync, id }
    }

    fn tell(&self, change: impl FnOnce(&mut Heard)) {
        let mut heard = self.sync.transfers.heard();
        change(&mut heard);
        let files = heard.merged();
        let due =
            files.len() != heard.told || heard.told_at.is_none_or(|t| t.elapsed() >= TELL_EVERY);
        if !due {
            return;
        }
        heard.told = files.len();
        heard.told_at = Some(Instant::now());
        // told while it is held: what two of them say arrives in order
        self.sync.tell(News::Moving(files));
    }
}

impl Progress for Shown<'_> {
    fn files(&mut self, moving: &[Moving]) {
        let id = self.id;
        self.tell(|heard| {
            if let Some(files) = heard.files.get_mut(&id) {
                files.clear();
                files.extend_from_slice(moving);
            }
        });
    }
}

impl Drop for Shown<'_> {
    fn drop(&mut self) {
        let id = self.id;
        self.tell(|heard| {
            heard.files.remove(&id);
        });
    }
}
