// SPDX-License-Identifier: AGPL-3.0-or-later

use std::io::Write;
use std::time::SystemTime;

use app_core::commands;
use app_core::store::NewNote;
use tempfile::TempDir;

use super::*;
use crate::session::open;

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// A moment to count back from.
const NOW: i64 = 100 * DAY;

// --- the folder

#[test]
fn a_folder_takes_files_lists_them_and_lets_them_go() {
    let chosen = tempfile::tempdir().unwrap();
    let folder = chosen.path().to_string_lossy();
    let place = Place::of(&folder).unwrap();
    let own = chosen.path().join(app_core::repo::folder_name(&folder));
    assert_eq!(place.dir, own);
    let name = auto_backup::file_name(1_792_742_400_000, 0);
    place
        .write(&name, |file| Ok(file.write_all(b"backup")?))
        .unwrap();
    // a failed write leaves nothing, not even its partial file
    let failed = place.write("other.ficelle", |_| -> app_core::Result<()> {
        Err(app_core::Error::Invalid("stopped".into()))
    });
    assert!(failed.is_err());
    assert_eq!(std::fs::read_dir(&own).unwrap().count(), 1);
    let made = Made {
        name: name.clone(),
        size: 6,
        automatic: true,
    };
    assert_eq!(place.list().unwrap(), [made]);
    assert!(place.open("../secrets.ficelle").is_err());

    // a run killed long ago left its partial file, one under way stays
    let killed = own.join(format!("{name}.partial"));
    let writing = own.join("other.ficelle.partial");
    for path in [&killed, &writing] {
        std::fs::write(path, b"half a backup").unwrap();
    }
    let killed_file = File::options().write(true).open(&killed).unwrap();
    killed_file
        .set_modified(SystemTime::now() - PARTIAL_KEPT * 2)
        .unwrap();
    drop(killed_file);
    place.clean_partial().unwrap();
    assert!(!killed.exists() && writing.exists());
    place.delete(&name).unwrap();
    assert!(place.list().unwrap().is_empty());
}

#[test]
fn files_put_there_by_hand_come_after_the_automatic_ones() {
    let chosen = tempfile::tempdir().unwrap();
    let place = Place::of(&chosen.path().to_string_lossy()).unwrap();
    let at = |minutes| auto_backup::file_name(1_792_742_400_000 + minutes * MINUTE, 0);
    let mine = format!("Mine.{}", app_brand::BACKUP_EXTENSION);
    for name in [&at(1), &mine, &at(2)] {
        place.write(name, |_| Ok(())).unwrap();
    }
    let names: Vec<_> = place.list().unwrap().into_iter().map(|m| m.name).collect();
    assert_eq!(names, [at(2), at(1), mine]);
}

#[test]
fn a_file_says_when_it_was_made() {
    let made = |name: &str| Made {
        name: name.into(),
        size: 0,
        automatic: auto_backup::is_automatic(name),
    };
    let at = jiff::Timestamp::from_millisecond(1_792_742_400_000).unwrap();
    let zone = TimeZone::system().to_offset(at).seconds();
    let own = made(&auto_backup::file_name(1_792_742_400_000, zone.into()));
    assert_eq!(own.at(), Some(1_792_742_400_000));
    assert_eq!(made("Mine.ficelle").at(), None);
}

// --- runs on notes

struct Desk {
    notes: Notes,
    dir: TempDir,
}

impl Desk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let notes = open(&dir.path().join("data")).unwrap();
        Self { notes, dir }
    }

    /// With backups on, in a folder beside the notes.
    fn backed_up() -> Self {
        let desk = Self::new();
        turn_on(&desk.notes, &desk.folder(), "").unwrap();
        desk
    }

    fn folder(&self) -> String {
        self.dir.path().join("kept").to_string_lossy().into_owned()
    }

    fn note(&self, title: &str) {
        let new = NewNote {
            title: title.into(),
            ..NewNote::default()
        };
        self.notes.with(|s| s.store.create_note(&new)).unwrap();
    }

    fn titles(&self) -> Vec<String> {
        let data = self.notes.with(|s| s.store.backup_data()).unwrap();
        data.notes.into_iter().map(|note| note.title).collect()
    }

    fn status(&self) -> BackupStatus {
        view(&self.notes).unwrap().status
    }

    /// Gives the file made last another time, since a name has no more than
    /// seconds.
    fn older(&self, minutes: i64) {
        let dir = place_of(&self.folder());
        let last = list(&self.notes).unwrap().remove(0);
        let at = auto_backup::file_name(1_792_742_400_000 - minutes * MINUTE, 0);
        std::fs::rename(dir.join(last.name), dir.join(at)).unwrap();
    }

    fn encrypt(&self, password: &str) {
        let session = self.notes.close().unwrap();
        drop(session.blobs);
        let made = commands::vault::encrypt(session.vault, session.store, Some(password), None);
        drop(made.map_err(|failed| failed.error).unwrap());
        let key = crate::session::Key::Password(password.into());
        self.notes.unlock(&key).unwrap();
    }
}

