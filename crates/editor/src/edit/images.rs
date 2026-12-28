// SPDX-License-Identifier: AGPL-3.0-or-later

//! A picture taken to another place in the text.

use super::{Act, Editing, Selection};
use crate::document::Place;
use crate::rich::{ATOM, Rich};

impl Editing {
    /// Moves the picture at `from` to `to`, or with `copy` puts another one
    /// there, and leaves it selected.
    pub fn move_image(&mut self, from: Place, to: Place, copy: bool) {
        let to = self.nearest(to);
        let end = from.at + ATOM.len_utf8();
        let stays = to.row == from.row && (from.at..=end).contains(&to.at);
        if self.image(from).is_none() || stays && !copy || !self.document.row(to.row).styled() {
            return;
        }
        let picture = self.document.row(from.row).rich.slice(from.at..end);
        self.act(Act::Other, |this| {
            let none = Rich::default();
            let put = |this: &mut Self| this.document.rewrite(to.row, to.at..to.at, &picture);
            // the later place first: the other one is still where it was
            let head = if copy {
                put(this)
            } else if to < from {
                this.document.rewrite(from.row, from.at..end, &none);
                put(this)
            } else if to.row == from.row {
                let mut words = this.document.row(to.row).rich.slice(end..to.at);
                words.append(&picture);
                this.document.rewrite(to.row, from.at..to.at, &words)
            } else {
                let head = put(this);
                this.document.rewrite(from.row, from.at..end, &none);
                head
            };
            this.selection = Selection {
                anchor: Place {
                    at: head.at.saturating_sub(ATOM.len_utf8()),
                    ..head
                },
                head,
            };
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHOTO: &str = "![Tomatoes](attachments/tomatoes.png){width=60}";

    fn moved(source: &str, to: Place, copy: bool) -> String {
        let source = source.replace('@', PHOTO);
        let mut editing = Editing::new(source.clone());
        let row = editing
            .document()
            .rows()
            .position(|row| row.rich.text().contains(ATOM));
        let row = row.unwrap();
        let at = editing.document().row(row).rich.text().find(ATOM).unwrap();
        editing.move_image(Place { row, at }, to, copy);
        assert!(editing.image(editing.selection().range().start).is_some());
        let out = editing.document().source().replace(PHOTO, "@");
        assert!(editing.undo());
        assert_eq!(editing.document().source(), source);
        out
    }

    #[test]
    fn a_picture_moves_in_its_line() {
        assert_eq!(
            moved("bed @one two", Place { row: 0, at: 10 }, false),
            "bed one@ two"
        );
        assert_eq!(
            moved("bed one@ two", Place { row: 0, at: 4 }, false),
            "bed @one two"
        );
    }

    #[test]
    fn a_picture_moves_to_another_line() {
        assert_eq!(
            moved("a @b\n\ntwo", Place { row: 1, at: 1 }, false),
            "a b\n\nt@wo"
        );
        assert_eq!(
            moved("two\n\na @b", Place { row: 0, at: 1 }, false),
            "t@wo\n\na b"
        );
    }

    #[test]
    fn a_copy_leaves_the_picture_where_it_is() {
        assert_eq!(
            moved("a @b\n\ntwo", Place { row: 1, at: 1 }, true),
            "a @b\n\nt@wo"
        );
    }
}
