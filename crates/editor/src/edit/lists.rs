// SPDX-License-Identifier: AGPL-3.0-or-later

//! Lists, checklists, quotes and headings.

use super::{Act, Editing, Selection};
use crate::document::Place;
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
        // what is under a list is not in the text of a footnote for it
        let note =
            |level: &Level| matches!(level, Level::Item(item) if item.marker == Marker::Note);
        if let Some(Level::Item(new)) = to.get(depth).filter(|new| note(new) == note(level)) {
            levels.push(Level::Item(Item {
                first: false,
                ..new.clone()
            }));
        }
    }
    draft.levels = levels;
}

/// Makes rows of one item the same item again, after some were changed: the
/// first of them says what it is.
fn agree(drafts: &mut [Draft]) {
    for index in 1..drafts.len() {
        let (above, below) = drafts.split_at_mut(index);
        for (own, last) in below[0].levels.iter_mut().zip(&above[index - 1].levels) {
            if let (Level::Item(own), Level::Item(last)) = (own, last)
                && own.id == last.id
            {
                *own = Item {
                    first: false,
                    ..last.clone()
                };
            }
        }
    }
}

/// Takes a row out of the items it is right in, not of those around a quote or
/// a section it is in.
pub(super) fn unlist(levels: &mut Vec<Level>) {
    while matches!(levels.last(), Some(Level::Item(_))) {
        levels.pop();
    }
}

pub(super) fn later(levels: &mut [Level]) {
    for level in levels {
        if let Level::Item(item) = level {
            item.first = false;
        }
    }
}

