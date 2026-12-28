// SPDX-License-Identifier: AGPL-3.0-or-later

//! Styled words as Markdown. Markdown takes a mark only where it stands
//! against a word in the right way, so marks are first moved to where they
//! are read, and the ones that still would not be are left out.

use std::cmp::Reverse;
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;

pub(super) const BOLD: u8 = 1;
pub(super) const ITALIC: u8 = 1 << 1;
pub(super) const STRIKE: u8 = 1 << 2;
pub(super) const UNDERLINE: u8 = 1 << 3;
pub(super) const CODE: u8 = 1 << 4;
/// Typed out in a fixed width, with its spaces: code when it has many lines.
pub(super) const VERBATIM: u8 = 1 << 5;

/// How words look.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Style {
    /// The marks on them, `BOLD` and the others added up.
    pub marks: u8,
    /// Where they lead.
    pub link: Option<Rc<str>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Say {
    Words(String),
    /// Markdown already, a picture say.
    Written(String),
    /// A line break.
    Break,
}

/// A piece of a paragraph.
#[derive(Debug, Clone)]
pub(super) struct Span {
    pub say: Say,
    pub style: Style,
}

impl Span {
    pub fn words(text: &str) -> Self {
        Self {
            say: Say::Words(text.to_owned()),
            style: Style::default(),
        }
    }

    pub fn has(&self, mark: u8) -> bool {
        self.style.marks & mark != 0
    }

    /// Its words, when it is some.
    pub fn text(&self) -> Option<&str> {
        match &self.say {
            Say::Words(text) => Some(text),
            _ => None,
        }
    }

    /// Whether nobody would see it.
    pub fn blank(&self) -> bool {
        match &self.say {
            Say::Words(text) => text.trim().is_empty(),
            Say::Written(_) => false,
            Say::Break => true,
        }
    }
}

/// Where words are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    Paragraph,
    Heading,
    Cell,
}

/// `spans` as Markdown.
pub(super) fn written(spans: &[Span], place: Place) -> String {
    let maths = maths(spans);
    let mut lines = Vec::new();
    for line in spans.split(|span| span.say == Say::Break) {
        let out = match line {
            // most of a page has no marks at all
            [
                Span {
                    say: Say::Words(text),
                    style,
                },
            ] if *style == Style::default() => {
                let around = Around {
                    maths,
                    ..Around::default()
                };
                escaped(text, around)
            }
            _ => put(&settled(tokens(&tidy(line.to_vec()), maths))),
        };
        let kept = out.trim_matches([' ', '\t']);
        if kept.is_empty() {
            continue;
        }
        lines.push(if place == Place::Paragraph {
            guarded(kept)
        } else {
            kept.to_owned()
        });
    }
    match place {
        // two spaces keep the line break in every Markdown app
        Place::Paragraph => lines.join("  \n"),
        Place::Cell => lines.join("<br>"),
        Place::Heading => {
            let mut out = lines.join(" ");
            // the ones at its end would close it
            let words = out.trim_end_matches('#');
            if words.len() < out.len() && (words.is_empty() || words.ends_with([' ', '\t'])) {
                out.insert(out.len() - 1, '\\');
            }
            out
        }
    }
}

/// Whether two dollars in `spans` could be read as maths: no space after the
/// first nor before the second. Between spans a mark can stand against them.
fn maths(spans: &[Span]) -> bool {
    let texts = spans.iter().filter_map(|span| match &span.say {
        Say::Words(text) | Say::Written(text) => Some(text.as_str()),
        Say::Break => None,
    });
    if spans.len() > 1 {
        return texts.flat_map(|text| text.matches('$')).nth(1).is_some();
    }
    let mut open = false;
    let mut last = ' ';
    for sign in texts.flat_map(str::chars) {
        if sign == '$' && (last == '$' || open && !last.is_ascii_whitespace()) {
            return true;
        }
        open |= last == '$' && !sign.is_ascii_whitespace();
        last = sign;
    }
    false
}

/// Whether Markdown takes `c` for punctuation when it looks at a mark beside
/// it: the signs of this kind that text has, not all there are.
fn punctuation(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(c, '¡' | '§' | '«' | '¶' | '·' | '»' | '¿')
        || matches!(c, '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205e}')
        || matches!(c, '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}')
}

/// A sign Markdown may take for a letter when it looks at a mark beside it.
fn letter(sign: Option<char>) -> bool {
    sign.is_some_and(|c| !c.is_whitespace() && !punctuation(c))
}

