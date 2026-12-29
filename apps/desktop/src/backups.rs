// SPDX-License-Identifier: AGPL-3.0-or-later

//! Automatic backups: a backup file of the notes made in a folder on a
//! schedule, the newest few kept, and restored from that folder. The runs
//! happen while the notes are open. A run holds the notes only to read what
//! to back up, they stay usable while the file is written.

use std::collections::BTreeSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use app_core::auto_backup::{self, AutoBackups, DEFAULT_KEEP, MAX_KEEP};
use app_core::backup::{Backup, write_backup_data};
use app_core::clock::{Clock, SystemClock, Timestamp};
use app_core::crypto::KdfParams;
use app_core::repo::{BackupStatus, Schedule};
use app_core::store::RestoreReport;
use app_core::vault::Vault;
use gpui_kit::{AnyWindowHandle, App, AppContext, Context, Entity, Global, Task, Window};
use jiff::civil;
use jiff::tz::TimeZone;

use crate::dialogs::ask;
use crate::errors::{Shown, shown};
use crate::hub::{HubEvent, Stage, hub};
use crate::session::{self, Failure, Notes};
use crate::settings::{self, prefs};
use crate::text::{count, fill, t};
use crate::workspace::Toast;

/// How long a partial file may go unwritten before a run takes it for one a
/// crash left.
const PARTIAL_KEPT: Duration = Duration::from_hours(1);

/// The first look at the schedule comes once the notes are open and shown.
const FIRST_LOOK: Duration = Duration::from_secs(20);
/// How often the schedule is looked at.
const LOOK_AGAIN: Duration = Duration::from_mins(5);
/// A failed run is tried again after this, whatever the schedule, in
/// milliseconds as [`Schedule::period_ms`].
const RETRY: i64 = 30 * 60_000;
/// How often the person is told that backups are late.
const WARN_EVERY: i64 = 24 * 60 * 60_000;

/// This device's backups, without their password.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    /// `None` when they are off.
    pub config: Option<Config>,
    pub status: BackupStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The folder that was chosen.
    pub folder: String,
    pub schedule: Schedule,
    pub keep: u32,
}

/// A backup file in the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub name: String,
    pub size: u64,
    /// Made by itself, else put there by hand.
    pub automatic: bool,
}

impl Made {
    /// When it was made, from the name it gave itself in local time.
    pub fn at(&self) -> Option<Timestamp> {
        if !self.automatic {
            return None;
        }
        let ending = 1 + app_brand::BACKUP_EXTENSION.len();
        let named = self.name.len().checked_sub(ending)?;
        let time = self.name.get(named.checked_sub(17)?..named)?;
        let time = civil::DateTime::strptime("%Y-%m-%d-%H%M%S", time).ok()?;
        let at = time.to_zoned_datetime(TimeZone::system()).ok()?;
        Some(at.timestamp().as_millisecond())
    }
}

fn now() -> Timestamp {
    SystemClock.now()
}

// --- the folder

/// The folder the files are in: the chosen one, or one of its own inside it.
#[derive(Debug)]
struct Place {
    dir: PathBuf,
}

/// Whether `name` is a backup file's, and never a path.
fn is_backup(name: &str) -> bool {
    !name.starts_with('.')
        && !name.contains(['/', '\\'])
        && name
            .strip_suffix(app_brand::BACKUP_EXTENSION)
            .is_some_and(|name| name.ends_with('.'))
}

/// A folder that is there and refused is not one without backups.
fn refused(err: std::io::Error) -> Failure {
    match err.kind() {
        std::io::ErrorKind::PermissionDenied => Failure::new("unreadable", err.to_string()),
        // a drive that is not plugged in
        std::io::ErrorKind::NotFound => Failure::new("notFound", err.to_string()),
        _ => err.into(),
    }
}

/// Deletes a file, which may be gone already.
fn remove(path: &Path) -> Result<(), Failure> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(refused(err)),
        _ => Ok(()),
    }
}

