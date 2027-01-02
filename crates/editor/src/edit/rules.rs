// SPDX-License-Identifier: AGPL-3.0-or-later

//! What typing turns into something else: `# ` into a heading, `- ` into a
//! list, `**words**` into bold ones, `->` into an arrow, `:smile:` into its
//! emoji, `[words](address)` into a link.

use std::ops::Range;
use std::sync::Arc;

use super::{Act, Editing, Selection};
use crate::document::{Document, Place};
use crate::emoji::emoji;
use crate::parse::inline;
use crate::rich::{Mark, Rich, Style};
use crate::row::{Item, Kind, Level, Marker};

/// What the person wants typing to turn into something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Typing {
    /// What `->` becomes. `None` leaves every arrow as typed.
    pub arrow: Option<char>,
    /// Whether `:smile:` becomes its emoji.
    pub emoji: bool,
    /// Whether `- ` and `1. ` start a list. A checkbox always does.
    pub lists: bool,
}

impl Default for Typing {
    fn default() -> Self {
        Self {
            arrow: Some('➔'),
            emoji: true,
            lists: true,
        }
    }
}

/// Marks typed around words, the longer ones first.
const AROUND: [(&str, Mark); 6] = [
    ("**", Mark::Bold),
    ("__", Mark::Bold),
    ("~~", Mark::Strike),
    ("*", Mark::Italic),
    ("_", Mark::Italic),
    ("`", Mark::Code),
];

enum Start {
    Heading(u8),
    Item(Marker, Option<bool>),
    Quote,
    Footnote(Arc<str>),
}

/// What `typed` at the start of a row makes of it.
fn start(typed: &str, in_item: bool) -> Option<Start> {
    let sign = typed.strip_suffix(' ')?;
    let checkbox = match sign {
        "[ ]" | "[]" => Some(false),
        "[x]" | "[X]" => Some(true),
        _ => None,
    };
    if checkbox.is_some() {
        return Some(Start::Item(Marker::Bullet('-'), checkbox));
    }
    if in_item {
        return None;
    }
    let depth = sign.len();
    if (1..=6).contains(&depth) && sign.bytes().all(|b| b == b'#') {
        return Some(Start::Heading(u8::try_from(depth).unwrap_or(6)));
    }
    if let "-" | "*" | "+" = sign {
        return Some(Start::Item(Marker::Bullet(sign.chars().next()?), None));
    }
    if sign == ">" {
        return Some(Start::Quote);
    }
    if let Some(label) = sign.strip_prefix("[^").and_then(|s| s.strip_suffix("]:")) {
        let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
        return (!label.is_empty() && label.chars().all(word))
            .then(|| Start::Footnote(label.into()));
    }
    let end = sign
        .chars()
        .next_back()
        .filter(|end| matches!(end, '.' | ')'))?;
    let digits = &sign[..sign.len() - 1];
    if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(Start::Item(Marker::Number(digits.parse().ok()?, end), None))
}

/// What takes the place of `range`, words just typed.
struct Turn {
    range: Range<usize>,
    with: Rich,
}

/// Words between the marks just closed at `at`, without them.
fn marked(rich: &Rich, at: usize) -> Option<Turn> {
    let typed = &rich.text()[..at];
    AROUND.into_iter().find_map(|(sign, mark)| {
        let words = typed.strip_suffix(sign)?;
        let open = words.rfind(sign)?;
        let from = open + sign.len();
        let inside = &words[from..];
        let before = words[..open].chars().next_back();
        let with = rich.slice(from..words.len());
        if inside.is_empty() {
            return None;
        }
        if mark == Mark::Code {
            // it can start inside a word and with a space, and has no other mark
            let mut code = Style::default();
            code.set(mark, true);
            return (before != Some('`') && typed_out(&with)).then(|| Turn {
                range: open..at,
                with: Rich::new(inside, code),
            });
        }
        let whole = !inside.starts_with(char::is_whitespace)
            && !inside.ends_with(char::is_whitespace)
            && !inside.contains(&sign[..1])
            && before.is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '"' | '\'' | '«'));
        whole.then(|| Turn {
            range: open..at,
            with: with.restyled(0..with.len(), |style| style.set(mark, true)),
        })
    })
}