/// Whether a mark between `before` and `after` can open and can close,
/// `None` when it depends on a sign not known to be a letter or not.
fn stands(before: Option<char>, after: Option<char>) -> Option<(bool, bool)> {
    let space = |c: Option<char>| c.is_none_or(char::is_whitespace);
    let with = |all: bool| {
        let sign =
            |c: Option<char>| c.is_some_and(|c| punctuation(c) || all && !c.is_alphanumeric());
        let side = |inner, outer| !space(inner) && (!sign(inner) || space(outer) || sign(outer));
        (side(after, before), side(before, after))
    };
    Some(with(true)).filter(|stands| *stands == with(false))
}

/// How many bytes at the start of a mark cannot be in it: spaces, and signs
/// that would touch both the mark and a letter before it.
fn outside(signs: impl Iterator<Item = char>, before: Option<char>, strict: bool) -> usize {
    let mut len = 0;
    let mut before = before;
    let mut moved = false;
    for sign in signs {
        if !sign.is_whitespace() {
            moved |= strict && letter(before);
            if sign.is_alphanumeric() || !moved {
                break;
            }
        }
        before = Some(sign);
        len += sign.len_utf8();
    }
    len
}

fn edge(span: Option<&Span>, last: bool) -> Option<char> {
    let span = span?;
    match &span.say {
        Say::Words(text) if !span.has(CODE) => {
            if last {
                text.chars().next_back()
            } else {
                text.chars().next()
            }
        }
        _ => Some('`'),
    }
}

/// What a style can have on or off: a mark, or the link for 0.
fn marked(span: &Span, mark: u8) -> bool {
    if mark == 0 {
        span.style.link.is_some()
    } else {
        span.has(mark)
    }
}

fn unmark(span: &mut Span, mark: u8) {
    if mark == 0 {
        span.style.link = None;
    } else {
        span.style.marks &= !mark;
    }
}

/// The spans of a line with each mark where Markdown reads it.
fn tidy(mut spans: Vec<Span>) -> Vec<Span> {
    // two bold words with a plain space between are bold together
    for at in 1..spans.len().saturating_sub(1) {
        if !spans[at].blank() {
            continue;
        }
        let shared = spans[at - 1].style.marks & spans[at + 1].style.marks & (BOLD | ITALIC);
        spans[at].style.marks |= shared;
        let link = spans[at - 1].style.link.clone();
        if link == spans[at + 1].style.link {
            spans[at].style.link = link;
        }
    }
    for mark in [BOLD, ITALIC, STRIKE, UNDERLINE, CODE, 0] {
        if spans.iter().any(|span| marked(span, mark)) {
            spans = trimmed(spans, mark);
        }
    }
    joined(spans)
}

/// `spans` with `mark` taken off the edges of what it covers where it could
/// not be read.
fn trimmed(spans: Vec<Span>, mark: u8) -> Vec<Span> {
    let strict = matches!(mark, BOLD | ITALIC | STRIKE);
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    let mut spans = spans.into_iter().peekable();
    while let Some(span) = spans.next() {
        if !marked(&span, mark) {
            out.push(span);
            continue;
        }
        let mut inside = VecDeque::from([span]);
        let same = |next: &Span, inside: &VecDeque<Span>| {
            marked(next, mark)
                && (mark != 0
                    || inside
                        .back()
                        .is_some_and(|b| b.style.link == next.style.link))
        };
        while let Some(next) = spans.next_if(|next| same(next, &inside)) {
            inside.push_back(next);
        }
        while let Some(mut span) = inside.pop_front() {
            let before = edge(out.last(), true);
            let (len, cut) = match &span.say {
                Say::Words(text) if mark == CODE || !span.has(CODE) => {
                    (text.len(), outside(text.chars(), before, strict))
                }
                _ => (1, usize::from(strict && letter(before))),
            };
            if cut < len {
                if let Say::Words(text) = &mut span.say
                    && cut > 0
                {
                    let mut head = Span {
                        say: Say::Words(text[..cut].to_owned()),
                        style: span.style.clone(),
                    };
                    *text = text[cut..].to_owned();
                    unmark(&mut head, mark);
                    out.push(head);
                }
                inside.push_front(span);
                break;
            }
            unmark(&mut span, mark);
            out.push(span);
        }
        let mut after = Vec::new();
        while let Some(mut span) = inside.pop_back() {
            let next = edge(after.last().or(spans.peek()), false);
            let (len, cut) = match &span.say {
                Say::Words(text) if mark == CODE || !span.has(CODE) => {
                    (text.len(), outside(text.chars().rev(), next, strict))
                }
                _ => (1, usize::from(strict && letter(next))),
            };
            if cut < len {
                if let Say::Words(text) = &mut span.say
                    && cut > 0
                {
                    let mut tail = Span {
                        say: Say::Words(text.split_off(len - cut)),
                        style: span.style.clone(),
                    };
                    unmark(&mut tail, mark);
                    after.push(tail);
                }
                inside.push_back(span);
                break;
            }
            unmark(&mut span, mark);
            after.push(span);
        }
        out.extend(inside);
        out.extend(after.into_iter().rev());
    }
    out
}

