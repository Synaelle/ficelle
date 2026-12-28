// SPDX-License-Identifier: AGPL-3.0-or-later

//! Links in Markdown to the notes and files of an export, written as
//! `[[Note]]` or as `[words](path)`, found by the names people use in them.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use regex::Captures;

use crate::export::{base_name, extension, is_web, mime_of, resolve, stem};
use crate::model::{Content, File, Report, WarningKind, file_ref, is_mark, note_ref};
use crate::text::{decoded, free_name, group, re, trim, wide_len};

/// Whether a file is Markdown by its name.
pub(crate) fn is_markdown(path: &str) -> bool {
    matches!(
        extension(path).as_str(),
        "md" | "markdown" | "mdown" | "mkd"
    )
}

/// The notes and files of an export by the names links use.
pub(crate) struct Index {
    paths: HashSet<String>,
    notes: HashMap<String, Vec<String>>,
    files: HashMap<String, Vec<String>>,
    aliases: HashMap<String, String>,
}

/// Of several, the one nearest the note that links to it, then the shortest.
fn best<'a>(found: impl Iterator<Item = &'a String>, from: &str) -> Option<&'a str> {
    let dir = &from[..from.rfind('/').map_or(0, |at| at + 1)];
    let rank = |path: &&String| {
        let near = path.starts_with(dir);
        (Reverse(near), path.matches('/').count(), wide_len(path))
    };
    found.min_by_key(rank).map(String::as_str)
}

impl Index {
    pub fn new(paths: &[String], notes: &[String]) -> Self {
        let note_paths: HashSet<&String> = notes.iter().collect();
        let mut index = Self {
            paths: paths.iter().cloned().collect(),
            notes: HashMap::new(),
            files: HashMap::new(),
            aliases: HashMap::new(),
        };
        for path in paths {
            let name = base_name(path).to_lowercase();
            if note_paths.contains(path) {
                let short = stem(path).to_lowercase();
                index.notes.entry(name).or_default().push(path.clone());
                index.notes.entry(short).or_default().push(path.clone());
            } else {
                index.files.entry(name).or_default().push(path.clone());
            }
        }
        index
    }

    /// Another name a note is linked by, its title or an id. The first note
    /// of a name keeps it.
    pub fn alias(&mut self, name: &str, path: &str) {
        let name = trim(name).to_lowercase();
        if !name.is_empty() {
            self.aliases.entry(name).or_insert_with(|| path.to_owned());
        }
    }

    /// The note `Note`, `folder/Note` or `Note.md` is, linked in `from`.
    fn note(&self, target: &str, from: &str) -> Option<String> {
        let target = trim(target);
        if target.is_empty() {
            return None;
        }
        let whole = if is_markdown(target) {
            target.to_owned()
        } else {
            format!("{target}.md")
        };
        if let Some(near) = resolve(from, &whole).filter(|path| self.paths.contains(path)) {
            return Some(near);
        }
        if self.paths.contains(&whole) {
            return Some(whole);
        }
        if let Some(named) = self.aliases.get(&target.to_lowercase()) {
            return Some(named.clone());
        }
        let named = self.notes.get(&base_name(target).to_lowercase())?;
        let end = format!("/{}", whole.to_lowercase());
        let exact = |path: &&String| format!("/{}", path.to_lowercase()).ends_with(&end);
        best(named.iter().filter(exact), from)
            .or_else(|| best(named.iter(), from))
            .map(str::to_owned)
    }

    /// The file a path from the note, one from the top or a name alone is.
    fn file(&self, target: &str, from: &str) -> Option<String> {
        if let Some(near) = resolve(from, target).filter(|path| self.paths.contains(path)) {
            return Some(near);
        }
        let target = decoded(target);
        if self.paths.contains(&target) {
            return Some(target);
        }
        let named = self.files.get(&base_name(&target).to_lowercase())?;
        best(named.iter(), from).map(str::to_owned)
    }

