// SPDX-License-Identifier: AGPL-3.0-or-later

//! Blocks of code, callouts, folded sections, and what is pasted as
//! Markdown.

use std::ops::Range;

use super::{Act, Editing, Selection};
use crate::document::{Document, Place};
use crate::rich::{Atom, Image, Object, Rich};
use crate::row::{Kind, Level, Marker};
use crate::write::Draft;

/// Whether rows are in a callout or a section, not only in a list or a quote.
pub(super) fn holds(level: &Level) -> bool {
    matches!(level, Level::Callout(_) | Level::Fold(_))
}

impl Editing {
    /// The rows around `row` that are in the same `level`, the one at `depth`.
    pub(super) fn inside(&self, row: usize, depth: usize) -> Range<usize> {
        let level = self.document.draft(row).levels[depth].clone();
        let same = |row: &usize| {
            let levels = self.document.draft(*row).levels;
            levels.get(depth).is_some_and(|own| own.same(&level))
        };
        let from = (0..row).rev().take_while(same).last().unwrap_or(row);
        let to = (row..self.document.len()).take_while(same).last();
        from..to.unwrap_or(row) + 1
    }

    /// Whether `row` is the last one of the callout or section it is in.
    pub(super) fn ends(&self, row: usize) -> bool {
        let levels = &self.document.row(row).levels;
        levels.last().is_some_and(holds) && self.inside(row, levels.len() - 1).end == row + 1
    }

    /// Takes away the callout or the section that `row` is the first line of:
    /// a callout is a quote then, a section only its lines.
    pub(super) fn unwrap(&mut self, row: usize) {
        if !matches!(self.document.row(row).kind, Kind::Title | Kind::Summary) {
            return;
        }
        let depth = self.document.row(row).levels.len() - 1;
        let rows = self.inside(row, depth);
        let words = self.document.row(row).rich.clone();
        let drafts: Vec<_> = rows
            .clone()
            .map(|at| {
                let mut draft = self.document.draft(at);
                if at == row {
                    draft.kind = Kind::Paragraph;
                    draft.say(&words);
                }
                if matches!(draft.levels[depth], Level::Callout(_)) {
                    draft.levels[depth] = Level::Quote;
                } else {
                    draft.levels.remove(depth);
                }
                draft
            })
            .collect();
        let (changes, count) = (self.document.changes.len(), self.document.len());
        self.document.redraft(rows, &drafts);
        if self.document.len() != count {
            // HTML left open above would take it all in
            self.document.revert(changes);
        }
    }

    /// The word after the fence of the block of code at the caret.
    #[must_use]
    pub fn language(&self) -> Option<&str> {
        let row = self.document.row(self.selection.head.row);
        (row.kind == Kind::Code).then_some(&*row.language)
    }

    /// Changes the word after the fence of the block of code in `row`.
    pub fn set_language(&mut self, row: usize, language: &str) {
        let here = self.document.row(row).clone();
        if here.kind != Kind::Code {
            return;
        }
        let selection = self.selection;
        self.act(Act::Other, |this| {
            let levels = this.document.draft(row).levels;
            let draft = Draft::code(levels, language, here.rich.text());
            this.document.redraft(row..row + 1, &[draft]);
            this.selection = selection;
        });
    }

    /// Makes what is selected a block of code, or lines of text again.
    pub fn toggle_code_block(&mut self) {
        if self.document.raw() {
            return;
        }
        let range = self.selection.range();
        let rows = range.start.row..range.end.row + 1;
        if rows
            .clone()
            .all(|row| self.document.row(row).kind == Kind::Code)
        {
            return self.act(Act::Other, |this| {
                for row in rows.rev() {
                    this.uncode(row);
                }
            });
        }
        if !rows.clone().all(|row| self.document.row(row).kind.text()) {
            return;
        }
        self.act(Act::Other, |this| {
            let mut levels = this.document.draft(rows.start).levels;
            super::lists::unlist(&mut levels);
            super::lists::later(&mut levels);
            let lines: Vec<_> = rows
                .clone()
                .map(|row| this.document.row(row).rich.spelled())
                .collect();
            let gone = this.document.draft(rows.end - 1).levels;
            let draft = Draft::code(levels, "", &lines.join("\n"));
            let last = &this.document.row(range.end.row).rich;
            let mut at = last.slice(0..range.end.at).spelled().len();
            at += lines[..lines.len() - 1]
                .iter()
                .map(|l| l.len() + 1)
                .sum::<usize>();
            this.replace(rows.clone(), vec![draft], &gone);
            this.selection = Selection::caret(this.nearest(Place {
                row: rows.start,
                at,
            }));
        });
    }

