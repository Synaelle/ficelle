// SPDX-License-Identifier: AGPL-3.0-or-later

//! The choices that follow the person to every device, on the devices where
//! that is asked for. One changed here goes into the notes, which sync it; one
//! changed on another device comes back from them and replaces the one here.

use std::collections::HashMap;

use gpui_kit::App;
use serde_json::{Map, Value};

use super::state::try_syncing;
use crate::hub::hub;
use crate::session::Notes;
use crate::settings::{self, Prefs, prefs};

/// The names and the values travel to other devices, and other versions read
/// them there: a rename or another kind of value must keep reading what an
/// older one sends. One that this app has no choice for is left where it is.
/// Every choice that is not here is about this device and never leaves it.
const SYNCED: [&str; 15] = [
    "mode",
    "sort",
    "openNoteFirst",
    "scopedSearch",
    "nameFromAttachment",
    "hiddenTools",
    "autoLists",
    "emojiShortcodes",
    "arrow",
    "clock",
    "dyslexicFont",
    "coediting",
    "shortcuts",
    "spellcheck",
    "haptics",
];

/// What the notes last said for each choice: a value equal to it came from
/// there and is not sent back.
pub type Known = HashMap<&'static str, Value>;

fn as_map(prefs: &Prefs) -> Map<String, Value> {
    match serde_json::to_value(prefs) {
        Ok(Value::Object(all)) => all,
        _ => Map::new(),
    }
}

/// What a typed arrow can become. Any text would be read, and a newer version
/// may send others.
fn known_arrow(value: &Value) -> bool {
    ["", "→", "➔", "➞"].iter().any(|arrow| value == arrow)
}

/// The choices of the notes put in `prefs`, without those this version does
/// not know.
fn taken(prefs: &Prefs, stored: &[(String, String)], known: &mut Known) -> Prefs {
    let own = as_map(&Prefs::default());
    let mut all = as_map(prefs);
    let mut kept = prefs.clone();
    for (name, value) in stored {
        let Some(name) = SYNCED.iter().find(|own| *own == name) else {
            continue;
        };
        let Ok(value) = serde_json::from_str::<Value>(value) else {
            continue;
        };
        if !own.contains_key(*name) || (*name == "arrow" && !known_arrow(&value)) {
            continue;
        }
        let before = all.insert((*name).to_owned(), value.clone());
        match serde_json::from_value(Value::Object(all.clone())) {
            Ok(read) => {
                kept = read;
                known.insert(name, value);
            }
            Err(_) => {
                all.insert((*name).to_owned(), before.unwrap_or_default());
            }
        }
    }
    kept
}

/// The choices to send: those changed from `before` that did not come from
/// the notes.
fn changed(before: &Prefs, now: &Prefs, known: &mut Known) -> Vec<(&'static str, String)> {
    // off, nothing is sent, and turning it on sends nothing chosen meanwhile
    if !before.sync_settings || !now.sync_settings {
        return Vec::new();
    }
    let own = as_map(&Prefs::default());
    let (before, now) = (as_map(before), as_map(now));
    let mut out = Vec::new();
    for name in SYNCED {
        let Some(value) = now.get(name).filter(|_| own.contains_key(name)) else {
            continue;
        };
        if before.get(name) != Some(value) && known.get(name) != Some(value) {
            known.insert(name, value.clone());
            out.push((name, value.to_string()));
        }
    }
    out
}

/// Takes in the choices of every device.
pub fn take(cx: &mut App) {
    if !prefs(cx).sync_settings {
        return;
    }
    let Some(notes) = hub(cx).read(cx).notes() else {
        return;
    };
    let stored = match notes.quietly(|s| s.store.synced_settings()) {
        Ok(stored) => stored,
        Err(err) => {
            if err.kind != "locked" {
                eprintln!("the settings of the other devices: {}", err.detail);
            }
            return;
        }
    };
    let Some(syncing) = try_syncing(cx) else {
        return;
    };
    let own = prefs(cx).clone();
    let new = syncing.update(cx, |syncing, _| taken(&own, &stored, &mut syncing.known));
    settings::change(cx, |prefs| *prefs = new);
}

