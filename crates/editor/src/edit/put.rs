// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the app puts in a note or takes out of it: links, pictures, files.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;

use super::{Act, Editing, Selection, lists, rules};
use crate::document::{Document, Place};
use crate::rich::{Link, Object, Rich, Style};
use crate::row::{Kind, Level, Marker, Row};
use crate::write::Draft;

/// `url` without its `%20`s: a file is the same one whichever way its
/// address is written.
pub(crate) fn decoded(url: &str) -> Cow<'_, [u8]> {
    if !url.contains('%') {
        return url.as_bytes().into();
    }
    let bytes = url.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let sign = (bytes[at] == b'%')
            .then(|| url.get(at + 1..at + 3))
            .flatten()
            .filter(|digits| digits.bytes().all(|digit| digit.is_ascii_hexdigit()))
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        out.push(sign.unwrap_or(bytes[at]));
        at += if sign.is_some() { 3 } else { 1 };
    }
    out.into()
}

/// Where the pictures and the links that lead to `target` are in `row`.
fn leading(row: &Row, target: &[u8]) -> Vec<Range<usize>> {
    row.rich.ranges(|style| {
        let link = style.link.as_ref().map(|link| &link.url);
        let image = match style.atom.as_deref().map(|atom| &atom.object) {
            Some(Object::Image(image)) => Some(&image.url),
            _ => None,
        };
        [link, image]
            .into_iter()
            .flatten()
            .any(|url| *decoded(url) == *target)
    })
}

/// The words of Markdown that is no more than a part of a line.
fn words(markdown: &str) -> Option<Rich> {
    let read = Document::new(markdown.trim());
    let first = read.row(0);
    let line = read.len() == 1 && first.kind == Kind::Paragraph && first.levels.is_empty();
    line.then(|| {
        let mut rich = first.rich.clone();
        if markdown.ends_with(' ') {
            rich.push(" ", &Style::default());
        }
        rich
    })
}

impl Editing {
    /// Puts a new link in, in place of what is selected. It says its address
    /// when `text` is empty, and what is typed after it is no link.
    pub fn put_link(&mut self, text: &str, url: &str) {
        let url = rules::address(url);
        let row = self.document.row(self.selection.range().start.row);
        if url.is_empty() || !row.styled() && row.kind != Kind::Divider {
            return;
        }
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = if text.is_empty() { &url } else { &text };
        self.pending = Some(Style {
            link: Some(Arc::new(Link {
                url: url.clone(),
                title: String::new(),
                bare: false,
            })),
            code: false,
            raw: false,
            ..self.typing_style()
        });
        self.act(Act::Other, |this| this.put(text));
        self.pending = None;
    }

    /// Puts Markdown that is a part of a line at `place`, or at the caret: a
    /// picture, a link. What is selected stays. `apart`: with a space before
    /// it when it lands against a word. Code takes it as it is written.
    pub fn put_inline(&mut self, place: Option<Place>, markdown: &str, apart: bool) {
        let place = self.nearest(place.unwrap_or(self.selection.head));
        let row = self.document.row(place.row);
        let before = row.rich.text()[..place.at].chars().next_back();
        let space = if apart && before.is_some_and(|sign| !sign.is_whitespace()) {
            " "
        } else {
            ""
        };
        let reads = row.styled() || row.kind == Kind::Divider;
        self.act(Act::Other, |this| {
            this.selection = Selection::caret(place);
            this.pending = None;
            match words(markdown) {
                _ if !reads => this.put(&format!("{space}{markdown}")),
                Some(words) => {
                    let mut rich = Rich::plain(space);
                    rich.append(&words);
                    this.put_rich(&rich);
                }
                None => this.put_markdown(markdown),
            }
        });
    }

    /// Puts Markdown on a line of its own under the caret's, or with `at_end`
    /// at the end of the note. An empty line takes it as it is.
    pub fn put_line(&mut self, markdown: &str, at_end: bool) {
        self.act(Act::Other, |this| {
            if at_end {
                this.selection = Selection::caret(this.document.end());
            }
            if this.document.raw() {
                return this.put_raw_line(markdown);
            }
            let row = this.selection.head.row;
            let here = this.document.row(row);
            this.pending = None;
            if here.rich.is_empty() && (here.kind.text() && !at_end || here.kind.cell()) {
                return this.put_read(markdown);
            }
            match words(markdown) {
                Some(words) if !at_end => this.put_under(row, &words),
                _ => {
                    let blank = here.rich.is_empty()
                        && here.levels.is_empty()
                        && here.kind == Kind::Paragraph;
                    if !blank {
                        this.paragraph_below();
                    }
                    this.put_read(markdown);
                }
            }
        });
    }

    fn put_read(&mut self, markdown: &str) {
        match words(markdown) {
            Some(words) => self.put_rich(&words),
            None => self.put_markdown(markdown),
        }
    }

