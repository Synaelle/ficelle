// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the buttons, the menu and the dialogs around the note ask of it. Each
//! does nothing where it is of no use.

use std::ops::Range;

use gpui::{Bounds, Context, MouseDownEvent, Pixels, Point, Window, point, size};

use super::handles::Under;
use super::overlay::ListKey;
use super::{Editor, EditorEvent};
use crate::document::Place;
use crate::edit::{Editing, Formats, Selection, Side, Target, decoded};
use crate::rich::ATOM;
use crate::row::Kind;

/// What the menu is about.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuOn {
    /// The address of the picture there.
    pub image: Option<String>,
    /// The address of the link.
    pub link: Option<String>,
    /// The note a link leads to and the heading in it, as in
    /// [`EditorEvent::OpenNote`].
    pub note: Option<(String, String)>,
    /// A checkbox, ticked or not.
    pub task: Option<bool>,
    /// A block of code.
    pub code: bool,
    /// The caret is in a table.
    pub table: bool,
    /// The misspelled word there, for [`Editor::correct`].
    pub misspelled: Option<String>,
}

/// What the menu was asked for: with the mouse it can be another row than the
/// caret's.
pub(super) struct Asked {
    of: (usize, Selection),
    row: usize,
    target: Option<Target>,
}

/// What the buttons show for what is selected in the note at a version.
pub(super) struct Lit {
    of: (usize, Selection),
    formats: Formats,
}

/// A heading's anchor as GitHub makes it: no capitals, no punctuation, a dash
/// for each space.
fn anchor(heading: &str) -> String {
    let kept = |sign: &char| {
        sign.is_alphanumeric()
            || sign.is_whitespace()
            || matches!(sign, '_' | '-' | '\u{300}'..='\u{36f}')
    };
    let lower = heading.trim().to_lowercase();
    lower
        .chars()
        .filter(kept)
        .map(|sign| if sign.is_whitespace() { '-' } else { sign })
        .collect()
}

impl Editor {
    fn of(&self) -> (usize, Selection) {
        (self.editing.version(), self.editing.selection())
    }

    /// Which buttons are lit. Quick enough for every frame.
    #[must_use]
    pub fn formats(&self) -> Formats {
        if self.editing.selection().is_caret() {
            return self.editing.formats();
        }
        // of a whole note selected each row is looked at
        let of = self.of();
        let mut lit = self.lit.borrow_mut();
        if let Some(lit) = lit.as_ref().filter(|lit| lit.of == of) {
            return lit.formats;
        }
        let formats = self.editing.formats();
        *lit = Some(Lit { of, formats });
        formats
    }

    /// Whether anything is selected, to cut or copy.
    #[must_use]
    pub fn has_selection(&self) -> bool {
        !self.editing.selection().is_caret()
    }

