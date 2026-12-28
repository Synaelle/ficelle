// SPDX-License-Identifier: AGPL-3.0-or-later

//! The note changed by another device while it is open: the caret stays where
//! it was in the words, and undo takes back only what was done here.

use std::ops::Range;

use super::{Editing, Past, Selection};
use crate::document::Place;
use crate::patch;

impl Editing {
    /// Takes in the note as another device left it.
    pub fn take_in(&mut self, source: &str) {
        let changes = patch::changes(self.document.source(), source);
        if changes.is_empty() {
            return;
        }
        self.document.set_open_line(None);
        let offset = |place: Place| self.document.offset_of(place);
        let anchor = patch::moved(offset(self.selection.anchor), &changes);
        let head = patch::moved(offset(self.selection.head), &changes);
        rebase(&mut self.undo, &changes, true);
        rebase(&mut self.redo, &changes, false);
        self.document.hold(|document| {
            for (range, with) in &changes {
                document.splice(range.clone(), with);
            }
        });
        self.document.changes.clear();
        self.version += 1;
        self.turned = false;
        self.selection = Selection {
            anchor: self.nearest(self.document.place_of(anchor)),
            head: self.nearest(self.document.place_of(head)),
        };
    }
}

/// Moves the steps of a history to where their words now are. One whose
/// words were changed too can not be taken back any more, nor any before it.
/// `back`: the steps are to undo, the next one last, else to do again.
fn rebase(history: &mut Vec<Past>, changes: &[(Range<usize>, String)], back: bool) {
    let mut changes = changes.to_vec();
    let lost = history
        .iter_mut()
        .rposition(|past| !moves(past, &mut changes, back));
    if let Some(lost) = lost {
        history.drain(..=lost);
    }
}

/// Moves one step of a history, and `changes` to how the note was before it.
/// False when both change the same words.
fn moves(past: &mut Past, changes: &mut [(Range<usize>, String)], back: bool) -> bool {
    let steps = past.changes.len();
    for index in 0..steps {
        let index = if back { steps - 1 - index } else { index };
        let change = &mut past.changes[index];
        let (here, there) = if back {
            (change.added.len(), change.removed.len())
        } else {
            (change.removed.len(), change.added.len())
        };
        let own = change.at..change.at + here;
        for (range, with) in &mut *changes {
            if range.end <= own.start {
                change.at = change.at + with.len() - range.len();
            } else if range.start >= own.end {
                *range = range.start + there - here..range.end + there - here;
            } else {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(source: &str, at: Place, text: &str) -> Editing {
        let mut editing = Editing::new(source);
        editing.select(at, at);
        for sign in text.chars() {
            editing.insert(&sign.to_string());
        }
        editing
    }

    #[test]
    fn undo_leaves_what_came_from_elsewhere() {
        let mut editing = typed("one\n\ntwo", Place { row: 1, at: 3 }, "more");
        editing.take_in("zero\n\none!\n\ntwomore\n\nlast");
        assert_eq!(editing.selection().head, Place { row: 2, at: 7 });
        assert!(editing.undo());
        assert_eq!(editing.document().source(), "zero\n\none!\n\ntwo\n\nlast");
        assert!(editing.redo());
        assert_eq!(
            editing.document().source(),
            "zero\n\none!\n\ntwomore\n\nlast"
        );
    }

    #[test]
    fn what_was_changed_there_too_is_not_undone() {
        let mut editing = typed("one", Place { row: 0, at: 3 }, "more");
        editing.take_in("one mire");
        assert!(!editing.undo());
        assert_eq!(editing.document().source(), "one mire");
    }
}