/// `spans` with neighbours of one style put together.
fn joined(spans: Vec<Span>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        if let Some(last) = out.last_mut()
            && last.style == span.style
            && let (Say::Words(text), Say::Words(more)) = (&mut last.say, &span.say)
        {
            text.push_str(more);
        } else if span.text() != Some("") {
            out.push(span);
        }
    }
    out
}

/// The marks around words, the outermost first when they start and end
/// together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mark {
    Link,
    Underline,
    Strike,
    Bold,
    Italic,
}

const MARKS: [(Mark, u8); 5] = [
    (Mark::Link, 0),
    (Mark::Underline, UNDERLINE),
    (Mark::Strike, STRIKE),
    (Mark::Bold, BOLD),
    (Mark::Italic, ITALIC),
];

impl Mark {
    fn sign(self) -> &'static str {
        match self {
            Self::Link => "[",
            Self::Underline => "<u>",
            Self::Strike => "~~",
            Self::Bold => "**",
            Self::Italic => "*",
        }
    }
}

/// A piece of what is written.
#[derive(Debug)]
enum Token {
    Words(String),
    /// Code, without its backticks.
    Code(String),
    /// A mark, its number shared by both ends.
    Open(Mark, usize),
    Close(Mark, usize, String),
}

impl Token {
    fn text(&self) -> &str {
        match self {
            Self::Words(text) | Self::Close(_, _, text) => text,
            Self::Code(_) => "`",
            Self::Open(mark, _) => mark.sign(),
        }
    }

    /// The sign it is made of, for the marks Markdown is strict about.
    fn sign(&self) -> Option<u8> {
        match self {
            Self::Open(mark, _) | Self::Close(mark, _, _) if *mark > Mark::Underline => {
                self.text().bytes().next()
            }
            _ => None,
        }
    }
}

/// A mark that is open: which, up to which span, and its number.
struct Open {
    mark: Mark,
    end: usize,
    number: usize,
    link: Rc<str>,
}

impl Open {
    fn close(self) -> Token {
        let text = match self.mark {
            Mark::Link => format!("]({})", address(&self.link)),
            Mark::Underline => "</u>".to_owned(),
            mark => mark.sign().to_owned(),
        };
        Token::Close(self.mark, self.number, text)
    }
}

