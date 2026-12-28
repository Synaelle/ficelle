// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the keys and the buttons do to a note: typing, splitting and joining
//! rows, lists, styles, undo. Nothing here knows of a window.

mod lists;
mod rules;

use std::ops::Range;
use std::sync::Arc;

use unicode_segmentation::UnicodeSegmentation;

pub use lists::List;

use crate::document::{Change, Document, Place};
use crate::rich::{Link, Mark, Rich, Style};
use crate::row::{Kind, Level};
use crate::write::Draft;

/// What is selected: from where it began to where the caret is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Selection {
    /// Where it began.
    pub anchor: Place,
    /// Where the caret is.
    pub head: Place,
}

impl Selection {
    /// The caret at `place`, nothing selected.
    #[must_use]
    pub fn caret(place: Place) -> Self {
        Self {
            anchor: place,
            head: place,
        }
    }

    /// From the first place to the last, whichever way it was made.
    #[must_use]
    pub fn range(&self) -> Range<Place> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    /// Whether it is only a caret.
    #[must_use]
    pub fn is_caret(&self) -> bool {
        self.anchor == self.head
    }
}

/// Which way, and how far at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// One character back.
    Left,
    /// One character on.
    Right,
    /// To the start of a word.
    WordLeft,
    /// To the end of a word.
    WordRight,
    /// To the start of the row.
    RowStart,
    /// To the end of the row.
    RowEnd,
    /// To the start of the note.
    Start,
    /// To the end of the note.
    End,
}

/// What a step in the history was, for typing to join the step before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Typing,
    Erasing,
    Other,
}

#[derive(Debug, Clone)]
struct Past {
    changes: Vec<Change>,
    before: Selection,
    after: Selection,
    act: Act,
}

/// Steps kept to undo.
const HISTORY: usize = 1000;

/// A note being edited.
#[derive(Debug, Clone)]
pub struct Editing {
    document: Document,
    selection: Selection,
    /// The style of what is typed next, when it is not the text's around it.
    pending: Option<Style>,
    undo: Vec<Past>,
    redo: Vec<Past>,
    /// The last thing typed was turned into something (`# ` into a heading):
    /// Backspace gives it back as typed.
    turned: bool,
    version: usize,
    /// New list items' ids, counted down from the highest.
    ids: usize,
}

impl Editing {
    /// Opens `source`, the caret at its start.
    #[must_use]
    pub fn new(source: impl Into<String>) -> Self {
        Self {
            document: Document::new(source),
            selection: Selection::default(),
            pending: None,
            undo: Vec::new(),
            redo: Vec::new(),
            turned: false,
            version: 0,
            ids: usize::MAX,
        }
    }

    /// The note.
    #[must_use]
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// A number that is another one after every change.
    #[must_use]
    pub fn version(&self) -> usize {
        self.version
    }

    /// What is selected.
    #[must_use]
    pub fn selection(&self) -> Selection {
        self.selection
    }

    /// Selects, and leaves what was about to be typed in another style.
    pub fn select(&mut self, anchor: Place, head: Place) {
        self.selection = Selection {
            anchor: self.nearest(anchor),
            head: self.nearest(head),
        };
        self.leave_open_line();
        self.pending = None;
        self.turned = false;
        // what is typed from here on is another step
        if let Some(last) = self.undo.last_mut() {
            last.act = Act::Other;
        }
    }

    /// An empty last line goes once the caret is on another row.
    fn leave_open_line(&mut self) {
        if self
            .document
            .open_line
            .is_some_and(|row| row != self.selection.head.row)
        {
            self.document.set_open_line(None);
            self.selection.anchor = self.nearest(self.selection.anchor);
        }
    }

    /// Selects the whole note.
    pub fn select_all(&mut self) {
        self.select(Place::default(), self.document.end());
    }

    /// Selects the word at `place`.
    pub fn select_word(&mut self, place: Place) {
        let place = self.nearest(place);
        let text = self.document.row(place.row).rich.text();
        let word = text
            .split_word_bound_indices()
            .find(|(at, word)| place.at < at + word.len())
            .or_else(|| text.split_word_bound_indices().next_back());
        let (from, to) = word.map_or((0, 0), |(at, word)| (at, at + word.len()));
        self.select(Place { at: from, ..place }, Place { at: to, ..place });
    }