#[test]
fn a_run_makes_a_file_only_when_something_changed() {
    let desk = Desk::backed_up();
    desk.note("Weekly plan");
    run(&desk.notes).unwrap();
    let status = desk.status();
    assert!(status.last_success_at.is_some() && status.last_error.is_none());
    assert_eq!((status.files, status.stored_bytes > 0), (1, true));
    desk.older(5);
    run(&desk.notes).unwrap();
    assert_eq!(list(&desk.notes).unwrap().len(), 1);
    desk.note("Seeds");
    run(&desk.notes).unwrap();
    assert_eq!(list(&desk.notes).unwrap().len(), 2);
    // the only file gone, one is made though nothing changed
    std::fs::remove_dir_all(place_of(&desk.folder())).unwrap();
    run(&desk.notes).unwrap();
    assert_eq!(list(&desk.notes).unwrap().len(), 1);
}

#[test]
fn only_the_newest_files_are_kept() {
    let desk = Desk::backed_up();
    set(&desk.notes, Some(Schedule::Weekly), Some(2)).unwrap();
    for (at, title) in ["One", "Two", "Three"].into_iter().enumerate() {
        desk.note(title);
        run(&desk.notes).unwrap();
        desk.older(10 - i64::try_from(at).unwrap());
    }
    desk.note("Four");
    run(&desk.notes).unwrap();
    assert_eq!(list(&desk.notes).unwrap().len(), 2);
    let config = view(&desk.notes).unwrap().config.unwrap();
    assert_eq!((config.schedule, config.keep), (Schedule::Weekly, 2));
    set(&desk.notes, None, Some(0)).unwrap();
    assert_eq!(view(&desk.notes).unwrap().config.unwrap().keep, 1);
}

#[test]
fn a_backup_brings_back_what_is_missing_and_leaves_the_rest() {
    let desk = Desk::backed_up();
    desk.note("Weekly plan");
    desk.note("Seeds");
    run(&desk.notes).unwrap();
    let file = list(&desk.notes).unwrap().remove(0).name;
    let report = restore(&desk.notes, &file, None).unwrap();
    assert_eq!((report.notes, report.skipped), (0, 2));

    let other = Desk::new();
    turn_on(&other.notes, &desk.folder(), "").unwrap();
    other.note("Here before");
    let report = restore(&other.notes, &file, None).unwrap();
    assert_eq!((report.notes, report.skipped), (2, 0));
    let mut titles = other.titles();
    titles.sort();
    assert_eq!(titles, ["Here before", "Seeds", "Weekly plan"]);
}

#[test]
fn encrypted_notes_seal_their_backups_with_their_password() {
    let desk = Desk::backed_up();
    desk.note("Weekly plan");
    run(&desk.notes).unwrap();
    desk.older(5);
    desk.encrypt("cedar");
    // nobody gave the backups the password yet
    assert_eq!(run(&desk.notes).err().unwrap().kind, "unprotected");
    assert_eq!(desk.status().last_error_kind.unwrap(), "unprotected");
    protect(&desk.notes, "cedar").unwrap();
    run(&desk.notes).unwrap();
    let made = list(&desk.notes).unwrap();
    // no note changed, and yet there is one that opens with the password
    assert_eq!(made.len(), 2);
    let path = place_of(&desk.folder()).join(&made[0].name);
    assert!(app_core::backup::is_encrypted(&path).unwrap());
    assert!(Backup::open(&path, Some("cedar")).is_ok());
    let wrong = restore(&desk.notes, &made[0].name, Some("oak"));
    assert_eq!(wrong.err().unwrap().kind, "wrongPassword");
}

#[test]
fn the_backups_of_lost_notes_stay_beside_those_of_new_ones() {
    let desk = Desk::new();
    let place = Place::of(&desk.folder()).unwrap();
    // more than are kept
    let lost: Vec<_> = (0..12)
        .map(|day| auto_backup::file_name(NOW + day * DAY, 0))
        .collect();
    for name in &lost {
        place.write(name, |_| Ok(())).unwrap();
    }
    turn_on_first(&desk.notes, &desk.folder()).unwrap();
    set(&desk.notes, None, Some(1)).unwrap();
    desk.note("Weekly plan");
    run(&desk.notes).unwrap();
    let names: Vec<_> = place.list().unwrap().into_iter().map(|m| m.name).collect();
    assert_eq!(names.len(), 13);
    assert!(lost.iter().all(|name| names.contains(name)));
}