fn tokens(spans: &[Span], maths: bool) -> Vec<Token> {
    // for each span, where each of its marks ends
    let mut ends = vec![[0; MARKS.len()]; spans.len() + 1];
    for (at, span) in spans.iter().enumerate().rev() {
        for (index, (_, mark)) in MARKS.iter().enumerate() {
            let goes_on = spans.get(at + 1).is_some_and(|next| {
                marked(next, *mark) && (*mark != 0 || next.style.link == span.style.link)
            });
            if marked(span, *mark) {
                ends[at][index] = if goes_on { ends[at + 1][index] } else { at + 1 };
            }
        }
    }
    let mut out = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    let mut count = 0;
    for (at, span) in spans.iter().enumerate() {
        // a link is not cut in two by a mark that ends inside it
        let in_link = open
            .iter()
            .any(|open| open.mark == Mark::Link && open.end > at);
        let link = if in_link { 0 } else { ends[at][0] };
        let kept = open
            .iter()
            .take_while(|open| open.end > at && open.end >= link)
            .count();
        // a mark that is cut there has no space against it either
        let space = if kept < open.len() {
            trailing(&mut out)
        } else {
            String::new()
        };
        out.extend(open.drain(kept..).rev().map(Open::close));
        out.push(Token::Words(space));
        if let Some(url) = &span.style.link
            && link == at + 1
            && open.is_empty()
            && span.style.marks == 0
            && span.text() == Some(url)
            && plain_address(url)
        {
            out.push(Token::Words(format!("<{url}>")));
            continue;
        }
        let mut next: Vec<_> = MARKS
            .iter()
            .zip(ends[at])
            .filter(|((mark, _), end)| *end > at && open.iter().all(|open| open.mark != *mark))
            .map(|((mark, _), end)| (Reverse(end), *mark))
            .collect();
        next.sort_unstable();
        let link_text = span.style.link.is_some();
        let mut said = span.text().unwrap_or_default();
        if !next.is_empty() && !span.has(CODE) {
            let words = said.trim_start();
            out.push(Token::Words(said[..said.len() - words.len()].to_owned()));
            said = words;
        }
        for (Reverse(end), mark) in next {
            count += 1;
            out.push(Token::Open(mark, count));
            open.push(Open {
                mark,
                end,
                number: count,
                link: span.style.link.clone().unwrap_or_default(),
            });
        }
        out.push(match &span.say {
            // `[`a]: b`](c)` would say where a link named `a leads
            Say::Words(_) if span.has(CODE) && !(link_text && said.contains("]:")) => {
                Token::Code(said.to_owned())
            }
            Say::Words(_) => {
                let around = Around {
                    maths,
                    in_link: link_text,
                    before_link: spans.get(at + 1).is_some_and(|next| {
                        next.style.link.is_some() && next.style.link != span.style.link
                    }),
                    after_picture: at > 0 && matches!(spans[at - 1].say, Say::Written(_)),
                    next: edge(spans.get(at + 1), false),
                };
                Token::Words(escaped(said, around))
            }
            Say::Written(text) => Token::Words(text.clone()),
            Say::Break => continue,
        });
    }
    out.extend(open.into_iter().rev().map(Open::close));
    out.retain(|token| !token.text().is_empty());
    out
}

/// Takes the spaces off the end of what was written last.
fn trailing(out: &mut [Token]) -> String {
    match out.last_mut() {
        Some(Token::Words(text)) => text.split_off(text.trim_end().len()),
        _ => String::new(),
    }
}

/// Whether an address can be written alone between `<` and `>`.
fn plain_address(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && !url.contains(|c: char| c.is_whitespace() || c.is_control() || "<>|&\\".contains(c))
}

/// `tokens` without the marks that Markdown would not take as such.
fn settled(mut tokens: Vec<Token>) -> Vec<Token> {
    // one mark less can change how the next one stands, a few times at most
    for round in 0..5 {
        let lost = if round < 4 {
            unread(&tokens)
        } else {
            let strict = tokens.iter().filter(|token| token.sign().is_some());
            strict.filter_map(number).collect()
        };
        if lost.is_empty() {
            break;
        }
        tokens.retain(|token| number(token).is_none_or(|number| !lost.contains(&number)));
    }
    tokens
}

fn number(token: &Token) -> Option<usize> {
    match token {
        Token::Open(_, number) | Token::Close(_, number, _) => Some(*number),
        Token::Words(_) | Token::Code(_) => None,
    }
}

/// Marks that touch, which Markdown reads as one run of their sign.
struct Run {
    sign: u8,
    /// Its length as written.
    len: usize,
    /// It could both open and close.
    both: bool,
    /// The marks in it that are still open, the outermost first.
    open: Vec<(Mark, usize)>,
}

/// The numbers of the marks that would not be read as they are meant: those
/// that stand wrongly against a letter, then those that Markdown's own way of
/// pairing runs of signs would pair with others.
fn unread(tokens: &[Token]) -> HashSet<usize> {
    let mut lost = HashSet::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let Some(sign) = tokens[at].sign() else {
            at += 1;
            continue;
        };
        let same = |token: &&Token| token.sign() == Some(sign);
        let count = tokens[at..].iter().take_while(same).count();
        let marks = &tokens[at..at + count];
        let after = tokens.get(at + count);
        let after = after.and_then(|token| token.text().chars().next());
        let before = at
            .checked_sub(1)
            .and_then(|at| tokens[at].text().chars().next_back());
        at += count;
        let (opens, closes) = stands(before, after).unwrap_or_default();
        let (marks, wrong): (Vec<_>, Vec<_>) = marks.iter().partition(|token| match token {
            Token::Open(..) => opens,
            _ => closes,
        });
        lost.extend(wrong.into_iter().filter_map(number));
        let run = Run {
            sign,
            len: marks.iter().map(|token| token.text().len()).sum(),
            both: opens && closes,
            open: Vec::new(),
        };
        pair(&marks, run, closes, &mut runs, &mut lost);
    }
    let open = runs.iter().flat_map(|run| &run.open);
    lost.extend(open.map(|(_, number)| number));
    lost
}