impl Place {
    fn of(folder: &str) -> Result<Self, Failure> {
        if folder.trim().is_empty() {
            return Err(Failure::new("invalid", "choose a folder"));
        }
        let chosen = PathBuf::from(folder);
        let name = app_core::repo::folder_name(folder);
        // the snapshot backups of earlier versions had their settings there
        let own = chosen.join("config").is_file()
            || chosen.file_name().is_some_and(|own| own == name.as_str());
        Ok(Self {
            dir: if own { chosen } else { chosen.join(name) },
        })
    }

    fn entries(&self) -> Result<Vec<std::fs::DirEntry>, Failure> {
        match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries.map(|entry| entry.map_err(refused)).collect(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(err) => Err(refused(err)),
        }
    }

    /// The backup files there, those made by themselves first and the newest
    /// of them on top.
    fn list(&self) -> Result<Vec<Made>, Failure> {
        let entries = self.entries()?.into_iter();
        let mut made: Vec<_> = entries
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                is_backup(&name).then(|| Made {
                    size: entry.metadata().map_or(0, |own| own.len()),
                    automatic: auto_backup::is_automatic(&name),
                    name,
                })
            })
            .collect();
        made.sort_by(|a, b| b.automatic.cmp(&a.automatic).then(b.name.cmp(&a.name)));
        Ok(made)
    }

    /// Writes the file `name`, beside it first and then renamed: a run that
    /// fails leaves no half backup.
    fn write<T>(
        &self,
        name: &str,
        put: impl FnOnce(&mut File) -> app_core::Result<T>,
    ) -> Result<T, Failure> {
        std::fs::create_dir_all(&self.dir).map_err(refused)?;
        let path = self.dir.join(name);
        let partial = self.dir.join(format!("{name}.partial"));
        let mut file = File::create(&partial).map_err(refused)?;
        let written = put(&mut file)
            .and_then(|filled| {
                file.sync_all()?;
                Ok(filled)
            })
            .and_then(|filled| {
                // Windows renames no file that is open
                drop(file);
                std::fs::rename(&partial, &path)?;
                app_core::disk::sync_folder_of(&path)?;
                Ok(filled)
            });
        if written.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
        Ok(written?)
    }

    /// Removes the partial files of runs a crash cut short, each as large as
    /// a whole backup. One written to in the last hour stays: another device
    /// may be writing it into a shared folder.
    fn clean_partial(&self) -> Result<(), Failure> {
        let left = format!(".{}.partial", app_brand::BACKUP_EXTENSION);
        for entry in self.entries()? {
            let written = entry.metadata().and_then(|own| own.modified()).ok();
            let age = written.and_then(|at| at.elapsed().ok());
            let stale = age.is_some_and(|age| age >= PARTIAL_KEPT);
            if stale && entry.file_name().to_string_lossy().ends_with(&left) {
                remove(&entry.path())?;
            }
        }
        Ok(())
    }

    fn open(&self, name: &str) -> Result<File, Failure> {
        if !is_backup(name) {
            return Err(Failure::new("invalid", "not a backup file"));
        }
        File::open(self.dir.join(name)).map_err(refused)
    }

    fn delete(&self, name: &str) -> Result<(), Failure> {
        remove(&self.dir.join(name))
    }
}

/// Where the files of a chosen folder go, to show it.
pub fn place_of(folder: &str) -> PathBuf {
    Place::of(folder).map_or_else(|_| PathBuf::from(folder), |place| place.dir)
}

/// The system's folder for documents. The notes of a test have one of their
/// own: nothing of a test goes to the person's.
fn documents() -> Option<PathBuf> {
    if let Some(own) = session::given_dir() {
        return Some(own.join("Documents"));
    }
    let named = std::env::var_os("XDG_DOCUMENTS_DIR")
        .filter(|_| cfg!(not(windows)))
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute());
    named
        .or_else(dirs::document_dir)
        // a desktop that names none
        .or_else(|| Some(std::env::home_dir()?.join("Documents")))
}

// --- files that no note has yet