    /// Puts words on a line under `row`, in the item and the quote it is in.
    fn put_under(&mut self, row: usize, words: &Rich) {
        let row = self.document.table(row).map_or(row, |table| table.end - 1);
        let here = self.document.draft(row);
        let gone = here.levels.clone();
        let mut levels = gone.clone();
        lists::later(&mut levels);
        // what comes after the text of a footnote is not in it
        if matches!(levels.last(), Some(Level::Item(item)) if item.marker == Marker::Note) {
            levels.pop();
        }
        let mut below = Draft::nothing(levels);
        below.say(words);
        self.replace(row..row + 1, vec![here, below], &gone);
        self.selection = Selection::caret(self.nearest(Place {
            row: row + 1,
            at: words.len(),
        }));
    }

    /// In the raw view the line is parted from those around it by blank ones.
    fn put_raw_line(&mut self, markdown: &str) {
        let row = self.selection.head.row;
        let blank = |row: usize| self.document.row(row).rich.text().trim().is_empty();
        let last = self.document.len() - 1;
        let above = match row.checked_sub(1) {
            _ if !blank(row) => "\n\n",
            Some(above) if !blank(above) => "\n",
            _ => "",
        };
        let under = if row < last && !blank(row + 1) {
            "\n"
        } else {
            ""
        };
        let end = self.document.row(row).rich.len();
        self.selection = Selection::caret(Place { row, at: end });
        let text = format!("{above}{markdown}");
        let text = self.document.native(&text).into_owned();
        self.put_raw(&text);
        let caret = self.selection;
        let under = self.document.native(under).into_owned();
        self.put_raw(&under);
        self.selection = caret;
    }

