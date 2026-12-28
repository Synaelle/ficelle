// SPDX-License-Identifier: AGPL-3.0-or-later

//! The raw view: the lines of the note as they are written. It is the same
//! text, so the caret and what can be undone go with it.

use super::{Act, Editing, Selection};
use crate::document::Place;

impl Editing {
    /// Shows the note's Markdown, or what it reads as again. What is selected
    /// stays selected.
    pub fn set_raw(&mut self, raw: bool) {
        if self.document.raw() == raw {
            return;
        }
        let offset = |place| self.document.offset_of(place);
        let (anchor, head) = (offset(self.selection.anchor), offset(self.selection.head));
        self.document.set_raw(raw);
        self.version += 1;
        self.pending = None;
        self.turned = false;
        self.selection = Selection {
            anchor: self.nearest(self.document.place_of(anchor)),
            head: self.nearest(self.document.place_of(head)),
        };
    }

    /// The caret after a step that was made in the other view.
    pub(super) fn caret_at_change(&self, changes: &[(usize, usize)]) -> Selection {
        let end = changes.last().map_or(0, |(at, len)| at + len);
        Selection::caret(self.nearest(self.document.place_of(end)))
    }

    /// Takes out what is between two places, line breaks too.
    pub(super) fn cut_raw(&mut self, start: Place, end: Place) {
        let range = self.document.offset_of(start)..self.document.offset_of(end);
        self.document.splice(range, "");
        self.selection = Selection::caret(start);
    }

    /// Puts lines in at the caret.
    pub(super) fn put_raw(&mut self, text: &str) {
        let at = self.document.offset_of(self.selection.head);
        self.document.splice(at..at, text);
        let end = at + text.len();
        self.selection = Selection::caret(self.document.place_of(end));
    }

    /// Takes away the line of the caret in the raw view.
    pub(super) fn delete_raw_line(&mut self) {
        let row = self.selection.head.row;
        let last = self.document.len() - 1;
        let len = self.document.row(row).rich.len();
        self.act(Act::Other, |this| {
            let place = |row, at| Place { row, at };
            if row < last {
                this.cut_raw(place(row, 0), place(row + 1, 0));
            } else if row > 0 {
                let above = this.document.row(row - 1).rich.len();
                this.cut_raw(place(row - 1, above), place(row, len));
            } else {
                this.cut_raw(place(row, 0), place(row, len));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rich::Mark;

    #[test]
    fn writes_the_markdown_itself() {
        let mut editing = Editing::new("a **bold** word\n\n- one\n- two\n");
        let place = Place { row: 0, at: 4 };
        editing.select(place, place);
        editing.set_raw(true);
        assert_eq!(editing.document().len(), 5);
        assert_eq!(editing.selection().head, Place { row: 0, at: 2 });
        editing.toggle(Mark::Italic);
        editing.insert("x");
        editing.enter();
        editing.insert("\u{e9}");
        assert_eq!(
            editing.document().source(),
            "a x\n\u{e9}**bold** word\n\n- one\n- two\n"
        );
        editing.backspace(false);
        editing.backspace(false);
        editing.paste("1\n2");
        assert_eq!(
            editing.document().source(),
            "a x1\n2**bold** word\n\n- one\n- two\n"
        );
        editing.select(Place { row: 1, at: 1 }, Place { row: 3, at: 0 });
        editing.delete(false);
        assert_eq!(editing.document().source(), "a x1\n2- one\n- two\n");
        editing.delete_line();
        assert_eq!(editing.document().source(), "a x1\n- two\n");
        editing.set_raw(false);
        while editing.undo() {}
        assert_eq!(
            editing.document().source(),
            "a **bold** word\n\n- one\n- two\n"
        );
        while editing.redo() {}
        assert_eq!(editing.document().source(), "a x1\n- two\n");
    }
}
