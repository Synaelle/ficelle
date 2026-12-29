// SPDX-License-Identifier: AGPL-3.0-or-later

//! The keys of the app. Any can be changed in the settings, written as
//! `Mod+Shift+K` with Mod for Ctrl, and the choice is the same file as
//! before.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::{
    Action, App, Global, KeyBinding, KeyBindingContextPredicate, Keystroke, SharedString, actions,
};

use crate::settings::prefs;
use crate::text::t;

actions!(
    ficelle,
    [
        Back, FindInNote, NewNote, Pin, Save, Search, Settings, Sides, Trash,
    ]
);

/// Where the keys work: the main window, whatever has the focus in it.
pub const CONTEXT: &str = "Ficelle";

/// The name of an action in the settings, its key unless changed, and what
/// it does.
type Bound = (&'static str, &'static str, fn() -> Box<dyn Action>);

const APP: [Bound; 9] = [
    ("newNote", "Mod+N", || Box::new(NewNote)),
    ("search", "Mod+Shift+F", || Box::new(Search)),
    ("findInNote", "Mod+F", || Box::new(FindInNote)),
    ("pin", "Mod+Shift+P", || Box::new(Pin)),
    ("trash", "Mod+Backspace", || Box::new(Trash)),
    ("back", "Alt+ArrowLeft", || Box::new(Back)),
    ("settings", "Mod+,", || Box::new(Settings)),
    ("sides", "F9", || Box::new(Sides)),
    ("syncNow", "Mod+S", || Box::new(Save)),
];

/// `None` for a key that cannot be read.
fn bound(key: &str, action: Box<dyn Action>, cx: &App) -> Option<KeyBinding> {
    let context = KeyBindingContextPredicate::parse(CONTEXT).ok().map(Rc::new);
    KeyBinding::load(&written(key), action, context, false, None, cx).ok()
}

/// Those of the editor, which has the same by default.
const EDITOR: [(&str, &str); 7] = [
    ("bold", "Mod+B"),
    ("italic", "Mod+I"),
    ("strike", "Mod+Shift+X"),
    ("code", "Mod+E"),
    ("link", "Mod+K"),
    ("checklist", "Mod+Shift+9"),
    ("deleteLine", "Mod+Shift+K"),
];

fn chosen(name: &str, default: &str, cx: &App) -> String {
    let own = prefs(cx).shortcuts.get(name);
    own.map_or(default, String::as_str).to_owned()
}

/// `Mod+Shift+ArrowLeft` as GPUI writes it, `ctrl-shift-left`.
fn written(key: &str) -> String {
    let mut parts: Vec<_> = key.split('+').collect();
    // the plus itself
    if key.ends_with("++") {
        parts.truncate(parts.len() - 2);
        parts.push("+");
    }
    let named = parts.into_iter().map(|part| match part {
        "Mod" => "ctrl".to_owned(),
        "ArrowLeft" => "left".to_owned(),
        "ArrowRight" => "right".to_owned(),
        "ArrowUp" => "up".to_owned(),
        "ArrowDown" => "down".to_owned(),
        " " => "space".to_owned(),
        other => other.to_lowercase(),
    });
    named.collect::<Vec<_>>().join("-")
}

/// Every action whose key can be changed, in the order the settings list them.
pub fn actions() -> impl Iterator<Item = &'static str> {
    let app = APP.iter().map(|(name, ..)| *name);
    app.chain(EDITOR.iter().map(|(name, _)| *name))
}

fn key_of(name: &str, cx: &App) -> Option<String> {
    let app = APP.iter().map(|(name, key, _)| (*name, *key));
    let (_, default) = app.chain(EDITOR).find(|(own, _)| *own == name)?;
    Some(chosen(name, default, cx))
}

/// The other thing that the key of `name` does too, an action or
/// [`QUICK_NOTE`].
pub fn same_as(name: &str, cx: &App) -> Option<&'static str> {
    let key = key_of(name, cx)?;
    let quick = prefs(cx).quick_note_shortcut.as_deref();
    let quick = (quick == Some(&*key)).then_some(QUICK_NOTE);
    let other = |own: &&str| *own != name && key_of(own, cx).as_deref() == Some(&*key);
    actions().find(other).or(quick)
}

