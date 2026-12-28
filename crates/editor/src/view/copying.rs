// SPDX-License-Identifier: AGPL-3.0-or-later

//! What goes out of the note and comes into it: copied, pasted, put in by the
//! app or dropped on it.

use std::rc::Rc;

use gpui::{App, ClipboardItem, Context, Pixels, Point};

use super::Editor;
use crate::clipboard;
use crate::document::{Document, Place};

/// Where the app puts what is copied from a note, when it has a better way
/// than GPUI's, which only takes text.
pub trait Clipboard {
    /// Puts the same words there as `text`, as `html` for mail and word
    /// processors, and as `markdown` for a paste in a note. `html` is empty
    /// when it is the Markdown itself that was copied, from the raw view.
    fn write(&self, text: &str, html: &str, markdown: &str, cx: &mut App);
}

impl Editor {
    /// Says where what is copied goes.
    pub fn set_clipboard(&mut self, clipboard: Rc<dyn Clipboard>) {
        self.clipboard = Some(clipboard);
    }

    /// Copies what is selected.
    pub fn copy(&mut self, cx: &mut Context<Self>) {
        if self.editing.selection().is_caret() {
            return;
        }
        // what it is in Markdown goes with it, for a paste in a note
        let even = self.look.even;
        let text = self.editing.copied_text(even);
        let markdown = self.editing.selected_markdown();
        if let Some(clipboard) = self.clipboard.clone() {
            let html = if self.raw() {
                String::new()
            } else {
                clipboard::to_html(&markdown, even)
            };
            return clipboard.write(&text, &html, &markdown, cx);
        }
        cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(text, markdown));
    }

    /// Copies what is selected and takes it out.
    pub fn cut(&mut self, cx: &mut Context<Self>) {
        if !self.editing.selection().is_caret() {
            self.copy(cx);
            self.change(cx, |editing| drop(editing.cut()));
        }
    }

    /// Puts in the text of the clipboard, or with `plain` the same with no
    /// Markdown read in it.
    pub fn paste(&mut self, plain: bool, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let own = item.metadata().cloned();
        let Some(text) = item.text() else {
            return;
        };
        let text = text.replace("\r\n", "\n").replace(['\u{c}', '\u{b}'], "\n");
        let even = self.look.even;
        self.change(cx, |editing| match own {
            // code takes it as it is
            _ if !editing.takes_markdown() => editing.paste(&text),
            Some(markdown) if !plain => editing.paste_markdown(&markdown),
            _ if !plain && clipboard::looks_like_markdown(&text) => editing.paste_markdown(&text),
            _ if text.contains('\n') => {
                editing.paste_markdown(&clipboard::from_plain(&text, even));
            }
            _ => editing.paste(&text),
        });
    }

    /// Puts in what was copied from a page or a document. `plain` is the text
    /// that came with it.
    pub fn paste_html(&mut self, html: &str, plain: Option<&str>, cx: &mut Context<Self>) {
        // the room between two paragraphs is their empty line otherwise
        let blanks = plain.filter(|_| self.look.even);
        self.change(cx, |editing| match plain {
            Some(plain) if !editing.takes_markdown() => editing.paste(plain),
            _ => editing.paste_markdown(&clipboard::from_html(html, blanks)),
        });
    }

    /// Puts in Markdown as what it reads as, for what was copied from a note.
    /// Code takes its words.
    pub fn paste_markdown(&mut self, markdown: &str, cx: &mut Context<Self>) {
        let raw = self.raw();
        self.change(cx, |editing| {
            if raw || editing.takes_markdown() {
                return editing.paste_markdown(markdown);
            }
            let read = Document::new(markdown.trim_end_matches('\n'));
            let words: Vec<_> = read.rows().map(|row| row.rich.said()).collect();
            editing.paste(&words.join("\n"));
        });
    }

    /// Puts Markdown that is a part of a line, a picture or a link, at
    /// `place` or at the caret. `apart`: with a space before it when it lands
    /// against a word. A block of code takes it as it is written.
    pub fn put(
        &mut self,
        place: Option<Place>,
        markdown: &str,
        apart: bool,
        cx: &mut Context<Self>,
    ) {
        self.change(cx, |editing| editing.put_inline(place, markdown, apart));
    }

    /// Puts Markdown on a line of its own under the caret's, or at the end
    /// when the caret was put nowhere since the note was opened. An empty
    /// line takes it as it is.
    pub fn put_on_own_line(&mut self, markdown: &str, cx: &mut Context<Self>) {
        let at_end = !self.placed;
        self.change(cx, |editing| editing.put_line(markdown, at_end));
    }

    /// Takes every picture and every link that leads to the file `target` out
    /// of the note.
    pub fn remove_target(&mut self, target: &str, cx: &mut Context<Self>) {
        let placed = self.placed;
        self.change_in_sight(cx, |editing| {
            editing.remove_target(target);
        });
        self.placed = placed;
    }

    /// Shows where what is carried over the note would land, or with `None`
    /// no more.
    pub fn show_drop(&mut self, position: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let to = position.and_then(|position| self.drop_place(position));
        if self.dropping != to {
            self.dropping = to;
            cx.notify();
        }
    }

    /// The place in the words closest to `position`, their end under them.
    /// `None` beside them.
    #[must_use]
    pub fn drop_place(&self, position: Point<Pixels>) -> Option<Place> {
        let frame = self.seen()?;
        frame.over_column(position).then(|| {
            if frame.under(position) {
                self.editing.document().end()
            } else {
                frame.place(position)
            }
        })
    }
}
