// SPDX-License-Identifier: AGPL-3.0-or-later

//! The keys of the app. Any can be changed in the settings, written as
//! `Mod+Shift+K` with Mod for Ctrl, and the choice is the same file as
//! before.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::{Action, App, KeyBinding, KeyBindingContextPredicate, SharedString, actions};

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
    let app = APP.iter().map(|(name, key, _)| (*name, *key));
    let known = app.chain(EDITOR).find(|(own, _)| *own == name);
    let Some((_, default)) = known else {
        return SharedString::default();
    };
    let key = chosen(name, default, cx);
    let named = key.split('+').map(|part| match part {
        "Mod" => t("keys.ctrl"),
        "Shift" => t("keys.shift"),
        "Alt" => t("keys.alt"),
        "Backspace" => t("keys.backspace"),
        "Delete" => t("keys.delete"),
        "Enter" => t("keys.enter"),
        "Escape" => t("keys.escape"),
        " " => t("keys.space"),
        "ArrowLeft" => "←".into(),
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
}
