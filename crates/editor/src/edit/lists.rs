// SPDX-License-Identifier: AGPL-3.0-or-later

//! Lists, checklists, quotes and headings.

use super::{Act, Editing, Selection};
use crate::document::{Document, Place};
use crate::row::{Item, Kind, Level, Marker};
use crate::write::Draft;

/// A kind of list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum List {
    /// With bullets.
    Bullets,
    /// With numbers.
    Numbers,
    /// With checkboxes.
    Tasks,
}

/// Puts what was inside the items of `gone` inside those of `to` instead, or
/// out of them where `to` has none.
pub(super) fn move_under(draft: &mut Draft, gone: &[Level], to: &[Level]) {
    let mut levels = Vec::with_capacity(draft.levels.len());
    for (depth, level) in draft.levels.iter().enumerate() {
        let moved = match (level, gone.get(depth)) {
            (Level::Item(item), Some(Level::Item(old))) => item.id == old.id && !item.first,
            _ => false,
        };
        if !moved {
            levels.push(level.clone());
            continue;
        }
        if let Some(Level::Item(new)) = to.get(depth) {
            levels.push(Level::Item(Item {
                first: false,
                ..new.clone()
            }));
        }
    }
    draft.levels = levels;
}

fn later(levels: &mut [Level]) {
    for level in levels {
        if let Level::Item(item) = level {
            item.first = false;
        }
    }
}

impl Editing {
    fn id(&mut self) -> usize {
        self.ids -= 1;
        self.ids
    }

    /// Makes `levels` those of the next item in the same list.
    pub(super) fn next_item(&mut self, levels: &mut [Level]) {
        let id = self.id();
        later(levels);
        let Some(Level::Item(item)) = levels.last_mut() else {
            return;
        };
        item.id = id;
        item.first = true;
        item.task = item.task.map(|_| false);
        if let Marker::Number(number, sign) = item.marker {
            item.remark(Marker::Number(number + 1, sign));
        }
    }

    /// The rows of the item `row` is in, or `row` alone.
    fn item_end(&self, row: usize) -> usize {
        let Some(id) = self
            .document
            .draft(row)
            .levels
            .last()
            .and_then(|level| match level {
                Level::Item(item) => Some(item.id),
                Level::Quote => None,
            })
        else {
            return row + 1;
        };
        let inside = |row: usize| {
            self.document
                .draft(row)
                .levels
                .iter()
                .any(|level| matches!(level, Level::Item(item) if item.id == id))
        };
        (row + 1..self.document.len())
            .find(|row| !inside(*row))
            .unwrap_or(self.document.len())
    }

    /// Takes a row out of the innermost list or quote it is in. What was
    /// inside its item stays with it.
    pub(super) fn lift(&mut self, row: usize) {
        let mut draft = self.document.draft(row);
        let gone = draft.levels.clone();
        let Some(inner) = draft.levels.pop() else {
            return;
        };
        let outer = matches!(
            (&inner, draft.levels.last()),
            (Level::Item(_), Some(Level::Item(_)))
        );
        if outer {
            let task = match &inner {
                Level::Item(item) => item.task,
                Level::Quote => None,
            };
            self.next_item(&mut draft.levels);
            if let Some(Level::Item(item)) = draft.levels.last_mut() {
                item.task = item.task.map(|_| task == Some(true));
            }
        }
        let to = draft.levels.clone();
        let depth = gone.len() - 1;
        self.replace_with(row..row + 1, vec![draft], |draft| {
            let Some(Level::Item(old)) = gone.get(depth) else {
                return;
            };
            // the rest of the item comes out with it
            let own = matches!(draft.levels.get(depth),
                Some(Level::Item(item)) if item.id == old.id && !item.first);
            if own {
                draft.levels.remove(depth);
            }
            if outer {
                // the items after it are now inside it
                move_under(draft, &gone[..depth], &to);
            } else if own && depth == 0 {
                later(&mut []);
            }
        });
        self.number(row);
    }

    /// Tab: the item goes inside the one before it. False when the row is
    /// not in a list.
    pub fn indent(&mut self) -> bool {
        let range = self.selection.range();
        if self.document.row(range.start.row).item().is_none() {
            return false;
        }
        let selection = self.selection;
        self.act(Act::Other, |this| {
            let mut row = range.start.row;
            while row <= range.end.row && row < this.document.len() {
                row = this.indent_item(row);
            }
            this.selection = selection;
        });
        true
    }

