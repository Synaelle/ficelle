// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is selected taken to another place in the text with the mouse. It is
//! only done when every word is still in the note after it.

use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;

use super::{Act, Editing, Selection};
use crate::document::Place;
use crate::rich::{Link, Rich};
use crate::row::Kind;
use crate::write::address;

/// What is carried, in the form that keeps the most where it lands.
enum Piece {
    /// Words of one row.
    Words(Rich),
    /// Rows, as Markdown.
    Rows(String),
    /// Letters alone, for code and Markdown shown as written.
    Letters(String),
}

/// The letters of a note, in their own order, and the addresses in it.
struct Held {
    text: String,
    letters: Vec<char>,
    links: BTreeSet<String>,
}

impl Held {
    /// Whether all of `other` is in it.
    fn has(&self, other: &Self) -> bool {
        let mut own = self.letters.iter();
        let letters = other
            .letters
            .iter()
            .all(|wanted| own.by_ref().find(|sign| *sign >= wanted) == Some(wanted));
        // in code an address is written beside its words
        let mut lost = other.links.difference(&self.links);
        letters && lost.all(|url| self.text.contains(url))
    }
}

impl Editing {
    /// Whether what is selected can be carried. Cells are selected as a part
    /// of their table and stay in it.
    #[must_use]
    pub fn carries(&self) -> bool {
        !self.selection.is_caret() && self.cells(false).is_none()
    }

    /// Whether what is selected can be moved to `to`, or with `copy` put
    /// there too: it is somewhere else.
    #[must_use]
    pub fn lands(&self, to: Place, copy: bool) -> bool {
        let Range { start, end } = self.selection.range();
        let apart = if copy {
            to <= start || to >= end
        } else {
            to < start || to > end
        };
        apart && self.carries()
    }

    /// Moves what is selected to `to`, or with `copy` puts it there too, in
    /// one step to undo. False when nothing was done: it is there already, or
    /// some of the note's words would be lost.
    pub fn move_words(&mut self, to: Place, copy: bool) -> bool {
        let to = self.nearest(to);
        if !self.lands(to, copy) {
            return false;
        }
        let selection = self.selection;
        let mut kept = self.held();
        if copy {
            for (row, range) in self.parts() {
                let words = self.document.row(row).rich.slice(range);
                kept.letters.extend(letters(&words.spelled()));
            }
            kept.letters.sort_unstable();
        }
        let ways = [self.piece(to), Piece::Letters(self.addressed())];
        let version = self.version;
        self.act(Act::Other, |this| {
            this.document.set_open_line(None);
            for piece in &ways {
                this.selection = this.settled_selection(selection);
                this.carry(piece, to, copy);
                if this.held().has(&kept) {
                    return;
                }
                this.document.set_open_line(None);
                this.document.revert(0);
            }
            this.selection = selection;
        });
        self.version != version
    }

    /// What is selected, for a place that is not in it.
    fn piece(&self, to: Place) -> Piece {
        let Range { start, end } = self.selection.range();
        let target = self.document.row(to.row);
        let first = self.document.row(start.row);
        if !target.styled() && target.kind != Kind::Divider {
            Piece::Letters(self.addressed())
        } else if start.row != end.row {
            Piece::Rows(self.selected_markdown())
        } else if first.styled() {
            Piece::Words(first.rich.slice(start.at..end.at))
        } else if first.kind == Kind::Code && first.rich.text()[start.at..end.at].contains('\n') {
            Piece::Rows(self.selected_markdown())
        } else {
            // a word of a block of code is not another block
            Piece::Letters(self.addressed())
        }
    }

    fn carry(&mut self, piece: &Piece, to: Place, copy: bool) {
        let Range { start, end } = self.selection.range();
        let to = self.nearest(to);
        if copy || to <= start {
            if !copy {
                self.erase();
            }
            self.selection = Selection::caret(self.nearest(to));
            return self.land(piece);
        }
        // the later place first: the words selected are still where they were
        self.selection = Selection::caret(to);
        self.land(piece);
        // counted from the end, where taking them out changes nothing
        let head = self.selection.head;
        let rows = self.document.len() - head.row;
        let after = self.document.row(head.row).rich.len() - head.at;
        self.selection = self.settled_selection(Selection {
            anchor: start,
            head: end,
        });
        self.erase();
        let row = self.document.len().saturating_sub(rows);
        let len = self.document.row(row).rich.len();
        let head = self.nearest(Place {
            row,
            at: len.saturating_sub(after),
        });
        self.selection = Selection::caret(head);
        if let Piece::Words(words) = piece {
            self.select_landed(words);
        }
    }

    /// Puts what is carried at the caret, and leaves words selected.
    fn land(&mut self, piece: &Piece) {
        match piece {
            Piece::Words(words) => {
                self.put_rich(words);
                self.select_landed(words);
            }
            Piece::Rows(markdown) => self.put_markdown(markdown),
            Piece::Letters(text) => self.put(text),
        }
    }

    /// Selects the words that end at the caret when they are `words`.
    fn select_landed(&mut self, words: &Rich) {
        let head = self.selection.head;
        let Some(from) = head.at.checked_sub(words.len()) else {
            return;
        };
        if self.document.row(head.row).rich.text().get(from..head.at) == Some(words.text()) {
            self.selection.anchor = Place { at: from, ..head };
        }
    }

