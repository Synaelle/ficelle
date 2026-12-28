// SPDX-License-Identifier: AGPL-3.0-or-later

//! The choices made on this device. They are not secret and are needed
//! before encrypted notes open, so they are in a file beside the notes. The
//! names are those the other apps use.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::Duration;

use app_core::id::{NoteId, TagId};
use app_core::model::{NoteScope, NoteSort};
use gpui_kit::{App, BorrowAppContext, Global, Task};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::updates::Channel;

/// How long after a change the file is written: dragging a divider changes
/// a width many times a second.
const WRITE_AFTER: Duration = Duration::from_millis(400);

/// What a typed -> can become, the first being nothing else.
pub const ARROWS: [&str; 4] = ["", "→", "➔", "➞"];

/// The languages of the app.
pub const LANGUAGES: [&str; 2] = ["en", "fr"];

/// The notes whose place is remembered.
const PLACES: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    Dark,
    Light,
}

/// The size of text, buttons and spacing everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UiSize {
    Small,
    Medium,
    Huge,
}

impl UiSize {
    pub fn scale(self) -> f32 {
        match self {
            Self::Small => 1.,
            Self::Medium => 1.1,
            Self::Huge => 1.25,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LineSpacing {
    Compact,
    Normal,
    Relaxed,
}

impl LineSpacing {
    /// The height of a line, in sizes of its words.
    pub fn leading(self) -> f32 {
        match self {
            Self::Compact => 1.35,
            Self::Normal => 1.5,
            Self::Relaxed => 1.65,
        }
    }
}

/// The font of the interface and of the notes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Font {
    Default,
    Ubuntu,
}

/// The font of code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CodeFont {
    /// Ubuntu Mono
    Default,
    JetbrainsMono,
}

/// How hours are said.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Clock {
    #[serde(rename = "system")]
    System,
    #[serde(rename = "24")]
    TwentyFour,
    #[serde(rename = "12")]
    Twelve,
}

/// The notes a list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Scope {
    All,
    /// The notes of a folder and of those in it. A folder is kept as a tag.
    Tag {
        id: TagId,
    },
    /// The notes in no folder.
    Untagged,
    Trash,
}

impl From<Scope> for NoteScope {
    fn from(scope: Scope) -> Self {
        match scope {
            Scope::All => Self::All,
            Scope::Tag { id } => Self::Tag(id),
            Scope::Untagged => Self::Untagged,
            Scope::Trash => Self::Trash,
        }
    }
}

/// Where a note was scrolled: the row at the top and how much of it is above
/// the edge.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub note: NoteId,
    pub row: usize,
    pub past: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prefs {
    pub mode: Mode,
    /// Dark on pure black.
    pub pure_black: bool,
    /// `None` follows the system.
    pub language: Option<String>,
    pub sort: NoteSort,
    /// The keys changed from their default, by action.
    pub shortcuts: BTreeMap<String, String>,
    pub ui_size: UiSize,
    /// Typing "- " or "1. " starts a list.
    pub auto_lists: bool,
    /// `:name:` becomes its emoji.
    pub emoji_shortcodes: bool,
    /// What a typed -> becomes, nothing leaves it.
    pub arrow: String,
    pub line_spacing: LineSpacing,
    /// Two paragraphs are no further apart than two lines.
    pub even_lines: bool,
    pub font: Font,
    pub code_font: CodeFont,
    /// OpenDyslexic for everything, over the fonts chosen.
    pub dyslexic_font: bool,
    /// Misspelled words are underlined.
    pub spellcheck: bool,
    /// The keys that open a quick note from any app, `None` for none.
    pub quick_note_shortcut: Option<String>,
    pub clock: Clock,
    /// The open note stays first in the list.
    pub open_note_first: bool,
    /// The search looks only in the folder shown.
    pub scoped_search: bool,
    /// A note left without a title takes its first file's name.
    pub name_from_attachment: bool,
    pub animations: bool,
    /// Minutes with no key and no press after which encrypted notes lock, 0
    /// for never.
    pub auto_lock_minutes: u32,
    /// The caret glides along its line.
    pub smooth_typing: bool,
    /// Edits of other devices show in the open note, with a server.
    pub coediting: bool,
    /// Some choices are the same on every device, see [`crate::sync`].
    pub sync_settings: bool,
    /// The app opens on the note it closed on.
    pub open_last_note: bool,
    /// The section of the settings last looked at.
    pub settings_page: String,
    /// Formatting buttons left out.
    pub hidden_tools: Vec<String>,
    pub last_note: Option<NoteId>,
    pub last_scope: Option<Scope>,
    /// Widths before the size of the interface is counted.
    pub sidebar_width: f32,
    pub list_width: f32,
    /// The folders and the list are put away beside an open note.
    pub sides_hidden: bool,
    /// The lines of a note are as wide as its pane.
    pub full_width: bool,
    /// Looks for new versions by itself.
    pub update_checks: bool,
    /// Tells of a new version outside of the app.
    pub update_notifications: bool,
    /// The list of versions this device follows.
    pub channel: Channel,
    /// A channel was chosen: a nightly follows Nightly by itself until then.
    pub channel_asked: bool,
    /// The welcome of a nightly was read.
    pub beta_welcomed: bool,
    /// The version whose card was skipped.
    pub update_skipped: Option<String>,
    /// The critical version that was refused.
    pub critical_refused: Option<String>,
    /// The version told outside of the app last.
    pub update_notified: Option<String>,
    /// The last places, the newest last.
    pub places: Vec<Place>,
    /// When the person was last told that backups are late, unix
    /// milliseconds.
    pub backup_overdue_warned: Option<i64>,
    /// What this version does not know, kept for the one that does.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            mode: Mode::Dark,
            pure_black: false,
            language: None,
            sort: NoteSort::UpdatedDesc,
            shortcuts: BTreeMap::new(),
            ui_size: UiSize::Medium,
            auto_lists: true,
            emoji_shortcodes: true,
            arrow: "➔".to_owned(),
            line_spacing: LineSpacing::Normal,
            even_lines: true,
            font: Font::Default,
            code_font: CodeFont::Default,
            dyslexic_font: false,
            spellcheck: false,
            quick_note_shortcut: None,
            clock: Clock::System,
            open_note_first: false,
            scoped_search: false,
            name_from_attachment: true,
            animations: true,
            auto_lock_minutes: 15,
            smooth_typing: true,
            coediting: true,
            sync_settings: false,
            open_last_note: false,
            settings_page: "appearance".to_owned(),
            hidden_tools: Vec::new(),
            last_note: None,
            last_scope: None,
            sidebar_width: 220.,
            list_width: 320.,
            sides_hidden: false,
            full_width: false,
            update_checks: true,
            update_notifications: false,
            channel: Channel::Stable,
            channel_asked: false,
            beta_welcomed: false,
            update_skipped: None,
            critical_refused: None,
            update_notified: None,
            places: Vec::new(),
            backup_overdue_warned: None,
            rest: Map::new(),
        }
    }
}

