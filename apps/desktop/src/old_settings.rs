// SPDX-License-Identifier: AGPL-3.0-or-later

//! The choices made in the app before this one. It showed its interface in
//! the system's web view, which kept them in a storage of its own: LevelDB
//! under Windows, SQLite under Linux. They are read once, when this app has
//! no settings yet, from a copy, so that storage stays as it was. Without
//! them the app starts as a new one does.

#[cfg(any(windows, test))]
mod leveldb;

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{Map, Value};

/// What the storage held, by name.
type Kept = HashMap<String, String>;

/// Names of their own there, and what they are called now.
const BESIDE: [(&str, &str); 4] = [
    ("updateSkipped", "updateSkipped"),
    ("criticalRefused", "criticalRefused"),
    ("updateNotified", "updateNotified"),
    ("backup-overdue-warned", "backupOverdueWarned"),
];

/// How often they are read when that fails, and what is between two times:
/// the web view of the app before may still be closing.
const TRIES: u32 = 5;
const BETWEEN: Duration = Duration::from_millis(200);

/// Writes `settings`, this app's file, from the choices of the app before
/// when it is not there. `data` and `cache` are the folders both apps have.
/// When they cannot be read, the next start tries once more.
pub fn bring(settings: &Path, data: &Path, cache: &Path) {
    let again = settings.with_extension("again");
    let second = std::fs::remove_file(&again).is_ok();
    if settings.exists() && !second {
        return;
    }
    let Some(folder) = storage(data, cache) else {
        return;
    };
    let mut kept = read(&folder);
    for _ in 1..TRIES {
        if kept.is_err() {
            std::thread::sleep(BETWEEN);
            kept = read(&folder);
        }
    }
    let brought = kept.map(|kept| translated(&kept));
    let written = brought.and_then(|brought| match brought {
        Some(choices) => {
            let new = settings.with_extension("part");
            std::fs::write(&new, serde_json::to_string_pretty(&choices)?)?;
            std::fs::rename(&new, settings)
        }
        None => Ok(()),
    });
    if let Err(err) = written {
        eprintln!("the settings of the version before were not brought over: {err}");
        if !second {
            let _ = std::fs::write(&again, "");
        }
    }
}

/// Where the web view kept them. The portable exe had its folder in its data.
#[cfg(windows)]
fn storage(data: &Path, cache: &Path) -> Option<PathBuf> {
    [data.join("webview"), cache.to_path_buf()]
        .into_iter()
        .map(|own| own.join("EBWebView/Default/Local Storage/leveldb"))
        .find(|own| own.is_dir())
}

#[cfg(not(windows))]
fn storage(data: &Path, _: &Path) -> Option<PathBuf> {
    let own = data.join("localstorage/tauri_localhost_0.localstorage");
    own.is_file().then_some(own)
}

/// A copy of `files`, which goes with the folder it is in.
struct Copy(PathBuf);

impl Copy {
    fn of(files: &[PathBuf]) -> io::Result<Self> {
        // the tests make several at once
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let made = MADE.fetch_add(1, Ordering::Relaxed);
        let name = format!("{}-settings-{}-{made}", app_brand::SLUG, std::process::id());
        let copy = Self(std::env::temp_dir().join(name));
        std::fs::create_dir_all(&copy.0)?;
        for file in files {
            if let Some(name) = file.file_name() {
                std::fs::copy(file, copy.0.join(name))?;
            }
        }
        Ok(copy)
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        // the system empties that folder too
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(windows)]
fn read(folder: &Path) -> io::Result<Kept> {
    let files: Vec<_> = std::fs::read_dir(folder)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| leveldb::holds_entries(path))
        .collect();
    let copy = Copy::of(&files)?;
    Ok(of_the_app(leveldb::read(&copy.0)?))
}

/// Chromium's names for the app's own entries: the page they belong to, a
/// zero, and the name as a text. The other pages of a storage never are its.
#[cfg(any(windows, test))]
fn of_the_app(entries: HashMap<Vec<u8>, Vec<u8>>) -> Kept {
    const PAGE: &[u8] = b"_http://tauri.localhost\0";
    let named = entries.into_iter().filter_map(|(name, value)| {
        let name = text(name.strip_prefix(PAGE)?)?;
        Some((name, text(&value)?))
    });
    named.collect()
}

/// A text as Chromium writes it: a 1 and Latin-1, or a 0 and UTF-16.
#[cfg(any(windows, test))]
fn text(bytes: &[u8]) -> Option<String> {
    match bytes.split_first()? {
        (1, latin) => Some(latin.iter().map(|byte| char::from(*byte)).collect()),
        (0, wide) => utf16(wide),
        _ => None,
    }
}

/// UTF-16 with the low byte first, as both web views have it.
fn utf16(bytes: &[u8]) -> Option<String> {
    let (units, []) = bytes.as_chunks::<2>() else {
        return None;
    };
    let units: Vec<_> = units.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
    String::from_utf16(&units).ok()
}

#[cfg(not(windows))]
fn read(file: &Path) -> io::Result<Kept> {
    let beside = |end: &str| {
        let mut name = file.as_os_str().to_owned();
        name.push(end);
        PathBuf::from(name)
    };
    // what was written last is in the second one, until SQLite moves it
    let files: Vec<_> = [file.to_path_buf(), beside("-wal")]
        .into_iter()
        .filter(|file| file.is_file())
        .collect();
    let copy = Copy::of(&files)?;
    let own = copy.0.join(file.file_name().unwrap_or_default());
    entries(&own).map_err(io::Error::other)
}

#[cfg(not(windows))]
fn entries(file: &Path) -> rusqlite::Result<Kept> {
    let store = rusqlite::Connection::open(file)?;
    let mut query = store.prepare("SELECT key, value FROM ItemTable")?;
    let rows = query.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
    })?;
    let mut kept = Kept::new();
    for row in rows {
        let (name, value) = row?;
        if let Some(value) = utf16(&value) {
            kept.insert(name, value);
        }
    }
    Ok(kept)
}

/// The choices as this app reads them, `None` when none were made. What it
/// does not know in them is the default again as the file is read. Here goes
/// only what it would take for a choice.
fn translated(kept: &Kept) -> Option<Map<String, Value>> {
    let saved = kept.get("prefs")?;
    let mut choices: Map<String, Value> = serde_json::from_str(saved).ok()?;
    let is = |choices: &Map<String, Value>, name: &str, known: &[&str]| {
        let own = choices.get(name).and_then(Value::as_str);
        own.is_some_and(|own| known.contains(&own))
    };
    // the nightlies tried fonts under that name, Ubuntu stays
    if choices.remove("trialFont") == Some("ubuntu".into()) && !choices.contains_key("font") {
        choices.insert("font".into(), "ubuntu".into());
    }
    // following the system became dark
    if !is(&choices, "mode", &["light"]) {
        choices.insert("mode".into(), "dark".into());
    }
    for (name, known) in [
        ("language", ["en", "fr"].as_slice()),
        ("arrow", &["", "→", "➔", "➞"]),
        ("font", &["default", "ubuntu"]),
        ("codeFont", &["default", "jetbrainsMono"]),
    ] {
        if !is(&choices, name, known) {
            choices.remove(name);
        }
    }
    for (name, now) in BESIDE {
        let Some(value) = kept.get(name) else {
            continue;
        };
        // the time of a message is a number
        let value = match value.parse::<i64>() {
            Ok(number) if name == "backup-overdue-warned" => number.into(),
            _ => Value::from(value.as_str()),
        };
        choices.insert(now.into(), value);
    }
    Some(choices)
}

#[cfg(test)]
mod tests;
