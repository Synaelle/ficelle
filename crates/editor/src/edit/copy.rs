// SPDX-License-Identifier: AGPL-3.0-or-later

//! What is selected as Markdown, for a paste into a note.

use std::collections::HashSet;

use super::{Act, Editing};
use crate::document::Place;
use crate::rich::Rich;
use crate::row::{Kind, Level, Marker};
use crate::write::{Draft, between};

impl Editing {
    /// What is selected, as Markdown of its own.
    #[must_use]
    pub fn selected_markdown(&self) -> String {
        if self.document.raw() {
            return self.selected_text();
        }
        let cells = self.cells(false);
        let mut drafts: Vec<Draft> = Vec::new();
        for (row, range) in self.parts() {
            let here = self.document.row(row);
            let mut draft = self.document.draft(row);
            let whole = range == (0..here.rich.len());
            if here.kind.cell() && cells.is_none() && !self.whole_table(row) {
                // cells of a table left in part are lines of text
                draft = Draft::nothing(Vec::new());
                draft.say(&here.rich.slice(range));
            } else if here.styled() && !whole {
                draft.say(&here.rich.slice(range.clone()));
                if range.start > 0 && drafts.is_empty() {
                    // words from the middle of a heading or an item are only words
                    draft.kind = Kind::Paragraph;
                    draft.levels.clear();
                    draft.say(&here.rich.slice(range));
                }
            } else if here.kind == Kind::Code && !whole {
                let text = &here.rich.text()[range];
                draft = Draft::code(draft.levels, &here.language, text);
            } else if matches!(here.kind, Kind::Block | Kind::Math) && !whole {
                // a part of a formula is none
                draft = Draft::nothing(draft.levels);
                draft.say(&here.rich.slice(range));
            }
            drafts.push(draft);
        }
        if let Some(cells) = cells {
            return super::table::write(drafts, &cells, &self.document);
        }
        // a callout or a section only goes with its first line
        let heads: Vec<_> = drafts
            .iter()
            .filter(|draft| matches!(draft.kind, Kind::Title | Kind::Summary))
            .filter_map(|draft| draft.levels.last().cloned())
            .collect();
        // and an item too: set in with no bullet above, its lines would be code
        let items: HashSet<usize> = drafts
            .iter()
            .flat_map(|draft| &draft.levels)
            .filter_map(|level| match level {
                Level::Item(item) if item.first => Some(item.id),
                _ => None,
            })
            .collect();
        for draft in &mut drafts {
            draft.levels.retain(|level| match level {
                Level::Callout(_) | Level::Fold(_) => heads.iter().any(|head| head.same(level)),
                Level::Item(item) => items.contains(&item.id),
                Level::Quote => true,
            });
            for level in &mut draft.levels {
                if let Level::Item(item) = level {
                    // set in for the list it was in
                    item.width -= std::mem::take(&mut item.lead);
                }
            }
        }
        let mut out = String::new();
        for (index, draft) in drafts.iter().enumerate() {
            if index > 0 {
                out.push_str(&between(&drafts[index - 1], Some(draft)));
            }
            out.push_str(&draft.write());
        }
        if let Some(last) = drafts.last() {
            out.push_str(&between(last, None));
        }
        out
    }

    /// What is selected as plain text. A paragraph is a line of it, or with
    /// `even` off, two of them are an empty line apart.
    #[must_use]
    pub fn copied_text(&self, even: bool) -> String {
        if even || self.document.raw() {
            return self.selected_text();
        }
        let mut out = String::new();
        let mut above: Option<usize> = None;
        for (row, range) in self.parts() {
            if let Some(above) = above {
                let close = |row: usize| {
                    let here = self.document.row(row);
                    here.kind.cell() || matches!(here.levels.last(), Some(Level::Item(_)))
                };
                let gap = if close(above) && close(row) {
                    "\n"
                } else {
                    "\n\n"
                };
                out.push_str(gap);
            }
            out.push_str(&self.document.row(row).rich.slice(range).said());
            above = Some(row);
        }
        out
    }

    /// Whether the caret is where Markdown is read, not in code nor in the raw
    /// view.
    #[must_use]
    pub fn takes_markdown(&self) -> bool {
        let kind = self.document.row(self.selection.range().start.row).kind;
        !matches!(kind, Kind::Code | Kind::Math | Kind::Block | Kind::Source)
    }

    /// Whether all of the table that `row` is in is selected.
    fn whole_table(&self, row: usize) -> bool {
        let range = self.selection.range();
        self.document.table(row).is_some_and(|table| {
            let last = table.end - 1;
            (range.start.row, range.start.at) <= (table.start, 0)
                && (range.end.row, range.end.at) >= (last, self.document.row(last).rich.len())
        })
    }

    /// Makes headings text again.
    pub fn make_text(&mut self) {
        let range = self.selection.range();
        let selection = self.selection;
        self.act(Act::Other, |this| {
            for row in (range.start.row..=range.end.row).rev() {
                let here = this.document.row(row).clone();
                if matches!(here.kind, Kind::Heading(_)) {
                    let mut draft = this.document.draft(row);
                    draft.kind = Kind::Paragraph;
                    draft.say(&here.rich);
                    this.document.redraft(row..row + 1, &[draft]);
                }
            }
            this.selection = selection;
        });
    }

