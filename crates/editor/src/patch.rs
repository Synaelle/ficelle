// SPDX-License-Identifier: AGPL-3.0-or-later

//! A note's text changed on another device, as the few changes that make it
//! from the text shown here: the caret and the scroll stay on their words.

use std::collections::HashMap;
use std::ops::Range;

/// Pieces of text are lined up in a table of at most this many cells. Past it
/// the lines found once in both texts cut it into smaller ones, and what
/// differs in one line is one change.
const AT_ONCE: usize = 40_000;

/// The changes that turn `old` into `new`, from the last to the first, small
/// enough that a caret between two of them stays where it was.
#[must_use]
pub fn changes(old: &str, new: &str) -> Vec<(Range<usize>, String)> {
    if old == new {
        return Vec::new();
    }
    let was: Vec<&str> = old.split('\n').collect();
    let is: Vec<&str> = new.split('\n').collect();
    let mut pairs = Vec::new();
    line_up(&was, &is, (0, 0), &mut pairs);
    // where each line starts, and where one after the last would
    let starts: Vec<usize> = std::iter::once(0)
        .chain(was.iter().scan(0, |at, line| {
            *at += line.len() + 1;
            Some(*at)
        }))
        .collect();
    let mut out = Vec::new();
    let (mut from, mut from_new) = (0, 0);
    for (to, to_new) in pairs.into_iter().chain([(was.len(), is.len())]) {
        // lines that go with none are taken one for one, in order, and the
        // rest is put in or taken out
        let both = (to - from).min(to_new - from_new);
        for index in 0..both {
            let at = starts[from + index];
            in_line(was[from + index], is[from_new + index], at, &mut out);
        }
        let put = &is[from_new + both..to_new];
        if !put.is_empty() {
            out.push(put_in(put, from + both, &starts, was.len()));
        } else if from + both < to {
            let (start, end) = (starts[from + both], starts[to]);
            // the last line has no line break after it, but one before
            let last = usize::from(to == was.len());
            out.push((start - last..end - last, String::new()));
        }
        if to < was.len() {
            in_line(was[to], is[to_new], starts[to], &mut out);
        }
        (from, from_new) = (to + 1, to_new + 1);
    }
    out.reverse();
    out
}

/// Where `at` in the old text is in the new one. In text that was replaced
/// it goes to the end of what took its place.
#[must_use]
pub fn moved(at: usize, changes: &[(Range<usize>, String)]) -> usize {
    let mut at = at;
    for (range, with) in changes {
        if at < range.start || at == range.start && !range.is_empty() {
            continue;
        }
        at = if at == range.start {
            at + passed(at, with)
        } else {
            range.start + with.len() + at.saturating_sub(range.end)
        };
    }
    at
}

/// How much of `with`, put in right at the caret, goes before it: words of
/// its own line and lines above it do, lines under it do not.
fn passed(at: usize, with: &str) -> usize {
    if at > 0 && with.starts_with('\n') {
        0
    } else if with.ends_with('\n') {
        with.len()
    } else {
        with.find('\n').unwrap_or(with.len())
    }
}

/// Puts `lines` in before the old line `index`.
fn put_in(lines: &[&str], index: usize, starts: &[usize], count: usize) -> (Range<usize>, String) {
    let text = lines.join("\n");
    // the text says on which side of the caret it goes, see `passed`: an empty
    // line first would look as if it came under the line of the caret
    if index == count || index > 0 && text.starts_with('\n') || index > 0 && text.is_empty() {
        let at = starts[index] - 1;
        (at..at, format!("\n{text}"))
    } else {
        let at = starts[index];
        (at..at, format!("{text}\n"))
    }
}