impl Prefs {
    /// The choices alone, without what only says where the person was.
    fn choices(&self) -> Self {
        let none = Self::default();
        Self {
            last_note: none.last_note,
            last_scope: none.last_scope,
            settings_page: none.settings_page,
            sidebar_width: none.sidebar_width,
            list_width: none.list_width,
            sides_hidden: none.sides_hidden,
            update_skipped: none.update_skipped,
            critical_refused: none.critical_refused,
            update_notified: none.update_notified,
            places: none.places,
            backup_overdue_warned: none.backup_overdue_warned,
            rest: none.rest,
            ..self.clone()
        }
    }

    /// Reads what was saved. A value this version cannot read, a newer
    /// one's, is the default again and takes no other with it.
    pub fn read(source: &str) -> Self {
        let saved: Map<String, Value> = serde_json::from_str(source).unwrap_or_default();
        let mut kept = Self::default();
        let Ok(Value::Object(mut all)) = serde_json::to_value(&kept) else {
            return kept;
        };
        for (name, value) in saved {
            let before = all.insert(name.clone(), value);
            match serde_json::from_value(Value::Object(all.clone())) {
                Ok(read) => kept = read,
                Err(_) => match before {
                    Some(before) => drop(all.insert(name, before)),
                    None => drop(all.remove(&name)),
                },
            }
        }
        // words that any text could be are looked at by themselves
        if !ARROWS.contains(&kept.arrow.as_str()) {
            kept.arrow = Self::default().arrow;
        }
        kept.language = kept
            .language
            .filter(|own| LANGUAGES.contains(&own.as_str()));
        kept
    }

    /// Where `note` was left.
    pub fn place_of(&self, note: NoteId) -> Option<Place> {
        self.places.iter().find(|place| place.note == note).copied()
    }

    /// Remembers where a note is left. One left at its top needs nothing.
    pub fn keep_place(&mut self, place: Place) {
        self.places.retain(|other| other.note != place.note);
        if place.row > 0 || place.past > 0. {
            self.places.push(place);
        }
        let over = self.places.len().saturating_sub(PLACES);
        self.places.drain(..over);
    }
}

struct Settings {
    prefs: Prefs,
    /// `None` keeps them for this run alone, as tests do.
    file: Option<PathBuf>,
    /// Changes the file does not have yet.
    waits: bool,
    writing: Task<()>,
    /// What shows the choices, told the ones before.
    followed: fn(&Prefs, &mut App),
}

impl Global for Settings {}

impl Settings {
    fn write(&mut self) {
        if !self.waits {
            return;
        }
        let Some(file) = &self.file else {
            return;
        };
        let new = file.with_extension("part");
        let written = serde_json::to_string_pretty(&self.prefs)
            .map_err(std::io::Error::from)
            .and_then(|text| {
                let mut part = std::fs::File::create(&new)?;
                part.write_all(text.as_bytes())?;
                // a power cut would leave an empty one under the name
                part.sync_all()
            })
            .and_then(|()| std::fs::rename(&new, file));
        match written {
            Ok(()) => self.waits = false,
            // the next change tries again
            Err(err) => eprintln!("the settings were not saved: {err}"),
        }
    }
}