    /// Puts words with their styles in place of those from `from` to the
    /// caret.
    pub fn insert_rich(&mut self, from: Place, rich: &Rich) {
        self.selection.anchor = self.nearest(from);
        self.act(Act::Other, |this| this.put_rich(rich));
    }

    /// Gives the item in `row` the number of the one that was there.
    fn keep_number(&mut self, row: usize, gone: &[Level]) {
        let mut draft = self.document.draft(row);
        let depth = gone.len().wrapping_sub(1);
        if let (Some(Level::Item(was)), Some(Level::Item(item))) =
            (gone.last(), draft.levels.get_mut(depth))
            && let (Marker::Number(..), Marker::Number(..)) = (was.marker, item.marker)
            && was.first
            && item.first
            && was.marker != item.marker
        {
            item.remark(was.marker);
            self.document.redraft(row..row + 1, &[draft]);
        }
    }

    /// Takes away the line of the caret: in code only that one of the block,
    /// in a table the words of the cell.
    pub fn delete_line(&mut self) {
        if self.document.raw() {
            return self.delete_raw_line();
        }
        let Place { row, at } = self.selection.range().start;
        self.selection = super::Selection::caret(Place { row, at });
        self.act(Act::Other, |this| {
            let here = this.document.row(row).clone();
            let text = here.rich.text();
            if here.kind.cell() || this.document.len() == 1 && here.kind != Kind::Code {
                this.empty(std::iter::once(row));
                this.selection = super::Selection::caret(Place { row, at: 0 });
                return;
            }
            if here.kind == Kind::Code && text.contains('\n') {
                let start = text[..at].rfind('\n').map_or(0, |found| found + 1);
                let end = text[at..].find('\n').map(|found| at + found + 1);
                // the last one goes with the line break before it
                let (from, to) = match end {
                    Some(end) => (start, end),
                    None => (start - 1, text.len()),
                };
                this.document.rewrite(row, from..to, &Rich::default());
                let place = Place {
                    row,
                    at: start.min(this.document.row(row).rich.len()),
                };
                this.selection = super::Selection::caret(this.nearest(place));
                return;
            }
            this.unwrap(row);
            let gone = this.document.draft(row).levels;
            let drafts = if this.document.len() == 1 {
                vec![Draft::nothing(Vec::new())]
            } else {
                Vec::new()
            };
            this.replace(row..row + 1, drafts, &gone);
            let next = row.min(this.document.len() - 1);
            this.keep_number(next, &gone);
            this.number(next);
            let at = if next < row { usize::MAX } else { 0 };
            this.selection = super::Selection::caret(this.nearest(Place { row: next, at }));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(source: &str, anchor: (usize, usize), head: (usize, usize)) -> Editing {
        let mut editing = Editing::new(source);
        let place = |(row, at)| Place { row, at };
        editing.select(place(anchor), place(head));
        editing
    }

    #[test]
    fn copies_as_markdown() {
        let copied = |source, anchor, head| at(source, anchor, head).selected_markdown();
        assert_eq!(copied("a **bc** d", (0, 3), (0, 6)), "**c** d");
        assert_eq!(
            copied("# a\n\n- b\n- cd", (0, 0), (2, 1)),
            "# a\n\n- b\n- c"
        );
        let table = "| a | b |\n| :--- | --- |\n| c | d |";
        assert_eq!(copied(table, (0, 0), (2, 1)), "| a |\n| :--- |\n| c |");
        assert_eq!(copied(table, (0, 0), (3, 1)), table);
        assert_eq!(
            copied("> [!tip] a\n> b\n\nc", (0, 0), (2, 1)),
            "> [!tip] a\n> b\n\nc"
        );
        assert_eq!(copied("> [!tip] a\n> b\n\nc", (1, 0), (2, 1)), "b\n\nc");
        assert_eq!(
            copied("1. ab\n   - c\n\n     d", (0, 1), (2, 1)),
            "b\n\n- c\n\n  d"
        );
        let section = "<details>\n<summary>a</summary>\n\nb\n\n</details>";
        assert_eq!(copied(section, (0, 0), (1, 1)), section);
    }

    #[test]
    fn copies_as_text_with_the_lines_as_they_are_drawn() {
        let editing = at("a\n\nb\n\n- c\n- d", (0, 0), (3, 1));
        assert_eq!(editing.copied_text(true), "a\nb\nc\nd");
        assert_eq!(editing.copied_text(false), "a\n\nb\n\nc\nd");
    }

    #[test]
    fn deletes_a_line() {
        let after = |source: &str, row, place| {
            let mut editing = at(source, (row, place), (row, place));
            editing.delete_line();
            editing.document().source().to_owned()
        };
        assert_eq!(after("a\n\nb\n\nc", 1, 0), "a\n\nc");
        assert_eq!(after("1. a\n2. b\n3. c", 0, 0), "1. b\n2. c");
        assert_eq!(after("```\na\nb\n```", 0, 3), "```\na\n```");
        assert_eq!(after("```\n\nb\n```", 0, 0), "```\nb\n```");
        assert_eq!(after("| a |\n| --- |\n| b |", 1, 0), "| a |\n| --- |\n| |");
        assert_eq!(after("- a\n  - b", 0, 0), "- b");
        assert_eq!(after("# a", 0, 0), "# ");
    }
}