    /// The lines of a block of code as rows of text, the caret on its own.
    pub(super) fn uncode(&mut self, row: usize) {
        let text = self.document.row(row).rich.text().to_owned();
        let levels = self.document.draft(row).levels;
        let drafts: Vec<_> = text
            .split('\n')
            .enumerate()
            .map(|(index, line)| {
                let mut draft = Draft::nothing(levels.clone());
                if index > 0 {
                    super::lists::later(&mut draft.levels);
                }
                draft.say(&Rich::plain(line.trim_start()));
                draft
            })
            .collect();
        let head = self.selection.head;
        self.document.redraft(row..row + 1, &drafts);
        if head.row == row {
            let above = &text[..head.at.min(text.len())];
            let line = above.matches('\n').count();
            let at = above.len() - above.rfind('\n').map_or(0, |at| at + 1);
            self.selection = Selection::caret(self.nearest(Place {
                row: row + line,
                at,
            }));
        }
    }

    /// Enter in a block of code. The third one at its end leaves it.
    pub(super) fn code_line(&mut self) {
        let Place { row, at } = self.selection.head;
        let text = self.document.row(row).rich.text().to_owned();
        if at == text.len() && text.ends_with("\n\n") {
            let from = text.len() - 2;
            self.document.rewrite(row, from..at, &Rich::default());
            return self.paragraph_below();
        }
        let line = text[..at].rfind('\n').map_or(0, |at| at + 1);
        let indent = text[line..at].len() - text[line..at].trim_start_matches([' ', '\t']).len();
        // set in as far as the line above
        let with = Rich::plain(format!("\n{}", &text[line..line + indent]));
        let place = self.document.rewrite(row, at..at, &with);
        self.selection = Selection::caret(place);
    }

    /// Whether what is typed in `row` is the fence of a block of code, and
    /// the word after it.
    pub(super) fn fence(&self, row: usize) -> Option<String> {
        let here = self.document.row(row);
        let text = here.rich.text();
        let word = text
            .strip_prefix("```")
            .or_else(|| text.strip_prefix("~~~"))?;
        let plain = here.kind == Kind::Paragraph && !word.contains(['`', '~', '\n']);
        (plain && word.split_whitespace().count() < 2).then(|| word.trim().to_owned())
    }

    /// Puts an empty block of code in place of the caret's row.
    pub(super) fn start_code(&mut self, language: &str) {
        let row = self.selection.head.row;
        let levels = self.document.draft(row).levels;
        let draft = Draft::code(levels, language, "");
        self.document.redraft(row..row + 1, &[draft]);
        self.selection = Selection::caret(Place { row, at: 0 });
    }

    /// Puts something that is one sign in the text at the caret, in place of
    /// what is selected.
    pub fn insert_atom(&mut self, object: Object, written: String) {
        let mut rich = Rich::default();
        rich.push_atom(Atom { written, object }, &self.typing_style());
        self.act(Act::Other, |this| this.put_rich(&rich));
    }

    /// Puts a picture at the caret.
    pub fn insert_image(&mut self, image: Image) {
        let written = image.write();
        self.insert_atom(Object::Image(image), written);
    }

    /// The picture at `place`.
    #[must_use]
    pub fn image(&self, place: Place) -> Option<&Image> {
        let row = self.document.row(place.row);
        let (_, style) = row
            .rich
            .stretches()
            .find(|(range, _)| range.contains(&place.at))?;
        match style.atom.as_deref() {
            Some(Atom {
                object: Object::Image(image),
                ..
            }) => Some(image),
            _ => None,
        }
    }

    /// Changes the picture at `place`, and leaves it selected.
    pub fn set_image(&mut self, place: Place, image: Image) {
        if self.image(place).is_none() {
            return;
        }
        let end = Place {
            at: place.at + crate::rich::ATOM.len_utf8(),
            ..place
        };
        let style = self.document.row(place.row).rich.style_after(place.at);
        let mut rich = Rich::default();
        let written = image.write();
        let object = Object::Image(image);
        rich.push_atom(Atom { written, object }, &style);
        self.act(Act::Other, |this| {
            this.document.rewrite(place.row, place.at..end.at, &rich);
            this.selection = Selection {
                anchor: place,
                head: end,
            };
        });
    }