/// Closes what `marks`, the ones in `run`, would close in `runs`, and adds
/// what is left of them. The marks this pairs wrongly are `lost`.
fn pair(
    marks: &[&Token],
    mut run: Run,
    closes: bool,
    runs: &mut Vec<Run>,
    lost: &mut HashSet<usize>,
) {
    let mut left = marks;
    while closes && let Some(first) = left.first() {
        // two runs that make a multiple of three do not pair when one of them
        // could do both, unless each is one
        let pairs = |other: &Run| {
            let three = (run.len + other.len).is_multiple_of(3) && !run.len.is_multiple_of(3);
            other.sign == run.sign && !((run.both || other.both) && three)
        };
        let Some(index) = runs.iter().rposition(pairs) else {
            break;
        };
        // what was opened since stays a sign
        let above = runs.drain(index + 1..).flat_map(|run| run.open);
        lost.extend(above.map(|(_, number)| number));
        let open = &mut runs[index].open;
        let there: usize = open.iter().map(|(mark, _)| mark.sign().len()).sum();
        let here: usize = left.iter().map(|token| token.text().len()).sum();
        let taken = there.min(here).min(2);
        let ends = |back: usize| {
            let own = open.len().checked_sub(back + 1).map(|at| open[at].1);
            matches!(left.get(back), Some(Token::Close(_, number, _)) if own == Some(*number))
        };
        // `***` around words is read as bold in italic, and says the same
        let meant = ends(0) && (first.text().len() == taken || ends(1));
        let theirs = open.pop();
        if !meant {
            lost.extend(number(first));
            lost.extend(theirs.map(|(_, number)| number));
        }
        if open.is_empty() {
            runs.truncate(index);
        }
        left = &left[1..];
    }
    for token in left {
        match token {
            Token::Open(mark, number) => run.open.push((*mark, *number)),
            _ => lost.extend(number(token)),
        }
    }
    if !run.open.is_empty() {
        runs.push(run);
    }
}

fn put(tokens: &[Token]) -> String {
    let mut out = String::new();
    let mut tokens = tokens.iter().peekable();
    while let Some(token) = tokens.next() {
        let Token::Code(text) = token else {
            out.push_str(token.text());
            continue;
        };
        // the backticks of two that touch would be read together
        let mut text = text.clone();
        while let Some(Token::Code(more)) = tokens.next_if(|next| matches!(next, Token::Code(_))) {
            text.push_str(more);
        }
        out.push_str(&code(&text));
    }
    out
}

/// An address as it stands in the brackets of a link.
pub(super) fn address(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for (at, sign) in url.char_indices() {
        match sign {
            '\\' => out.push_str("%5C"),
            '<' => out.push_str("%3C"),
            '>' => out.push_str("%3E"),
            '&' if entity(&url[at + 1..], None) => out.push_str("&amp;"),
            sign if sign.is_control() => {}
            sign => out.push(sign),
        }
    }
    if out.is_empty() || out.contains(|c: char| c.is_whitespace() || matches!(c, '(' | ')')) {
        return format!("<{out}>");
    }
    out
}

/// A picture as Markdown.
pub(super) fn picture(alt: &str, url: &str) -> String {
    let around = Around {
        maths: alt.contains('$'),
        in_link: true,
        before_link: false,
        after_picture: false,
        next: None,
    };
    let alt = alt.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("![{}]({})", escaped(&alt, around), address(url))
}

/// Code between one more backtick than the longest run inside it.
pub(super) fn code(words: &str) -> String {
    let fence = "`".repeat(longest(words) + 1);
    let room = words.starts_with('`')
        || words.ends_with('`')
        || words.starts_with(' ') && words.ends_with(' ') && !words.trim().is_empty();
    let space = if room { " " } else { "" };
    [&fence, space, words, space, &fence].concat()
}

/// The longest run of backticks in `words`.
pub(super) fn longest(words: &str) -> usize {
    words
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default()
}