/// The lines of `old` and `new` that go together, in order: the same line, or
/// one that is mostly the same. `at` is where both start in the whole texts.
fn line_up(old: &[&str], new: &[&str], at: (usize, usize), out: &mut Vec<(usize, usize)>) {
    let (head, tail) = ends(old, new);
    out.extend((0..head).map(|index| (at.0 + index, at.1 + index)));
    let was = &old[head..old.len() - tail];
    let is = &new[head..new.len() - tail];
    let at = (at.0 + head, at.1 + head);
    if was.len() * is.len() <= AT_ONCE {
        let pairs = best(was.len(), is.len(), |a, b| likeness(was[a], is[b]));
        out.extend(pairs.into_iter().map(|(a, b)| (at.0 + a, at.1 + b)));
    } else {
        let (mut from, mut from_new) = (0, 0);
        let found = landmarks(was, is);
        let last = (!found.is_empty()).then_some((was.len(), is.len()));
        for (to, to_new) in found.into_iter().chain(last) {
            let start = (at.0 + from, at.1 + from_new);
            line_up(&was[from..to], &is[from_new..to_new], start, out);
            if to < was.len() {
                out.push((at.0 + to, at.1 + to_new));
            }
            (from, from_new) = (to + 1, to_new + 1);
        }
    }
    let at = (at.0 + was.len(), at.1 + is.len());
    out.extend((0..tail).map(|index| (at.0 + index, at.1 + index)));
}

/// How many are the same at the start and at the end.
fn ends<T: PartialEq>(old: &[T], new: &[T]) -> (usize, usize) {
    let same = |(a, b): &(&T, &T)| a == b;
    let head = old.iter().zip(new).take_while(same).count();
    let rest = old[head..].iter().rev().zip(new[head..].iter().rev());
    (head, rest.take_while(same).count())
}

/// How much two lines are one another, 0 for two that do not go together.
/// The same start and end must make half of the shorter.
fn likeness(a: &str, b: &str) -> usize {
    if a == b {
        // empty lines are everywhere, they say little of what goes with what
        return if a.trim().is_empty() { 1 } else { 100 };
    }
    let (head, tail) = ends(a.as_bytes(), b.as_bytes());
    let same = head + tail;
    if a.is_empty() || b.is_empty() || same * 2 < a.len().min(b.len()) {
        0
    } else {
        1 + 98 * same / a.len().max(b.len())
    }
}

/// The pairs, in order, that are worth the most together. A pair worth 0 is
/// never made.
fn best(rows: usize, columns: usize, worth: impl Fn(usize, usize) -> usize) -> Vec<(usize, usize)> {
    let width = columns + 1;
    // what the pairs from each cell on are worth
    let mut sums = vec![0; (rows + 1) * width];
    for row in (0..rows).rev() {
        for column in (0..columns).rev() {
            let here = row * width + column;
            let without = sums[here + width].max(sums[here + 1]);
            let paired = match worth(row, column) {
                0 => 0,
                pair => pair + sums[here + width + 1],
            };
            sums[here] = without.max(paired);
        }
    }
    let mut out = Vec::new();
    let (mut row, mut column) = (0, 0);
    while row < rows && column < columns {
        let here = row * width + column;
        let pair = worth(row, column);
        if pair > 0 && sums[here] == pair + sums[here + width + 1] {
            out.push((row, column));
            row += 1;
            column += 1;
        } else if sums[here] == sums[here + width] {
            row += 1;
        } else {
            column += 1;
        }
    }
    out
}

/// The lines found once in both texts, the longest run of them that is in the
/// same order.
fn landmarks(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    // how many times each line is in both, and where
    let mut seen: HashMap<&str, [(usize, usize); 2]> = HashMap::new();
    for (side, lines) in [old, new].into_iter().enumerate() {
        for (index, line) in lines.iter().enumerate() {
            let place = &mut seen.entry(line).or_default()[side];
            *place = (place.0 + 1, index);
        }
    }
    let once: Vec<(usize, usize)> = old
        .iter()
        .filter_map(|line| match seen[line] {
            [(1, a), (1, b)] => Some((a, b)),
            _ => None,
        })
        .collect();
    // the last of the best run of each length, and what comes before each
    let mut lasts: Vec<usize> = Vec::new();
    let mut before = vec![None; once.len()];
    for (index, (_, b)) in once.iter().enumerate() {
        let length = lasts.partition_point(|last| once[*last].1 < *b);
        before[index] = length.checked_sub(1).map(|shorter| lasts[shorter]);
        if length == lasts.len() {
            lasts.push(index);
        } else {
            lasts[length] = index;
        }
    }
    let mut out: Vec<_> = std::iter::successors(lasts.last().copied(), |index| before[*index])
        .map(|index| once[index])
        .collect();
    out.reverse();
    out
}