/// How many bytes at the end of `typed` are an arrow, and the one they
/// become. `chosen` is the one for `->`.
fn arrow(typed: &str, chosen: char) -> Option<(usize, char)> {
    // `<-` has already become `←` when the end of `<->` comes
    for (signs, arrow) in [("<=>", '⇔'), ("←>", '↔'), ("<->", '↔')] {
        if typed.ends_with(signs) {
            return Some((signs.len(), arrow));
        }
    }
    if typed.ends_with("<-") {
        return Some((2, '←'));
    }
    let line = typed.strip_suffix('>')?;
    let long = |sign: char| line.len() - line.trim_end_matches(sign).len();
    match (long('-'), long('=')) {
        (0, 0) => None,
        (1, _) => Some((2, chosen)),
        (_, 1) => Some((2, '⇒')),
        (0, count) => Some((count + 1, '⟹')),
        (count, _) => Some((count + 1, '⟶')),
    }
}

/// Where the Markdown of a formula, a link to a note, a footnote's mark or a
/// picture starts, when `typed` ends with its last sign. `next` comes after.
fn source(typed: &str, next: Option<char>) -> Option<usize> {
    let before = |at: usize| typed[..at].chars().next_back();
    if let Some(words) = typed.strip_suffix("]]") {
        return words.rfind("[[");
    }
    if let Some(words) = typed.strip_suffix(']') {
        let open = words.rfind("[^")?;
        // at the start of a line it may go on to be the footnote itself
        return before(open).filter(|c| *c != '[').map(|_| open);
    }
    if let Some(words) = typed.strip_suffix('$') {
        let open = words.rfind('$')?;
        let inside = &words[open + 1..];
        // `$5-$10` and `US$5 or A$7` are prices
        let price = inside.starts_with(|c: char| c.is_ascii_digit())
            && !inside.ends_with(|c: char| c.is_alphanumeric() || matches!(c, ')' | ']' | '}'));
        let opens = before(open).is_none_or(|c| !c.is_alphanumeric() && c != '$');
        let closes = next.is_none_or(|c| !c.is_ascii_digit());
        return (opens && closes && !price).then_some(open);
    }
    let (open, _) = link(typed)?;
    typed[..open].ends_with('!').then(|| open - 1)
}

/// Where the `[` and the `](` of a link are when `typed` ends with one.
fn link(typed: &str) -> Option<(usize, usize)> {
    let middle = typed.strip_suffix(')')?.rfind("](")?;
    let mut inner = 0;
    for (at, sign) in typed[..middle].char_indices().rev() {
        match sign {
            ']' => inner += 1,
            '[' if inner == 0 => return Some((at, middle)),
            '[' => inner -= 1,
            _ => {}
        }
    }
    None
}

/// Whether all of `rich` is words as typed: no code, no formula, no link but
/// an address that is one by itself.
fn typed_out(rich: &Rich) -> bool {
    !rich.text().contains('\u{fffc}')
        && rich.runs().iter().all(|(_, style)| {
            !style.code && !style.raw && style.link.as_ref().is_none_or(|link| link.bare)
        })
}

/// Markdown just closed at `at` as what it says, on the line from `start` on.
fn read(rich: &Rich, at: usize, start: usize) -> Option<Turn> {
    let typed = &rich.text()[start..at];
    let next = rich.text()[at..].chars().next();
    if let Some(open) = source(typed, next) {
        let written = rich.slice(start + open..at);
        let with = inline(written.text());
        let said = !with.is_empty()
            && with
                .runs()
                .iter()
                .all(|(_, style)| *style != Style::default());
        // a formula with words already made bold is not what was typed
        let even = !typed.ends_with('$')
            || written.runs().iter().all(|(_, style)| {
                [Mark::Bold, Mark::Italic, Mark::Strike]
                    .iter()
                    .all(|mark| style.has(*mark) == written.runs()[0].1.has(*mark))
            });
        return (said && even && typed_out(&written)).then_some(Turn {
            range: start + open..at,
            with,
        });
    }
    let (open, middle) = link(typed)?;
    let words = rich.slice(start + open + 1..start + middle);
    if words.text().trim().is_empty() || !typed_out(&rich.slice(start + middle..at)) {
        return None;
    }
    // only the address is read: the words may have styles of their own
    let whole = inline(&format!("[a{}", &typed[middle..]));
    let [(1, style)] = whole.runs() else {
        return None;
    };
    let link = style.link.clone().filter(|link| !link.url.is_empty())?;
    let plain = words.restyled(0..words.len(), |style| style.code = false);
    typed_out(&plain).then(|| Turn {
        range: start + open..at,
        with: words.restyled(0..words.len(), |style| style.link = Some(link.clone())),
    })
}