    /// Takes every picture and every link that leads to `target` out of the
    /// note, the words of a link with it. False when there is none.
    pub fn remove_target(&mut self, target: &str) -> bool {
        let raw = self.document.raw();
        self.set_raw(false);
        let target = decoded(target);
        let found: Vec<_> = self
            .document
            .rows()
            .enumerate()
            .map(|(row, words)| (row, leading(words, &target)))
            .filter(|(_, ranges)| !ranges.is_empty())
            .collect();
        let mut selection = self.selection;
        for place in [&mut selection.anchor, &mut selection.head] {
            let ranges = found.iter().find(|(row, _)| *row == place.row);
            let before = ranges.into_iter().flat_map(|(_, ranges)| ranges);
            let gone: usize = before
                .map(|range| range.end.min(place.at).saturating_sub(range.start))
                .sum();
            place.at -= gone;
        }
        if !found.is_empty() {
            self.act(Act::Other, |this| {
                for (row, ranges) in found.iter().rev() {
                    for range in ranges.iter().rev() {
                        this.document.rewrite(*row, range.clone(), &Rich::default());
                    }
                }
                this.selection = selection;
            });
        }
        self.set_raw(raw);
        !found.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(source: &str, row: usize, at: usize) -> Editing {
        let mut editing = Editing::new(source);
        editing.select(Place { row, at }, Place { row, at });
        editing
    }

    /// The note after `change`, which one step takes back.
    fn after(mut editing: Editing, change: impl FnOnce(&mut Editing)) -> String {
        let before = editing.document().source().to_owned();
        change(&mut editing);
        let out = editing.document().source().to_owned();
        if out != before {
            assert!(editing.undo());
        }
        assert_eq!(editing.document().source(), before);
        out
    }

    #[test]
    fn what_is_typed_after_a_new_link_is_no_link() {
        let linked = |source, row, place, text, url| {
            let mut editing = at(source, row, place);
            editing.put_link(text, url);
            editing.insert("x");
            editing.document().source().to_owned()
        };
        assert_eq!(
            linked("see ", 0, 4, "the shop", "example.org"),
            "see [the shop](https://example.org)x"
        );
        assert_eq!(
            linked("see it", 0, 4, " a\nb ", "https://example.org"),
            "see [a b](https://example.org)xit"
        );
        assert_eq!(
            linked("**bold** end", 0, 4, "a", "u"),
            "**bold[a](u)x** end"
        );
        assert_eq!(linked("```\nab\n```", 0, 1, "a", "u"), "```\naxb\n```");
    }

    #[test]
    fn a_link_with_no_words_says_its_address() {
        let put = |url| after(at("", 0, 0), |editing| editing.put_link("", url));
        assert_eq!(put("example.org"), "https://example.org");
        assert_eq!(put(""), "");
        let mut editing = at("", 0, 0);
        editing.put_link("", "example.org");
        editing.insert(" ");
        editing.insert("x");
        assert_eq!(editing.document().source(), "https://example.org x");
    }

    #[test]
    fn puts_a_link_where_it_is_dropped() {
        let put = |source: &str, row, place| {
            after(Editing::new(source), |editing| {
                editing.put_inline(Some(Place { row, at: place }), "[[Garden]] ", true);
            })
        };
        assert_eq!(put("one two", 0, 3), "one [[Garden]]  two");
        assert_eq!(put("one two", 0, 4), "one [[Garden]] two");
        assert_eq!(put("one", 0, 3), "one [[Garden]] ");
        assert_eq!(put("```\none\n```", 0, 3), "```\none [[Garden]] \n```");
        assert_eq!(
            put("| a | b |\n| --- | --- |", 0, 1),
            "| a [[Garden]] | b |\n| --- | --- |"
        );
        assert_eq!(put("one\n\n---", 1, 0), "one\n\n---\n\n[[Garden]] ");
    }

    #[test]
    fn what_is_put_in_takes_no_selected_words() {
        let mut editing = Editing::new("one two");
        editing.select(Place { row: 0, at: 0 }, Place { row: 0, at: 3 });
        editing.put_inline(None, "![p](attachments/p.png)", true);
        assert_eq!(
            editing.document().source(),
            "one ![p](attachments/p.png) two"
        );
    }

    #[test]
    fn puts_a_file_on_a_line_of_its_own() {
        let file = "[a.pdf](attachments/a.pdf)";
        let put = |source: &str, row, place, at_end| {
            after(at(source, row, place), |editing| {
                editing.put_line(file, at_end);
            })
            .replace(file, "@")
        };
        assert_eq!(put("one\n\ntwo", 0, 1, false), "one\n\n@\n\ntwo");
        assert_eq!(put("one\n\ntwo", 0, 1, true), "one\n\ntwo\n\n@");
        assert_eq!(put("", 0, 0, true), "@");
        assert_eq!(put("one\n\n\n\ntwo", 1, 0, false), "one\n\n@\n\ntwo");
        assert_eq!(put("- one\n- two", 0, 1, false), "- one\n\n  @\n- two");
        assert_eq!(put("- one\n- two", 0, 1, true), "- one\n- two\n\n@");
        assert_eq!(put("```\na\n```", 0, 1, false), "```\na\n```\n\n@");
        assert_eq!(
            put("| a |\n| --- |\n| b |\n\nc", 0, 1, false),
            "| a |\n| --- |\n| b |\n\n@\n\nc"
        );
        assert_eq!(put("# one\n\ntwo", 0, 1, false), "# one\n\n@\n\ntwo");
    }

    #[test]
    fn files_put_one_after_another_go_one_on_a_line() {
        let mut editing = at("one", 0, 3);
        editing.put_line("[a](attachments/a)", false);
        editing.put_line("![b](attachments/b)", false);
        assert_eq!(
            editing.document().source(),
            "one\n\n[a](attachments/a)\n\n![b](attachments/b)"
        );
    }

    #[test]
    fn puts_a_line_in_the_raw_view() {
        let put = |source: &str, row, at_end| {
            let mut editing = Editing::new(source);
            editing.set_raw(true);
            editing.select(Place { row, at: 0 }, Place { row, at: 0 });
            editing.put_line("![a](b)", at_end);
            editing.document().source().to_owned()
        };
        assert_eq!(put("one\ntwo", 0, false), "one\n\n![a](b)\n\ntwo");
        assert_eq!(put("one\n", 0, true), "one\n\n![a](b)");
        assert_eq!(put("one\n\ntwo", 1, false), "one\n\n![a](b)\n\ntwo");
        assert_eq!(put("", 0, true), "![a](b)");
    }

    #[test]
    fn takes_a_file_out_of_the_note() {
        let gone = |source: &str, target| {
            after(Editing::new(source), |editing| {
                editing.remove_target(target);
            })
        };
        let file = "attachments/my file.png";
        assert_eq!(
            gone(
                "a ![x](attachments/my%20file.png){width=60} b\n\n- [the *file*](<attachments/my file.png>) c",
                file
            ),
            "a  b\n\n- c"
        );
        assert_eq!(
            gone(
                "[a](attachments/my%20file.png)",
                "attachments/my%20file.png"
            ),
            ""
        );
        assert_eq!(
            gone("[a](attachments/my%20file.pdf)", file),
            "[a](attachments/my%20file.pdf)"
        );
        assert_eq!(
            gone("| a |\n| --- |\n| ![](attachments/my%20file.png) |", file),
            "| a |\n| --- |\n| |"
        );
    }

    #[test]
    fn the_caret_stays_at_its_words_when_a_file_goes() {
        let mut editing = at("a [b](f) cd", 0, 5);
        editing.set_raw(true);
        editing.remove_target("f");
        assert!(editing.document().raw());
        editing.set_raw(false);
        editing.select(Place { row: 0, at: 3 }, Place { row: 0, at: 3 });
        let mut other = at("a [b](f) cd", 0, 5);
        assert!(other.remove_target("f"));
        assert_eq!(other.selection().head, Place { row: 0, at: 4 });
        assert_eq!(other.document().source(), "a  cd");
        assert_eq!(editing.document().source(), "a  cd");
    }

    #[test]
    fn an_address_is_the_same_with_its_signs_spelled_out() {
        assert_eq!(*decoded("a%20b%C3%A9%2"), *"a b\u{e9}%2".as_bytes());
        assert_eq!(*decoded("100%\u{e9}t"), *"100%\u{e9}t".as_bytes());
    }
}