    fn is_note(&self, path: &str) -> bool {
        let named = self.notes.get(&base_name(path).to_lowercase());
        named.is_some_and(|paths| paths.iter().any(|own| own == path))
    }
}

/// The files a note uses, one each, their names made unique.
#[derive(Default)]
pub(crate) struct NoteFiles {
    pub files: Vec<File>,
    by_entry: HashMap<String, String>,
}

impl NoteFiles {
    /// Takes an entry of the export, named as it is there. Its name here.
    pub fn add(&mut self, entry: &str) -> String {
        self.add_as(entry, base_name(entry))
    }

    pub fn add_as(&mut self, entry: &str, name: &str) -> String {
        if let Some(known) = self.by_entry.get(entry) {
            return known.clone();
        }
        let name = self.put(name, mime_of(name), Content::Entry(entry.to_owned()));
        self.by_entry.insert(entry.to_owned(), name.clone());
        name
    }

    /// Takes a file that a note held itself.
    pub fn add_bytes(&mut self, name: &str, mime: &str, bytes: Vec<u8>) -> String {
        self.put(name, mime, Content::Bytes(bytes))
    }

    fn put(&mut self, name: &str, mime: &str, content: Content) -> String {
        let name = free_name(name, |name| self.files.iter().any(|f| f.name == name));
        self.files.push(File {
            name: name.clone(),
            mime: mime.to_owned(),
            content,
        });
        name
    }
}

/// `text` with `change` applied to all but its code.
fn outside_code(text: &str, mut change: impl FnMut(&str) -> String) -> String {
    let code = re!(concat!(
        r"(?:^|\n)```[^\n]*\n[^]*?(?:\n```[^\n]*|$)",
        r"|(?:^|\n)~~~[^\n]*\n[^]*?(?:\n~~~[^\n]*|$)",
        r"|`[^`\n]+`"
    ));
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for found in code.find_iter(text) {
        out.push_str(&change(&text[at..found.start()]));
        out.push_str(found.as_str());
        at = found.end();
    }
    out.push_str(&change(&text[at..]));
    out
}

/// The note whose links are rewritten.
pub(crate) struct Linking<'a> {
    /// Its entry in the export.
    pub from: &'a str,
    pub title: &'a str,
    pub index: &'a Index,
}

/// Rewrites the links of a text. Those to notes become [`note_ref`]s, those
/// to files [`file_ref`]s, with the file added to `files`.
pub(crate) fn rewrite(
    body: &str,
    note: &Linking,
    files: &mut NoteFiles,
    report: &mut Report,
) -> String {
    outside_code(body, |words| {
        let wiki = re!(r"(!?)\[\[([^\]|#\n]*)(#[^\]|\n]*)?(?:\|([^\]\n]*))?\]\]");
        let words = wiki.replace_all(words, |found: &Captures| note.wiki(found, files, report));
        // <path> too, and paths with spaces and brackets as Obsidian writes them
        let link = re!(
            r#"(!?)\[([^\]\n]*)\]\((?:<([^>\n]+)>|((?:[^()\n"]|\([^()\n]*\))+?))(\s+"[^"\n]*")?\)"#
        );
        let words = link.replace_all(&words, |found: &Captures| note.link(found, files, report));
        words.into_owned()
    })
}

