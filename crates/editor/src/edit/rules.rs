// SPDX-License-Identifier: AGPL-3.0-or-later

//! What typing turns into something else: `# ` into a heading, `- ` into a
//! list, `**words**` into bold ones.

use super::{Act, Editing, Selection};
use crate::document::{Document, Place};
use crate::rich::{Mark, Rich, Style};
use crate::row::{Kind, Level, Marker};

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

impl Editing {
    /// Looks at what was just typed, as a step of its own to undo.
    pub(super) fn turn(&mut self) {
        let Place { row, at } = self.selection.head;
        let here = self.document.row(row).clone();
        if here.kind != Kind::Paragraph || here.rich.style_before(at).code {
            return;
        }
        let typed = &here.rich.text()[..at];
        let plain = here
            .rich
            .slice(0..at)
            .runs()
            .iter()
            .all(|(_, style)| *style == Style::default());
        if let Some(start) = start(typed, here.item().is_some()).filter(|_| plain) {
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
                }
                this.selection = Selection::caret(Place { row, at: 0 });
            });
            self.turned = true;
            return;
        }
        for (sign, mark) in AROUND {
            let Some(words) = typed.strip_suffix(sign) else {
                continue;
            };
            let Some(open) = words.rfind(sign) else {
                continue;
            };
            let inside = &words[open + sign.len()..];
            let before = words[..open].chars().next_back();
            let whole = !inside.is_empty()
                && !inside.starts_with(char::is_whitespace)
                && !inside.ends_with(char::is_whitespace)
                && !inside.contains(&sign[..1])
                && before.is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '"' | '\'' | '«'));
            if !whole {
                continue;
            }
            let from = open + sign.len();
            let with = here.rich.slice(from..from + inside.len());
            let with = with.restyled(0..with.len(), |style| style.set(mark, true));
            self.act(Act::Other, |this| {
                let place = this.document.rewrite(row, open..at, &with);
                this.selection = Selection::caret(place);
            });
            // the marks are closed: what comes next is not in them
            self.pending = Some(here.rich.style_before(open));
            self.turned = true;
            return;
        }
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