/// Files stored for an import or a restore while the app runs, by their
/// hash. Their notes come after them, and a cleanup of the files no note
/// uses took them in between.
static PUT: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Those files. Held while one is stored and while a cleanup runs, so that
/// neither sees the other half done.
pub fn put_for_imports() -> MutexGuard<'static, BTreeSet<String>> {
    // a set of names, sound whatever stopped while it was held
    PUT.lock().unwrap_or_else(PoisonError::into_inner)
}

// --- what is done to them, away from the window

fn view(notes: &Notes) -> Result<View, Failure> {
    let (config, status) =
        notes.quietly(|s| Ok((s.store.auto_backups()?, s.store.backup_status()?)))?;
    Ok(View {
        config: config.map(|own| Config {
            folder: own.folder,
            schedule: own.schedule,
            keep: own.keep,
        }),
        status,
    })
}

fn config(notes: &Notes) -> Result<AutoBackups, Failure> {
    notes
        .quietly(|s| s.store.auto_backups())?
        .ok_or_else(|| Failure::new("notFound", "backups are not set up"))
}

fn unprotected() -> Failure {
    Failure::new(
        "unprotected",
        "the notes have a password, the backups need it",
    )
}

/// Turns automatic backups on in `folder`. Encrypted notes give their
/// password here, checked: the files are sealed with it.
pub fn turn_on(notes: &Notes, folder: &str, password: &str) -> Result<(), Failure> {
    let encrypted = notes.quietly(|s| Ok(s.vault.is_encrypted()))?;
    let password = if encrypted {
        if password.is_empty() {
            return Err(unprotected());
        }
        // opened beside the notes: the check takes a moment
        Vault::open(notes.dir())?.key_with_password(password)?;
        Some(password.to_owned())
    } else {
        None
    };
    // one that cannot be read fails now, not at the first run
    Place::of(folder)?.list()?;
    notes.quietly(|s| {
        let old = s.store.auto_backups()?;
        s.store.set_auto_backups(Some(&AutoBackups {
            folder: folder.to_owned(),
            schedule: old.as_ref().map_or(Schedule::Daily, |old| old.schedule),
            keep: old.as_ref().map_or(DEFAULT_KEEP, |old| old.keep),
            since: old.and_then(|old| old.since),
            password,
        }))?;
        // a new place, which has no past
        s.store.set_backup_status(&BackupStatus::default())
    })
}

/// Turns them on for notes that were just made. The folder may have those of
/// notes that were lost, which stay.
fn turn_on_first(notes: &Notes, folder: &str) -> Result<(), Failure> {
    turn_on(notes, folder, "")?;
    notes.quietly(|s| {
        let Some(mut config) = s.store.auto_backups()? else {
            return Ok(());
        };
        config.since = Some(now());
        s.store.set_auto_backups(Some(&config))
    })
}

/// When to back up and how many files to keep. `None` leaves either as it is.
pub fn set(notes: &Notes, schedule: Option<Schedule>, keep: Option<u32>) -> Result<(), Failure> {
    notes.quietly(|s| {
        let Some(mut config) = s.store.auto_backups()? else {
            return Ok(());
        };
        config.schedule = schedule.unwrap_or(config.schedule);
        config.keep = keep.unwrap_or(config.keep).clamp(1, MAX_KEEP);
        s.store.set_auto_backups(Some(&config))
    })
}

/// Stops backing up. The files stay where they are.
pub fn turn_off(notes: &Notes) -> Result<(), Failure> {
    notes.quietly(|s| s.store.set_auto_backups(None))
}

/// The notes got a password, or another one: the next backups are sealed
/// with it. Those made before keep the one they were made with, so the next
/// run makes a file even when no note changed.
pub fn protect(notes: &Notes, password: &str) -> Result<(), Failure> {
    notes.quietly(|s| {
        let Some(mut config) = s.store.auto_backups()? else {
            return Ok(());
        };
        config.password = Some(password.to_owned());
        s.store.set_auto_backups(Some(&config))?;
        let mut status = s.store.backup_status()?;
        status.last_digest = None;
        s.store.set_backup_status(&status)
    })
}