/// What differs between two lines, word by word. `at` is where the old one
/// starts.
fn in_line(old: &str, new: &str, at: usize, out: &mut Vec<(Range<usize>, String)>) {
    if old == new {
        return;
    }
    let (was, is) = (words(old), words(new));
    let (head, tail) = ends(&was, &is);
    let mut at = at + was[..head].iter().map(|word| word.len()).sum::<usize>();
    let was = &was[head..was.len() - tail];
    let is = &is[head..is.len() - tail];
    let mut pairs = Vec::new();
    if was.len() * is.len() <= AT_ONCE {
        // a word says more than a space
        pairs = best(was.len(), is.len(), |a, b| match was[a] {
            word if word != is[b] => 0,
            word if word.starts_with(char::is_alphanumeric) => 1 + word.len(),
            _ => 1,
        });
    }
    let (mut from, mut from_new) = (0, 0);
    for (to, to_new) in pairs.into_iter().chain([(was.len(), is.len())]) {
        let gone = was[from..to].concat();
        differing(&gone, &is[from_new..to_new].concat(), at, out);
        at += gone.len() + was.get(to).map_or(0, |word| word.len());
        (from, from_new) = (to + 1, to_new + 1);
    }
}

/// The one change between two pieces of text, what they start and end with
/// alike left out.
fn differing(old: &str, new: &str, at: usize, out: &mut Vec<(Range<usize>, String)>) {
    let (mut head, mut tail) = ends(old.as_bytes(), new.as_bytes());
    while !old.is_char_boundary(head) || !new.is_char_boundary(head) {
        head -= 1;
    }
    while !old.is_char_boundary(old.len() - tail) || !new.is_char_boundary(new.len() - tail) {
        tail -= 1;
    }
    let range = at + head..at + old.len() - tail;
    let with = &new[head..new.len() - tail];
    if !range.is_empty() || !with.is_empty() {
        out.push((range, with.to_owned()));
    }
}

