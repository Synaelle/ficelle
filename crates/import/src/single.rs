// SPDX-License-Identifier: AGPL-3.0-or-later

//! One Markdown or text file as a note, and where a note from elsewhere
//! goes. A note has its title apart from its text, so a title in the front
//! matter or a first heading does not stay in the text too.

use crate::export::without_extension;
use crate::front;
use crate::text::{re, trim, trim_end, unix_lines};

/// A file read as a note.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileNote {
    /// Its title, the name of the file when it says none.
    pub title: String,
    /// Its Markdown.
    pub body: String,
    /// The tags its front matter names.
    pub tags: Vec<String>,
    /// Pinned, as an export of this app writes it.
    pub pinned: bool,
}

/// Whether a file is Markdown by its name.
pub fn is_markdown_file(name: &str) -> bool {
    crate::links::is_markdown(name)
}

/// A Markdown file as a note.
pub fn markdown_note(file_name: &str, text: &str) -> FileNote {
    let text = unix_lines(text.trim_start_matches('\u{feff}'));
    let (front, body) = front::split(&text);
    let mut title = front.text("title");
    let mut body = body.trim_start_matches('\n');
    if title.is_empty() {
        match front::take_heading(body) {
            (Some(heading), rest) => {
                heading.clone_into(&mut title);
                body = rest;
            }
            _ => without_extension(file_name).clone_into(&mut title),
        }
    }
    let tags = front.listed("tags").into_iter().filter_map(|tag| {
        let tag = tag.strip_prefix('#').unwrap_or(&tag);
        (!tag.is_empty()).then(|| tag.to_owned())
    });
    FileNote {
        title: trim(&title).to_owned(),
        body: body.to_owned(),
        tags: tags.collect(),
        pinned: front.text("pinned") == "true",
    }
}

/// Letters that Markdown, or a mark of this app, would read as formatting
/// anywhere in a line.
const MARKS: &str = "\\`*_[]<>~|$=&";

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for letter in text.chars() {
        if MARKS.contains(letter) {
            out.push('\\');
        }
        out.push(letter);
    }
    out
}

/// A plain text file as a note that shows the text as it was written. Line
/// breaks and indents stay, runs of empty lines become one.
pub fn text_note(file_name: &str, text: &str) -> FileNote {
    let text = unix_lines(text.trim_start_matches('\u{feff}'));
    let paragraphs = re!(r"\n[ \t]*\n\s*").split(&text).map(trim_end);
    let paragraphs = paragraphs.filter(|paragraph| !paragraph.is_empty());
    let body: Vec<String> = paragraphs
        .map(|paragraph| {
            let lines: Vec<String> = paragraph.split('\n').map(text_line).collect();
            lines.join("\\\n")
        })
        .collect();
    let title = re!(r"(?i)\.txt$").replace(file_name, "");
    FileNote {
        title: trim(&title).to_owned(),
        body: body.join("\n\n"),
        ..FileNote::default()
    }
}

/// A line of text as Markdown: nothing in it is a mark, and its indent is
/// made of spaces that start no block of code.
fn text_line(line: &str) -> String {
    let words = line.trim_start_matches([' ', '\t']);
    let indent = &line[..line.len() - words.len()];
    let indent = indent.replace('\t', "    ").replace(' ', "\u{a0}");
    let words = escaped(words);
    // what starts a heading, a list or a block, and the number of a list
    let words = re!(r"^(#|[-+]|:::)").replace(&words, r"\$1");
    let words = re!(r"^(\d{1,9})([.)])").replace(&words, r"$1\$2");
    format!("{indent}{words}")
}

/// Where a note goes, see [`place`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    /// The path of its folder, `None` for the top.
    pub folder: Option<String>,
    /// Its text, with the line of its other tags.
    pub body: String,
    /// The tags of that line.
    pub kept: Vec<String>,
}