    fn indent_item(&mut self, row: usize) -> usize {
        let end = self.item_end(row);
        let draft = self.document.draft(row);
        let depth = draft.levels.len() - usize::from(!draft.levels.is_empty());
        let Some(Level::Item(own)) = draft.levels.get(depth).cloned() else {
            return end;
        };
        // the item before it, in the same list
        let Some(above) = row.checked_sub(1).map(|row| self.document.draft(row)) else {
            return end;
        };
        let Some(Level::Item(before)) = above.levels.get(depth).cloned() else {
            return end;
        };
        if !own.first || before.id == own.id {
            return end;
        }
        // it goes on the list that one may already hold
        let marker = match above.levels.get(depth + 1) {
            Some(Level::Item(last)) => match last.marker {
                Marker::Number(number, sign) => Marker::Number(number + 1, sign),
                bullet @ Marker::Bullet(_) => bullet,
            },
            _ => match own.marker {
                Marker::Number(_, sign) => Marker::Number(1, sign),
                bullet @ Marker::Bullet(_) => bullet,
            },
        };
        let drafts: Vec<Draft> = (row..end)
            .map(|row| {
                let mut draft = self.document.draft(row);
                if let Some(Level::Item(item)) = draft.levels.get_mut(depth) {
                    item.remark(marker);
                }
                draft.levels.insert(
                    depth,
                    Level::Item(Item {
                        first: false,
                        ..before.clone()
                    }),
                );
                draft
            })
            .collect();
        self.document.redraft(row..end, &drafts);
        if end < self.document.len() {
            self.number(end);
        }
        end
    }

    /// Shift and Tab: the item leaves the one it is inside of, or its list.
    /// False when the row is not in one.
    pub fn outdent(&mut self) -> bool {
        let range = self.selection.range();
        if self.document.row(range.start.row).item().is_none() {
            return false;
        }
        let selection = self.selection;
        self.act(Act::Other, |this| {
            let mut row = range.start.row;
            while row <= range.end.row && row < this.document.len() {
                let next = this.item_end(row);
                if this.document.row(row).item().is_some_and(|item| item.first) {
                    this.lift(row);
                }
                row = next;
            }
            this.selection = selection;
        });
        true
    }

    /// Numbers the list `row` is in from its first item on.
    pub(super) fn number(&mut self, row: usize) {
        if row >= self.document.len() {
            return;
        }
        let levels = self.document.draft(row).levels;
        for (depth, level) in levels.iter().enumerate() {
            if let Level::Item(Item {
                marker: Marker::Number(_, sign),
                ..
            }) = level
            {
                self.number_list(row, depth, *sign);
            }
        }
    }

    fn number_list(&mut self, row: usize, depth: usize, sign: char) {
        let parents = |draft: &Draft| -> Vec<Option<usize>> {
            draft.levels[..depth]
                .iter()
                .map(|level| match level {
                    Level::Item(item) => Some(item.id),
                    Level::Quote => None,
                })
                .collect()
        };
        let here = parents(&self.document.draft(row));
        let member = |draft: &Draft| match draft.levels.get(depth) {
            Some(Level::Item(item)) => {
                matches!(item.marker, Marker::Number(_, own) if own == sign)
                    && parents(draft) == here
            }
            _ => false,
        };
        let mut from = row;
        while from > 0 && member(&self.document.draft(from - 1)) {
            from -= 1;
        }
        let mut drafts = Vec::new();
        let mut next = None;
        let mut last = None;
        let mut wrong = false;
        for index in from..self.document.len() {
            let mut draft = self.document.draft(index);
            if !member(&draft) {
                break;
            }
            if let Some(Level::Item(item)) = draft.levels.get_mut(depth)
                && let Marker::Number(number, sign) = item.marker
            {
                if last != Some(item.id) {
                    next = Some(next.map_or(number, |next| next + 1));
                    last = Some(item.id);
                }
                wrong |= next != Some(number);
                item.remark(Marker::Number(next.unwrap_or(number), sign));
            }
            drafts.push(draft);
        }
        if wrong {
            self.document.redraft(from..from + drafts.len(), &drafts);
        }
    }

    /// The kind of list everything selected is in.
    #[must_use]
    pub fn list(&self) -> Option<List> {
        let range = self.selection.range();
        let mut found = None;
        for row in range.start.row..=range.end.row {
            let item = self.document.row(row).item()?;
            let list = match (item.task, item.marker) {
                (Some(_), _) => List::Tasks,
                (None, Marker::Bullet(_)) => List::Bullets,
                (None, Marker::Number(..)) => List::Numbers,
            };
            if found.is_some_and(|found| found != list) {
                return None;
            }
            found = Some(list);
        }
        found
    }

    /// Makes a list of what is selected, or text again when it is that list.
    pub fn toggle_list(&mut self, list: List) {
        let off = self.list() == Some(list);
        let range = self.selection.range();
        let selection = self.selection;
        self.act(Act::Other, |this| {
            if off {
                // from the last one up, so that no row is moved before its turn
                for row in (range.start.row..=range.end.row).rev() {
                    while row < this.document.len()
                        && this.document.row(row).item().is_some_and(|item| item.first)
                    {
                        this.lift(row);
                    }
                }
            } else {
                let many = range.start.row != range.end.row;
                let mut number = 0;
                let drafts = (range.start.row..=range.end.row)
                    // empty lines between paragraphs do not become items
                    .filter(|row| !many || !this.document.draft(*row).blank())
                    .collect::<Vec<_>>();
                let mut made = Vec::new();
                for row in drafts {
                    number += 1;
                    made.push(this.listed(row, list, number));
                }
                let count = made.len();
                if count == 0 {
                    return;
                }
                this.replace(range.start.row..range.end.row + 1, made, &[]);
                this.number(range.start.row);
                this.selection = selection;
                if count <= range.end.row - range.start.row {
                    let end = this.nearest(Place {
                        row: range.start.row + count - 1,
                        at: usize::MAX,
                    });
                    this.selection = Selection {
                        anchor: range.start,
                        head: end,
                    };
                }
            }
        });
    }