/// Sends what was chosen here since `before`, while the notes are open.
/// Choices made before stay on this device until they are changed again: a
/// device never pushes what it had over what the others chose.
pub(super) fn send(before: &Prefs, cx: &mut App) {
    let Some(syncing) = try_syncing(cx) else {
        return;
    };
    let Some(notes) = hub(cx).read(cx).notes().filter(Notes::is_open) else {
        return;
    };
    let now = prefs(cx).clone();
    let changed = syncing.update(cx, |syncing, _| changed(before, &now, &mut syncing.known));
    for (name, value) in changed {
        if let Err(err) = notes.with(|s| s.store.set_synced_setting(name, &value)) {
            eprintln!("the setting {name} was not sent: {}", err.detail);
        }
    }
}

/// Turns it on or off. On, the choices of the other devices come in first:
/// they win over what this one had.
pub fn turn(on: bool, cx: &mut App) {
    let sort = prefs(cx).sort;
    settings::change(cx, |prefs| prefs.sync_settings = on);
    take(cx);
    if prefs(cx).sort != sort {
        // the list is read in its order
        hub(cx).update(cx, crate::hub::Hub::changed);
    }
}

#[cfg(test)]
mod tests {
    use app_core::model::NoteSort;

    use super::*;
    use crate::settings::{Clock, Mode};

    fn on() -> Prefs {
        Prefs {
            sync_settings: true,
            ..Prefs::default()
        }
    }

    fn stored(values: &[(&str, &str)]) -> Vec<(String, String)> {
        let own = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
        values.iter().map(own).collect()
    }

    #[test]
    fn only_what_changes_here_is_sent() {
        let before = Prefs {
            sort: NoteSort::CreatedDesc,
            ..on()
        };
        let mut known = Known::new();
        let now = Prefs {
            auto_lists: false,
            ui_size: crate::settings::UiSize::Huge,
            ..before.clone()
        };
        let sent = changed(&before, &now, &mut known);
        assert_eq!(sent, [("autoLists", "false".to_owned())]);
        // the size of the interface stays here, and the order that was there
        // before is nobody's choice
        assert!(changed(&now, &now, &mut known).is_empty());
    }

    #[test]
    fn a_choice_of_another_device_is_taken_and_not_sent_back() {
        let mut known = Known::new();
        let before = on();
        let now = taken(&before, &stored(&[("mode", "\"light\"")]), &mut known);
        assert_eq!(now.mode, Mode::Light);
        assert!(changed(&before, &now, &mut known).is_empty());
        // chosen otherwise here, it goes
        let sent = changed(&now, &before, &mut known);
        assert_eq!(sent, [("mode", "\"dark\"".to_owned())]);
    }

    #[test]
    fn what_this_version_does_not_know_and_what_stays_here_is_left_out() {
        let values = stored(&[
            ("sort", "\"byColour\""),
            ("clock", "24"),
            ("arrow", "\"=>\""),
            ("language", "\"fr\""),
            ("hiddenTools", "{}"),
            ("autoLists", "null"),
            ("newThing", "1"),
            ("mode", "not json"),
            ("scopedSearch", "true"),
        ]);
        let now = taken(&on(), &values, &mut Known::new());
        let expected = Prefs {
            scoped_search: true,
            ..on()
        };
        assert_eq!(now, expected);
    }

    #[test]
    fn choices_stay_here_until_it_is_turned_on() {
        let off = Prefs::default();
        let own = Prefs {
            clock: Clock::Twelve,
            ..off.clone()
        };
        let mut known = Known::new();
        assert!(changed(&off, &own, &mut known).is_empty());
        let turned = Prefs {
            sync_settings: true,
            ..own.clone()
        };
        assert!(changed(&own, &turned, &mut known).is_empty());
        let now = taken(&turned, &stored(&[("clock", "\"24\"")]), &mut known);
        assert_eq!(now.clock, Clock::TwentyFour);
        assert!(changed(&turned, &now, &mut known).is_empty());
    }

    #[test]
    fn every_choice_has_the_name_the_others_know() {
        let own = as_map(&Prefs::default());
        // those with no row in this app yet are only passed on
        let missing: Vec<_> = SYNCED.iter().filter(|n| !own.contains_key(**n)).collect();
        assert!(
            missing
                .iter()
                .all(|name| ["dyslexicFont", "spellcheck", "haptics"].contains(name)),
            "{missing:?}"
        );
    }
}