/// Backs up now: a new file when something changed since the last one, then
/// the files beyond those kept go.
fn run(notes: &Notes) -> Result<(), Failure> {
    let begun = notes.quietly(|s| {
        let mut status = s.store.backup_status()?;
        status.last_run_at = Some(now());
        s.store.set_backup_status(&status)
    });
    let done = begun.and_then(|()| write(notes));
    if let Err(failure) = &done {
        // the notes may be locked by now: whoever asked is told either way
        let _ = notes.quietly(|s| {
            let mut status = s.store.backup_status()?;
            status.last_error = Some(failure.detail.clone());
            status.last_error_kind = Some(failure.kind.to_owned());
            s.store.set_backup_status(&status)
        });
    }
    done
}

fn write(notes: &Notes) -> Result<(), Failure> {
    let _copying = notes.copying();
    let config = config(notes)?;
    // read with the notes held, written without
    let (encrypted, data, blobs, last) = notes.quietly(|s| {
        Ok((
            s.vault.is_encrypted(),
            s.store.backup_data()?,
            s.blobs.clone(),
            s.store.backup_status()?.last_digest,
        ))
    })?;
    if encrypted && config.password.is_none() {
        return Err(unprotected());
    }
    let mut here = Vec::new();
    for sha in data.file_hashes() {
        if blobs.has(&sha)? {
            here.push(sha);
        }
    }
    here.sort();
    let digest = auto_backup::digest(&data, &here)?;
    let place = Place::of(&config.folder)?;
    place.clean_partial()?;
    let mut damaged = None;
    // nothing changed since the last one, which is still there
    let there = place.list()?.iter().any(|made| made.automatic);
    if !there || last.as_deref() != Some(&digest) {
        let at = now();
        let zone = jiff::Timestamp::from_millisecond(at)
            .map_or(0, |at| TimeZone::system().to_offset(at).seconds());
        let name = auto_backup::file_name(at, zone.into());
        let manifest = place.write(&name, |file| {
            write_backup_data(
                &data,
                &blobs,
                file,
                config.password.as_deref(),
                KdfParams::DEFAULT,
            )
        })?;
        damaged = Some(manifest.damaged);
        // those of the notes before these stay: they may be all that is left
        let first = config
            .since
            .map(|since| auto_backup::file_name(since, zone.into()));
        let names: Vec<_> = place
            .list()?
            .into_iter()
            .map(|made| made.name)
            .filter(|name| first.as_ref().is_none_or(|first| name >= first))
            .collect();
        for gone in auto_backup::beyond(&names, config.keep) {
            place.delete(&gone)?;
        }
    }
    let sizes: Vec<_> = place
        .list()?
        .into_iter()
        .filter_map(|made| made.automatic.then_some(made.size))
        .collect();
    notes.quietly(|s| {
        // another folder or password was given meanwhile: this run was not
        // one of those
        let own = s.store.auto_backups()?;
        let same =
            |own: AutoBackups| own.folder == config.folder && own.password == config.password;
        if !own.is_some_and(same) {
            return Ok(());
        }
        let mut status = s.store.backup_status()?;
        status.last_success_at = Some(now());
        status.last_error = None;
        status.last_error_kind = None;
        status.last_digest = Some(digest);
        if let Some(damaged) = damaged {
            status.damaged = damaged;
        }
        status.files = sizes.len() as u64;
        status.stored_bytes = sizes.iter().sum();
        s.store.set_backup_status(&status)
    })
}

/// The backup files in the folder.
pub fn list(notes: &Notes) -> Result<Vec<Made>, Failure> {
    Place::of(&config(notes)?.folder)?.list()
}

/// The backups made by themselves that open without a password.
fn unencrypted(notes: &Notes) -> Result<Vec<String>, Failure> {
    let place = Place::of(&config(notes)?.folder)?;
    let plain = |name: &String| {
        let sealed = place
            .open(name)
            .and_then(|mut file| Ok(app_core::backup::is_encrypted_file(&mut file)?));
        // one that cannot be read is nothing to delete unasked
        matches!(sealed, Ok(false))
    };
    let made = place.list()?.into_iter().filter(|made| made.automatic);
    Ok(made.map(|made| made.name).filter(plain).collect())
}