    fn listed(&mut self, row: usize, list: List, number: u32) -> Draft {
        let mut draft = self.document.draft(row);
        if matches!(draft.kind, Kind::Heading(_)) {
            draft.kind = Kind::Paragraph;
        }
        let task = (list == List::Tasks).then_some(false);
        if let Some(Level::Item(item)) = draft.levels.last_mut() {
            let marker = match (list, item.marker) {
                (List::Numbers, Marker::Number(..)) | (_, Marker::Bullet(_))
                    if list != List::Numbers || matches!(item.marker, Marker::Number(..)) =>
                {
                    item.marker
                }
                (List::Numbers, _) => Marker::Number(number, '.'),
                _ => Marker::Bullet('-'),
            };
            item.remark(marker);
            item.task = task.map(|off| item.task.unwrap_or(off));
            return draft;
        }
        let marker = match list {
            List::Numbers => Marker::Number(number, '.'),
            List::Bullets | List::Tasks => Marker::Bullet('-'),
        };
        let id = self.id();
        draft.levels.push(Level::Item(Item::new(id, marker, task)));
        draft
    }

    /// Ticks or unticks the checkbox of `row`.
    pub fn tick(&mut self, row: usize) {
        let mut draft = self.document.draft(row);
        let Some(Level::Item(item)) = draft.levels.last_mut() else {
            return;
        };
        let Some(ticked) = item.task else {
            return;
        };
        item.task = Some(!ticked);
        let selection = self.selection;
        self.act(Act::Other, |this| {
            this.document.redraft(row..row + 1, &[draft]);
            this.selection = selection;
        });
    }

    /// Makes what is selected headings of `depth`, or text again when it is.
    pub fn toggle_heading(&mut self, depth: u8) {
        let range = self.selection.range();
        let rows = range.start.row..range.end.row + 1;
        let kind = Kind::Heading(depth);
        let off = rows.clone().all(|row| self.document.row(row).kind == kind);
        let selection = self.selection;
        self.act(Act::Other, |this| {
            for row in rows.rev() {
                if row >= this.document.len() {
                    continue;
                }
                let here = this.document.row(row).clone();
                if !here.styled() || here.rich.is_empty() && range.start.row != range.end.row {
                    continue;
                }
                let mut draft = this.document.draft(row);
                draft.kind = if off { Kind::Paragraph } else { kind };
                // it is not one of a list any more
                draft.levels.retain(|level| off || *level == Level::Quote);
                // a heading is one line
                let words = if off {
                    here.rich.clone()
                } else {
                    let mut line = crate::rich::Rich::default();
                    for (at, style) in here.rich.stretches() {
                        line.push(&here.rich.text()[at].replace('\n', " "), style);
                    }
                    line
                };
                draft.lines = Document::words_of(&words, draft.kind);
                let gone = this.document.draft(row).levels;
                this.replace(row..row + 1, vec![draft], &gone);
            }
            this.selection = selection;
        });
    }

    /// Puts what is selected in a quote, or takes it out.
    pub fn toggle_quote(&mut self) {
        let range = self.selection.range();
        let rows = range.start.row..range.end.row + 1;
        let quoted = |row: usize| self.document.row(row).levels.contains(&Level::Quote);
        let off = rows.clone().all(quoted);
        let selection = self.selection;
        self.act(Act::Other, |this| {
            let drafts: Vec<_> = rows
                .clone()
                .map(|row| {
                    let mut draft = this.document.draft(row);
                    if off {
                        let at = draft.levels.iter().position(|level| *level == Level::Quote);
                        if let Some(at) = at {
                            draft.levels.remove(at);
                        }
                    } else {
                        draft.levels.insert(0, Level::Quote);
                    }
                    draft
                })
                .collect();
            this.document.redraft(rows, &drafts);
            this.selection = selection;
        });
    }

    /// Turns the row at the caret into an item, for what was typed at its
    /// start.
    pub(super) fn make_item(&mut self, row: usize, marker: Marker, task: Option<bool>) {
        let mut draft = self.document.draft(row);
        if let Some(Level::Item(item)) = draft.levels.last_mut() {
            item.task = task;
        } else {
            let id = self.id();
            draft.levels.push(Level::Item(Item::new(id, marker, task)));
        }
        self.document.redraft(row..row + 1, &[draft]);
    }
}