/// What the file says, and where to write from now on. One that is there and
/// makes no sense is kept beside, one that cannot be read is not written over.
fn found(file: Option<PathBuf>) -> (Option<String>, Option<PathBuf>) {
    let Some(file) = file else {
        return (None, None);
    };
    match std::fs::read(&file) {
        Ok(bytes) => {
            let source = String::from_utf8(bytes)
                .ok()
                .filter(|own| serde_json::from_str::<Map<String, Value>>(own).is_ok());
            if source.is_none() {
                let kept = std::fs::copy(&file, file.with_extension("broken.json"));
                eprintln!("the settings cannot be read, kept beside: {kept:?}");
            }
            (source, Some(file))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => (None, Some(file)),
        Err(err) => {
            eprintln!("the settings cannot be opened, changes are for this run: {err}");
            (None, None)
        }
    }
}

/// Reads the settings from `file`. Before anything asks for them.
pub fn init(file: Option<PathBuf>, cx: &mut App) {
    let (source, file) = found(file);
    cx.set_global(Settings {
        prefs: source.as_deref().map_or_default(Prefs::read),
        file,
        waits: false,
        writing: Task::ready(()),
        followed: |_, _| {},
    });
    cx.on_app_quit(|cx| {
        cx.global_mut::<Settings>().write();
        async {}
    })
    .detach();
}

/// Has `followed` called after each choice, with the choices before it.
pub fn on_choice(followed: fn(&Prefs, &mut App), cx: &mut App) {
    cx.global_mut::<Settings>().followed = followed;
}

/// The settings as they are.
pub fn prefs(cx: &App) -> &Prefs {
    &cx.global::<Settings>().prefs
}

/// Saves the settings now, as the app is about to leave.
pub fn write_now(cx: &mut App) {
    cx.global_mut::<Settings>().write();
}

/// Changes the settings, and saves them soon after.
pub fn change(cx: &mut App, change: impl FnOnce(&mut Prefs)) {
    cx.update_global(|settings: &mut Settings, cx| {
        let before = settings.prefs.clone();
        change(&mut settings.prefs);
        if settings.prefs == before {
            return;
        }
        settings.waits = true;
        if settings.prefs.choices() != before.choices() {
            // once it is let go of, all that follows it reads it again
            let (before, followed) = (before.clone(), settings.followed);
            cx.defer(move |cx| followed(&before, cx));
        }
        settings.writing = cx.spawn(async move |cx| {
            cx.background_executor().timer(WRITE_AFTER).await;
            cx.update(|cx| cx.global_mut::<Settings>().write());
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_settings_file_that_cannot_be_read_is_kept_beside() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        assert_eq!(found(Some(file.clone())), (None, Some(file.clone())));
        std::fs::write(&file, "{\"mode\": \"li").unwrap();
        assert_eq!(found(Some(file.clone())), (None, Some(file.clone())));
        let kept = std::fs::read_to_string(dir.path().join("settings.broken.json"));
        assert_eq!(kept.unwrap(), "{\"mode\": \"li");
        // a folder in its place stands for one another program holds
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert_eq!(found(Some(file)), (None, None));
    }

    #[test]
    fn settings_come_back_as_they_were() {
        let mut prefs = Prefs {
            list_width: 280.,
            last_scope: Some(Scope::Untagged),
            ..Prefs::default()
        };
        prefs.keep_place(Place {
            note: NoteId::new(),
            row: 4,
            past: 12.5,
        });
        let text = serde_json::to_string(&prefs).unwrap();
        assert_eq!(Prefs::read(&text), prefs);
    }

    #[test]
    fn a_value_of_a_newer_version_loses_no_other() {
        let read = Prefs::read(r#"{"sort":"byMood","listWidth":300,"newThing":[1]}"#);
        assert_eq!(read.sort, NoteSort::UpdatedDesc);
        assert!((read.list_width - 300.).abs() < 0.1);
        assert!(read.rest.contains_key("newThing"));
        let odd = Prefs::read(r#"{"arrow":"=>","language":"xx","codeFont":"jetbrainsMono"}"#);
        assert_eq!((odd.arrow.as_str(), odd.language), ("➔", None));
        assert_eq!(odd.code_font, CodeFont::JetbrainsMono);
        assert_eq!(Prefs::read("not json"), Prefs::default());
    }

    #[test]
    fn a_hundred_places_are_kept_and_the_oldest_goes() {
        let mut prefs = Prefs::default();
        let notes: Vec<_> = (0..101).map(|_| NoteId::new()).collect();
        for note in &notes {
            prefs.keep_place(Place {
                note: *note,
                row: 1,
                past: 0.,
            });
        }
        assert_eq!(prefs.places.len(), 100);
        assert!(prefs.place_of(notes[0]).is_none());
        assert!(prefs.place_of(notes[100]).is_some());
        // back at its top, there is nothing to remember
        prefs.keep_place(Place {
            note: notes[100],
            row: 0,
            past: 0.,
        });
        assert!(prefs.place_of(notes[100]).is_none());
    }
}