fn delete(notes: &Notes, names: &[String]) -> Result<(), Failure> {
    let place = Place::of(&config(notes)?.folder)?;
    names.iter().try_for_each(|name| place.delete(name))
}

/// Puts back a backup file of the folder. `password` is for one made with
/// another than the notes have now.
pub fn restore(
    notes: &Notes,
    name: &str,
    password: Option<&str>,
) -> Result<RestoreReport, Failure> {
    let config = config(notes)?;
    let file = Place::of(&config.folder)?.open(name)?;
    let password = password.or(config.password.as_deref());
    bring_back(notes, &mut Backup::open_file(file, password)?)
}

/// Puts a backup back: what is missing here comes back, what is here stays.
/// Its files go first, without the notes held, since they take the longest.
pub fn bring_back(notes: &Notes, backup: &mut Backup) -> Result<RestoreReport, Failure> {
    let _copying = notes.copying();
    let data = backup.data()?;
    put_for_imports().extend(data.file_hashes());
    let ids: Vec<_> = data.notes.iter().map(|note| note.id).collect();
    let (present, blobs) =
        notes.quietly(|s| Ok((s.store.notes_present(&ids)?, s.blobs.clone())))?;
    backup.bring_files(&data, &present, &blobs)?;
    let has = |sha: &str| blobs.has(sha).unwrap_or(false);
    notes.with(|s| s.store.restore_backup(&data, &has))
}

// --- the schedule

/// Whether a run is due.
fn due(view: &View, now: Timestamp) -> bool {
    let period = view
        .config
        .as_ref()
        .and_then(|own| own.schedule.period_ms());
    let passed = |since: Option<Timestamp>, least| since.is_none_or(|at| now - at >= least);
    period.is_some_and(|period| {
        passed(view.status.last_success_at, period)
            && passed(view.status.last_run_at, period.min(RETRY))
    })
}

/// Whether no run went through for two periods, or for one since the first
/// was tried.
fn overdue(view: &View, now: Timestamp) -> bool {
    let period = view
        .config
        .as_ref()
        .and_then(|own| own.schedule.period_ms());
    let status = &view.status;
    period.is_some_and(
        |period| match (status.last_success_at, status.last_run_at) {
            (Some(success), _) => now - success >= 2 * period,
            (None, Some(run)) => now - run >= period,
            (None, None) => false,
        },
    )
}

/// Why a backup failed, in words.
pub fn said(failure: &Failure) -> Shown {
    let own = match failure.kind {
        "notFound" => t("backups.notThere"),
        "wrongPassword" => t("backups.wrongPassword"),
        "unprotected" => t("backups.unprotected"),
        "unreadable" => fill("backups.unreadable", &[("app", app_brand::DISPLAY_NAME)]),
        _ => return shown(failure, "BACKUP"),
    };
    Shown {
        reason: own,
        ..shown(failure, "BACKUP")
    }
}

/// The attachments a backup left out, their file on this device damaged.
pub fn damaged(names: &[String]) -> Shown {
    let failure = Failure::new("damagedFile", "");
    Shown {
        reason: count(
            "backup.damaged",
            names.len(),
            &[("files", &names.join(", "))],
        ),
        ..shown(&failure, "BACKUP")
    }
}

/// Why the last run failed. The kinds a run can fail with are known, one of
/// an older version is not.
pub fn last_failure(status: &BackupStatus) -> Option<Shown> {
    const KINDS: [&str; 13] = [
        "corrupt",
        "crypto",
        "database",
        "diskFull",
        "file",
        "invalid",
        "locked",
        "notFound",
        "notesDamaged",
        "tooLarge",
        "unprotected",
        "unreadable",
        "wrongPassword",
    ];
    let detail = status.last_error.as_ref()?;
    let kind = status.last_error_kind.as_deref().unwrap_or_default();
    let kind = KINDS.into_iter().find(|own| *own == kind);
    Some(said(&Failure::new(kind.unwrap_or("unknown"), detail)))
}

fn toast(text: gpui_kit::SharedString, code: Option<gpui_kit::SharedString>) -> Toast {
    Toast {
        from: t("backups.title"),
        text,
        code,
        undo: None,
    }
}