    /// The words selected with the addresses of links and pictures.
    fn addressed(&self) -> String {
        self.parts()
            .into_iter()
            .map(|(row, range)| addressed(&self.document.row(row).rich.slice(range)))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn held(&self) -> Held {
        let mut held = Held {
            text: String::new(),
            letters: Vec::new(),
            links: BTreeSet::new(),
        };
        for row in self.document.rows() {
            held.text.push_str(&row.rich.spelled());
            held.text.push('\n');
            for (_, style) in row.rich.stretches() {
                if let Some(link) = style.link.as_ref().filter(|link| !link.bare) {
                    held.links.insert(link.url.clone());
                }
            }
        }
        held.letters.extend(letters(&held.text));
        held.letters.sort_unstable();
        held
    }
}

/// The signs that are not spaces, which Markdown does not keep everywhere.
fn letters(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().filter(|sign| !sign.is_whitespace())
}

/// Words where no link can be, its address beside them.
fn addressed(rich: &Rich) -> String {
    let mut out = String::new();
    let mut open = None;
    for (range, style) in rich.stretches() {
        let link = style.link.as_ref().filter(|link| !link.bare);
        if open != link {
            close(&mut out, open);
            if link.is_some() {
                out.push('[');
            }
            open = link;
        }
        out.push_str(&rich.slice(range).spelled());
    }
    close(&mut out, open);
    out
}

fn close(out: &mut String, link: Option<&Arc<Link>>) {
    if let Some(link) = link {
        out.push_str("](");
        address(out, &link.url, &link.title);
        out.push(')');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(
        source: &str,
        from: (usize, usize),
        upto: (usize, usize),
        to: (usize, usize),
    ) -> String {
        carried(source, from, upto, to, false)
    }

    fn carried(
        source: &str,
        from: (usize, usize),
        upto: (usize, usize),
        to: (usize, usize),
        copy: bool,
    ) -> String {
        let place = |(row, at)| Place { row, at };
        let mut editing = Editing::new(source);
        editing.select(place(from), place(upto));
        let done = editing.move_words(place(to), copy);
        let out = editing.document().source().to_owned();
        assert_eq!(done, out != source);
        assert_eq!(editing.undo(), done);
        assert_eq!(editing.document().source(), source);
        out
    }

    #[test]
    fn words_move_with_their_styles() {
        assert_eq!(moved("a **bc** d", (0, 2), (0, 4), (0, 0)), "**bc**a  d");
        assert_eq!(
            moved("one **two** six", (0, 4), (0, 8), (0, 11)),
            "one six**two** "
        );
        assert_eq!(
            moved("see [it](u)\n\nend", (0, 4), (0, 6), (1, 3)),
            "see \n\nend[it](u)"
        );
        assert_eq!(
            moved("- one\n- two\n\nend", (0, 0), (0, 3), (2, 0)),
            "- \n- two\n\noneend"
        );
    }

    #[test]
    fn a_copy_leaves_the_words_where_they_are() {
        assert_eq!(
            carried("one two", (0, 0), (0, 3), (0, 7), true),
            "one twoone"
        );
        assert_eq!(
            carried("one two", (0, 4), (0, 7), (0, 0), true),
            "twoone two"
        );
    }

    #[test]
    fn words_let_go_where_they_are_stay() {
        for to in [0, 1, 3] {
            assert_eq!(moved("one two", (0, 0), (0, 3), (0, to)), "one two");
        }
        assert_eq!(carried("one two", (0, 0), (0, 3), (0, 1), true), "one two");
    }

    #[test]
    fn a_list_moves_into_a_cell_as_lines() {
        assert_eq!(
            moved("- one\n- **two**\n\n| a |\n| --- |", (0, 0), (1, 3), (2, 1)),
            "- \n\n| aone<br>**two** |\n| --- |"
        );
    }

    #[test]
    fn code_takes_words_with_their_addresses() {
        assert_eq!(
            moved(
                "**a** [b](c) ![d](e)\n\n```\nx\n```",
                (0, 0),
                (0, 7),
                (1, 1)
            ),
            "```\nxa [b](c) ![d](e)\n```".replace("```\nx", "\n\n```\nx")
        );
    }

    #[test]
    fn a_word_of_code_moves_as_a_word() {
        assert_eq!(
            moved("```js\nlet *a*\n```\n\nend", (0, 4), (0, 7), (1, 3)),
            "```js\nlet \n```\n\nend\\*a\\*"
        );
    }

    #[test]
    fn cells_stay_in_their_table() {
        let table = "| a | b |\n| --- | --- |\n| c | d |\n\nend";
        assert_eq!(moved(table, (0, 0), (1, 1), (4, 0)), table);
        assert_eq!(
            moved(table, (0, 0), (0, 1), (3, 1)),
            "| | b |\n| --- | --- |\n| c | da |\n\nend"
        );
    }

    #[test]
    fn moved_words_are_selected() {
        let mut editing = Editing::new("one two\n\nend");
        editing.select(Place { row: 0, at: 0 }, Place { row: 0, at: 3 });
        assert!(editing.move_words(Place { row: 1, at: 3 }, false));
        assert_eq!(editing.selected_text(), "one");
        assert_eq!(editing.selection().head, Place { row: 1, at: 6 });
        assert!(editing.move_words(Place { row: 1, at: 0 }, false));
        assert_eq!(editing.selected_text(), "one");
    }

    #[test]
    fn lines_of_the_raw_view_move_as_they_are_written() {
        let mut editing = Editing::new("- one\n- two\nend");
        editing.set_raw(true);
        editing.select(Place { row: 0, at: 0 }, Place { row: 1, at: 0 });
        assert!(editing.move_words(Place { row: 2, at: 0 }, false));
        assert_eq!(editing.document().source(), "- two\n- one\nend");
    }
}