    /// Puts words with their styles at the caret, in place of what is
    /// selected.
    pub(super) fn put_rich(&mut self, rich: &Rich) {
        self.erase();
        let mut head = self.selection.head;
        if self.document.row(head.row).kind == Kind::Divider {
            self.paragraph_below();
            head = self.selection.head;
        }
        let with = if self.document.row(head.row).styled() {
            rich.clone()
        } else {
            Rich::plain(rich.spelled())
        };
        let place = self.document.rewrite(head.row, head.at..head.at, &with);
        self.selection = Selection::caret(place);
        self.pending = None;
    }

    /// Puts Markdown in as what it reads as.
    pub fn paste_markdown(&mut self, source: &str) {
        let pasted = Document::new(source.trim_end_matches('\n'));
        let row = self.selection.range().start.row;
        let here = self.document.row(row).clone();
        if !here.styled() && here.kind != Kind::Divider {
            return self.paste(source);
        }
        let first = pasted.row(0);
        let line = pasted.len() == 1 && first.kind == Kind::Paragraph && first.levels.is_empty();
        if line || !here.kind.text() && here.kind != Kind::Divider {
            // in a cell, or the first line of a callout, there is only room
            // for words
            let mut rich = Rich::default();
            for (index, row) in pasted.rows().enumerate() {
                if index > 0 {
                    rich.push("\n", &crate::rich::Style::default());
                }
                rich.append(&row.rich);
            }
            return self.act(Act::Other, |this| this.put_rich(&rich));
        }
        self.act(Act::Other, |this| {
            this.erase();
            this.ids -= source.len() + 1;
            let ids = this.ids;
            let around = this.document.draft(this.selection.head.row).levels;
            let mut drafts: Vec<_> = (0..pasted.len())
                .map(|row| {
                    let mut draft = pasted.draft(row);
                    for level in &mut draft.levels {
                        level.renumber(|id| id + ids);
                    }
                    // inside the quote or the item it is pasted in
                    let mut levels = around.clone();
                    super::lists::later(&mut levels);
                    // a footnote's text can not have another in it
                    let note = |level: &Level| matches!(level, Level::Item(item) if item.marker == Marker::Note);
                    if levels.iter().any(note) {
                        draft.levels.retain(|level| !note(level));
                    }
                    levels.append(&mut draft.levels);
                    draft.levels = levels;
                    draft
                })
                .collect();
            let Place { row, at } = this.selection.head;
            let here = this.document.row(row).clone();
            let words = here.rich.len();
            let plain = |at: usize| pasted.row(at).kind.text() && pasted.row(at).levels.is_empty();
            let rows = row..row + 1;
            let mut caret = Place {
                row: row + pasted.len() - 1,
                at: usize::MAX,
            };
            let (left, right) = (here.rich.slice(0..at), here.rich.slice(at..words));
            if here.kind == Kind::Divider {
                drafts.insert(0, this.document.draft(row));
                caret.row += 1;
            } else if !right.is_empty() {
                if plain(pasted.len() - 1) {
                    let mut rich = pasted.row(pasted.len() - 1).rich.clone();
                    caret.at = rich.len();
                    rich.append(&right);
                    if let Some(last) = drafts.last_mut() {
                        last.say(&rich);
                    }
                } else {
                    let mut rest = this.document.draft(row);
                    super::lists::later(&mut rest.levels);
                    rest.kind = Kind::Paragraph;
                    rest.say(&right);
                    drafts.push(rest);
                }
            }
            if here.kind != Kind::Divider {
                let mut above = this.document.draft(row);
                if left.is_empty() && here.levels.is_empty() {
                    // it takes the place of an empty line
                } else if plain(0) {
                    let mut rich = left;
                    rich.append(&pasted.row(0).rich);
                    if pasted.len() == 1 {
                        caret.at = rich.len();
                        rich.append(&right);
                    }
                    above.say(&rich);
                    drafts[0] = above;
                } else {
                    above.say(&left);
                    drafts.insert(0, above);
                    caret.row += 1;
                }
            }
            this.document.redraft(rows, &drafts);
            this.selection = Selection::caret(this.nearest(caret));
            this.number(caret.row.min(this.document.len() - 1));
        });
    }
}