impl Editing {
    pub(super) fn id(&mut self) -> usize {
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

    /// The first row of the item `row` is right in, or `row` itself.
    fn item_start(&self, row: usize) -> usize {
        let levels = &self.document.row(row).levels;
        match levels.last() {
            Some(Level::Item(item)) if !item.first => self.inside(row, levels.len() - 1).start,
            _ => row,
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
                _ => None,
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
        if let Some(depth) = self.document.row(row).levels.len().checked_sub(1) {
            self.lift_from(row, depth);
        }
    }

    /// Takes a row out of the innermost item it is in, with the quote around
    /// it there.
    fn lift_item(&mut self, row: usize) {
        let mut levels = self.document.row(row).levels.iter();
        let item =
            |level: &Level| matches!(level, Level::Item(item) if item.marker != Marker::Note);
        if let Some(depth) = levels.rposition(item) {
            self.lift_from(row, depth);
        }
    }

    /// Takes a row out of what it is in at `depth`.
    fn lift_from(&mut self, row: usize, depth: usize) {
        let mut draft = self.document.draft(row);
        let gone = draft.levels.clone();
        let deeper = draft.levels.split_off(depth + 1);
        let Some(inner) = draft.levels.pop() else {
            return;
        };
        let outer = matches!(
            (&inner, draft.levels.last()),
            (Level::Item(_), Some(Level::Item(item))) if item.marker != Marker::Note
        );
        if outer {
            let task = match &inner {
                Level::Item(item) => item.task,
                _ => None,
            };
            self.next_item(&mut draft.levels);
            if let Some(Level::Item(item)) = draft.levels.last_mut() {
                item.task = item.task.map(|_| task == Some(true));
            }
        }
        let to = draft.levels.clone();
        draft.levels.extend(deeper);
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
        let together = draft.levels[..depth]
            .iter()
            .zip(&above.levels)
            .all(|(a, b)| a.same(b));
        let note = [&own, &before]
            .iter()
            .any(|item| item.marker == Marker::Note);
        if !own.first || before.id == own.id || !together || note {
            return end;
        }
        // it goes on the list that one may already hold
        let marker = match above.levels.get(depth + 1) {
            Some(Level::Item(last)) if last.marker != Marker::Note => match last.marker {
                Marker::Number(number, sign) => Marker::Number(number + 1, sign),
                other => other,
            },
            _ => match own.marker {
                Marker::Number(_, sign) => Marker::Number(1, sign),
                other => other,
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
                    this.lift_item(row);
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
                    _ => None,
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
            let Some(Level::Item(item)) = self.document.row(row).levels.last() else {
                return None;
            };
            if item.marker == Marker::Note {
                return None;
            }
            let list = match (item.task, item.marker) {
                (Some(_), _) => List::Tasks,
                (None, Marker::Bullet(_) | Marker::Note) => List::Bullets,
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
        if self.document.raw() {
            return;
        }
        let off = self.list() == Some(list);
        let range = self.selection.range();
        let selection = self.selection;
        self.act(Act::Other, |this| {
            if off {
                // from the last one up, so that no row is moved before its turn
                for row in (range.start.row..=range.end.row).rev() {
                    let levels = this.document.row(row).levels.len();
                    for depth in (0..levels).rev() {
                        let levels = &this.document.row(row).levels;
                        let Some(Level::Item(item)) = levels.get(depth) else {
                            break;
                        };
                        // the item it goes on, when it is not its first line
                        let first = if item.first {
                            row
                        } else {
                            this.inside(row, depth).start
                        };
                        this.lift_from(first, depth);
                    }
                }
            } else {
                let many = range.start.row != range.end.row;
                let mut number = 0;
                // an item is another from its first line on
                let top = this.item_start(range.start.row);
                let drafts = (top..=range.end.row)
                    // empty lines between paragraphs do not become items
                    .filter(|row| !many || !this.document.draft(*row).blank())
                    .collect::<Vec<_>>();
                let mut made = Vec::new();
                for row in drafts {
                    number += 1;
                    let own = row == top || row >= range.start.row;
                    if own && this.document.row(row).kind.text() {
                        made.push(this.listed(row, list, number));
                    } else {
                        made.push(this.document.draft(row));
                    }
                }
                let count = made.len();
                if count == 0 {
                    return;
                }
                agree(&mut made);
                let gone = this.document.draft(range.end.row).levels;
                this.replace(top..range.end.row + 1, made, &gone);
                this.number(top);
                this.selection = selection;
                if count <= range.end.row - top {
                    let end = this.nearest(Place {
                        row: top + count - 1,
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
        if let Some(Level::Item(item)) = draft.levels.last_mut()
            && item.marker != Marker::Note
        {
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
            if draft.lines == ["&nbsp;"] {
                draft.hold_open();
            }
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
        let row = self.item_start(row);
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
        if self.document.raw() {
            return;
        }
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
                if !here.kind.text() || here.rich.is_empty() && range.start.row != range.end.row {
                    continue;
                }
                let mut draft = this.document.draft(row);
                draft.kind = if off { Kind::Paragraph } else { kind };
                // it is not one of a list any more
                if !off {
                    unlist(&mut draft.levels);
                }
                draft.say(&here.rich);
                let gone = this.document.draft(row).levels;
                this.replace(row..row + 1, vec![draft], &gone);
            }
            this.selection = selection;
        });
    }

    /// Puts what is selected in a quote, or takes it out. In a callout or a
    /// section the quote is inside it. In a table there can be none.
    pub fn toggle_quote(&mut self) {
        let range = self.selection.range();
        let rows = range.start.row..range.end.row + 1;
        let table = self.document.table(rows.start);
        if table.is_some_and(|table| table.contains(&range.end.row)) {
            return;
        }
        // the callouts and the sections that all of it is in
        let mut around = self.document.draft(rows.start).levels;
        for row in rows.clone() {
            let draft = self.document.draft(row);
            let own = matches!(draft.kind, Kind::Title | Kind::Summary);
            let levels = &draft.levels[..draft.levels.len() - usize::from(own)];
            let same = around
                .iter()
                .zip(levels)
                .take_while(|(a, b)| a.same(b))
                .count();
            around.truncate(same);
        }
        let depth = around
            .iter()
            .rposition(super::blocks::holds)
            .map_or(0, |at| at + 1);
        let quote = |row: usize| {
            let levels = &self.document.row(row).levels;
            let found = levels
                .iter()
                .skip(depth)
                .position(|level| *level == Level::Quote);
            found.map(|at| at + depth)
        };
        let off = rows.clone().all(|row| quote(row).is_some());
        // an item, a table or a callout goes with all that is in it
        let mut whole = rows.clone();
        for row in [rows.start, rows.end - 1] {
            let from = quote(row).filter(|_| off).map_or(depth, |at| at + 1);
            let mut levels = self.document.row(row).levels.iter().skip(from);
            let part = levels
                .position(|level| *level != Level::Quote)
                .map(|at| self.inside(row, at + from));
            for part in part.into_iter().chain(self.document.table(row)) {
                whole = whole.start.min(part.start)..whole.end.max(part.end);
            }
        }
        let drafts: Vec<_> = whole
            .clone()
            .map(|row| {
                let mut draft = self.document.draft(row);
                match quote(row) {
                    Some(at) if off => drop(draft.levels.remove(at)),
                    _ if off => {}
                    _ => draft.levels.insert(depth, Level::Quote),
                }
                draft
            })
            .collect();
        let selection = self.selection;
        self.act(Act::Other, |this| {
            this.document.redraft(whole, &drafts);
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
