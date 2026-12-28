// SPDX-License-Identifier: AGPL-3.0-or-later

//! A table's lines cut into cells.

use std::ops::Range;

use crate::row::Align;

/// What is not a part of a cell's words. A space that does not break is.
const BLANK: [char; 3] = [' ', '\t', '\r'];

/// The cells of a line of a table, the spaces around each left out. A cell
/// with nothing in it is a place its words can go.
pub(super) fn cells(line: &str) -> Vec<Range<usize>> {
    let mut bars = Vec::new();
    let mut at = 0;
    while let Some(next) = line[at..].find(['\\', '`', '|']) {
        at += next;
        let rest = &line[at..];
        at += match rest.as_bytes()[0] {
            b'\\' => 1 + rest[1..].chars().next().map_or(0, char::len_utf8),
            b'`' => {
                // a bar in code is the code's
                let fence = rest.len() - rest.trim_start_matches('`').len();
                super::words::code_end(&rest[fence..], fence).map_or(fence, |end| fence + end)
            }
            _ => {
                bars.push(at);
                1
            }
        };
    }
    let trimmed = line.trim_matches(BLANK);
    let first = line.len() - line.trim_start_matches(BLANK).len();
    let mut starts = vec![first];
    starts.extend(bars.iter().map(|bar| bar + 1));
    let mut ends = bars;
    ends.push(line.trim_end_matches(BLANK).len().max(first));
    let mut cells: Vec<_> = starts
        .into_iter()
        .zip(ends)
        .map(|(start, end)| {
            let text = &line[start..end.max(start)];
            let words = text.trim_matches(BLANK);
            if words.is_empty() {
                let at = start + usize::from(!text.is_empty());
                at..at
            } else {
                let from = start + text.len() - text.trim_start_matches(BLANK).len();
                from..from + words.len()
            }
        })
        .collect();
    // the bars at both ends are the table's edges
    if trimmed.starts_with('|') {
        cells.remove(0);
    }
    if trimmed.len() > 1 && trimmed.ends_with('|') && !trimmed.ends_with("\\|") {
        cells.pop();
    }
    cells
}

/// How the columns stand, from the line under the header.
pub(super) fn columns(line: &str) -> Vec<Align> {
    cells(line)
        .into_iter()
        .map(|cell| {
            let marks = &line[cell];
            match (marks.starts_with(':'), marks.ends_with(':')) {
                (true, true) => Align::Center,
                (true, false) => Align::Left,
                (false, true) => Align::Right,
                (false, false) => Align::None,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_cut_at_its_bars() {
        let words = |line: &'static str| -> Vec<&str> {
            cells(line).into_iter().map(|cell| &line[cell]).collect()
        };
        assert_eq!(words("| a | b |"), ["a", "b"]);
        assert_eq!(words("a | b"), ["a", "b"]);
        assert_eq!(words(r"| a \| b | `c | d` |"), [r"a \| b", "`c | d`"]);
        assert_eq!(words("|  || |"), ["", "", ""]);
        assert_eq!(cells("| |").first(), Some(&(2..2)));
    }
}
