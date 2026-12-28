// SPDX-License-Identifier: AGPL-3.0-or-later

//! Markdown files taken in as notes. A note has its title apart from its
//! text, so a title in the front matter or a first heading becomes it.

use std::path::{Path, PathBuf};

use app_core::store::NewNote;
use gpui_kit::Context;

use super::{Toast, Workspace, folders};
use crate::errors::shown;
use crate::session::Failure;
use crate::text::{fill, t};

const ENDINGS: [&str; 4] = ["md", "markdown", "mdown", "mkd"];

/// What Markdown or the editor would read as a mark anywhere in a line.
const MARKS: &str = "\\`*_[]<>~|$=&";

pub fn is_markdown(path: &Path) -> bool {
    path.extension()
        .and_then(|end| end.to_str())
        .is_some_and(|end| ENDINGS.contains(&end.to_lowercase().as_str()))
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Read {
    title: String,
    body: String,
    tags: Vec<String>,
    pinned: bool,
}

/// A value of the front matter without its quotes, and what they escape as
/// it is.
fn unquoted(value: &str) -> String {
    let value = value.trim();
    let inside = |quote| value.strip_prefix(quote)?.strip_suffix(quote);
    if let Some(text) = inside('"') {
        // YAML escapes as JSON does, but for a few rare letters
        return serde_json::from_str(value).unwrap_or_else(|_| text.to_owned());
    }
    inside('\'').map_or_else(|| value.to_owned(), |text| text.replace("''", "'"))
}

/// Splits `a, "b, c"` at the commas out of quotes.
fn listed(line: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut quote = None;
    let mut escaped = false;
    let mut from = 0;
    for (at, letter) in line.char_indices() {
        match letter {
            _ if escaped => escaped = false,
            '\\' if quote == Some('"') => escaped = true,
            '"' | '\'' if quote == Some(letter) => quote = None,
            '"' | '\'' if quote.is_none() && line[from..at].trim().is_empty() => {
                quote = Some(letter);
            }
            ',' if quote.is_none() => {
                parts.push(&line[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&line[from..]);
    parts
}

/// Takes the block of settings off the top of a file, only the usual forms.
fn front_matter<'a>(text: &'a str, read: &mut Read) -> &'a str {
    let Some(inside) = text.strip_prefix("---\n") else {
        return text;
    };
    let mut at = 0;
    let end = inside.split_inclusive('\n').find_map(|line| {
        let from = at;
        at += line.len();
        (line.trim_end_matches(['\n', ' ', '\t']) == "---").then_some((from, at))
    });
    let Some((end, rest)) = end else {
        return text;
    };
    let mut in_tags = false;
    for line in inside[..end].lines() {
        if in_tags && let Some(tag) = line.trim_start().strip_prefix("- ") {
            read.tags.push(unquoted(tag));
            continue;
        }
        in_tags = false;
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match name {
            "title" => read.title = unquoted(value),
            "pinned" => read.pinned = value == "true",
            "tags" if value.is_empty() => in_tags = true,
            "tags" => {
                let inside = value.strip_prefix('[').and_then(|v| v.strip_suffix(']'));
                let names = listed(inside.unwrap_or(value));
                read.tags.extend(names.into_iter().map(unquoted));
            }
            _ => {}
        }
    }
    for tag in &mut read.tags {
        if let Some(name) = tag.strip_prefix('#') {
            *tag = name.to_owned();
        }
    }
    read.tags.retain(|tag| !tag.is_empty());
    &inside[rest..]
}

fn parse(name: &str, text: &str) -> Read {
    let text = text
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut read = Read::default();
    let mut body = front_matter(&text, &mut read).trim_start_matches('\n');
    if read.title.is_empty() {
        let (line, rest) = body.split_once('\n').unwrap_or((body, ""));
        let heading = line
            .trim_start_matches([' ', '\t'])
            .strip_prefix('#')
            .filter(|rest| rest.starts_with([' ', '\t']))
            .map(|title| title.trim().trim_end_matches([' ', '\t', '#']));
        if let Some(title) = heading.filter(|title| !title.is_empty()) {
            title.clone_into(&mut read.title);
            body = rest;
        } else {
            name.clone_into(&mut read.title);
        }
    }
    read.title = read.title.trim().to_owned();
    body.trim_start_matches('\n').clone_into(&mut read.body);
    read
}

/// Where a note goes, and what is over its text then: it is in one folder,
/// the one shown or its first tag, and its other tags become a line. A tag
/// that the text has already is not said again.
fn placed(folder: Option<&str>, tags: &[String], body: String) -> (Option<String>, String) {
    let place = folder.or(tags.first().map(String::as_str));
    let text = body.to_lowercase();
    let kept: Vec<_> = tags
        .iter()
        .filter(|tag| {
            let own = folders::key(tag);
            Some(&own) != place.map(folders::key).as_ref() && !text.contains(&format!("#{own}"))
        })
        .map(|tag| {
            let mut said = String::new();
            for letter in tag.chars() {
                if MARKS.contains(letter) {
                    said.push('\\');
                }
                said.push(letter);
            }
            said
        })
        .collect();
    let place = place.map(str::to_owned);
    if kept.is_empty() {
        return (place, body);
    }
    let line = fill("import.tagsLine", &[("tags", &kept.join(", "))]);
    if body.is_empty() {
        (place, line.to_string())
    } else {
        (place, format!("{line}\n\n{body}"))
    }
}

impl Workspace {
    /// Makes a note of each Markdown file, in the folder shown or the first
    /// one it names, and opens the last. Others are left and that is said.
    pub fn import(&mut self, files: &[PathBuf], cx: &mut Context<Self>) {
        let markdown: Vec<_> = files.iter().filter(|file| is_markdown(file)).collect();
        if markdown.len() < files.len() {
            let error = shown(&Failure::new("notMarkdown", ""), "IMPORT");
            self.say(
                Toast {
                    from: t("list.import"),
                    text: error.reason,
                    code: error.code,
                    undo: None,
                },
                cx,
            );
        }
        if markdown.is_empty() || !self.leave(cx) {
            return;
        }
        let here = self.shown_folder().map(|tag| tag.name.clone());
        let mut last = None;
        let mut failed = None;
        for file in markdown {
            let read = std::fs::read(file)
                .map_err(Failure::from)
                .and_then(|bytes| {
                    String::from_utf8(bytes).map_err(|err| Failure::new("notText", err.to_string()))
                });
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            let made = read.and_then(|text| {
                let read = parse(&name, &text);
                let (folder, body) = placed(here.as_deref(), &read.tags, read.body);
                self.notes_here.with(|s| {
                    s.store.create_note(&NewNote {
                        title: read.title,
                        body,
                        tags: folder.into_iter().collect(),
                        pinned: read.pinned,
                        ..NewNote::default()
                    })
                })
            });
            match made {
                Ok(note) => last = Some(note),
                // one that cannot be read does not keep the others out
                Err(err) => failed = Some(err),
            }
        }
        if last.is_some() {
            self.trail.clear();
            self.show(last, cx);
        }
        self.refresh(cx);
        if let Some(err) = failed {
            self.report(&err, "IMPORT", cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_comes_from_the_front_matter_the_heading_or_the_file() {
        let read = parse(
            "a",
            "---\ntitle: \"Weekly plan\"\ntags: [Garden, \"a, b\"]\npinned: true\n---\n\ntext",
        );
        assert_eq!(read.title, "Weekly plan");
        assert_eq!(read.tags, ["Garden", "a, b"]);
        assert!(read.pinned);
        assert_eq!(read.body, "text");
        let read = parse("a", "\u{feff}\r\n# Seeds #\r\n\r\ntext\r\n");
        assert_eq!(
            (read.title.as_str(), read.body.as_str()),
            ("Seeds", "text\n")
        );
        let read = parse("Order", "text\n# Later");
        assert_eq!(
            (read.title.as_str(), read.body.as_str()),
            ("Order", "text\n# Later")
        );
        // a rule at the top is not front matter
        assert_eq!(parse("a", "---\ntext").body, "---\ntext");
        assert_eq!(parse("a", "#tag first").title, "a");
        let read = parse("a", "---\ntags:\n  - '#one'\n  - two\nother: x\n---\n");
        assert_eq!(read.tags, ["one", "two"]);
        let read = parse(
            "a",
            "---\ntitle: \"Say \\\"hi\\\"\"\ntags: 'it''s', b\n---\n",
        );
        assert_eq!(read.title, "Say \"hi\"");
        assert_eq!(read.tags, ["it's", "b"]);
    }

    #[test]
    fn a_note_is_in_one_folder_and_its_other_tags_are_a_line() {
        let tags = ["Garden".to_owned(), "a_b".to_owned(), "seen".to_owned()];
        let (folder, body) = placed(None, &tags, "text #seen".to_owned());
        assert_eq!(folder.as_deref(), Some("Garden"));
        assert_eq!(body, "Tags: a\\_b\n\ntext #seen");
        let (folder, body) = placed(Some("garden"), &tags[..1], "text".to_owned());
        assert_eq!((folder.as_deref(), body.as_str()), (Some("garden"), "text"));
    }
}
