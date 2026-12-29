// SPDX-License-Identifier: AGPL-3.0-or-later

//! Errors nothing handled, the ones that mean a bug. The app ends with most
//! of them: what was typed is saved if it can be, and what happened is
//! written down for the next start, which offers a report of it. The report
//! is copied or mailed by the person, nothing is sent from here.

mod notice;
mod scrub;

use std::backtrace::Backtrace;
use std::collections::VecDeque;
use std::panic::PanicHookInfo;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::thread::ThreadId;

use gpui_kit::{App, Global, SharedString};
use log::{Level, LevelFilter, Log, Metadata, Record};

use crate::errors::{Shown, shown};
use crate::session::{self, Failure};

pub use notice::notice;
use scrub::{quoted_out, scrub};

/// The warnings and errors kept, the newest.
const LINES: usize = 50;
/// The longest of them.
const LINE: usize = 500;
/// The calls that led to an error, the first of them.
const CALLS: usize = 5;

/// A list that several threads use, whole whatever thread stopped with it.
fn held<T>(own: &Mutex<T>) -> MutexGuard<'_, T> {
    own.lock().unwrap_or_else(PoisonError::into_inner)
}

// --- what was warned of

static WARNED: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());

fn warned(level: Level, said: &str) {
    let now = jiff::ZonedDateTime::now().strftime("%H:%M:%S").to_string();
    let said: String = said.chars().take(LINE).collect();
    let mut lines = held(&WARNED);
    lines.push_back(format!("{now} {}: {said}", level.as_str().to_lowercase()));
    if lines.len() > LINES {
        lines.pop_front();
    }
}

/// Keeps the warnings and errors of the app and of what it is built on, in
/// the memory alone.
struct Kept;

impl Log for Kept {
    fn enabled(&self, about: &Metadata) -> bool {
        about.level() <= Level::Warn
    }

    fn log(&self, record: &Record) {
        if self.enabled(record.metadata()) {
            let said = record.args().to_string();
            eprintln!("{said}");
            warned(record.level(), &said);
        }
    }

    fn flush(&self) {}
}

// --- what is only in the memory

type Saves = Box<dyn Fn() + Send>;

/// A window's number, and the thread it is on: the tests run many apps beside
/// each other, whose windows have the same numbers.
type Own = (ThreadId, u64);

fn here(own: u64) -> Own {
    (std::thread::current().id(), own)
}

/// How each window's words would be saved, by the window's own number.
static TYPED: Mutex<Vec<(Own, Saves)>> = Mutex::new(Vec::new());

/// Has `saves` run if the app ends by an error before [`release`] is called:
/// something was typed that is saved nowhere yet. It takes the place of the
/// one before.
pub fn keep(own: u64, saves: impl Fn() + Send + 'static) {
    let own = here(own);
    let mut typed = held(&TYPED);
    typed.retain(|(other, _)| *other != own);
    typed.push((own, Box::new(saves)));
}

/// What was typed is saved.
pub fn release(own: u64) {
    let own = here(own);
    held(&TYPED).retain(|(other, _)| *other != own);
}

/// Saves what one window has, for the tests.
#[cfg(test)]
pub fn save_of(own: u64) {
    let own = here(own);
    for (_, saves) in held(&TYPED).iter().filter(|(other, _)| *other == own) {
        saves();
    }
}

// --- the end by an error

/// An error as a report has it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Caught {
    code: String,
    /// The error in one line, and where it happened.
    said: String,
    /// What was warned of before it.
    lines: String,
}

/// What divides the parts of the file. No error says it.
const BETWEEN: &str = "\n--- warnings ---\n";

impl Caught {
    fn written(&self) -> String {
        format!("{}\n{}{BETWEEN}{}", self.code, self.said, self.lines)
    }

    fn read(text: &str) -> Option<Self> {
        let (code, rest) = text.split_once('\n')?;
        let (said, lines) = rest.split_once(BETWEEN).unwrap_or((rest, ""));
        Some(Self {
            code: code.to_owned(),
            said: said.to_owned(),
            lines: lines.to_owned(),
        })
    }
}

/// Where an error that ended the app waits for the next start.
fn place() -> Option<PathBuf> {
    Some(session::data_dir()?.join("last-error.txt"))
}

/// The first calls that led here, less those of the panic itself. A release
/// has no names for its own.
fn calls() -> String {
    let trace = Backtrace::force_capture().to_string();
    let named = trace
        .lines()
        .map(str::trim)
        .filter(|line| {
            line.split_once(": ")
                .is_some_and(|(at, _)| at.parse::<u32>().is_ok())
        })
        .filter_map(|line| line.split_once(": ").map(|(_, call)| call));
    let own = named.skip_while(|call| !call.contains("panic_fmt")).skip(1);
    let calls: Vec<_> = own
        .filter(|call| *call != "<unknown>")
        .take(CALLS)
        .collect();
    calls.join("\n")
}

