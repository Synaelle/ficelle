// SPDX-License-Identifier: AGPL-3.0-or-later

//! Plain text preview of a markdown body, for note lists. Not a markdown
//! renderer: it only removes the syntax people would notice in a one line
//! summary (markers, link targets, images, escapes, footnote marks, folded
//! section tags) and turns emoji shortcodes into their emoji.

use std::collections::HashMap;
use std::sync::LazyLock;

/// GitHub's emoji shortcodes the editor knows, the same table.
static EMOJI: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("emoji.json")).expect("emoji.json is a name to emoji map")
});

/// The tags of a folded section, which read as nothing in a summary.
const DETAILS_TAGS: [&str; 5] = [
    "<details>",
    "<details open>",
    "</details>",
    "<summary>",
    "</summary>",
];

/// A footnote's label, `[^label]` without the brackets: letters, digits,
/// dashes and underscores. Its length with the brackets.
fn footnote(rest: &str) -> Option<usize> {
    let label = rest.strip_prefix("[^")?;
    let end = label.find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))?;
    (end > 0 && label[end..].starts_with(']')).then_some(end + 3)
}

/// The emoji of a `:name:` shortcode at the start of `rest`, and its length.
fn shortcode(rest: &str) -> Option<(&'static str, usize)> {
    let name = rest.strip_prefix(':')?;
    let end = name.find(':')?;
    let emoji = EMOJI.get(&name[..end])?;
    Some((emoji.as_str(), end + 2))
}

/// Removes a list, quote, heading or task marker at the start of a line.
fn strip_line_start(mut line: &str) -> &str {
    loop {
        let trimmed = line.trim_start();
        let next = if let Some(rest) = trimmed.strip_prefix('>') {
            rest
        } else if trimmed.starts_with('#') {
            trimmed.trim_start_matches('#')
        } else if let Some(rest) = ["- ", "* ", "+ "]
            .iter()
            .find_map(|m| trimmed.strip_prefix(m))
        {
            rest
        } else if let Some(rest) = ["[ ] ", "[x] ", "[X] "]
            .iter()
            .find_map(|m| trimmed.strip_prefix(m))
        {
            rest
        } else if let Some(rest) = trimmed
            .strip_prefix("[!")
            .and_then(|r| r.split_once(']').map(|(_, rest)| rest))
        {
            rest
        } else if let Some(rest) =
            footnote(trimmed).and_then(|len| trimmed[len..].strip_prefix(':'))
        {
            // a footnote's text, its label left out
            rest
        } else {
            let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
            match trimmed[digits..]
                .strip_prefix(". ")
                .or_else(|| trimmed[digits..].strip_prefix(") "))
            {
                Some(rest) if digits > 0 => rest,
                _ => return trimmed,
            }
        };
        line = next;
    }
}

/// Character for an html entity like `&gt;` or `&#62;`, and its length.
/// Older notes were saved with `&`, `<` and `>` written as entities.
fn entity(rest: &str) -> Option<(char, usize)> {
    let end = rest.get(..rest.len().min(12)).unwrap_or(rest).find(';')?;
    let name = &rest[1..end];
    let c = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        _ => {
            let code = name.strip_prefix('#')?;
            let value = match code.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => code.parse().ok()?,
            };
            char::from_u32(value)?
        }
    };
    Some((c, end + 1))
}

/// The address inside an autolink like `<https://example.org>` or
/// `<me@example.org>`, and the autolink's length. Other angle brackets
/// (`<c>`, `a < b > c`) are not one.
fn autolink(rest: &str) -> Option<(&str, usize)> {
    let end = 1 + rest[1..].find(|c: char| c == '>' || c == '<' || c.is_whitespace())?;
    let inner = rest[end..].starts_with('>').then(|| &rest[1..end])?;
    let scheme = inner.split_once(':').is_some_and(|(scheme, _)| {
        (2..=32).contains(&scheme.len())
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    });
    (scheme || inner.contains('@')).then_some((inner, inner.len() + 2))
}

/// Where `pattern` is next in a line, from a place that only moves on:
/// remembered, so a line of many `[` is not searched again from each.
struct Next {
    pattern: &'static str,
    /// Whether it was looked for yet.
    searched: bool,
    /// Where the last search found it, `None` for nowhere.
    found: Option<usize>,
}

impl Next {
    const fn of(pattern: &'static str) -> Self {
        Self {
            pattern,
            searched: false,
            found: None,
        }
    }