/// A failure in `area` as a message from what the text `from` names.
pub fn toast_of(from: &str, failure: &Failure, area: &str) -> Toast {
    let why = shown(failure, area);
    Toast {
        from: t(from),
        ..toast(why.reason, why.code)
    }
}

/// The backups as the pages show them, and their schedule.
pub struct Backups {
    /// As it was read last, `None` while the notes are locked.
    pub view: Option<View>,
    /// One run at a time.
    pub running: bool,
    looks: Task<()>,
}

struct Shared(Entity<Backups>);

impl Global for Shared {}

/// The one keeper of the backups.
pub fn backups(cx: &App) -> Entity<Backups> {
    cx.global::<Shared>().0.clone()
}

/// Makes it, after the hub and before the hub opens the notes.
pub fn init(cx: &mut App) {
    let hub = hub(cx);
    let own = cx.new(|cx| {
        cx.subscribe(&hub, |this: &mut Backups, hub, event, cx| match event {
            HubEvent::Stage if *hub.read(cx).stage() == Stage::Open => this.start(cx),
            HubEvent::Stage => {
                this.looks = Task::ready(());
                this.view = None;
                cx.notify();
            }
            HubEvent::FirstStart => this.first_start(cx),
        })
        .detach();
        Backups {
            view: None,
            running: false,
            looks: Task::ready(()),
        }
    });
    cx.set_global(Shared(own));
}

impl Backups {
    /// Looks at the schedule soon and every few minutes, while the notes are
    /// open.
    fn start(&mut self, cx: &mut Context<Self>) {
        self.refresh(cx).detach();
        self.looks = cx.spawn(async move |this, cx| {
            let mut wait = FIRST_LOOK;
            loop {
                cx.background_executor().timer(wait).await;
                wait = LOOK_AGAIN;
                let Ok(read) = this.update(cx, Self::refresh) else {
                    return;
                };
                read.await;
                if this.update(cx, Self::look).is_err() {
                    return;
                }
            }
        });
    }