impl Editing {
    /// What an input method was working on is done: it may turn into
    /// something as what is typed does.
    pub fn composed(&mut self) {
        self.turn();
    }

    /// Looks at what was just typed, as a step of its own to undo.
    pub(super) fn turn(&mut self) {
        let Place { row, at } = self.selection.head;
        let here = self.document.row(row).clone();
        let style = here.rich.style_before(at);
        if !here.styled() || style.code || style.raw {
            return;
        }
        if here.kind == Kind::Paragraph && self.turn_row(row, at) {
            return;
        }
        let Some(turn) = marked(&here.rich, at).or_else(|| self.sign(&here.rich, at)) else {
            return;
        };
        // what comes next is as what was typed, not as what it became
        let next = Style {
            link: None,
            ..style
        };
        let version = self.version;
        self.act(Act::Other, |this| {
            let place = this.document.rewrite(row, turn.range, &turn.with);
            this.selection = Selection::caret(place);
        });
        self.pending = Some(next);
        self.turned = self.version != version;
    }

    /// What the start of a row makes of it. False when nothing.
    fn turn_row(&mut self, row: usize, at: usize) -> bool {
        let here = self.document.row(row).clone();
        let typed = here.rich.slice(0..at);
        let plain = typed
            .runs()
            .iter()
            .all(|(_, style)| *style == Style::default());
        // right under words these would make a heading of them
        let under = row.checked_sub(1).map(|above| self.document.row(above));
        let under =
            under.is_some_and(|above| above.kind == Kind::Paragraph && !above.rich.is_empty());
        let line = typed.text() == "---" && here.rich.len() == at && here.item().is_none();
        if plain && under && line {
            self.act(Act::Other, |this| {
                let mut draft = this.document.draft(row);
                draft.kind = Kind::Divider;
                draft.lines = vec!["***".to_owned()];
                draft.rich = Rich::default();
                this.document.redraft(row..row + 1, &[draft]);
                this.selection = Selection::caret(Place { row, at: 0 });
            });
            self.turned = true;
            return true;
        }
        let Some(start) = start(typed.text(), here.item().is_some()).filter(|_| plain) else {
            return false;
        };
        if !self.typing.lists && matches!(start, Start::Item(_, None)) {
            return false;
        }
        // a footnote's text stands at the edge of the note, in nothing else
        if matches!(start, Start::Footnote(_)) && !here.levels.is_empty() {
            return false;
        }
        self.act(Act::Other, |this| {
            this.document.rewrite(row, 0..at, &Rich::default());
            match start {
                Start::Heading(depth) => {
                    let mut draft = this.document.draft(row);
                    draft.kind = Kind::Heading(depth);
                    let words = this.document.row(row).rich.clone();
                    draft.lines = Document::words_of(&words, draft.kind);
                    this.document.redraft(row..row + 1, &[draft]);
                }
                Start::Item(marker, task) => this.make_item(row, marker, task),
                Start::Quote => {
                    let mut draft = this.document.draft(row);
                    draft.levels.push(Level::Quote);
                    this.document.redraft(row..row + 1, &[draft]);
                }
                Start::Footnote(label) => {
                    let mut item = Item::new(this.id(), Marker::Note, None);
                    item.label = Some(label);
                    let mut draft = this.document.draft(row);
                    draft.levels.push(Level::Item(item));
                    this.document.redraft(row..row + 1, &[draft]);
                }
            }
            this.selection = Selection::caret(Place { row, at: 0 });
        });
        self.turned = true;
        true
    }

