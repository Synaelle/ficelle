// SPDX-License-Identifier: AGPL-3.0-or-later

//! The note for screen readers: the rows as text they can read through, with
//! the caret and what is selected.

use std::cmp::Ordering;
use std::ops::Range;

use gpui::prelude::*;
use gpui::{Div, Role, SharedString, Stateful, Window, accesskit};
use unicode_segmentation::UnicodeSegmentation;

use crate::document::Place;
use crate::edit::Editing;
use crate::rich::{ATOM, Object, Rich};

/// Rows given on each side of the caret's: a long note whole would be copied
/// to the screen reader at every key.
const AROUND: usize = 60;

/// Bytes of one row given on each side of the caret, or from the end closest
/// to it: a block of code can be as long as a note.
const LONGEST: usize = 8000;

/// One row, or a part of one: a reader takes no more than 255 characters at
/// a time.
struct Run {
    text: String,
    lengths: Vec<u8>,
    /// How many bytes of the row each of them stands for.
    steps: Vec<usize>,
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
            let rich = &document.row(row).rich;
            let close = match row.cmp(&selection.head.row) {
                Ordering::Less => rich.len(),
                Ordering::Equal => selection.head.at,
                Ordering::Greater => 0,
            };
            push(&mut runs, row, rich, &around(rich.text(), close));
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
                .steps
                .iter()
                .take_while(|len| {
                    at += **len;
                    at <= place.at
                })
                .count();
            (index, count)
        };
        let (anchor, head) = (find(selection.anchor), find(selection.head));
        Some(Self { runs, anchor, head })
    }
}

/// What is said for the picture or the link at `at`: it is one sign to the
/// caret, whatever it is called.
fn name(rich: &Rich, at: usize) -> String {
    let Some((_, style)) = rich.stretches().find(|(range, _)| range.contains(&at)) else {
        return ATOM.to_string();
    };
    let mut name = match style.atom.as_deref() {
        Some(atom) => match &atom.object {
            Object::Image(image) if image.alt.is_empty() => image.url.clone(),
            Object::Image(image) => image.alt.clone(),
            _ => atom.said(),
        },
        None => ATOM.to_string(),
    };
    while name.len() > usize::from(u8::MAX) {
        name.pop();
    }
    name
}

/// The part of `text` that is given when the caret is close to `at`, whole
/// lines when it is not all of it.
fn around(text: &str, at: usize) -> Range<usize> {
    let from = text.floor_char_boundary(at.saturating_sub(LONGEST));
    let to = text.ceil_char_boundary(at + LONGEST);
    let start = if from == 0 {
        0
    } else {
        text[from..at].find('\n').map_or(from, |end| from + end + 1)
    };
    let end = if to == text.len() {
        to
    } else {
        text[at..to].rfind('\n').map_or(to, |end| at + end)
    };
    start..end
}

fn push(runs: &mut Vec<Run>, row: usize, rich: &Rich, part: &Range<usize>) {
    let text = format!("{}\n", &rich.text()[part.clone()]);
    let mut run = Run {
        text: String::new(),
        lengths: Vec::new(),
        steps: Vec::new(),
        words: Vec::new(),
        from: Place {
            row,
            at: part.start,
        },
    };
    let mut spaced = true;
    for (at, sign) in text.grapheme_indices(true) {
        let at = part.start + at;
        if run.lengths.len() == usize::from(u8::MAX) {
            let next = Run {
                text: String::new(),
                lengths: Vec::new(),
                steps: Vec::new(),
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
        let named = sign.starts_with(ATOM).then(|| name(rich, at));
        let said = named.as_deref().unwrap_or(sign);
        run.text.push_str(said);
        run.lengths
            .push(u8::try_from(said.len()).unwrap_or(u8::MAX));
        run.steps.push(sign.len());
    }
    runs.push(run);
}

/// Gives the note its role, and what it says while something listens.
pub(super) fn role(
    element: Stateful<Div>,
    name: SharedString,
    speech: Option<Speech>,
) -> Stateful<Div> {
    let element = element.role(Role::MultilineTextInput).aria_label(name);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_row_is_given_in_part() {
        assert_eq!(around("one\ntwo", 4), 0..7);
        let text = "\u{e9}t\u{e9} et hiver\n".repeat(4000);
        for at in [0, 30_000, text.len()] {
            let at = text.floor_char_boundary(at);
            let part = around(&text, at);
            assert!(part.start <= at && at <= part.end);
            assert!(part.len() <= 2 * LONGEST + 4);
            assert!(part.start == 0 || text[..part.start].ends_with('\n'));
        }
    }
}