    /// Reads them again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let Some(notes) = hub(cx).read(cx).notes() else {
            return Task::ready(());
        };
        let read = cx.background_executor().spawn(async move { view(&notes) });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                // locked meanwhile: the next opening reads them
                this.view = read.ok();
                cx.notify();
            });
        })
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(view) = &self.view else {
            return;
        };
        let now = now();
        let late = overdue(view, now);
        if due(view, now) && !self.running {
            self.run_scheduled(late, cx);
        } else if late {
            Self::warn(now, cx);
        }
    }

    /// A run nobody waits for: a failure is told in a message. `late` when
    /// no backup went through for a while, which this one may end.
    fn run_scheduled(&mut self, late: bool, cx: &mut Context<Self>) {
        self.run(cx, move |done, cx| match done {
            // whoever locked the notes knows
            Err(failure) if failure.kind != "locked" => {
                tell(&failure, cx);
                if late {
                    Self::warn(now(), cx);
                }
            }
            _ => {}
        });
    }

    /// Says that no backup went through for a while, once a day at most.
    fn warn(now: Timestamp, cx: &mut App) {
        let warned = prefs(cx).backup_overdue_warned;
        if warned.is_some_and(|at| now - at < WARN_EVERY) {
            return;
        }
        settings::change(cx, |prefs| prefs.backup_overdue_warned = Some(now));
        let text = t("backups.overdue");
        hub(cx).update(cx, |hub, cx| hub.say(toast(text, None), cx));
    }

    /// Backs up now, then does `then` with how it went.
    pub fn run(
        &mut self,
        cx: &mut Context<Self>,
        then: impl FnOnce(Result<(), Failure>, &mut App) + 'static,
    ) {
        let notes = hub(cx).read(cx).notes();
        let Some(notes) = notes.filter(|_| !self.running) else {
            let failure = Failure::new("invalid", "a backup is running already");
            return cx.defer(move |cx| then(Err(failure), cx));
        };
        self.running = true;
        cx.notify();
        let ran = cx.background_executor().spawn(async move { run(&notes) });
        cx.spawn(async move |this, cx| {
            let done = ran.await;
            let read = this.update(cx, |this, cx| {
                this.running = false;
                this.refresh(cx)
            });
            if let Ok(read) = read {
                read.await;
            }
            cx.update(|cx| then(done, cx));
        })
        .detach();
    }

    /// The notes have another password: a backup now, when they are on a
    /// schedule, so that one opens with it.
    pub fn run_after_password_change(&mut self, cx: &mut Context<Self>) {
        let read = self.refresh(cx);
        cx.spawn(async move |this, cx| {
            read.await;
            let _ = this.update(cx, |this, cx| {
                let own = this.view.as_ref().and_then(|view| view.config.as_ref());
                if own.is_some_and(|own| own.schedule != Schedule::Off) {
                    this.run_scheduled(false, cx);
                }
            });
        })
        .detach();
    }

    /// The notes were just encrypted: a backup now that nobody else can read,
    /// then the question whether those from before go.
    pub fn run_after_encryption(&mut self, window: &Window, cx: &mut Context<Self>) {
        let window = window.window_handle();
        let read = self.refresh(cx);
        cx.spawn(async move |this, cx| {
            read.await;
            let _ = this.update(cx, |this, cx| {
                if this.view.as_ref().is_none_or(|view| view.config.is_none()) {
                    return;
                }
                this.run(cx, move |done, cx| match done {
                    Ok(()) => ask_plain(window, cx),
                    Err(failure) => tell(&failure, cx),
                });
            });
        })
        .detach();
    }

    /// The notes were just made: backups are on from the start, in the
    /// system's folder for documents. The first look makes the first file.
    fn first_start(&mut self, cx: &mut Context<Self>) {
        let Some(notes) = hub(cx).read(cx).notes() else {
            return;
        };
        let turned_on = cx.background_executor().spawn(async move {
            let folder = documents()
                .ok_or_else(|| Failure::new("notFound", "the system names no documents folder"))?;
            turn_on_first(&notes, &folder.to_string_lossy())
        });
        cx.spawn(async move |this, cx| {
            let done = turned_on.await;
            let _ = this.update(cx, |this, cx| {
                this.refresh(cx).detach();
                // the notes open all the same
                if let Err(failure) = done {
                    tell(&failure, cx);
                }
            });
        })
        .detach();
    }
}

/// Asks whether the backups that open without a password go, when there are.
fn ask_plain(window: AnyWindowHandle, cx: &mut App) {
    let Some(notes) = hub(cx).read(cx).notes() else {
        return;
    };
    let own = notes.clone();
    let found = cx
        .background_executor()
        .spawn(async move { unencrypted(&own) });
    cx.spawn(async move |cx| {
        let found = match found.await {
            Ok(found) if found.is_empty() => return,
            Ok(found) => found,
            Err(failure) => return cx.update(|cx| tell(&failure, cx)),
        };
        // a window closed meanwhile asks nothing
        let _ = window.update(cx, |_, window, cx| {
            let question = t("backups.deletePlain");
            ask(
                question,
                t("common.delete"),
                true,
                window,
                cx,
                move |_, cx| {
                    let (notes, found) = (notes.clone(), found.clone());
                    let gone = cx
                        .background_executor()
                        .spawn(async move { delete(&notes, &found) });
                    cx.spawn(async move |cx| {
                        let gone = gone.await;
                        cx.update(|cx| {
                            if let Err(failure) = gone {
                                hub(cx).update(cx, |hub, cx| {
                                    hub.say(toast_of("backups.title", &failure, "BACKUP"), cx);
                                });
                            }
                            let own = backups(cx);
                            own.update(cx, |own, cx| own.refresh(cx).detach());
                        });
                    })
                    .detach();
                },
            );
        });
    })
    .detach();
}

/// Says in a message that a backup failed.
fn tell(failure: &Failure, cx: &mut App) {
    let why = said(failure);
    let text = fill("backups.failed", &[("error", &why.reason)]);
    hub(cx).update(cx, |hub, cx| hub.say(toast(text, why.code), cx));
}

#[cfg(test)]
mod tests;