    /// Signs that stand for another one or for something of the note, never
    /// in code that is still being typed.
    fn sign(&self, rich: &Rich, at: usize) -> Option<Turn> {
        let text = rich.text();
        let line = text[..at].rfind('\n').map_or(0, |found| found + 1);
        let in_code = |from: usize| {
            let before = rich.slice(line..from);
            let ticks = before
                .stretches()
                .filter(|(_, style)| !style.code && !style.raw)
                .map(|(range, _)| before.text()[range].matches('`').count());
            ticks.sum::<usize>() % 2 == 1
        };
        let one = |from: usize, sign: &str| {
            typed_out(&rich.slice(from..at)).then(|| Turn {
                range: from..at,
                with: Rich::new(sign, rich.style_before(at)),
            })
        };
        let typed = &text[line..at];
        let arrow = self.typing.arrow.and_then(|chosen| arrow(typed, chosen));
        let turn = if let Some((len, arrow)) = arrow {
            one(at - len, arrow.encode_utf8(&mut [0; 4]))
        } else if let Some(name) = typed.strip_suffix(':').filter(|_| self.typing.emoji) {
            let open = name.rfind(':')?;
            one(line + open, emoji(&name[open + 1..])?)
        } else {
            read(rich, at, line)
        };
        turn.filter(|turn| !in_code(turn.range.start))
    }
}