    /// The pattern's first place at `from` or after. `from` never goes back.
    fn from(&mut self, line: &str, from: usize) -> Option<usize> {
        match self.found {
            Some(at) if at >= from => Some(at),
            None if self.searched => None,
            _ => {
                self.searched = true;
                self.found = line[from..].find(self.pattern).map(|i| from + i);
                self.found
            }
        }
    }
}

/// Text of `[label](target)` or `[[target|label]]` links, images dropped,
/// autolinks without their brackets, emoji shortcodes as their emoji.
fn strip_inline(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    let (mut wiki_end, mut mid, mut close, mut layout_end) =
        (Next::of("]]"), Next::of("]("), Next::of(")"), Next::of("}"));
    while let Some(c) = rest.chars().next() {
        let at = line.len() - rest.len();
        if let Some(escaped) = rest.strip_prefix('\\').and_then(|r| r.chars().next()) {
            out.push(escaped);
            rest = &rest[1 + escaped.len_utf8()..];
        } else if let Some(len) = footnote(rest) {
            rest = &rest[len..];
        } else if let Some(tag) = DETAILS_TAGS.iter().find(|t| rest.starts_with(**t)) {
            // the summary's words stay, apart from what follows
            out.push(' ');
            rest = &rest[tag.len()..];
        } else if let Some((address, len)) = rest.starts_with('<').then(|| autolink(rest)).flatten()
        {
            out.push_str(address);
            rest = &rest[len..];
        } else if let Some((emoji, len)) = shortcode(rest) {
            out.push_str(emoji);
            rest = &rest[len..];
        } else if rest.starts_with("[[") {
            if let Some(end) = wiki_end.from(line, at + 2).map(|end| end - at) {
                let inner = &rest[2..end];
                let label = inner
                    .rsplit_once('|')
                    .map_or_else(|| inner.split('#').next().unwrap_or(""), |(_, l)| l);
                out.push_str(label);
                rest = &rest[end + 2..];
            } else {
                out.push_str("[[");
                rest = &rest[2..];
            }
        } else if rest.starts_with("![") || rest.starts_with('[') {
            let image = rest.starts_with('!');
            let open = usize::from(image) + 1;
            let target = mid.from(line, at + open).and_then(|found| {
                let found = found - at - open;
                close
                    .from(line, at + open + found)
                    .map(|end| (found, end - at))
            });
            if let Some((mid, close)) = target {
                if !image {
                    out.push_str(&rest[open..open + mid]);
                }
                rest = &rest[close + 1..];
                // layout block after an image: {width=320 wrap=left}
                if image && rest.starts_with('{') {
                    let from = line.len() - rest.len();
                    rest = layout_end
                        .from(line, from)
                        .map_or(rest, |end| &line[end + 1..]);
                }
            } else {
                out.push(c);
                rest = &rest[c.len_utf8()..];
            }
        } else if let Some((decoded, len)) = rest.starts_with('&').then(|| entity(rest)).flatten() {
            out.push(decoded);
            rest = &rest[len..];
        } else if matches!(c, '*' | '~' | '`') {
            rest = &rest[1..];
        } else if c == '_' && !inside_word(&out, &rest[1..]) {
            // _italic_ at a word's edge; inside one (spacing_cm) it stays,
            // as Markdown leaves it
            rest = &rest[1..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// Letters or digits on both sides: an underscore in a name, not emphasis.
fn inside_word(before: &str, after: &str) -> bool {
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    word(before.chars().next_back()) && word(after.chars().next())
}

/// A line that only draws something: a horizontal rule or a table's
/// separator row.
fn is_rule(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty()
        && line
            .chars()
            .all(|c| matches!(c, '-' | '*' | '_' | '=' | '|' | ':' | ' '))
        && line
            .chars()
            .filter(|c| matches!(c, '-' | '*' | '_' | '='))
            .count()
            >= 3
}

/// A line holding only a link, a note link or an image (they read as
/// nothing on their own in a summary), or a bare web address.
fn is_link_only(line: &str) -> bool {
    let line = strip_line_start(line).trim();
    let line = line
        .strip_prefix('<')
        .and_then(|l| l.strip_suffix('>'))
        .unwrap_or(line);
    if line.starts_with("http://") || line.starts_with("https://") {
        return !line.contains(char::is_whitespace);
    }
    let bracketed = (line.starts_with("[[") && line.ends_with("]]"))
        || ((line.starts_with('[') || line.starts_with("!["))
            && (line.ends_with(')') || line.ends_with('}')));
    // one link only: no second link starting inside it
    // past the opening `[[`, `![` or `[` and the character after it, which may
    // take more than one byte
    let inner = line.char_indices().nth(2).map_or("", |(at, _)| &line[at..]);
    bracketed && line[1..].matches("](").count() <= 1 && inner.matches("[[").count() == 0
}

/// Text lines of a body for its summary, code left out unless `with_code`.
/// Read as they are asked for: a list of thousands of notes needs one or
/// two lines of each, and a long note took far longer to clean whole.
fn text_lines(body: &str, with_code: bool) -> impl Iterator<Item = String> + '_ {
    let mut in_code = false;
    body.lines().filter_map(move |line| {
        let start = line.trim_start();
        if start.starts_with("```") || start.starts_with("~~~") {
            in_code = !in_code;
            return None;
        }
        if (in_code && !with_code) || is_rule(line) || (!in_code && is_link_only(line)) {
            return None;
        }
        let text = strip_inline(strip_line_start(line)).replace('|', " ");
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!text.is_empty()).then_some(text)
    })
}

/// The first line of a note's text for its summary, at most `max`
/// characters. Code, link or image only lines, rules and a first line that
/// repeats the title are left out. A note with nothing else shows its code.
pub fn preview(title: &str, body: &str, max: usize) -> String {
    let mut lines = text_lines(body, false).peekable();
    if lines.peek().is_none() {
        lines = text_lines(body, true).peekable();
    }
    let title = title.trim().to_lowercase();
    let mut first = lines.next().unwrap_or_default();
    if !title.is_empty() && first.to_lowercase() == title {
        first = lines.next().unwrap_or_default();
    }
    shorten(first, max)
}

/// The first two lines of a note without a title: the one it is called by in
/// a list, and the one shown under it. Read as [`preview`] reads them.
pub fn untitled_lines(body: &str, max: usize) -> (String, String) {
    let mut lines = text_lines(body, false).peekable();
    if lines.peek().is_none() {
        lines = text_lines(body, true).peekable();
    }
    let mut next = || shorten(lines.next().unwrap_or_default(), max);
    (next(), next())
}

fn shorten(line: String, max: usize) -> String {
    match line.char_indices().nth(max) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line,
    }
}

/// A body as plain words for the search index, so a match reads as text in
/// its snippet: markers, link targets, images, rules and fences go, while
/// code and the text of every link stay searchable.
pub fn search_text(body: &str) -> String {
    body.lines()
        .filter(|line| {
            let start = line.trim_start();
            !(start.starts_with("```") || start.starts_with("~~~") || is_rule(line))
        })
        .map(|line| strip_inline(strip_line_start(line)).replace('|', " "))
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(
            "
",
        )
}

#[cfg(test)]
mod tests {
    use super::{preview, search_text, untitled_lines};

    #[test]
    fn search_text_keeps_words_and_drops_syntax() {
        let body = "Ask about the [[Tomato trellis plan]].

> Prune *weekly*
```
spacing = 45
```
---
[[Garden log]]";
        assert_eq!(
            search_text(body),
            "Ask about the Tomato trellis plan.
Prune weekly
spacing = 45
Garden log"
        );
    }

    #[test]
    fn removes_markdown_people_would_notice() {
        let body = "# Plan\n\n![vines](attachments/a.png){width=320 wrap=left}Six **cedar** posts, see [[Garden log|the log]] and [site](https://x.y).\n\n- [ ] Ask *Inès*\n> [!note] Prune\n> weekly\n```\ncode = 1\n```\n1. \\# literal";
        assert_eq!(preview("", body, 200), "Plan");
        assert_eq!(
            preview("Plan", body, 200),
            "Six cedar posts, see the log and site."
        );
    }

    #[test]
    fn keeps_snake_case_and_plain_brackets() {
        assert_eq!(
            preview("", "spacing_cm = 45 [draft] [[Note#Part]]", 100),
            "spacing_cm = 45 [draft] Note"
        );
    }

    #[test]
    fn underscore_emphasis_goes_names_stay() {
        assert_eq!(
            preview("", "Some _italic_, __strong__ and my_var_name.", 100),
            "Some italic, strong and my_var_name."
        );
    }

    #[test]
    fn decodes_entities_from_older_notes() {
        assert_eq!(
            preview(
                "",
                "a -&gt; b &lt;c&gt; R&amp;D &#233;t&#xE9; \\&amp; & lone &bogus;",
                100
            ),
            "a -> b <c> R&D été &amp; & lone &bogus;"
        );
    }

    #[test]
    fn shortens_long_text() {
        let long = "word ".repeat(100);
        let out = preview("", &long, 140);
        assert!(out.ends_with('…'));
        assert_eq!(out.chars().count(), 141);
    }

    #[test]
    fn skips_a_first_line_repeating_the_title() {
        assert_eq!(
            preview("Garden plan", "# Garden plan\n\nSix posts.", 100),
            "Six posts."
        );
        assert_eq!(preview("Café list", "café LIST\nBeans", 100), "Beans");
        // only the first line, and only when it is the title
        assert_eq!(preview("Plan", "Intro\n# Plan", 100), "Intro");
        assert_eq!(preview("", "# Heading\nText", 100), "Heading");
    }

    #[test]
    fn a_note_without_a_title_is_called_by_its_first_line() {
        let lines = |body| untitled_lines(body, 100);
        assert_eq!(
            lines("![photo](a.png)\n# Call **Inès**\n\n- [ ] the ladder\nand more"),
            ("Call Inès".into(), "the ladder".into())
        );
        assert_eq!(lines("Only this"), ("Only this".into(), String::new()));
        assert_eq!(
            lines("```\ncode = 1\n```"),
            ("code = 1".into(), String::new())
        );
        assert_eq!(lines(""), (String::new(), String::new()));
    }

    #[test]
    fn skips_code_links_images_and_rules() {
        let body = "![photo](a.png){width=200}\nhttps://example.org/page\n[The site](https://x.y)\n[[Other note]]\n---\n```rust\nfn main() {}\n```\nThe real text.";
        assert_eq!(preview("", body, 100), "The real text.");
    }

    #[test]
    fn keeps_links_inside_sentences() {
        assert_eq!(
            preview("", "See [the site](https://x.y) and [[Note]] today.", 100),
            "See the site and Note today."
        );
        assert_eq!(preview("", "[a](x) and [b](y)", 100), "a and b");
    }

    #[test]
    fn a_link_line_with_accents_is_read_whole() {
        for line in [
            "[été](notes/ete.md)",
            "[日本](x)",
            "- [Ça va](https://example.org)",
        ] {
            assert_eq!(preview("", &format!("{line}\nThe text."), 100), "The text.");
        }
    }

    #[test]
    fn autolinks_lose_their_brackets() {
        assert_eq!(
            preview(
                "",
                "a link to <https://example.org/a?b=1> and <me@example.org>",
                100
            ),
            "a link to https://example.org/a?b=1 and me@example.org"
        );
        // not autolinks
        assert_eq!(
            preview("", "a <b> c, 1 < 2 > 0, <x y:z>", 100),
            "a <b> c, 1 < 2 > 0, <x y:z>"
        );
        // on its own line, like a bare address
        assert_eq!(
            preview("", "<https://example.org>\nThe real text.", 100),
            "The real text."
        );
    }

    #[test]
    fn tables_read_as_words() {
        assert_eq!(
            preview("", "| Plant | Days |\n| --- | :-: |\n| Basil | 7 |", 100),
            "Plant Days"
        );
    }

    #[test]
    fn github_extras_read_as_their_text() {
        let body = "<details>\n<summary>Watering :seedling:</summary>\n\nTwice a week[^1], more in July :sunny:.\n\n</details>\n\n[^1]: Less when it rains.";
        assert_eq!(preview("", body, 200), "Watering 🌱");
        assert_eq!(
            preview("", &body[body.find("Twice").unwrap()..], 200),
            "Twice a week, more in July ☀️."
        );
        // an unknown name, times and plain brackets stay as written
        assert_eq!(
            preview("", "Meet at 10:30:00 :nope: [^] [^a b]", 100),
            "Meet at 10:30:00 :nope: [^] [^a b]"
        );
    }

    /// Each `[` once looked for a `](` to the end of its line: 80 000 of
    /// them took seconds.
    #[test]
    fn long_runs_of_link_marks_are_read_in_one_pass() {
        let started = std::time::Instant::now();
        let brackets = "[".repeat(300_000);
        assert_eq!(preview("", &brackets, 3), "[[[…");
        let images = format!("{} and the site", "![".repeat(150_000));
        assert!(search_text(&images).ends_with("![ and the site"));
        let marks = ["[[", "[^", "<a", "![a](b){"]
            .map(|m| m.repeat(100_000))
            .concat();
        assert!(!search_text(&marks).is_empty());
        assert!(started.elapsed().as_secs() < 2, "{:?}", started.elapsed());
    }

    #[test]
    fn a_note_of_code_only_shows_its_code() {
        assert_eq!(preview("Snippet", "```\nlet x = 1\n```", 100), "let x = 1");
    }
}