#[test]
fn backups_from_before_the_password_are_found_and_go() {
    let desk = Desk::new();
    desk.note("Weekly plan");
    turn_on(&desk.notes, &desk.folder(), "").unwrap();
    run(&desk.notes).unwrap();
    let place = Place::of(&desk.folder()).unwrap();
    let plain = auto_backup::file_name(NOW, 0);
    let made = place.list().unwrap().remove(0);
    std::fs::rename(place.dir.join(made.name), place.dir.join(&plain)).unwrap();
    desk.encrypt("cedar");
    protect(&desk.notes, "cedar").unwrap();
    run(&desk.notes).unwrap();
    assert_eq!(unencrypted(&desk.notes).unwrap(), [plain.as_str()]);
    delete(&desk.notes, std::slice::from_ref(&plain)).unwrap();
    let left = place.list().unwrap();
    assert_eq!(left.len(), 1);
    assert!(app_core::backup::is_encrypted(&place.dir.join(&left[0].name)).unwrap());
}

#[test]
fn backups_of_encrypted_notes_ask_for_the_right_password() {
    let desk = Desk::new();
    desk.encrypt("cedar");
    let on = |password| turn_on(&desk.notes, &desk.folder(), password);
    assert_eq!(on("").err().unwrap().kind, "unprotected");
    assert_eq!(on("oak").err().unwrap().kind, "wrongPassword");
    on("cedar").unwrap();
    turn_off(&desk.notes).unwrap();
    assert_eq!(view(&desk.notes).unwrap().config, None);
}

#[test]
fn a_run_that_fails_says_why_and_goes_on_later() {
    let desk = Desk::new();
    desk.note("Weekly plan");
    // a file is where the folder should be
    std::fs::write(desk.dir.path().join("kept"), "").unwrap();
    let folder = desk.folder();
    desk.notes
        .with(|s| {
            s.store.set_auto_backups(Some(&AutoBackups {
                folder,
                schedule: Schedule::Daily,
                keep: DEFAULT_KEEP,
                password: None,
                since: None,
            }))
        })
        .unwrap();
    assert!(run(&desk.notes).is_err());
    let status = desk.status();
    assert!(last_failure(&status).is_some() && status.last_success_at.is_none());
    std::fs::remove_file(desk.dir.path().join("kept")).unwrap();
    run(&desk.notes).unwrap();
    assert!(last_failure(&desk.status()).is_none());
}

// --- the schedule

fn shown_as(schedule: Option<Schedule>, success: Option<i64>, tried: Option<i64>) -> View {
    View {
        config: schedule.map(|schedule| Config {
            folder: "D:/Backups".into(),
            schedule,
            keep: 10,
        }),
        status: BackupStatus {
            last_success_at: success.map(|ago| NOW - ago),
            last_run_at: tried.map(|ago| NOW - ago),
            ..BackupStatus::default()
        },
    }
}

#[test]
fn a_run_is_due_when_a_period_passed_since_the_last() {
    let after = |schedule, ago| {
        let view = shown_as(Some(schedule), Some(ago), Some(ago));
        due(&view, NOW)
    };
    assert!(due(&shown_as(Some(Schedule::Daily), None, None), NOW));
    assert!(!after(Schedule::Daily, 23 * HOUR));
    assert!(after(Schedule::Daily, 25 * HOUR));
    assert!(after(Schedule::Hourly, 61 * MINUTE));
    assert!(!after(Schedule::Weekly, 6 * DAY));
}

#[test]
fn no_run_is_due_when_they_are_off_or_not_set_up() {
    assert!(!due(&shown_as(Some(Schedule::Off), None, None), NOW));
    assert!(!due(&shown_as(None, None, None), NOW));
}

#[test]
fn a_failed_run_is_tried_again_in_half_an_hour() {
    let tried = |ago| shown_as(Some(Schedule::Daily), Some(2 * DAY), Some(ago));
    assert!(!due(&tried(10 * MINUTE), NOW));
    assert!(due(&tried(31 * MINUTE), NOW));
}

#[test]
fn two_periods_without_a_backup_are_worth_a_warning() {
    let since = |schedule, success, tried| overdue(&shown_as(Some(schedule), success, tried), NOW);
    assert!(!since(Schedule::Daily, Some(30 * HOUR), None));
    assert!(since(Schedule::Daily, Some(49 * HOUR), None));
    // never one through, though tried a day ago
    assert!(since(Schedule::Daily, None, Some(25 * HOUR)));
    // just set up, not tried yet
    assert!(!since(Schedule::Daily, None, None));
    assert!(!since(Schedule::Off, Some(300 * DAY), None));
}

#[test]
fn damaged_attachments_are_named_with_a_code() {
    let shown = damaged(&["fence quote.pdf".into(), "garden.jpg".into()]);
    assert_eq!(shown.code.unwrap(), "BACKUP-DAMAGED-FILE");
    assert!(shown.reason.contains("2 damaged attachments"));
    assert!(shown.reason.contains("fence quote.pdf, garden.jpg"));
}
