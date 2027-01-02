// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the keys and the buttons do to a note: typing, splitting and joining
//! rows, lists, styles, undo. Nothing here knows of a window.

mod blocks;
mod carry;
mod copy;
mod images;
mod lists;
mod outside;
mod put;
mod raw;
mod rules;
mod state;
mod table;

use std::ops::Range;
use std::sync::Arc;

use unicode_segmentation::UnicodeSegmentation;

pub use lists::List;
pub(crate) use put::decoded;
pub use rules::Typing;
pub use state::Formats;
pub(crate) use state::Target;
pub use table::{Cells, Side};

use crate::document::{Change, Document, Place};
use crate::rich::{AROUND, Link, Mark, Rich, Style};
use crate::row::{Kind, Level, Marker};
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
    /// It was made in the raw view.
    raw: bool,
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
    /// What typing turns into something else.
    pub typing: Typing,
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
            typing: Typing::default(),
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
            .open_row()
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

    fn settled_selection(&self, selection: Selection) -> Selection {
        Selection {
            anchor: self.nearest(selection.anchor),
            head: self.nearest(selection.head),
        }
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
        self.follow_lines();
        self.leave_open_line();
        let changes = std::mem::take(&mut self.document.changes);
        let after = self.settled_selection(self.selection);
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
                    raw: self.document.raw(),
                });
            }
        }
    }

    /// Moves what is selected down by the empty lines that came above it to
    /// keep rows apart.
    fn follow_lines(&mut self) {
        for line in std::mem::take(&mut self.document.grown) {
            for place in [&mut self.selection.anchor, &mut self.selection.head] {
                place.row += usize::from(place.row >= line);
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
        let back = past.changes.iter().rev();
        self.document.splice_all(
            back.map(|change| (change.at..change.at + change.added.len(), &*change.removed)),
        );
        self.document.changes.clear();
        self.selection = if past.raw == self.document.raw() {
            self.settled_selection(past.before)
        } else {
            let places: Vec<_> = past
                .changes
                .iter()
                .rev()
                .map(|c| (c.at, c.removed.len()))
                .collect();
            self.caret_at_change(&places)
        };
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
        let again = past.changes.iter();
        self.document.splice_all(
            again.map(|change| (change.at..change.at + change.removed.len(), &*change.added)),
        );
        self.document.changes.clear();
        self.selection = if past.raw == self.document.raw() {
            self.settled_selection(past.after)
        } else {
            let places: Vec<_> = past.changes.iter().map(|c| (c.at, c.added.len())).collect();
            self.caret_at_change(&places)
        };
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
            return Style {
                atom: None,
                ..rich.style_after(from.at)
            };
        }
        let after = (from.at < rich.len()).then(|| rich.style_after(from.at));
        let mut style = rich.style_before(from.at);
        let inside = from.at > 0 && after.is_some();
        // a link or a picture ends where it ends, bold goes on
        if !inside || after.as_ref().is_some_and(|after| after.link != style.link) {
            style.link = None;
        }
        style.atom = None;
        style.raw &= inside && after.is_some_and(|after| after.raw);
        style.code &= from.at > 0;
        style
    }

    /// Types `text` in place of what is selected.
    pub fn insert(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        // the fence of a block of code, as with Enter
        let head = self.selection.head;
        if text == " "
            && self.selection.is_caret()
            && head.at == self.document.row(head.row).rich.len()
            && let Some(language) = self.fence(head.row)
        {
            self.act(Act::Other, |this| this.start_code(&language));
            self.turned = true;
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
        if self.document.raw() && text.contains('\n') {
            self.erase();
            let after = self.document.source().len() - self.document.offset_of(self.selection.head);
            let text = self.document.native(&text.replace('\r', "")).into_owned();
            self.put_raw(&text);
            let end = self.document.source().len() - after;
            self.selection = Selection::caret(self.document.place_of(end));
            return;
        }
        let style = self.typing_style();
        // what has its lines in one row, unless all of it was selected
        let holds = |this: &Self| {
            let row = this.document.row(this.selection.range().start.row);
            row.kind.cell() || !row.styled() && row.kind != Kind::Divider
        };
        if text.contains('\n') && holds(self) {
            self.erase();
        }
        if text.contains('\n') && holds(self) {
            let text = text.replace('\r', "");
            let Place { row, at } = self.selection.head;
            let style = if self.document.row(row).kind.cell() {
                style
            } else {
                Style::default()
            };
            let with = Rich::new(text.trim_end_matches('\n'), style);
            let place = self.document.rewrite(row, at..at, &with);
            self.selection = Selection::caret(place);
            return;
        }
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
            AROUND.iter().any(|m| style.has(*m) && was.has(*m))
        };
        let (from, mut with) = if joins {
            let mut spaces = style.clone();
            let was = rich.style_before(words);
            for mark in AROUND {
                spaces.set(mark, style.has(mark) && was.has(mark));
            }
            spaces.link = None;
            spaces.atom = None;
            spaces.code = false;
            (words, Rich::new(&before[words..], spaces))
        } else {
            (head.at, Rich::default())
        };
        with.push(text, style);
        let place = self.document.rewrite(head.row, from..head.at + over, &with);
        self.selection = Selection::caret(place);
        self.pending =
            (style.marked() && text.ends_with(char::is_whitespace)).then(|| style.clone());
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
        if self.document.raw() {
            return self.cut_raw(start, end);
        }
        let tables = (start.row..=end.row).any(|row| self.document.row(row).kind.cell());
        if start.row != end.row && tables {
            let all = start == Place::default() && end == self.document.end();
            if !all && (self.erase_cells() || self.erase_with_tables()) {
                return;
            }
        }
        self.selection = Selection::caret(start);
        // nothing left of the note, not even that it was a heading
        if start == Place::default() && end == self.document.end() {
            let blank = Draft::nothing(Vec::new());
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
        self.follow_lines();
        let start = self.selection.head;
        // the items after those gone
        self.number(start.row);
        self.number(start.row + 1);
    }

    /// Takes out everything from `start` to `end`, on two rows: what is left
    /// of them is one row, the first one's kind.
    fn join(&mut self, start: Place, end: Place) {
        self.selection = Selection::caret(start);
        // a callout or a section whose first line goes is none any more
        let cut = self.document.row(end.row).clone();
        let rest = cut.rich.slice(end.at..cut.rich.len());
        let kept = self.document.row(start.row).rich.slice(0..start.at);
        for row in start.row + 1..=end.row {
            self.unwrap(row);
        }
        let mut end = end;
        for line in std::mem::take(&mut self.document.grown) {
            end.row += usize::from(end.row >= line);
        }
        let first = self.document.row(start.row).clone();
        let last = self.document.row(end.row).clone();
        let gone = self.document.draft(end.row).levels;
        // an empty line in front of something goes, not what follows it
        if kept.is_empty() && self.document.draft(start.row).blank() && end.at == 0 {
            let draft = self.document.draft(end.row);
            self.replace(start.row..end.row + 1, vec![draft], &[]);
            self.selection = Selection::caret(Place { at: 0, ..start });
            return;
        }
        let mut draft = self.document.draft(start.row);
        if first.styled() {
            if first.kind.cell() || last.kind.cell() {
                return;
            }
            let mut words = kept;
            let at = words.len();
            if last.styled() {
                words.append(&rest);
            } else {
                words.append(&Rich::plain(rest.text()));
            }
            let (words, at) = words.settled_at(at);
            draft.say(&words);
            self.replace(start.row..end.row + 1, vec![draft], &gone);
            let place = self.document.landed(Place { at, ..start }, &words);
            self.selection = Selection::caret(place);
        } else if first.kind == Kind::Divider {
            let mut drafts = Vec::new();
            if !rest.is_empty() {
                let mut below = self.document.draft(end.row);
                below.say(&rest);
                drafts.push(below);
            }
            drafts.insert(0, draft);
            self.replace(start.row..end.row + 1, drafts, &gone);
        } else {
            let mut text = kept.text().to_owned();
            text.push_str(&rest.spelled());
            if first.kind != Kind::Code && text.is_empty() {
                draft = Draft::nothing(draft.levels);
            } else if first.kind != Kind::Code && kept.is_empty() {
                // nothing is left of it
                draft.kind = last.kind;
                draft.lines = self.document.draft(end.row).lines;
                draft.say(&rest);
            } else if first.kind == Kind::Code {
                draft = Draft::code(draft.levels, &first.language, &text);
            } else {
                draft.lines = text.split('\n').map(str::to_owned).collect();
            }
            self.replace(start.row..end.row + 1, vec![draft], &gone);
        }
    }

    /// Enter.
    pub fn enter(&mut self) {
        if self.selection.is_caret() {
            if self.cell_below() {
                return;
            }
            if let Some(language) = self.fence(self.selection.head.row) {
                return self.act(Act::Other, |this| this.start_code(&language));
            }
        }
        self.act(Act::Other, |this| {
            this.erase();
            this.split();
        });
    }

    /// Shift and Enter: another line of the same row.
    pub fn line_break(&mut self) {
        let row = self.document.row(self.selection.range().start.row);
        if row.kind == Kind::Code {
            // it leaves the block
            return self.act(Act::Other, Self::paragraph_below);
        }
        let cell = row.kind.cell() || row.kind == Kind::Summary;
        // only an item has lines that are not rows
        let item = matches!(row.levels.last(), Some(Level::Item(_)));
        if !cell && row.kind != Kind::Paragraph {
            return self.enter();
        }
        if !cell && !item {
            return self.act(Act::Other, |this| {
                this.erase();
                this.split();
            });
        }
        let style = Style {
            code: false,
            raw: false,
            atom: None,
            ..self.typing_style()
        };
        self.act(Act::Other, |this| {
            this.erase();
            let Place { row, at } = this.selection.head;
            let rich = &this.document.row(row).rich;
            if cell {
                // an empty last line has no Markdown of its own
            } else if at == 0
                || rich.text()[..at].ends_with('\n')
                || rich.text()[at..].starts_with('\n') && this.document.open_line.is_none()
            {
                return this.split();
            }
            // a second one leaves the row, as Enter does
            if !cell && this.document.open_line == Some(row) && at + 1 >= rich.len() {
                return this.split();
            }
            let place = this.document.rewrite(row, at..at, &Rich::new("\n", style));
            this.selection = Selection::caret(place);
        });
    }

    /// Parts the row in two at the caret.
    fn split(&mut self) {
        self.part();
        self.follow_lines();
    }

    fn part(&mut self) {
        if self.document.raw() {
            return self.put_raw("\n");
        }
        let Place { row, at } = self.selection.head;
        self.document.set_open_line(None);
        self.selection = Selection::caret(self.nearest(Place { row, at }));
        let at = self.selection.head.at;
        let here = self.document.row(row).clone();
        self.pending = None;
        match here.kind {
            Kind::Code => return self.code_line(),
            Kind::Block | Kind::Math if at < here.rich.len() => {
                let place = self.document.rewrite(row, at..at, &Rich::plain("\n"));
                self.selection = Selection::caret(place);
                return;
            }
            Kind::Cell { .. } => return,
            Kind::Divider | Kind::Block | Kind::Math => return self.paragraph_below(),
            _ => {}
        }
        // a callout or a section is left by its last line only, or it would
        // be parted in two
        let leaves = match here.levels.last() {
            Some(Level::Callout(_) | Level::Fold(_)) => self.ends(row),
            level => level.is_some(),
        };
        if here.rich.is_empty() && here.kind == Kind::Paragraph && leaves {
            self.lift(row);
            return self.leave_room(row);
        }
        let style = here.rich.style_before(at);
        let mut above = self.document.draft(row);
        let mut rest = above.clone();
        if at == 0 && !here.rich.is_empty() && here.kind.text() {
            // the line made above a heading is text
            above.kind = Kind::Paragraph;
        } else {
            rest.kind = Kind::Paragraph;
        }
        above.say(&here.rich.slice(0..at));
        rest.say(&here.rich.slice(at..here.rich.len()));
        let below = Place {
            row: row + above.clone().by_line().len(),
            at: 0,
        };
        if matches!(rest.levels.last(), Some(Level::Item(item)) if item.marker == Marker::Note) {
            // what comes after the text of a footnote is not in it
            rest.levels.pop();
        } else {
            self.next_item(&mut rest.levels);
        }
        let levels = self.document.draft(row).levels;
        self.replace_with(row..row + 1, vec![above, rest.clone()], |draft| {
            crate::edit::lists::move_under(draft, &levels, &rest.levels);
        });
        self.number(below.row);
        self.selection = Selection::caret(below);
        // bold goes on on the next line
        if at == here.rich.len() && style.marked() {
            self.pending = Some(style.marks());
        }
    }

    /// An empty line under the caret's row, the caret in it.
    fn paragraph_below(&mut self) {
        let mut row = self.selection.head.row;
        if let Some(table) = self.document.table(row) {
            row = table.end - 1;
        }
        let here = self.document.draft(row);
        // still in the callout or the quote, not in the item
        let mut levels = here.levels.clone();
        lists::unlist(&mut levels);
        lists::later(&mut levels);
        let blank = Draft::nothing(levels);
        let gone = here.levels.clone();
        self.replace(row..row + 1, vec![here, blank], &gone);
        self.selection = Selection::caret(Place {
            row: row + 1,
            at: 0,
        });
        self.leave_room(row + 1);
    }

    /// Leaves an empty line over the empty one in `row` when words on it would
    /// be more of what is above: they would go down as they are typed.
    fn leave_room(&mut self, row: usize) {
        self.follow_lines();
        let here = self.document.draft(row);
        let Some(above) = row.checked_sub(1).map(|row| self.document.draft(row)) else {
            return;
        };
        let mut words = Draft::nothing(here.levels.clone());
        words.say(&Rich::plain("a"));
        if here.rich.is_empty() && here.kind == Kind::Paragraph && above.takes_in(&words) {
            self.replace(row..row + 1, vec![here.clone(), here], &[]);
            self.selection = Selection::caret(Place {
                row: row + 1,
                at: 0,
            });
        }
    }

    /// Adds an empty line at the end unless there is one, the caret in it: a
    /// click under the note goes on writing.
    pub fn write_at_end(&mut self) {
        let end = self.document.end();
        self.select(end, end);
        if self.document.raw() {
            return;
        }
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
        let to = if !self.document.raw() && self.kept_out(head.row, to.row + 1) {
            Place {
                row: to.row + 1,
                at: 0,
            }
        } else {
            to
        };
        if self.document.raw() {
            return self.act(Act::Other, |this| this.cut_raw(head, to));
        }
        let (here, next) = (
            self.document.row(head.row).kind,
            self.document.row(to.row).kind,
        );
        if here.cell() {
            return;
        }
        if next.cell() {
            return self.select_table(to.row);
        }
        // Markdown shown as written would no longer be what it is
        let written = |kind: Kind| matches!(kind, Kind::Block | Kind::Math);
        if (written(here) || written(next)) && !self.document.draft(head.row).blank() {
            if self.document.draft(to.row).blank() {
                self.act(Act::Other, |this| {
                    this.replace(to.row..to.row + 1, Vec::new(), &[]);
                });
            } else {
                self.select(to, to);
            }
            return;
        }
        self.act(Act::Other, |this| {
            if next == Kind::Divider {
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
            this.pending = style.marked().then_some(Style {
                link: None,
                ..style
            });
        });
    }

    /// Backspace at the start of a row takes off what it is, one thing at a
    /// time, and then joins it to the row above.
    fn back_from_start(&mut self) {
        let row = self.selection.head.row;
        if self.document.raw() {
            if row > 0 {
                let head = self.selection.head;
                self.cut_raw(self.step(head, Step::Left), head);
            }
            return;
        }
        let here = self.document.row(row).clone();
        if matches!(here.kind, Kind::Heading(_)) {
            let mut draft = self.document.draft(row);
            draft.kind = Kind::Paragraph;
            draft.say(&here.rich);
            return self.replace(row..row + 1, vec![draft], &[]);
        }
        match here.kind {
            Kind::Cell { .. } => return,
            Kind::Title | Kind::Summary => return self.unwrap(row),
            Kind::Code => return self.uncode(row),
            _ => {}
        }
        let own = match here.levels.last() {
            Some(Level::Item(item)) => item.first,
            Some(Level::Quote) => true,
            _ => false,
        };
        if own {
            return self.lift(row);
        }
        let Some(above) = row.checked_sub(1) else {
            return;
        };
        if self.document.row(above).kind.cell() {
            if here.rich.is_empty() && here.kind == Kind::Paragraph {
                self.replace(row..row + 1, Vec::new(), &[]);
                self.selection = Selection::caret(self.nearest(Place {
                    row: above,
                    at: usize::MAX,
                }));
            } else {
                self.select_table(above);
            }
            return;
        }
        let table = above
            .checked_sub(1)
            .filter(|table| self.document.row(*table).kind.cell() && !here.rich.is_empty());
        if let Some(table) = table.filter(|_| self.document.draft(above).blank()) {
            return self.select_table(table);
        }
        if self.document.row(above).kind == Kind::Divider {
            self.replace(above..row, Vec::new(), &[]);
            self.selection = Selection::caret(Place { row: above, at: 0 });
            return;
        }
        let end = Place {
            row: above,
            at: self.document.row(above).rich.len(),
        };
        // Markdown shown as written would no longer be what it is
        let written = |kind: Kind| matches!(kind, Kind::Block | Kind::Math);
        let raw = written(here.kind) || written(self.document.row(above).kind);
        if raw && !self.document.draft(above).blank() {
            if self.document.draft(row).blank() {
                self.replace(row..row + 1, Vec::new(), &[]);
            }
            self.selection = Selection::caret(end);
            return;
        }
        // the empty line that keeps it out of a list goes with the way in
        let end = above
            .checked_sub(1)
            .filter(|list| self.kept_out(*list, row))
            .map_or(end, |list| Place {
                row: list,
                at: self.document.row(list).rich.len(),
            });
        self.join(end, Place { row, at: 0 });
        self.number(end.row);
        self.number(end.row + 1);
    }

    /// Whether the empty line between two rows of words has to be there.
    fn kept_out(&self, above: usize, row: usize) -> bool {
        row < self.document.len()
            && self.document.row(above).styled()
            && !self.document.row(above).kind.cell()
            && self.document.row(row).styled()
            && !self.document.row(row).kind.cell()
            && self.document.draft(above + 1).blank()
            && self
                .document
                .draft(above)
                .takes_in(&self.document.draft(row))
    }

    /// Selects the whole table that `row` is a cell of: the next key takes it
    /// away.
    fn select_table(&mut self, row: usize) {
        if let Some(table) = self.document.table(row) {
            let last = table.end - 1;
            self.selection = Selection {
                anchor: Place {
                    row: table.start,
                    at: 0,
                },
                head: Place {
                    row: last,
                    at: self.document.row(last).rich.len(),
                },
            };
        }
    }

    // --- styles

    /// The rows and the part of each that is selected.
    fn parts(&self) -> Vec<(usize, Range<usize>)> {
        if let Some(cells) = self.cells(false) {
            return cells
                .rows()
                .map(|row| (row, 0..self.document.row(row).rich.len()))
                .collect();
        }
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
        if self.document.raw() {
            return;
        }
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
                for mark in AROUND {
                    style.set(mark, false);
                }
            } else if style.code && mark != Mark::Code {
                style.set(mark, false);
            }
        });
    }

    fn restyle(&mut self, change: impl Fn(&mut Style) + Copy) {
        let parts = self.parts();
        self.restyle_parts(parts, |style| {
            if !style.raw && style.atom.is_none() {
                change(style);
            }
        });
    }

    fn restyle_parts(&mut self, parts: Vec<(usize, Range<usize>)>, change: impl Fn(&mut Style)) {
        let selection = self.selection;
        let meant: Vec<_> = parts
            .into_iter()
            .filter(|(row, range)| self.document.row(*row).styled() && !range.is_empty())
            .map(|(row, range)| {
                let with = self.document.row(row).rich.slice(range.clone());
                (row, range, with.restyled(0..with.len(), &change))
            })
            .collect();
        self.act(Act::Other, |this| {
            this.document.rewrite_all(&meant);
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
        if self.document.raw() {
            return;
        }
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
            .map(|(row, range)| self.document.row(row).rich.slice(range).said())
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