/// Puts a note in one folder, the one it is in or its first tag, and its
/// other tags in a line over its text. A tag the text has already is not
/// said again. `tags_line` is that line in the app's language, with `{tags}`
/// where they go (`import.tagsLine`).
pub fn place(folder: Option<&str>, tags: &[String], body: &str, tags_line: &str) -> Placed {
    let folder = folder.or(tags.first().map(String::as_str));
    let own = folder.map(str::to_lowercase);
    let text = body.to_lowercase();
    let kept = tags.iter().filter(|tag| {
        let tag = tag.to_lowercase();
        Some(&tag) != own.as_ref() && !text.contains(&format!("#{tag}"))
    });
    let kept: Vec<String> = kept.cloned().collect();
    let names: Vec<String> = kept.iter().map(|tag| escaped(tag)).collect();
    let line = tags_line.replace("{tags}", &names.join(", "));
    let body = match (kept.is_empty(), body.is_empty()) {
        (true, _) => body.to_owned(),
        (_, true) => line,
        _ => format!("{line}\n\n{body}"),
    };
    Placed {
        folder: folder.map(str::to_owned),
        body,
        kept,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(title: &str, body: &str, tags: &[&str]) -> FileNote {
        FileNote {
            title: title.into(),
            body: body.into(),
            tags: tags.iter().map(|&tag| tag.into()).collect(),
            pinned: false,
        }
    }

    #[test]
    fn the_usual_markdown_endings_are_taken_only() {
        for name in ["a.md", "b.MD", "c.markdown", "d.mdown", "e.mkd"] {
            assert!(is_markdown_file(name), "{name}");
        }
        for name in ["a.txt", "b.png", "md", "notes.md.zip"] {
            assert!(!is_markdown_file(name), "{name}");
        }
    }

    #[test]
    fn the_pin_of_an_exported_note_is_kept() {
        let text = "---\ntitle: \"Roadmap\"\ntags: [\"work\"]\npinned: true\n---\n\nplan\n";
        assert!(markdown_note("Roadmap.md", text).pinned);
    }

    #[test]
    fn the_title_is_the_heading_or_the_file_name() {
        assert_eq!(
            markdown_note("Garden log.md", "Some text\n"),
            note("Garden log", "Some text\n", &[])
        );
        assert_eq!(
            markdown_note("x.md", "\n# Garden log #\n\nFirst line\n## Kept\n"),
            note("Garden log", "First line\n## Kept\n", &[])
        );
        // another level, or later in the text, is no title
        assert_eq!(markdown_note("x.md", "## Sub\ntext").title, "x");
        assert_eq!(markdown_note("x.md", "intro\n# Late").body, "intro\n# Late");
    }

    #[test]
    fn front_matter_gives_title_and_tags_and_goes() {
        let text = "---\ntitle: \"Trip plan\"\ntags: [travel, #2026]\ndate: 2026-01-02\n---\n\
            # Day one\nGo";
        assert_eq!(
            markdown_note("x.md", text),
            note("Trip plan", "# Day one\nGo", &["travel", "2026"])
        );
        let text = "---\ntags:\n  - one\n  - \"two\"\naliases: x\n---\nbody";
        assert_eq!(
            markdown_note("Note.md", text),
            note("Note", "body", &["one", "two"])
        );
    }

    #[test]
    fn an_export_of_this_app_reads_back() {
        let text = "---\nid: 1\ntitle: \"Say \\\"hi\\\" to C:\\\\temp\\nnext\"\n\
            tags: [\"work, home\", \"don't\", 'it''s']\npinned: false\n---\nBody\n";
        assert_eq!(
            markdown_note("x.md", text),
            note(
                "Say \"hi\" to C:\\temp\nnext",
                "Body\n",
                &["work, home", "don't", "it's"]
            )
        );
    }

    #[test]
    fn windows_line_breaks_and_a_byte_order_mark_go() {
        assert_eq!(
            markdown_note("x.md", "\u{feff}# Title\r\nline\r\n"),
            note("Title", "line\n", &[])
        );
    }

    #[test]
    fn a_text_file_shows_as_it_was_written() {
        assert_eq!(
            text_note(
                "Shopping list.txt",
                "# not a heading\n- not a list\n1. still text"
            ),
            note(
                "Shopping list",
                "\\# not a heading\\\n\\- not a list\\\n1\\. still text",
                &[]
            )
        );
        let read = text_note("a.txt", "a *b* [[c]] <d>\r\n    indented\n\n\n\nnext");
        assert_eq!(
            read.body,
            "a \\*b\\* \\[\\[c\\]\\] \\<d\\>\\\n\u{a0}\u{a0}\u{a0}\u{a0}indented\n\nnext"
        );
    }

    #[test]
    fn a_note_is_in_one_folder_and_its_other_tags_are_a_line() {
        let tags = ["Garden", "a_b", "seen"].map(str::to_owned);
        let placed = place(None, &tags, "text #seen", "Tags: {tags}");
        assert_eq!(placed.folder.as_deref(), Some("Garden"));
        assert_eq!(placed.body, "Tags: a\\_b\n\ntext #seen");
        assert_eq!(placed.kept, ["a_b"]);
        let placed = place(Some("garden"), &tags[..1], "text", "Tags: {tags}");
        assert_eq!(placed.folder.as_deref(), Some("garden"));
        assert_eq!(placed.body, "text");
    }
}