/// A line cut into its words and each sign between them.
fn words(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(sign) = line[from..].chars().next() {
        let word = line[from..]
            .find(|c: char| !c.is_alphanumeric())
            .unwrap_or(line.len() - from);
        let len = word.max(sign.len_utf8());
        out.push(&line[from..from + len]);
        from += len;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(old: &str, changes: &[(Range<usize>, String)]) -> String {
        let mut text = old.to_owned();
        for (range, with) in changes {
            text.replace_range(range.clone(), with);
        }
        text
    }

    /// `new` with `^` where the caret of `marked` has gone.
    fn after(marked: &str, new: &str) -> String {
        let caret = marked.find('^').unwrap();
        let old = marked.replacen('^', "", 1);
        let changes = changes(&old, new);
        let mut text = applied(&old, &changes);
        assert_eq!(text, new);
        text.insert(moved(caret, &changes), '^');
        text
    }

    #[test]
    fn a_line_added_above_keeps_the_caret_on_its_words() {
        assert_eq!(
            after(
                "# Plan\n\nfirst line\n\nsecond^ line",
                "# Plan\n\nadded elsewhere\n\nfirst line\n\nsecond line"
            ),
            "# Plan\n\nadded elsewhere\n\nfirst line\n\nsecond^ line"
        );
        assert_eq!(after("one\n^two", "one\n\n\ntwo"), "one\n\n\n^two");
        assert_eq!(after("^two", "one\ntwo"), "one\n^two");
    }

    #[test]
    fn a_line_added_under_leaves_the_caret_alone() {
        assert_eq!(after("two^", "two\n\nthree"), "two^\n\nthree");
        assert_eq!(after("two^", "two\n"), "two^\n");
        assert_eq!(after("two^\nend", "two\n\nend"), "two^\n\nend");
        assert_eq!(
            after("one\n\ntwo^", "one\n\ntwo and\n\nthree\n"),
            "one\n\ntwo and^\n\nthree\n"
        );
    }

    #[test]
    fn a_change_in_the_line_of_the_caret() {
        assert_eq!(
            after("one^ two three", "one two and a half three"),
            "one^ two and a half three"
        );
        assert_eq!(
            after("one two^ three", "one two and a half three"),
            "one two^ and a half three"
        );
        assert_eq!(
            after("hello wor^ld", "well, hello world!"),
            "well, hello wor^ld!"
        );
        assert_eq!(
            after("start abc^def", "start abcXYZdef"),
            "start abcXYZ^def"
        );
        assert_eq!(after("a wrong^ word", "a right word"), "a right^ word");
        assert_eq!(after("the ol^d one", "the new one"), "the new^ one");
        // a space just typed goes on being where the next word is typed
        assert_eq!(
            after("one\n\ntwo ^\n\nthree", "one\n\ntwo and \n\nthree"),
            "one\n\ntwo and ^\n\nthree"
        );
    }

    #[test]
    fn changes_above_and_under_the_caret_at_once() {
        assert_eq!(
            after(
                "alpha line\n\nbravo line tb0^\n\ncharlie line",
                "alpha line ta0 ta1\n\nbravo line tb0\n\ncharlie line tc0 tc1"
            ),
            "alpha line ta0 ta1\n\nbravo line tb0^\n\ncharlie line tc0 tc1"
        );
        assert_eq!(
            after(
                "alpha line ta0 ta1\n\nbravo line tb0 tb1^\n\ncharlie line tc0 tc1",
                "new first\n\nalpha\n\nBravo line tb0 tb1\n\ncharlie\n\n- a\n- b"
            ),
            "new first\n\nalpha\n\nBravo line tb0 tb1^\n\ncharlie\n\n- a\n- b"
        );
    }

    #[test]
    fn items_and_cells_around_the_caret() {
        assert_eq!(
            after("- one\n- two^\n- three", "- one!\n- two\n- three!\n- four"),
            "- one!\n- two^\n- three!\n- four"
        );
        assert_eq!(
            after(
                "| a | b |\n| --- | --- |\n| c^ | d |",
                "| a2 | b |\n| --- | --- |\n| c | d2 |\n| e | f |"
            ),
            "| a2 | b |\n| --- | --- |\n| c^ | d2 |\n| e | f |"
        );
    }

    #[test]
    fn a_line_taken_out_under_the_caret() {
        assert_eq!(
            after("one\n\ntw^o\n\nthree", "one\n\nthree"),
            "one\n\n^three"
        );
        assert_eq!(after("one\n\ntw^o", "one"), "one^");
    }

    #[test]
    fn any_text_becomes_any_other() {
        let texts = [
            "",
            "\n",
            "only",
            "# Plan\n\nfirst\n\nsecond",
            "first\n\n- a\n- b\n\nsecond\n\nthird\n",
            "> quote\n\n```js\ncodé\n```\n\nfirst",
            "- [ ] task\n- [x] done\n\n| a | b |\n| --- | --- |\n| c | d |\n\nsecond",
            "second\n\nfirst\r\n\r\nsecond\n\nfirst",
        ];
        for old in texts {
            assert!(changes(old, old).is_empty());
            for new in texts {
                assert_eq!(applied(old, &changes(old, new)), new, "{old:?}");
            }
        }
    }

    #[test]
    fn long_notes_are_cut_at_the_lines_found_once() {
        let line = |index: usize| format!("- item {index} of the list");
        let old: Vec<_> = (0..2000).map(line).collect();
        let mut new = old.clone();
        for index in (0..2000).step_by(7).rev() {
            new[index].push_str(" done");
            new.insert(index, "again".to_owned());
        }
        let (old, new) = (old.join("\n"), new.join("\n"));
        let changes = changes(&old, &new);
        assert_eq!(applied(&old, &changes), new);
        assert!(changes.iter().all(|(range, _)| range.is_empty()));
    }
}