    /// Selects the row at `place`.
    pub fn select_row(&mut self, place: Place) {
        let end = self.document.row(place.row).rich.len();
        self.select(Place { at: 0, ..place }, Place { at: end, ..place });
    }

    /// The place itself, or the closest one that is between two characters.
    fn nearest(&self, place: Place) -> Place {
        let row = place.row.min(self.document.len() - 1);
        let text = self.document.row(row).rich.text();
        let mut at = place.at.min(text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        Place { row, at }
    }

    /// The place one step from `from`.
    #[must_use]
    pub fn step(&self, from: Place, step: Step) -> Place {
        let text = self.document.row(from.row).rich.text();
        let above = |row: usize| Place {
            row,
            at: self.document.row(row).rich.len(),
        };
        let below = |row: usize| Place { row, at: 0 };
        match step {
            Step::Left | Step::WordLeft if from.at == 0 => {
                from.row.checked_sub(1).map_or(from, above)
            }
            Step::Right | Step::WordRight if from.at == text.len() => {
                if from.row + 1 < self.document.len() {
                    below(from.row + 1)
                } else {
                    from
                }
            }
            Step::Left => Place {
                at: text[..from.at]
                    .grapheme_indices(true)
                    .next_back()
                    .map_or(0, |(at, _)| at),
                ..from
            },
            Step::Right => Place {
                at: from.at + text[from.at..].graphemes(true).next().map_or(0, str::len),
                ..from
            },
            Step::WordLeft => Place {
                at: text[..from.at]
                    .unicode_word_indices()
                    .next_back()
                    .map_or(0, |(at, _)| at),
                ..from
            },
            Step::WordRight => Place {
                at: text[from.at..]
                    .unicode_word_indices()
                    .next()
                    .map_or(text.len(), |(at, word)| from.at + at + word.len()),
                ..from
            },
            Step::RowStart => below(from.row),
            Step::RowEnd => above(from.row),
            Step::Start => below(0),
            Step::End => self.document.end(),
        }
    }

    /// Moves the caret, what is selected growing with it when `extend`.
    pub fn go(&mut self, step: Step, extend: bool) {
        let Selection { anchor, head } = self.selection;
        let range = self.selection.range();
        if !extend && !self.selection.is_caret() {
            // the arrows leave a selection by its side
            match step {
                Step::Left => return self.select(range.start, range.start),
                Step::Right => return self.select(range.end, range.end),
                _ => {}
            }
        }
        if step == Step::Right && !extend && self.leaves_code() {
            return;
        }
        let to = self.step(head, step);
        self.select(if extend { anchor } else { to }, to);
    }

    /// At the end of a stretch of code, the first step right only leaves it:
    /// what is typed next is text again.
    fn leaves_code(&mut self) -> bool {
        let head = self.selection.head;
        let rich = &self.document.row(head.row).rich;
        let ends = head.at > 0
            && rich.style_before(head.at).code
            && !(head.at < rich.len() && rich.style_after(head.at).code);
        if !ends || self.pending.as_ref().is_some_and(|style| !style.code) {
            return false;
        }
        self.pending = Some(Style::default());
        true
    }

    // --- history

    /// Runs `change` as one step to undo.
    fn act(&mut self, act: Act, change: impl FnOnce(&mut Self)) {
        let before = self.selection;
        self.turned = false;
        change(self);
        self.leave_open_line();
        let changes = std::mem::take(&mut self.document.changes);
        let after = Selection {
            anchor: self.nearest(self.selection.anchor),
            head: self.nearest(self.selection.head),
        };
        self.selection = after;
        if changes.is_empty() {
            return;
        }
        self.version += 1;
        self.redo.clear();
        match self.undo.last_mut() {
            Some(last) if act != Act::Other && last.act == act && last.after == before => {
                last.changes.extend(changes);
                last.after = after;
            }
            _ => {
                if self.undo.len() == HISTORY {
                    self.undo.remove(0);
                }
                self.undo.push(Past {
                    changes,
                    before,
                    after,
                    act,
                });
            }
        }
    }

    /// Takes back the last step. False when there is none.
    pub fn undo(&mut self) -> bool {
        let Some(past) = self.undo.pop() else {
            return false;
        };
        self.version += 1;
        self.document.set_open_line(None);
        self.document.hold(|document| {
            for change in past.changes.iter().rev() {
                document.splice(change.at..change.at + change.added.len(), &change.removed);
            }
        });
        self.document.changes.clear();
        self.selection = past.before;
        self.pending = None;
        self.turned = false;
        self.redo.push(past);
        true
    }

    /// Does the last undone step again. False when there is none.
    pub fn redo(&mut self) -> bool {
        let Some(past) = self.redo.pop() else {
            return false;
        };
        self.version += 1;
        self.document.set_open_line(None);
        self.document.hold(|document| {
            for change in &past.changes {
                document.splice(change.at..change.at + change.removed.len(), &change.added);
            }
        });
        self.document.changes.clear();
        self.selection = past.after;
        self.pending = None;
        self.undo.push(past);
        true
    }

    // --- typing

    /// The style of what is typed at the caret.
    #[must_use]
    pub fn typing_style(&self) -> Style {
        if let Some(style) = &self.pending {
            return style.clone();
        }
        let from = self.selection.range().start;
        let rich = &self.document.row(from.row).rich;
        if !self.selection.is_caret() {
            return rich.style_after(from.at);
        }
        let after = (from.at < rich.len()).then(|| rich.style_after(from.at));
        let mut style = rich.style_before(from.at);
        let inside = from.at > 0 && after.is_some();
        // a link or a picture ends where it ends, bold goes on
        if !inside || after.as_ref().is_some_and(|after| after.link != style.link) {
            style.link = None;
        }
        style.raw &= inside && after.is_some_and(|after| after.raw);
        style.code &= from.at > 0;
        style
    }

    /// Types `text` in place of what is selected.
    pub fn insert(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        // a step to undo is a word with the spaces after it
        let starts_word = !text.starts_with(char::is_whitespace) && {
            let head = self.selection.head;
            let row = self.document.row(head.row).rich.text();
            row[..head.at].ends_with(char::is_whitespace)
        };
        if starts_word && let Some(last) = self.undo.last_mut() {
            last.act = Act::Other;
        }
        let act = if self.selection.is_caret() {
            Act::Typing
        } else {
            Act::Other
        };
        self.act(act, |this| this.put(text));
        if text.chars().count() == 1 {
            self.turn();
        }
    }

    /// Types what an input method is working on, in place of `over` in the
    /// caret's row. It turns into nothing else, and with `goes_on` it is one
    /// step to undo with what was typed just before.
    pub fn compose(&mut self, over: Option<Range<usize>>, text: &str, goes_on: bool) {
        if let Some(range) = over {
            let row = self.selection.head.row;
            self.selection = Selection {
                anchor: self.nearest(Place {
                    row,
                    at: range.start,
                }),
                head: self.nearest(Place { row, at: range.end }),
            };
        }
        let steps = self.undo.len();
        self.act(Act::Other, |this| this.put(text));
        if goes_on
            && steps > 0
            && self.undo.len() > steps
            && let Some(step) = self.undo.pop()
            && let Some(last) = self.undo.last_mut()
        {
            last.changes.extend(step.changes);
            last.after = step.after;
        }
    }

    fn put(&mut self, text: &str) {
        let style = self.typing_style();
        let mut lines = text.split('\n');
        let first = lines.next().unwrap_or_default().trim_end_matches('\r');
        let Range { start, end } = self.selection.range();
        // in one go: taken out first, a word at the start of a row would
        // leave a space there, which Markdown drops
        if start.row == end.row && !first.is_empty() {
            self.put_words(end.at - start.at, first, &style);
        } else {
            self.erase();
            self.put_words(0, first, &style);
        }
        for line in lines {
            self.split();
            self.put_words(0, line.trim_end_matches('\r'), &style);
        }
    }

    /// Puts words at the caret, or where what is selected starts, in place
    /// of the next `over` bytes.
    fn put_words(&mut self, over: usize, text: &str, style: &Style) {
        if text.is_empty() {
            return;
        }
        let mut head = self.selection.range().start;
        if self.document.row(head.row).kind == Kind::Divider {
            self.paragraph_below();
            head = self.selection.head;
        }
        let rich = &self.document.row(head.row).rich;
        // spaces typed after bold words are not bold in Markdown until a
        // word follows them
        let before = &rich.text()[..head.at];
        let words = before.trim_end_matches([' ', '\t']).len();
        let joins = words > 0 && words < head.at && {
            let was = rich.style_before(words);
            [Mark::Bold, Mark::Italic, Mark::Strike]
                .iter()
                .any(|m| style.has(*m) && was.has(*m))
        };
        let (from, mut with) = if joins {
            let mut spaces = style.clone();
            let was = rich.style_before(words);
            for mark in [Mark::Bold, Mark::Italic, Mark::Strike] {
                spaces.set(mark, style.has(mark) && was.has(mark));
            }
            spaces.link = None;
            spaces.code = false;
            (words, Rich::new(&before[words..], spaces))
        } else {
            (head.at, Rich::default())
        };
        with.push(text, style);
        let place = self.document.rewrite(head.row, from..head.at + over, &with);
        self.selection = Selection::caret(place);
        let marked = style.bold || style.italic || style.strike;
        self.pending = (marked && text.ends_with(char::is_whitespace)).then(|| style.clone());
    }

    /// Takes out what is selected.
    fn erase(&mut self) {
        self.take_out();
        self.selection = Selection::caret(self.nearest(self.selection.head));
    }

    fn take_out(&mut self) {
        let Range { start, end } = self.selection.range();
        if start == end {
            return;
        }
        self.selection = Selection::caret(start);
        // nothing left of the note, not even that it was a heading
        if start == Place::default() && end == self.document.end() {
            let blank = Draft {
                kind: Kind::Paragraph,
                levels: Vec::new(),
                lines: vec![String::new()],
            };
            self.document.redraft(0..self.document.len(), &[blank]);
            return;
        }
        if start.row == end.row {
            let place = self
                .document
                .rewrite(start.row, start.at..end.at, &Rich::default());
            self.selection = Selection::caret(place);
            return;
        }
        self.join(start, end);
        // the items after those gone
        self.number(start.row);
        self.number(start.row + 1);
    }

    /// Takes out everything from `start` to `end`, on two rows: what is left
    /// of them is one row, the first one's kind.
    fn join(&mut self, start: Place, end: Place) {
        let first = self.document.row(start.row).clone();
        let last = self.document.row(end.row).clone();
        let kept = first.rich.slice(0..start.at);
        let mut rest = last.rich.slice(end.at..last.rich.len());
        // an empty line in front of something goes, not what follows it
        if kept.is_empty() && self.document.draft(start.row).blank() && end.at == 0 {
            let draft = self.document.draft(end.row);
            self.replace(start.row..end.row + 1, vec![draft], &[]);
            self.selection = Selection::caret(Place { at: 0, ..start });
            return;
        }
        let mut draft = self.document.draft(start.row);
        if first.styled() {
            if !last.styled() {
                rest = Rich::plain(rest.text().replace('\n', " "));
            }
            let mut words = kept;
            let at = words.len();
            words.append(&rest);
            let (words, at) = words.settled_at(at);
            draft.lines = Document::words_of(&words, first.kind);
            self.replace(start.row..end.row + 1, vec![draft], &last.levels);
            self.selection = Selection::caret(Place { at, ..start });
        } else if first.kind == Kind::Divider {
            let mut drafts = Vec::new();
            if !rest.is_empty() {
                let mut below = self.document.draft(end.row);
                if last.styled() {
                    below.lines = Document::words_of(&rest, last.kind);
                }
                drafts.push(below);
            }
            drafts.insert(0, draft);
            self.replace(start.row..end.row + 1, drafts, &[]);
        } else {
            let mut text = kept.text().to_owned();
            text.push_str(rest.text());
            draft.lines = text.split('\n').map(str::to_owned).collect();
            self.replace(start.row..end.row + 1, vec![draft], &last.levels);
        }
    }

    /// Enter.
    pub fn enter(&mut self) {
        self.act(Act::Other, |this| {
            this.erase();
            this.split();
        });
    }

    /// Shift and Enter: another line of the same row.
    pub fn line_break(&mut self) {
        let row = self.document.row(self.selection.range().start.row);
        if row.kind != Kind::Paragraph {
            return self.enter();
        }
        let style = Style {
            code: false,
            raw: false,
            ..self.typing_style()
        };
        self.act(Act::Other, |this| {
            this.erase();
            let Place { row, at } = this.selection.head;
            let rich = &this.document.row(row).rich;
            if at == 0
                || rich.text()[..at].ends_with('\n')
                || rich.text()[at..].starts_with('\n') && this.document.open_line.is_none()
            {
                return this.split();
            }
            // a second one leaves the row, as Enter does
            if this.document.open_line == Some(row) && at + 1 >= rich.len() {
                return this.split();
            }
            let place = this.document.rewrite(row, at..at, &Rich::new("\n", style));
            this.selection = Selection::caret(place);
        });
    }

    /// Parts the row in two at the caret.
    fn split(&mut self) {
        let Place { row, at } = self.selection.head;
        self.document.set_open_line(None);
        let at = self.nearest(Place { row, at }).at;
        let here = self.document.row(row).clone();
        let below = Place {
            row: row + 1,
            at: 0,
        };
        self.pending = None;
        match here.kind {
            Kind::Block if at < here.rich.len() => {
                let place = self.document.rewrite(row, at..at, &Rich::plain("\n"));
                self.selection = Selection::caret(place);
                return;
            }
            Kind::Divider | Kind::Block => return self.paragraph_below(),
            _ => {}
        }
        if here.rich.is_empty() && here.kind == Kind::Paragraph && !here.levels.is_empty() {
            return self.lift(row);
        }
        let style = here.rich.style_before(at);
        let mut above = self.document.draft(row);
        let mut rest = above.clone();
        above.lines = Document::words_of(&here.rich.slice(0..at), here.kind);
        rest.lines = Document::words_of(&here.rich.slice(at..here.rich.len()), here.kind);
        if at == 0 && !here.rich.is_empty() {
            // the line made above a heading is text
            above.kind = Kind::Paragraph;
        } else {
            rest.kind = Kind::Paragraph;
        }
        self.next_item(&mut rest.levels);
        let levels = here.levels.clone();
        self.replace_with(row..row + 1, vec![above, rest.clone()], |draft| {
            crate::edit::lists::move_under(draft, &levels, &rest.levels);
        });
        self.number(below.row);
        self.selection = Selection::caret(below);
        // bold goes on on the next line
        if at == here.rich.len() && (style.bold || style.italic || style.strike) {
            self.pending = Some(Style {
                bold: style.bold,
                italic: style.italic,
                strike: style.strike,
                ..Style::default()
            });
        }
    }

    /// An empty line under the caret's row, the caret in it.
    fn paragraph_below(&mut self) {
        let row = self.selection.head.row;
        let here = self.document.draft(row);
        let blank = Draft {
            kind: Kind::Paragraph,
            levels: Vec::new(),
            lines: vec![String::new()],
        };
        self.replace(row..row + 1, vec![here, blank], &[]);
        self.selection = Selection::caret(Place {
            row: row + 1,
            at: 0,
        });
    }

    /// Adds an empty line at the end unless there is one, the caret in it: a
    /// click under the note goes on writing.
    pub fn write_at_end(&mut self) {
        let end = self.document.end();
        self.select(end, end);
        let row = self.document.row(end.row);
        if !row.rich.is_empty() || !row.levels.is_empty() || row.kind != Kind::Paragraph {
            self.act(Act::Other, Self::paragraph_below);
        }
    }

    /// Backspace, or with `word` the word before the caret.
    pub fn backspace(&mut self, word: bool) {
        if self.turned && self.undo() {
            return;
        }
        if !self.selection.is_caret() {
            return self.act(Act::Other, Self::erase);
        }
        let head = self.selection.head;
        if head.at == 0 {
            return self.act(Act::Other, Self::back_from_start);
        }
        let from = self.step(head, if word { Step::WordLeft } else { Step::Left });
        self.cut_words(from, head);
    }

    /// Delete, or with `word` the word after the caret.
    pub fn delete(&mut self, word: bool) {
        if !self.selection.is_caret() {
            return self.act(Act::Other, Self::erase);
        }
        let head = self.selection.head;
        let to = self.step(head, if word { Step::WordRight } else { Step::Right });
        if to.row == head.row {
            return self.cut_words(head, to);
        }
        self.act(Act::Other, |this| {
            if this.document.row(to.row).kind == Kind::Divider {
                this.replace(to.row..to.row + 1, Vec::new(), &[]);
            } else {
                this.join(head, to);
                this.number(head.row);
                this.number(head.row + 1);
            }
        });
    }

    fn cut_words(&mut self, from: Place, to: Place) {
        let style = self.typing_style();
        self.act(Act::Erasing, |this| {
            let place = this
                .document
                .rewrite(from.row, from.at..to.at, &Rich::default());
            this.selection = Selection::caret(place);
            // the next word typed is as the one erased
            let marked = style.bold || style.italic || style.strike;
            this.pending = marked.then_some(Style {
                link: None,
                ..style
            });
        });
    }

    /// Backspace at the start of a row takes off what it is, one thing at a
    /// time, and then joins it to the row above.
    fn back_from_start(&mut self) {
        let row = self.selection.head.row;
        let here = self.document.row(row).clone();
        if matches!(here.kind, Kind::Heading(_)) {
            let mut draft = self.document.draft(row);
            draft.kind = Kind::Paragraph;
            draft.lines = Document::words_of(&here.rich, Kind::Paragraph);
            return self.replace(row..row + 1, vec![draft], &[]);
        }
        if here.item().is_none_or(|item| item.first) && !here.levels.is_empty() {
            return self.lift(row);
        }
        let Some(above) = row.checked_sub(1) else {
            return;
        };
        if self.document.row(above).kind == Kind::Divider {
            self.replace(above..row, Vec::new(), &[]);
            self.selection = Selection::caret(Place { row: above, at: 0 });
            return;
        }
        let end = Place {
            row: above,
            at: self.document.row(above).rich.len(),
        };
        self.join(end, Place { row, at: 0 });
        self.number(above);
        self.number(row);
    }

    // --- styles

    /// The rows and the part of each that is selected.
    fn parts(&self) -> Vec<(usize, Range<usize>)> {
        let Range { start, end } = self.selection.range();
        (start.row..=end.row)
            .map(|row| {
                let len = self.document.row(row).rich.len();
                let from = if row == start.row { start.at } else { 0 };
                let to = if row == end.row { end.at } else { len };
                (row, from..to)
            })
            .collect()
    }

    /// Whether everything selected, or what is about to be typed, has `mark`.
    #[must_use]
    pub fn has(&self, mark: Mark) -> bool {
        if self.selection.is_caret() {
            return self.typing_style().has(mark);
        }
        let mut any = false;
        for (row, range) in self.parts() {
            let row = self.document.row(row);
            if !row.styled() {
                continue;
            }
            for (at, style) in row.rich.slice(range.clone()).stretches() {
                let words = &row.rich.text()[range.start + at.start..range.start + at.end];
                if words.trim().is_empty() {
                    continue;
                }
                if !style.has(mark) {
                    return false;
                }
                any = true;
            }
        }
        any
    }

    /// Turns `mark` on or off for what is selected, or for what is typed
    /// next.
    pub fn toggle(&mut self, mark: Mark) {
        let on = !self.has(mark);
        if self.selection.is_caret() {
            let mut style = self.typing_style();
            style.set(mark, on);
            self.pending = Some(style);
            return;
        }
        self.restyle(|style| {
            style.set(mark, on);
            // Markdown has no bold inside code
            if mark == Mark::Code && on {
                style.bold = false;
                style.italic = false;
                style.strike = false;
            } else if style.code && mark != Mark::Code {
                style.set(mark, false);
            }
        });
    }

    fn restyle(&mut self, change: impl Fn(&mut Style) + Copy) {
        let parts = self.parts();
        self.restyle_parts(parts, |style| {
            if !style.raw {
                change(style);
            }
        });
    }

    fn restyle_parts(&mut self, parts: Vec<(usize, Range<usize>)>, change: impl Fn(&mut Style)) {
        let selection = self.selection;
        self.act(Act::Other, |this| {
            this.document.hold(|document| {
                for (row, range) in parts.into_iter().rev() {
                    let here = document.row(row).clone();
                    if here.styled() && !range.is_empty() {
                        let with = here.rich.slice(range.clone());
                        let with = with.restyled(0..with.len(), &change);
                        document.rewrite(row, range, &with);
                    }
                }
            });
            this.selection = selection;
        });
    }

    /// The link at the caret, and where its words are.
    #[must_use]
    pub fn link(&self) -> Option<(Arc<Link>, Range<Place>)> {
        let Place { row, at } = self.selection.range().start;
        let rich = &self.document.row(row).rich;
        let found = rich.ranges(|style| style.link.is_some());
        let range = found
            .into_iter()
            .find(|range| range.start <= at && at <= range.end)?;
        let link = rich.style_after(range.start).link?;
        Some((
            link,
            Place {
                row,
                at: range.start,
            }..Place { row, at: range.end },
        ))
    }

    /// Links what is selected, or the link at the caret, to `url`. An empty
    /// one takes the link off. With nothing to link, the address is written.
    pub fn set_link(&mut self, url: &str) {
        let url = rules::address(url);
        let mut parts = self.parts();
        let mut caret = self.selection.is_caret();
        if caret && let Some((_, words)) = self.link() {
            parts = vec![(words.start.row, words.start.at..words.end.at)];
            caret = false;
        }
        let link = (!url.is_empty()).then(|| {
            Arc::new(Link {
                url: url.clone(),
                title: String::new(),
                bare: false,
            })
        });
        if caret {
            if link.is_some() {
                self.pending = Some(Style {
                    link,
                    ..self.typing_style()
                });
                self.act(Act::Other, |this| this.put(&url));
                self.pending = None;
            }
            return;
        }
        self.restyle_parts(parts, |style| style.link.clone_from(&link));
    }

    // --- the clipboard

    /// The words selected, a line for each row.
    #[must_use]
    pub fn selected_text(&self) -> String {
        self.parts()
            .into_iter()
            .map(|(row, range)| &self.document.row(row).rich.text()[range])
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Takes out what is selected and gives it back.
    pub fn cut(&mut self) -> String {
        let text = self.selected_text();
        self.act(Act::Other, Self::erase);
        text
    }

    /// Puts `text` in, a row for each of its lines.
    pub fn paste(&mut self, text: &str) {
        self.act(Act::Other, |this| this.put(text));
    }

    // --- rows

    /// Replaces rows. Those after them that were inside an item now gone go
    /// into what takes its place, which has `gone` for its levels before.
    fn replace(&mut self, range: Range<usize>, drafts: Vec<Draft>, gone: &[Level]) {
        let to = drafts
            .last()
            .map_or_else(Vec::new, |draft| draft.levels.clone());
        self.replace_with(range, drafts, |draft| lists::move_under(draft, gone, &to));
    }

    /// Replaces rows, and changes those after them for as long as `follow`
    /// finds something to change.
    fn replace_with(
        &mut self,
        range: Range<usize>,
        mut drafts: Vec<Draft>,
        follow: impl Fn(&mut Draft),
    ) {
        let mut end = range.end;
        while end < self.document.len() {
            let was = self.document.draft(end);
            let mut is = was.clone();
            follow(&mut is);
            if is == was {
                break;
            }
            drafts.push(is);
            end += 1;
        }
        self.document.redraft(range.start..end, &drafts);
    }
}

#[cfg(test)]
mod tests;
