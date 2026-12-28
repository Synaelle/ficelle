// SPDX-License-Identifier: AGPL-3.0-or-later

//! Misspelled words. Only the rows in sight are looked at, once each until
//! their words change, and away from the window.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Context, Task, UnderlineStyle, Window, point, px};

use super::Editor;
use super::frame::Drawn;
use crate::document::Place;
use crate::edit::Selection;
use crate::rich::Rich;
use crate::row::Row;

/// The wait after the last change: a word being typed is no word yet.
const PAUSE: Duration = Duration::from_millis(250);

/// The rows remembered. A few screens of text, past it all are forgotten.
const KEPT: usize = 4000;

/// What finds misspelled words, given by the app.
pub trait Spelling {
    /// The misspelled words of each text, as byte ranges in order.
    fn check(&self, texts: Vec<String>, cx: &mut App) -> Task<Vec<Vec<Range<usize>>>>;
}

type Found = Rc<[Range<usize>]>;

#[derive(Default)]
pub(super) struct Spelled {
    by: Option<Rc<dyn Spelling>>,
    /// What was found, by the words of a row.
    known: HashMap<String, Found>,
    /// What each row showed last, so that its marks stay while it is edited.
    shown: RefCell<HashMap<usize, (String, Found)>>,
    /// `None` while nothing is looked at.
    asking: Option<Task<()>>,
}

/// Whether a row is words, and not code or a formula.
fn read(row: &Row) -> bool {
    row.styled() && !row.rich.is_empty()
}

/// Whether nothing of `range` is code, an address, a picture or a link to a
/// note: those are no words of a language.
fn words(rich: &Rich, range: &Range<usize>) -> bool {
    rich.stretches()
        .filter(|(own, _)| own.start < range.end && range.start < own.end)
        .all(|(_, style)| {
            let address = style.link.as_ref().is_some_and(|link| link.bare);
            !style.code && !style.raw && !address && style.atom.is_none()
        })
}

/// What is left of the marks of `old` once it became `new`: those that the
/// edit did not touch, where they are now.
fn kept(old: &str, marks: &[Range<usize>], new: &str) -> Vec<Range<usize>> {
    let same = |(a, b): &(u8, u8)| a == b;
    let head = old.bytes().zip(new.bytes()).take_while(same).count();
    let most = old.len().min(new.len()) - head;
    let ends = old.bytes().rev().zip(new.bytes().rev());
    let tail = ends.take(most).take_while(same).count();
    marks
        .iter()
        .filter_map(|mark| {
            if mark.end < head {
                Some(mark.clone())
            } else if mark.start > old.len() - tail {
                let from_end = |at: usize| new.len() - (old.len() - at);
                Some(from_end(mark.start)..from_end(mark.end))
            } else {
                None
            }
        })
        .collect()
}

impl Editor {
    /// Underlines misspelled words, or with `None` no more.
    pub fn set_spelling(&mut self, by: Option<Rc<dyn Spelling>>, cx: &mut Context<Self>) {
        if by.is_none() && self.spelled.by.is_none() {
            return;
        }
        self.spelled = Spelled {
            by,
            ..Spelled::default()
        };
        cx.notify();
    }

    /// Looks at every word again: one was learned.
    pub fn spell_again(&mut self, cx: &mut Context<Self>) {
        self.spelled.known.clear();
        self.spelled.shown.borrow_mut().clear();
        self.spelled.asking = None;
        cx.notify();
    }

    /// Asks about the rows in sight that were not looked at yet.
    pub(super) fn look_at_words(&mut self, cx: &mut Context<Self>) {
        if self.spelled.by.is_none() || self.spelled.asking.is_some() || self.new_rows().is_empty()
        {
            return;
        }
        self.spelled.asking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            let asked = this.update(cx, |this, cx| {
                let texts = this.new_rows();
                let by = this.spelled.by.clone();
                by.map(|by| (texts.clone(), by.check(texts, cx)))
            });
            let Ok(Some((texts, found))) = asked else {
                return;
            };
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                let known = &mut this.spelled.known;
                if known.len() > KEPT {
                    known.clear();
                    this.spelled.shown.borrow_mut().clear();
                }
                known.extend(texts.into_iter().zip(found.into_iter().map(Rc::from)));
                this.spelled.asking = None;
                cx.notify();
            });
        }));
    }

    fn new_rows(&self) -> Vec<String> {
        let Some(frame) = &self.frame else {
            return Vec::new();
        };
        let rows = frame.rows.iter().map(|drawn| &drawn.layout.row);
        rows.filter(|row| read(row) && !self.spelled.known.contains_key(row.rich.text()))
            .map(|row| row.rich.text().to_owned())
            .collect()
    }

    /// The misspelled words of a row that show. Not the one that is still
    /// being typed.
    fn misspelled(&self, index: usize, row: &Row) -> Vec<Range<usize>> {
        let text = row.rich.text();
        let mut shown = self.spelled.shown.borrow_mut();
        let marks = match (self.spelled.known.get(text), shown.get(&index)) {
            (Some(known), Some((old, _))) if old == text => known.to_vec(),
            (Some(known), _) => {
                shown.insert(index, (text.to_owned(), known.clone()));
                known.to_vec()
            }
            (None, Some((old, marks))) => kept(old, marks, text),
            (None, None) => Vec::new(),
        };
        let caret = self.editing.selection();
        let typing = |range: &Range<usize>| {
            self.typed
                && caret.is_caret()
                && caret.head
                    == Place {
                        row: index,
                        at: range.end,
                    }
        };
        marks
            .into_iter()
            .filter(|range| words(&row.rich, range) && !typing(range))
            .collect()
    }

    pub(super) fn draw_misspelled(&self, drawn: &Drawn, window: &mut Window) {
        let (layout, look) = (&drawn.layout, &self.look);
        if self.spelled.by.is_none() || !read(&layout.row) {
            return;
        }
        let style = UnderlineStyle {
            thickness: px(1.),
            color: Some(look.callouts.danger),
            wavy: true,
        };
        // under the tails of the letters
        let up = (layout.line_height - layout.size * 1.2).max(px(0.)) / 2. + px(2.);
        for range in self.misspelled(drawn.index, &layout.row) {
            for (at, size) in layout.boxes(&range, false) {
                let from = drawn.words + at + point(px(0.), size.height - up);
                window.paint_underline(from, size.width, &style);
            }
        }
    }

    /// The misspelled word at `place`, where it is and what it says.
    pub(super) fn misspelled_at(&self, place: Place) -> Option<(Selection, String)> {
        self.spelled.by.as_ref()?;
        let row = self.editing.document().row(place.row);
        let range = self
            .misspelled(place.row, row)
            .into_iter()
            .find(|range| range.start <= place.at && place.at <= range.end)?;
        let word = row.rich.text()[range.clone()].to_owned();
        let at = |at| Place { at, ..place };
        let whole = Selection {
            anchor: at(range.start),
            head: at(range.end),
        };
        Some((whole, word))
    }

    /// Puts `with` in place of the misspelled word that is selected, for the
    /// menu that is open for it.
    pub fn correct(&mut self, with: &str, cx: &mut Context<Self>) {
        let place = self.editing.selection().range().start;
        let Some((whole, _)) = self.misspelled_at(place) else {
            return;
        };
        self.change(cx, |editing| {
            editing.select(whole.anchor, whole.head);
            editing.paste(with);
        });
    }
}