/// `typed` as a link's address, with `https://` in front when it is a bare
/// domain, which would otherwise be a path inside the notes. Anything with a
/// scheme, a path, an anchor or a mail address stays as it is.
pub(super) fn address(typed: &str) -> String {
    let url = typed.trim();
    let scheme = url.split_once(':').is_some_and(|(name, rest)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic())
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
            && !rest.starts_with(|c: char| c.is_ascii_digit())
    });
    if scheme || url.starts_with(['/', '#', '.', '?']) || url.is_empty() {
        return url.to_owned();
    }
    if url.contains('@') && !url.contains('/') {
        return format!("mailto:{url}");
    }
    let host = url.split(['/', '?', '#', ':']).next().unwrap_or_default();
    let parts: Vec<_> = host.split('.').collect();
    let domain = parts.len() > 1
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        });
    if domain {
        format!("https://{url}")
    } else {
        url.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is in the note after `text` is typed in `editing`.
    fn typed(editing: &mut Editing, text: &str) -> String {
        for sign in text.chars() {
            editing.insert(sign.encode_utf8(&mut [0; 4]));
        }
        editing.document().source().to_owned()
    }

    fn note(text: &str) -> String {
        typed(&mut Editing::new(""), text)
    }

    #[test]
    fn arrows() {
        assert_eq!(note("a-> b <- c <-> d => e <=> f"), "a➔ b ← c ↔ d ⇒ e ⇔ f");
        assert_eq!(note("a --> b ----> c ==> d ===> e"), "a ⟶ b ⟶ c ⟹ d ⟹ e");
        assert_eq!(note("a <-- b <--> c <==> d"), "a ←- b ←➔ c <⟹ d");
        assert_eq!(note("a > b >= c - d = e"), "a > b >= c - d = e");
        assert_eq!(note("# One -> **two ->** end"), "# One ➔ **two ➔** end");
    }

    #[test]
    fn arrows_and_emoji_can_be_off_or_another() {
        let mut editing = Editing::new("");
        editing.typing = Typing {
            arrow: Some('→'),
            emoji: false,
            ..Typing::default()
        };
        typed(&mut editing, "a -> :tada:");
        editing.typing.arrow = None;
        typed(&mut editing, " -> <- =>");
        let row = editing.document().row(0);
        assert_eq!(row.rich.text(), "a → :tada: -> <- =>");
    }

    #[test]
    fn lists_can_be_left_as_typed() {
        let mut editing = Editing::new("");
        editing.typing.lists = false;
        typed(&mut editing, "- one");
        assert!(editing.document().row(0).levels.is_empty());
        assert_eq!(editing.document().row(0).rich.text(), "- one");
        editing.enter();
        typed(&mut editing, "1. two");
        assert_eq!(editing.document().row(1).rich.text(), "1. two");
        editing.enter();
        typed(&mut editing, "[ ] three");
        assert_eq!(editing.task(2), Some(false));
    }

    #[test]
    fn emoji_names() {
        assert_eq!(note("a:smile:b :+1:"), "a😄b 👍");
        assert_eq!(
            note(":SMILE: :nothing: 10:30:45"),
            ":SMILE: :nothing: 10:30:45"
        );
    }

    #[test]
    fn a_footnote_at_the_start_of_a_line() {
        let mut editing = Editing::new("");
        assert_eq!(typed(&mut editing, "[^1]: text"), "[^1]: text");
        let row = editing.document().row(0);
        assert_eq!(row.rich.text(), "text");
        assert!(
            matches!(&row.levels[..], [Level::Item(item)] if item.label.as_deref() == Some("1"))
        );
        assert_eq!(note("[^my note]: text"), "\\[^my note\\]: text");
        assert_eq!(note("> [^1]: text"), "> [^1\\]: text");
    }

    #[test]
    fn nothing_turns_in_code() {
        assert_eq!(note("`a -> :smile:` ->"), "`a -> :smile:` ➔");
        assert_eq!(note("`[a](b.md) x"), "\\`\\[a\\](b.md) x");
        let mut editing = Editing::new("```\na\n```");
        editing.select(Place { row: 0, at: 5 }, Place { row: 0, at: 5 });
        assert!(!typed(&mut editing, "->").contains('➔'));
    }

    #[test]
    fn backspace_gives_back_the_signs() {
        for (text, back) in [
            ("a ->", "a ->"),
            ("a <->", "a ←>"),
            ("a :smile:", "a :smile:"),
            ("a [b](c.md)", "a [b](c.md)"),
            ("a $x$", "a $x$"),
        ] {
            let mut editing = Editing::new("");
            typed(&mut editing, text);
            editing.backspace(false);
            assert_eq!(editing.document().row(0).rich.text(), back);
            assert!(typed_out(&editing.document().row(0).rich));
        }
    }

    #[test]
    fn code_starts_inside_a_word() {
        assert_eq!(note("an`x`b"), "an`x`b");
        assert_eq!(note("`an **x** b` c"), "`an x b` c");
        let mut editing = Editing::new("");
        typed(&mut editing, "a**b** 2*3*4");
        assert_eq!(editing.document().row(0).rich, Rich::plain("a**b** 2*3*4"));
    }

    #[test]
    fn links() {
        assert_eq!(note("see [this](a.md) now"), "see [this](a.md) now");
        assert_eq!(
            note("[in **two** words](https://a.b/c_(d)) end"),
            "[in **two** words](https://a.b/c_(d)) end"
        );
        assert_eq!(note("a [b] (c) [d]()"), "a \\[b\\] (c) \\[d\\]()");
        let mut editing = Editing::new("");
        typed(&mut editing, "[a [b] c](d.md \"title\")");
        let link = editing.link().unwrap().0;
        assert_eq!((&*link.url, &*link.title), ("d.md", "title"));
        assert_eq!(editing.document().row(0).rich.text(), "a [b] c");
    }

    #[test]
    fn formulas_and_pictures() {
        assert_eq!(
            note("so $x^2$, ![a](b.png) end"),
            "so $x^2$, ![a](b.png) end"
        );
        let turned = |text: &str| {
            let mut editing = Editing::new("");
            typed(&mut editing, text);
            editing.turned
        };
        assert!(turned("$x$") && turned("($2x + 3$") && turned("![a](b.png)"));
        for price in ["$5 and $", "$5-$", "US$5 A$", "$$x$", "$ x$", "$x $"] {
            assert!(!turned(price), "{price}");
        }
    }

    #[test]
    fn links_to_notes_and_footnotes() {
        assert_eq!(
            note("**see [[One#Two|three]] and** this[^1] end"),
            "**see [[One#Two|three]] and** this[^1] end"
        );
        // at the start of a line it may go on to be the footnote itself
        for text in ["[^1]", "a [[]]", "a [^my note]", "[[^1]", "[a]"] {
            let mut editing = Editing::new("");
            typed(&mut editing, text);
            assert_eq!(editing.document().row(0).rich, Rich::plain(text));
        }
    }
}