impl Linking<'_> {
    /// `[[Note]]`, or `![[picture.png|300]]`.
    fn wiki(&self, found: &Captures, files: &mut NoteFiles, report: &mut Report) -> String {
        let all = &found[0];
        let embedded = !group(found, 1).is_empty();
        let (target, heading, alias) = (trim(&found[2]), group(found, 3), group(found, 4));
        if target.is_empty() {
            return all.to_owned();
        }
        let label = if alias.is_empty() {
            String::new()
        } else {
            format!("|{alias}")
        };
        if let Some(path) = self.index.note(target, self.from) {
            if embedded {
                report.of(self.title, WarningKind::Simplified, all);
            }
            return format!("[[{}{heading}{label}]]", note_ref(&path, stem(target)));
        }
        if let Some(entry) = self.index.file(target, self.from) {
            let width = re!(r"^(\d+)(?:x\d+)?$").captures(alias);
            let width = width.as_ref().map(|width| group(width, 1));
            let label = match (embedded, alias) {
                (true, _) if width.is_some() => stem(&entry),
                (true, "") => stem(&entry),
                (false, "") => base_name(&entry),
                _ => alias,
            };
            return link_to(&entry, label, embedded, width, files);
        }
        if embedded && !extension(target).is_empty() {
            report.of(self.title, WarningKind::FileMissing, target);
            return all.to_owned();
        }
        // a note the export does not have stays a link, by its name
        let missing = note_ref(&format!("missing:{target}"), target);
        format!("[[{missing}{heading}{label}]]")
    }

    /// `[words](path)`, or `![words](picture.png)`.
    fn link(&self, found: &Captures, files: &mut NoteFiles, report: &mut Report) -> String {
        let all = &found[0];
        let picture = !group(found, 1).is_empty();
        let label = group(found, 2);
        let target = trim(
            found
                .get(3)
                .or(found.get(4))
                .map_or("", |path| path.as_str()),
        );
        // the web, or a file of the note already, from a link above
        if is_web(target) || target.contains(is_mark) {
            return all.to_owned();
        }
        let mut parts = target.split('#');
        let path = parts.next().unwrap_or_default();
        let anchor = parts.next().unwrap_or_default();
        if let Some(entry) = resolve(self.from, path).filter(|path| self.index.is_note(path)) {
            return note_link(&entry, stem(&entry), anchor, label);
        }
        let entry = self.index.file(path, self.from);
        if let Some(entry) = entry.filter(|entry| !self.index.is_note(entry)) {
            return link_to(&entry, label, picture, None, files);
        }
        if !path.is_empty() {
            let kind = if picture {
                WarningKind::FileMissing
            } else {
                WarningKind::LinkMissing
            };
            report.of(self.title, kind, target);
        }
        all.to_owned()
    }
}

/// `[[Note#heading|label]]` for the note `key`, `anchor` being what an
/// address had after its `#`.
pub(crate) fn note_link(key: &str, name: &str, anchor: &str, label: &str) -> String {
    let heading = if anchor.is_empty() {
        String::new()
    } else {
        format!("#{}", decoded(anchor).replace('-', " "))
    };
    let label = if label.is_empty() || label == name {
        String::new()
    } else {
        format!("|{}", label.replace(['|', ']'], ""))
    };
    format!("[[{}{heading}{label}]]", note_ref(key, name))
}

/// A link to a file of the note, or the file itself if it is a picture.
fn link_to(
    entry: &str,
    label: &str,
    picture: bool,
    width: Option<&str>,
    files: &mut NoteFiles,
) -> String {
    let name = files.add(entry);
    if picture && mime_of(entry).starts_with("image/") {
        let width = width.map_or_else(String::new, |width| format!("{{width={width}}}"));
        return format!("![{label}]({}){width}", file_ref(&name));
    }
    let label = if label.is_empty() { &name } else { label };
    format!("[{label}]({})", file_ref(&name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_the_nearest_note_of_it_then_the_shortest() {
        let paths = ["a/Plan.md", "Plan.md", "b/Plan.md", "b/c/Old plan.md"].map(str::to_owned);
        let mut index = Index::new(&paths, &paths);
        index.alias(" Next ", "b/c/Old plan.md");
        index.alias("next", "Plan.md");
        let found = |name, from| index.note(name, from);
        assert_eq!(found("plan", "b/x.md").as_deref(), Some("b/Plan.md"));
        assert_eq!(found("plan", "d/x.md").as_deref(), Some("Plan.md"));
        assert_eq!(found("A/plan", "x.md").as_deref(), Some("a/Plan.md"));
        assert_eq!(found("NEXT", "x.md").as_deref(), Some("b/c/Old plan.md"));
        assert_eq!(found("Nowhere", "x.md"), None);
    }
}