    /// Selects the whole note.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.change(cx, Editing::select_all);
    }

    // --- the menu

    pub(super) fn right_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        // an input method goes on composing where it is, whatever is clicked
        if self.marked.is_some() || self.held.is_some() || self.selecting {
            return;
        }
        let position = event.position;
        let Some(frame) = self.seen() else {
            return;
        };
        if frame.bar.as_ref().is_some_and(|bar| bar.at(position)) {
            return;
        }
        let place = frame.place(position);
        let word = frame.exact(position).filter(|(_, on_words)| *on_words);
        let image = match self.under(position, false) {
            Under::Picture(at) => Some(at),
            Under::Grip(_) | Under::Bar(_) => Some(self.editing.selection().range().start),
            Under::Text | Under::Note => None,
        };
        let mut target = self.target_at(position);
        if let Some(at) = image {
            target = self.linked_picture(at);
            self.pick(at, cx);
        } else if !self.within(place) {
            let sign = self.note_at(position).map(|(at, _)| at);
            self.change_in_sight(cx, |editing| match (sign, word) {
                // beside it, where the link is the caret's own
                (Some(at), _) => editing.select(at, at),
                (None, Some((under, _))) => {
                    editing.select_around(under);
                    if editing.selection().is_caret() {
                        editing.select(place, place);
                    }
                }
                (None, None) => editing.select(place, place),
            });
        }
        let row = image.map_or(place.row, |at| at.row);
        self.ask_menu(position, row, image, target, cx);
    }

    /// Whether `place` is in what is selected.
    fn within(&self, place: Place) -> bool {
        let selected = self.editing.selection();
        if selected.is_caret() || self.picks() {
            return false;
        }
        match self.editing.cells(false) {
            Some(cells) => cells.table.contains(&place.row) && cells.contains(place.row),
            None => (selected.range().start..=selected.range().end).contains(&place),
        }
    }

    /// The same menu for the caret's place, for a key.
    pub(super) fn open_menu(&mut self, cx: &mut Context<Self>) {
        let start = self.editing.selection().range().start;
        let image = self.picks().then_some(start);
        let row = self.editing.selection().head.row;
        let position = self.spot();
        self.reveal = true;
        cx.notify();
        self.ask_menu(position, row, image, self.editing.target(), cx);
    }

    fn ask_menu(
        &mut self,
        position: Point<Pixels>,
        row: usize,
        image: Option<Place>,
        target: Option<Target>,
        cx: &mut Context<Self>,
    ) {
        let (link, note) = match &target {
            Some(Target::Link(url)) => (Some(url.clone()), None),
            Some(Target::Note(title, heading)) => (None, Some((title.clone(), heading.clone()))),
            None => (None, None),
        };
        let start = self.editing.selection().range().start;
        let misspelled = self.misspelled_at(start).filter(|_| image.is_none());
        let image = image.and_then(|at| self.editing.image(at));
        let on = MenuOn {
            image: image.map(|image| image.url.clone()),
            link,
            note,
            task: self.editing.task(row),
            code: self.editing.document().row(row).kind == Kind::Code,
            table: self.editing.cells(true).is_some(),
            misspelled: misspelled.map(|(_, word)| word),
        };
        self.asked = Some(Asked {
            of: self.of(),
            row,
            target,
        });
        cx.emit(EditorEvent::Menu { position, on });
    }

    /// What the menu is open for, as long as nothing else was done since.
    fn asked(&self) -> Option<&Asked> {
        self.asked.as_ref().filter(|asked| asked.of == self.of())
    }

    fn asked_row(&self) -> usize {
        self.asked()
            .map_or(self.editing.selection().head.row, |asked| asked.row)
    }

    /// Where the caret or the picture selected is in the window.
    fn spot(&self) -> Point<Pixels> {
        let Some(frame) = &self.frame else {
            return Point::default();
        };
        let selection = self.editing.selection();
        let picture = frame
            .pictures
            .iter()
            .find(|drawn| self.picks() && drawn.at == selection.range().start);
        let at = picture.map_or_else(
            || frame.caret(selection.head).map(|caret| caret.bottom_left()),
            |drawn| Some(drawn.bounds.center()),
        );
        let at = at.unwrap_or_else(|| point(frame.left, frame.bounds.top()));
        at.clamp(&frame.bounds.origin, &frame.bounds.bottom_right())
    }

    // --- links

    /// Follows the link at the caret, or the one the menu is open for, as a
    /// click does.
    pub fn follow(&mut self, cx: &mut Context<Self>) {
        let target = match self.asked() {
            Some(asked) => asked.target.clone(),
            None => self.editing.target(),
        };
        if let Some(target) = target {
            self.go_to(target, false, self.spot(), cx);
        }
    }

    pub(super) fn go_to(
        &mut self,
        target: Target,
        at_once: bool,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        match target {
            Target::Note(title, heading) => cx.emit(EditorEvent::OpenNote(title, heading)),
            // a heading of this note, by the anchor GitHub gives it
            Target::Link(url) if url.starts_with('#') => {
                let wanted = decoded(&url[1..]);
                let wanted = String::from_utf8_lossy(&wanted).to_lowercase();
                self.show_heading_that(|heading| anchor(heading) == wanted, cx);
            }
            Target::Link(url) => cx.emit(EditorEvent::OpenLink {
                url,
                at_once,
                position,
            }),
        }
    }

    /// Asks for the address of a link, when there can be one.
    pub fn ask_link(&mut self, cx: &mut Context<Self>) {
        self.asks_link(cx);
    }

    /// The same. False when there can be none.
    pub(super) fn asks_link(&mut self, cx: &mut Context<Self>) -> bool {
        let selection = self.editing.selection();
        let range = selection.range();
        let document = self.editing.document();
        let words = (range.start.row..=range.end.row).any(|row| {
            let row = document.row(row);
            row.styled() || row.kind == Kind::Divider && selection.is_caret()
        });
        if !words {
            return false;
        }
        let link = self.editing.link();
        let text_too = selection.is_caret() && link.is_none();
        let (url, range) = match link {
            Some((link, own)) if selection.is_caret() => (link.url.clone(), own),
            Some((link, _)) => (link.url.clone(), range),
            None => (String::new(), range),
        };
        cx.emit(EditorEvent::AskLink {
            url,
            text_too,
            around: self.around(&range),
        });
        true
    }

    /// Puts a new link in at the caret, its address for `text` when that is
    /// empty.
    pub fn put_link(&mut self, text: &str, url: &str, cx: &mut Context<Self>) {
        self.change(cx, |editing| editing.put_link(text, url));
    }

    /// The part of the window where `range` is seen.
    fn around(&self, range: &Range<Place>) -> Bounds<Pixels> {
        let Some(frame) = &self.frame else {
            return Bounds::default();
        };
        let nowhere = Bounds::new(
            point(frame.left, frame.bounds.top()),
            size(Pixels::ZERO, Pixels::ZERO),
        );
        let Some(frame) = self.seen() else {
            return nowhere;
        };
        let rows = frame
            .rows
            .iter()
            .filter(|drawn| (range.start.row..=range.end.row).contains(&drawn.index));
        let boxes = rows.flat_map(|drawn| {
            let from = if drawn.index == range.start.row {
                range.start.at
            } else {
                0
            };
            let to = if drawn.index == range.end.row {
                range.end.at
            } else {
                drawn.layout.row.rich.len()
            };
            let seen = frame.seen(drawn.index);
            drawn
                .layout
                .boxes(&(from..to), false)
                .into_iter()
                .map(move |(at, size)| Bounds::new(drawn.words + at, size).intersect(&seen))
        });
        boxes
            .filter(|area| !area.is_empty())
            .chain(frame.caret(range.start).filter(|_| range.is_empty()))
            .reduce(|all, area| all.union(&area))
            .unwrap_or(nowhere)
    }

    // --- rows

    /// Ticks or unticks the checkbox of the caret's row, or of the one the
    /// menu is open for.
    pub fn tick(&mut self, cx: &mut Context<Self>) {
        let row = self.asked_row();
        self.change_in_sight(cx, |editing| editing.tick(row));
    }

    /// Opens the list of languages for the block of code at the caret, or the
    /// one the menu is open for.
    pub fn ask_language_here(&mut self, cx: &mut Context<Self>) {
        let row = self.asked_row();
        if self.editing.document().row(row).kind == Kind::Code {
            self.show_row(row);
            self.ask_language(row, cx);
        }
    }

    /// Adds a line or a column to the table at the caret.
    pub fn add_to_table(&mut self, side: Side, cx: &mut Context<Self>) {
        self.change(cx, |editing| {
            editing.add(side);
        });
    }

    /// Takes the lines selected out of their table.
    pub fn delete_row(&mut self, cx: &mut Context<Self>) {
        self.change(cx, |editing| {
            editing.delete_lines();
        });
    }

    /// Takes the columns selected out of their table.
    pub fn delete_column(&mut self, cx: &mut Context<Self>) {
        self.change(cx, |editing| {
            editing.delete_columns();
        });
    }

    /// Takes the table at the caret away.
    pub fn delete_table(&mut self, cx: &mut Context<Self>) {
        self.change(cx, |editing| {
            editing.delete_table();
        });
    }

    /// Escape: lets go of what is carried, or closes the list that is open.
    /// False when there is nothing to leave.
    pub(super) fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self.held.is_some() {
            self.pressed = None;
            self.let_go(cx);
            return true;
        }
        self.list_key(ListKey::Close, cx)
    }

    /// Selects the picture at `at`, where it is seen.
    pub(super) fn pick(&mut self, at: Place, cx: &mut Context<Self>) {
        let end = Place {
            at: at.at + ATOM.len_utf8(),
            ..at
        };
        self.change_in_sight(cx, |editing| editing.select(at, end));
    }

    /// Where a picture that is a link leads.
    pub(super) fn linked_picture(&self, at: Place) -> Option<Target> {
        let row = self.editing.document().row(at.row);
        let link = row.rich.style_after(at.at).link?;
        Some(Target::Link(link.url.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_are_as_github_makes_them() {
        assert_eq!(anchor(" What's new, in 2.3? "), "whats-new-in-23");
        assert_eq!(
            anchor("L'\u{e9}t\u{e9} & l_hiver"),
            "l\u{e9}t\u{e9}--l_hiver"
        );
    }
}