fn ended(info: &PanicHookInfo) {
    let said = info
        .payload_as_str()
        // a text cut at the wrong place says the whole text
        .map_or_else(|| "a panic with no words".to_owned(), quoted_out);
    let at = info.location().map_or_default(ToString::to_string);
    for (_, saves) in &*held(&TYPED) {
        saves();
    }
    let said = format!("{said}\n{at}\n{}", calls());
    let lines: Vec<_> = held(&WARNED).iter().cloned().collect();
    let caught = Caught {
        code: "APP-PANIC".to_owned(),
        said: scrub(said.trim_end(), &[]),
        lines: scrub(&lines.join("\n"), &[]),
    };
    if let Some(place) = place() {
        // there is nothing left to do about a failure
        let _ = std::fs::write(place, caught.written());
    }
}

/// Watches for errors, first of all.
pub fn watch() {
    static KEPT: Kept = Kept;
    if log::set_logger(&KEPT).is_ok() {
        log::set_max_level(LevelFilter::Warn);
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        before(info);
        ended(info);
    }));
}

// --- what is shown of it

/// The error that is offered to be reported.
#[derive(Default)]
struct Offered {
    caught: Option<Caught>,
    /// Each error is said once a run.
    seen: Vec<String>,
}

impl Global for Offered {}

/// Offers a report of the error that ended the app the last time.
pub fn look_back(cx: &mut App) {
    let Some(place) = place() else {
        return;
    };
    let Ok(text) = std::fs::read_to_string(&place) else {
        return;
    };
    let _ = std::fs::remove_file(place);
    cx.default_global::<Offered>().caught = Caught::read(&text);
}

/// Something failed that nothing expected to: it is offered to be reported.
pub fn caught(failure: &Failure, cx: &mut App) {
    log::error!("{} ({})", failure.detail, failure.kind);
    let offered = cx.default_global::<Offered>();
    let said = format!("{}: {}", failure.kind, failure.detail);
    if offered.seen.contains(&said) {
        return;
    }
    offered.seen.push(said.clone());
    if offered.caught.is_some() {
        return;
    }
    offered.caught = Some(Caught {
        code: shown(failure, "APP").code.unwrap_or_default().to_string(),
        said,
        lines: held(&WARNED).iter().cloned().collect::<Vec<_>>().join("\n"),
    });
    cx.refresh_windows();
}

impl Caught {
    /// The error in the words of the notice.
    fn shown(&self) -> Shown {
        Shown {
            reason: crate::text::t("errors.unknown"),
            code: Some(SharedString::from(self.code.clone())),
        }
    }

    /// The whole report, without what could say something of the person's
    /// notes or computer.
    fn report(&self, titles: &[String]) -> String {
        let head = format!(
            "{} {}, {}",
            app_brand::DISPLAY_NAME,
            app_brand::VERSION,
            *SYSTEM
        );
        let parts = [
            head,
            format!("{}\n{}", self.code, self.said),
            self.lines.clone(),
        ];
        let parts: Vec<_> = parts.into_iter().filter(|part| !part.is_empty()).collect();
        let titles: Vec<_> = titles.iter().map(String::as_str).collect();
        scrub(&parts.join("\n\n"), &titles)
    }
}

/// The system's name and version.
static SYSTEM: LazyLock<String> = LazyLock::new(|| {
    let arch = std::env::consts::ARCH;
    format!("{} {arch}", system_name())
});

#[cfg(windows)]
fn system_name() -> String {
    use winsafe::{HKEY, RegistryValue, co};

    let read = |name| {
        let key = Some("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        match HKEY::LOCAL_MACHINE.RegGetValue(key, Some(name), co::RRF::RT_REG_SZ) {
            Ok(RegistryValue::Sz(value)) => value,
            _ => String::new(),
        }
    };
    // Windows 11 still calls itself 10 there: its build tells
    format!(
        "Windows {} {}",
        read("DisplayVersion"),
        read("CurrentBuild")
    )
}

#[cfg(not(windows))]
fn system_name() -> String {
    let about = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = about
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="))
        .map_or("Linux", |name| name.trim_matches('"'));
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    format!("{name} {desktop} {session}").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_comes_back_at_the_next_start_as_it_was() {
        let caught = Caught {
            code: "APP-PANIC".into(),
            said: "index out of bounds\nsrc/a.rs:4:2".into(),
            lines: "12:00:01 warn: slow\n12:00:02 error: gone".into(),
        };
        assert_eq!(Caught::read(&caught.written()), Some(caught));
        assert_eq!(Caught::read(""), None);
    }

    #[test]
    fn the_newest_warnings_are_kept() {
        for at in 0..LINES + 10 {
            warned(Level::Warn, &format!("line {at} {}", "x".repeat(2 * LINE)));
        }
        let lines = held(&WARNED);
        assert_eq!(lines.len(), LINES);
        let last = lines.back().unwrap();
        assert!(
            last.contains(" warn: line 59 x") && last.len() < LINE + 30,
            "{last}"
        );
    }

    #[test]
    fn a_report_says_the_version_and_the_code() {
        let caught = Caught {
            code: "APP-PANIC".into(),
            said: "the note Weekly plan broke".into(),
            lines: String::new(),
        };
        let report = caught.report(&["Weekly plan".into()]);
        assert!(report.starts_with(&format!(
            "{} {}",
            app_brand::DISPLAY_NAME,
            app_brand::VERSION
        )));
        assert!(
            report.ends_with("\n\nAPP-PANIC\nthe note [title] broke"),
            "{report}"
        );
    }
}