/// What was typed as the settings write it, `None` for what cannot be a
/// shortcut: it would fire while typing. One that works `everywhere` is a
/// letter, a digit or an F key.
pub fn recorded(key: &Keystroke, everywhere: bool) -> Option<String> {
    let held = &key.modifiers;
    let own = key.key.as_str();
    let numbered = own.strip_prefix('f').and_then(|n| n.parse::<u8>().ok());
    if !(held.control || held.alt || numbered.is_some() && !everywhere) {
        return None;
    }
    let simple = own.len() == 1 && own.chars().all(|c| c.is_ascii_alphanumeric());
    if everywhere && !simple && numbered.is_none() {
        return None;
    }
    let named = match own {
        "" | "shift" | "control" | "alt" | "platform" | "function" => return None,
        "left" => "ArrowLeft".to_owned(),
        "right" => "ArrowRight".to_owned(),
        "up" => "ArrowUp".to_owned(),
        "down" => "ArrowDown".to_owned(),
        "space" => " ".to_owned(),
        "pageup" => "PageUp".to_owned(),
        "pagedown" => "PageDown".to_owned(),
        own if own.chars().count() == 1 || numbered.is_some() => own.to_uppercase(),
        own => own[..1].to_uppercase() + &own[1..],
    };
    let parts = [
        held.control.then_some("Mod"),
        held.alt.then_some("Alt"),
        held.shift.then_some("Shift"),
        Some(&*named),
    ];
    Some(parts.into_iter().flatten().collect::<Vec<_>>().join("+"))
}

// --- the shortcut that works in every app

/// Its name among those of the actions.
pub const QUICK_NOTE: &str = "quickNote";
/// What it is when it is turned on.
pub const QUICK_NOTE_KEY: &str = "Mod+Alt+N";

/// Asks the system for the keys, or gives them back with `None`. False when
/// another app has them.
type Hold = fn(Option<&str>, &mut App) -> bool;

struct Everywhere {
    hold: Hold,
    /// The system refused the last keys asked for.
    taken: bool,
}

impl Global for Everywhere {}

/// Has `hold` asked for the keys of the quick note, now for those chosen and
/// after each change of them.
pub fn hold_quick_note(hold: Hold, cx: &mut App) {
    let key = prefs(cx).quick_note_shortcut.clone();
    let taken = key.is_some() && !hold(key.as_deref(), cx);
    cx.set_global(Everywhere { hold, taken });
}

/// Chooses the keys of the quick note, `None` for none. Those another app
/// has are not taken, and the former stay.
pub fn choose_quick_note(key: Option<String>, cx: &mut App) {
    if let Some(ask) = cx.try_global::<Everywhere>().map(|own| own.hold) {
        let taken = !ask(key.as_deref(), cx);
        cx.global_mut::<Everywhere>().taken = taken;
        if taken {
            let former = prefs(cx).quick_note_shortcut.clone();
            ask(former.as_deref(), cx);
            return cx.refresh_windows();
        }
    }
    crate::settings::change(cx, |prefs| prefs.quick_note_shortcut = key);
}

/// The desktop, which was asked, refused the keys after all.
#[cfg(target_os = "linux")]
pub fn quick_note_refused(cx: &mut App) {
    cx.global_mut::<Everywhere>().taken = true;
    cx.refresh_windows();
}

/// Whether another app has the keys last asked for.
pub fn quick_note_taken(cx: &App) -> bool {
    cx.try_global::<Everywhere>().is_some_and(|own| own.taken)
}

/// Binds the keys. Those of the editor and of the ready-made controls are
/// there already.
pub fn bind(cx: &mut App) {
    let app = APP.map(|(name, default, action)| {
        bound(&chosen(name, default, cx), action(), cx).or_else(|| bound(default, action(), cx))
    });
    cx.bind_keys(app.into_iter().flatten());
    let editor: Vec<_> = EDITOR
        .iter()
        .filter_map(|(name, default)| app_editor::bound(name, &written(&chosen(name, default, cx))))
        .collect();
    cx.bind_keys(editor);
}