/// What is around words, as far as it changes how they are read.
#[derive(Debug, Clone, Copy, Default)]
#[expect(clippy::struct_excessive_bools, reason = "each is a thing apart")]
struct Around {
    maths: bool,
    in_link: bool,
    before_link: bool,
    after_picture: bool,
    /// The first sign of the next piece: the mark between may be left out.
    next: Option<char>,
}

/// `text` with a `\` before each sign that Markdown would take for a mark.
fn escaped(text: &str, around: Around) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    // nothing is known of what stands past the edges: a mark may
    let blank = |sign: Option<char>| sign.is_some_and(char::is_whitespace);
    let mut before = None;
    let mut before_run = None;
    for (at, sign) in text.char_indices() {
        let rest = &text[at + sign.len_utf8()..];
        let after = rest.chars().next();
        if before != Some(sign) {
            before_run = before;
        }
        let mark = match sign {
            // at the end of a line it would be a line break
            '\\' => rest.trim_start().is_empty() || after.is_some_and(|c| c.is_ascii_punctuation()),
            '`' | '[' => true,
            ']' => around.in_link,
            // a space at the end can still be moved past a mark
            '*' | '~' => !(blank(before) && blank(after)) || rest.trim_start().is_empty(),
            '_' => {
                let end = rest.chars().take(64).find(|c| *c != '_');
                let inside = |sign: Option<char>| sign.is_some_and(char::is_alphanumeric);
                !(inside(before_run) && inside(end) || blank(before) && blank(after))
            }
            '<' => after.is_none_or(|c| c.is_ascii_alphabetic() || matches!(c, '/' | '!' | '?')),
            '&' => entity(rest, around.next),
            '$' => around.maths,
            ':' => emoji(rest, around.next),
            '!' => after.is_none() && around.before_link,
            '{' => at == 0 && around.after_picture,
            _ => false,
        };
        if mark {
            out.push('\\');
        }
        out.push(sign);
        before = Some(sign);
    }
    out
}

/// The name `rest` starts with, of signs `named` allows, and whether `end`
/// comes after it. A name cut by the end of the piece can go on in the next
/// one, which starts with `next`.
fn name(rest: &str, end: char, next: Option<char>, named: impl Fn(char) -> bool) -> (&str, bool) {
    let len = rest
        .bytes()
        .take(60)
        .take_while(|b| named(char::from(*b)))
        .count();
    let after = rest[len..].chars().next();
    let cut = after.is_none() && next.is_some_and(|c| c == end || named(c));
    (&rest[..len], cut || len > 0 && after == Some(end))
}

/// Whether `rest`, after a `&` and before `next`, makes an entity of it.
fn entity(rest: &str, next: Option<char>) -> bool {
    name(rest, ';', next, |c| c.is_ascii_alphanumeric() || c == '#').1
}

/// Whether `rest`, after a `:` and before `next`, could make the name of an
/// emoji of it.
fn emoji(rest: &str, next: Option<char>) -> bool {
    let named = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '-');
    let (name, ends) = name(rest, ':', next, named);
    // `12:30:45` is a time
    let word = name.contains(|c: char| c.is_ascii_alphabetic());
    ends && (word || matches!(name, "" | "+1" | "-1" | "100" | "1234"))
}

/// `line` with a `\` where its start would be read as a heading, a list, a
/// quote, a rule or a part of a table.
fn guarded(line: &str) -> String {
    let ends = |rest: &str| rest.is_empty() || rest.starts_with([' ', '\t']);
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    let only = |signs: &[char]| line.trim_end().chars().all(|c| signs.contains(&c));
    let starts = match line.as_bytes().first() {
        Some(b'#') => hashes < 7 && ends(&line[hashes..]),
        Some(b'>') => true,
        Some(b'=') => only(&['=']),
        Some(b'-' | b'+' | b'*') if ends(&line[1..]) => true,
        Some(b'-' | b'|' | b':') => line.contains('-') && only(&['-', '|', ':', ' ', '\t']),
        _ => false,
    };
    if starts {
        return format!("\\{line}");
    }
    let numbered = (1..10).contains(&digits)
        && line[digits..].starts_with(['.', ')'])
        && ends(&line[digits + 1..]);
    if numbered {
        return format!("{}\\{}", &line[..digits], &line[digits..]);
    }
    line.to_owned()
}
