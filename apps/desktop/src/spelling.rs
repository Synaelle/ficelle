// SPDX-License-Identifier: AGPL-3.0-or-later

//! The spell checker of the system behind the notes, once it is asked for.

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use app_editor::{Editor, Spelling};
use app_spell::{Checker, Opened};
use gpui_kit::{App, Entity, FutureExt, Global, Task};

use crate::menus::{Item, row};
use crate::session::data_dir;
use crate::settings::prefs;
use crate::text::t;

/// How long a menu waits for its suggestions. It opens without them past it.
const PATIENCE: Duration = Duration::from_millis(400);

struct Words(Checker);

impl Global for Words {}

impl Spelling for Words {
    fn check(&self, texts: Vec<String>, cx: &mut App) -> Task<Vec<Vec<Range<usize>>>> {
        let checker = self.0.clone();
        cx.background_executor()
            .spawn(async move { texts.iter().map(|text| checker.check(text)).collect() })
    }
}

/// The checker, started the first time. `None` while the setting is off.
fn checker(cx: &mut App) -> Option<Checker> {
    if !prefs(cx).spellcheck {
        return None;
    }
    if !cx.has_global::<Words>() {
        let words = data_dir()?.join("learned-words.txt");
        cx.set_global(Words(Checker::open(None, &words)));
    }
    Some(cx.global::<Words>().0.clone())
}

/// What the editor underlines with.
pub fn spelling(cx: &mut App) -> Option<Rc<dyn Spelling>> {
    checker(cx).map(|checker| Rc::new(Words(checker)) as Rc<dyn Spelling>)
}

/// The languages it checks and those it cannot, once all are read. `None`
/// while the setting is off.
pub fn opened(cx: &mut App) -> Option<Task<Opened>> {
    let checker = checker(cx)?;
    let read = async move { checker.opened() };
    Some(cx.background_executor().spawn(read))
}

/// The words that could be meant by `word`, the likeliest first. `None` when
/// they do not come soon enough.
pub fn suggest(word: &str, cx: &mut App) -> Task<Option<Vec<String>>> {
    let Some(checker) = checker(cx) else {
        return Task::ready(None);
    };
    let word = word.to_owned();
    let background = cx.background_executor().clone();
    background.clone().spawn(async move {
        let found = background.spawn(async move { checker.suggest(&word) });
        found.with_timeout(PATIENCE, &background).await.ok()
    })
}

/// The rows of a menu for a word that is misspelled: those that could be
/// `meant`, and putting it in the dictionary.
pub fn rows(word: &str, meant: &[String], editor: &Entity<Editor>) -> Vec<Item> {
    let mut rows: Vec<Item> = Vec::new();
    for with in meant {
        let (editor, own) = (editor.clone(), with.clone());
        let correct = row(with.clone(), move |_, cx| {
            editor.update(cx, |editor, cx| editor.correct(&own, cx));
        });
        rows.push(correct.into());
    }
    let (editor, word) = (editor.clone(), word.to_owned());
    let learned = row(t("editor.learnWord"), move |_, cx| {
        learn(&word, &editor, cx);
    });
    rows.push(learned.into());
    rows
}

/// Puts a word in the dictionary, and looks at the note again.
fn learn(word: &str, editor: &Entity<Editor>, cx: &mut App) {
    let Some(checker) = checker(cx) else {
        return;
    };
    let (word, editor) = (word.to_owned(), editor.downgrade());
    let learned = cx
        .background_executor()
        .spawn(async move { checker.learn(&word) });
    cx.spawn(async move |cx| {
        if let Err(err) = learned.await {
            eprintln!("the word was not learned: {err}");
        }
        let _ = editor.update(cx, Editor::spell_again);
    })
    .detach();
}