/// The choice of keys changed from `before`: the old ones do nothing any more.
pub fn change(before: &BTreeMap<String, String>, cx: &mut App) {
    let old = |name: &str, default: &str| {
        let key = before.get(name).map_or(default, String::as_str);
        written(key)
    };
    let context = KeyBindingContextPredicate::parse(CONTEXT).ok().map(Rc::new);
    let app: Vec<_> = APP
        .iter()
        .filter_map(|(name, default, _)| {
            let nothing = Box::new(gpui_kit::NoAction {});
            KeyBinding::load(
                &old(name, default),
                nothing,
                context.clone(),
                false,
                None,
                cx,
            )
            .ok()
        })
        .collect();
    cx.bind_keys(app);
    let editor = EDITOR.iter().map(|(name, default)| old(name, default));
    cx.bind_keys(editor.filter_map(|key| app_editor::unbound(&key)));
    bind(cx);
}

/// The key of `name`, as the keyboard of the app's language has it.
pub fn said(name: &str, cx: &App) -> SharedString {
    key_of(name, cx).map_or_default(|key| shown(&key))
}

/// A shortcut as the keyboard of the app's language has it.
pub fn shown(key: &str) -> SharedString {
    // the plus itself
    let (parts, plus) = match key.strip_suffix("++") {
        Some(parts) => (parts, Some("+")),
        None => (key, None),
    };
    let named = parts.split('+').chain(plus).map(|part| match part {
        "Mod" => t("keys.ctrl"),
        "Shift" => t("keys.shift"),
        "Alt" => t("keys.alt"),
        "Backspace" => t("keys.backspace"),
        "Delete" => t("keys.delete"),
        "Enter" => t("keys.enter"),
        "Escape" => t("keys.escape"),
        " " => t("keys.space"),
        "ArrowLeft" => "←".into(),
        "ArrowRight" => "→".into(),
        "ArrowUp" => "↑".into(),
        "ArrowDown" => "↓".into(),
        other => other.to_owned().into(),
    });
    named.map(String::from).collect::<Vec<_>>().join("+").into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_written_as_the_window_reads_them() {
        assert_eq!(written("Mod+Shift+P"), "ctrl-shift-p");
        assert_eq!(written("Alt+ArrowLeft"), "alt-left");
        assert_eq!(written("Mod+,"), "ctrl-,");
        assert_eq!(written("Mod++"), "ctrl-+");
        assert_eq!(written("F9"), "f9");
    }

    #[test]
    fn what_is_typed_is_kept_as_the_settings_write_it() {
        let typed = |key: &'static str| recorded(&Keystroke::parse(key).unwrap(), false);
        assert_eq!(typed("ctrl-shift-p").as_deref(), Some("Mod+Shift+P"));
        assert_eq!(typed("alt-left").as_deref(), Some("Alt+ArrowLeft"));
        assert_eq!(typed("f9").as_deref(), Some("F9"));
        assert_eq!(typed("ctrl-+").as_deref(), Some("Mod++"));
        assert_eq!(typed("ctrl-backspace").as_deref(), Some("Mod+Backspace"));
        for key in ["ctrl-shift-p", "alt-left", "f9", "ctrl-+", "ctrl-pageup"] {
            assert_eq!(written(&typed(key).unwrap()), key);
        }
    }

    #[test]
    fn what_fires_while_typing_is_no_shortcut() {
        let typed = |key: &'static str, all| recorded(&Keystroke::parse(key).unwrap(), all);
        for key in ["p", "shift-p", "enter", "backspace", "space"] {
            assert_eq!(typed(key, false), None, "{key}");
        }
        // in every app, an F key alone is another app's too
        assert_eq!(typed("f9", true), None);
        assert_eq!(typed("ctrl-,", true), None);
        assert_eq!(typed("ctrl-alt-n", true).as_deref(), Some(QUICK_NOTE_KEY));
        assert_eq!(typed("ctrl-f9", true).as_deref(), Some("Mod+F9"));
    }

    #[test]
    fn a_shortcut_is_said_by_its_keys() {
        assert_eq!(shown("Mod+Shift+K"), "Ctrl+Shift+K");
        assert_eq!(shown("Mod++"), "Ctrl++");
        assert_eq!(shown("Alt+ArrowUp"), "Alt+↑");
    }
}
