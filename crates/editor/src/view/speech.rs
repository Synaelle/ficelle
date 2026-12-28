// SPDX-License-Identifier: AGPL-3.0-or-later

//! The note for screen readers: the rows as text they can read through, with
//! the caret and what is selected.

use gpui::prelude::*;
use gpui::{Div, Role, Stateful, Window, accesskit};
use unicode_segmentation::UnicodeSegmentation;

use crate::document::Place;
use crate::edit::Editing;

/// Rows given on each side of the caret's: a long note whole would be copied
/// to the screen reader at every key.
const AROUND: usize = 60;

/// One row, or a part of one: a reader takes no more than 255 characters at
/// a time.
struct Run {
    text: String,
    lengths: Vec<u8>,
    words: Vec<u8>,
    /// The row, and the bytes of it before this part.
    from: Place,
}

/// What a screen reader is told.
pub(super) struct Speech {
    runs: Vec<Run>,
    anchor: (usize, usize),
    head: (usize, usize),
}

impl Speech {
    /// `None` while nothing is listening.
    pub fn of(editing: &Editing, window: &Window) -> Option<Self> {
        if !window.is_a11y_active() {
            return None;
        }
        let selection = editing.selection();
        let document = editing.document();
        let first = selection.head.row.saturating_sub(AROUND);
        let last = (selection.head.row + AROUND + 1).min(document.len());
        let mut runs = Vec::new();
        for row in first..last {
            let mut text = document.row(row).rich.text().to_owned();
            text.push('\n');
            push(&mut runs, row, &text);
        }
        let find = |place: Place| {
            let index = runs
                .partition_point(|run| run.from <= place)
                .saturating_sub(1);
            let run = &runs[index];
            if place < run.from {
                return (index, 0);
            }
            if place.row > run.from.row {
                return (index, run.lengths.len());
            }
            let mut at = run.from.at;
            let count = run
                .lengths
                .iter()
                .take_while(|len| {
                    at += usize::from(**len);
                    at <= place.at
                })
                .count();
            (index, count)
        };
        let (anchor, head) = (find(selection.anchor), find(selection.head));
        Some(Self { runs, anchor, head })
    }
}

fn push(runs: &mut Vec<Run>, row: usize, text: &str) {
    let mut run = Run {
        text: String::new(),
        lengths: Vec::new(),
        words: Vec::new(),
        from: Place { row, at: 0 },
    };
    let mut spaced = true;
    for (at, sign) in text.grapheme_indices(true) {
        if run.lengths.len() == usize::from(u8::MAX) {
            let next = Run {
                text: String::new(),
                lengths: Vec::new(),
                words: Vec::new(),
                from: Place { row, at },
            };
            runs.push(std::mem::replace(&mut run, next));
        }
        let space = sign.chars().all(char::is_whitespace);
        if spaced && !space {
            run.words
                .push(u8::try_from(run.lengths.len()).unwrap_or(u8::MAX));
        }
        spaced = space;
        run.text.push_str(sign);
        run.lengths
            .push(u8::try_from(sign.len()).unwrap_or(u8::MAX));
    }
    runs.push(run);
}

/// Gives the note its role, and what it says while something listens.
pub(super) fn role(element: Stateful<Div>, speech: Option<Speech>) -> Stateful<Div> {
    let element = element.role(Role::MultilineTextInput).aria_label("Note");
    let Some(speech) = speech else {
        return element;
    };
    element.a11y_synthetic_children(move |builder| {
        let ids: Vec<_> = (0..speech.runs.len())
            .map(|index| builder.synthetic_node_id(("row", index)))
            .collect();
        for (index, run) in speech.runs.into_iter().enumerate() {
            let mut node = accesskit::Node::new(Role::TextRun);
            node.set_value(run.text);
            node.set_character_lengths(run.lengths);
            node.set_word_starts(run.words);
            builder.push_child(ids[index], node);
        }
        let place = |(run, character_index): (usize, usize)| accesskit::TextPosition {
            node: ids[run],
            character_index,
        };
        builder
            .parent_node()
            .set_text_selection(accesskit::TextSelection {
                anchor: place(speech.anchor),
                focus: place(speech.head),
            });
    })
}
