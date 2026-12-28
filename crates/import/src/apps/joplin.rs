// SPDX-License-Identifier: AGPL-3.0-or-later

//! Joplin: a JEX file (a tar) or the folder of a RAW export. Every item is
//! an `<id>.md` with a title, a text and `key: value` lines at its end, the
//! last of which says what it is. Files are in `resources`, and a text names
//! files and notes alike as `:/<id>`.

use std::collections::{HashMap, HashSet};

use regex::Captures;

use super::{Importer, paths};
use crate::dates;
use crate::dom::{self, Element, Node};
use crate::export::{Export, base_name, dirs_above, stem};
use crate::links::{NoteFiles, note_link};
use crate::model::{Folder, Model, Note, Report, WarningKind, file_ref, note_ref};
use crate::text::{group, re, trim, unix_lines};

pub(super) const IMPORTER: Importer = Importer {
    id: "joplin",
    app: "Joplin",
    folder: true,
    file: true,
    endings: &["jex", "tar"],
    path_keys: false,
    from_html: false,
    empty_folders: false,
    sure: |export| {
        if export.name().to_lowercase().ends_with(".jex") {
            return 0.95;
        }
        let items = paths(export, is_item).len();
        let all = paths(export, |path| path.to_lowercase().ends_with(".md")).len();
        if items * 2 > all { 0.9 } else { 0.0 }
    },
    read,
};

fn is_item(path: &str) -> bool {
    re!(r"^(?:.*/)?[0-9a-f]{32}\.md$").is_match(path) && !path.contains("resources/")
}

// what an item is, by its `type_`
const NOTE: &str = "1";
const FOLDER: &str = "2";
const RESOURCE: &str = "4";
const TAG: &str = "5";
const NOTE_TAG: &str = "6";

/// An item of the export.
#[derive(Debug, Default, PartialEq, Eq)]
struct Item {
    id: String,
    title: String,
    body: String,
    fields: HashMap<String, String>,
}

impl Item {
    fn get(&self, name: &str) -> &str {
        self.fields.get(name).map_or("", String::as_str)
    }

    fn time(&self, name: &str) -> Option<i64> {
        let value = self.get(name);
        let time = value.parse().ok().or_else(|| dates::any(value));
        time.filter(|time| *time > 0)
    }
}

/// Reads an item from its end, where its fields are.
fn item(id: &str, text: &str) -> Item {
    let text = unix_lines(text);
    let mut lines: Vec<&str> = text.split('\n').collect();
    let mut fields = HashMap::new();
    while let Some(line) = lines.last()
        && let Some(field) = re!(r"^([a-z_]+): ?(.*)$").captures(line)
    {
        fields.insert(field[1].to_owned(), field[2].replace("\\n", "\n"));
        lines.pop();
    }
    while lines.last().is_some_and(|line| trim(line).is_empty()) {
        lines.pop();
    }
    let (title, rest) = lines.split_first().unwrap_or((&"", &[]));
    let rest = rest.strip_prefix(&[""]).unwrap_or(rest);
    Item {
        id: id.to_owned(),
        title: (*title).to_owned(),
        body: rest.join("\n"),
        fields,
    }
}

/// What a `:/<id>` can lead to.
struct Targets<'a> {
    /// The entry of each file and its name.
    files: HashMap<&'a str, (&'a str, String)>,
    /// The title of each note.
    notes: HashMap<&'a str, &'a str>,
}

/// The entries of files, by their id.
fn resources(export: &Export) -> HashMap<&str, &str> {
    let mut entries = HashMap::new();
    for path in export.paths() {
        let inside = dirs_above(path)
            .next()
            .is_some_and(|dir| base_name(dir) == "resources");
        if inside {
            let name = base_name(path);
            let id = name.split_once('.').map_or(name, |(id, _)| id);
            entries.entry(id).or_insert(path.as_str());
        }
    }
    entries
}

fn read(export: &mut Export, report: &mut Report) -> Model {
    let total = export.paths().len();
    let mut items: Vec<Item> = Vec::new();
    let mut places = HashMap::new();
    for (done, path) in paths(export, is_item).iter().enumerate() {
        report.progress(done, total);
        let Ok(text) = export.text(path, None) else {
            report.add(WarningKind::Unreadable, path);
            continue;
        };
        let own = item(stem(path), &text);
        let place = *places.entry(own.id.clone()).or_insert(items.len());
        if place < items.len() {
            items[place] = own;
        } else {
            items.push(own);
        }
    }
    let of = |kind: &'static str| items.iter().filter(move |item| item.get("type_") == kind);

    let entries = resources(export);
    let files = of(RESOURCE).filter_map(|item| {
        let entry = *entries.get(item.id.as_str())?;
        let ending = match item.get("file_extension") {
            "" => String::new(),
            ending => format!(".{ending}"),
        };
        let name = match (item.get("filename"), item.title.as_str()) {
            ("", "") => format!("{}{ending}", item.id),
            ("", title) if title.contains('.') => title.to_owned(),
            ("", title) => format!("{title}{ending}"),
            (name, _) => name.to_owned(),
        };
        Some((item.id.as_str(), (entry, name)))
    });
    let targets = Targets {
        files: files.collect(),
        notes: of(NOTE)
            .map(|item| (item.id.as_str(), item.title.as_str()))
            .collect(),
    };
    let names: HashMap<&str, &str> = of(TAG).map(|i| (i.id.as_str(), i.title.as_str())).collect();
    let mut tags: HashMap<&str, Vec<String>> = HashMap::new();
    for link in of(NOTE_TAG) {
        if let Some(name) = names
            .get(link.get("tag_id"))
            .filter(|name| !name.is_empty())
        {
            let own = tags.entry(link.get("note_id")).or_default();
            own.push((*name).to_owned());
        }
    }
    let folder_ids: HashSet<&str> = of(FOLDER).map(|item| item.id.as_str()).collect();
    let parent = |item: &Item| {
        let parent = item.get("parent_id");
        folder_ids.contains(parent).then(|| parent.to_owned())
    };
    let folders = of(FOLDER).map(|item| Folder {
        key: item.id.clone(),
        parent: parent(item),
        name: item.title.clone(),
    });
    let folders = folders.collect();
    let mut notes = Vec::new();
    for item in of(NOTE) {
        if item.get("encryption_applied") == "1" {
            report.add(WarningKind::Encrypted, &item.id);
            continue;
        }
        // a copy made for a conflict is Joplin's own, the note comes in
        if item.get("is_conflict") == "1" {
            continue;
        }
        let own = tags.remove(item.id.as_str()).unwrap_or_default();
        notes.push(Note {
            folder: parent(item),
            ..note(item, own, &targets, report)
        });
    }
    report.progress(total, total);
    Model { folders, notes }
}

fn note(item: &Item, mut tags: Vec<String>, targets: &Targets, report: &mut Report) -> Note {
    let mut files = NoteFiles::default();
    let body = if item.get("markup_language") == "2" {
        from_html(item, targets, &mut files, report)
    } else {
        from_markdown(item, targets, &mut files, report)
    };
    if item.get("is_todo") == "1" {
        let done = item.time("todo_completed").is_some();
        tags.push(if done { "done" } else { "todo" }.to_owned());
    }
    let time = |own, theirs| item.time(own).or_else(|| item.time(theirs));
    Note {
        key: item.id.clone(),
        title: item.title.clone(),
        body,
        tags,
        created: time("user_created_time", "created_time"),
        updated: time("user_updated_time", "updated_time"),
        trashed: item.time("deleted_time").is_some(),
        files: files.files,
        ..Note::default()
    }
}

fn from_markdown(
    item: &Item,
    targets: &Targets,
    files: &mut NoteFiles,
    report: &mut Report,
) -> String {
    let link = re!(r"(!?)\[([^\]\n]*)\]\(:/([0-9a-f]{32})(?:#([^)\s]*))?\)");
    let body = link.replace_all(&item.body, |found: &Captures| {
        let (bang, label, id) = (&found[1], &found[2], &found[3]);
        if let Some((entry, name)) = targets.files.get(id) {
            let name = files.add_as(entry, name);
            return format!("{bang}[{label}]({})", file_ref(&name));
        }
        if let Some(title) = targets.notes.get(id) {
            return note_link(id, title, group(found, 4), label);
        }
        let kind = if bang.is_empty() {
            WarningKind::LinkMissing
        } else {
            WarningKind::FileMissing
        };
        report.of(&item.title, kind, if label.is_empty() { id } else { label });
        label.to_owned()
    });
    body.into_owned()
}

fn from_html(item: &Item, targets: &Targets, files: &mut NoteFiles, report: &mut Report) -> String {
    let mut page = dom::body(&item.body);
    page.replace(&mut |element: &mut Element| {
        let place = match element.name.as_str() {
            "img" => "src",
            "a" => "href",
            _ => return None,
        };
        let id = element
            .get(place)?
            .strip_prefix(":/")?
            .get(..32)?
            .to_owned();
        if let Some((entry, name)) = targets.files.get(id.as_str()) {
            element.set(place, &file_ref(&files.add_as(entry, name)));
            return None;
        }
        match targets.notes.get(id.as_str()) {
            Some(title) if place == "href" => Some(vec![Node::Element(dom::note_link(
                &note_ref(&id, title),
                "",
            ))]),
            // what a link says stays
            _ if place == "href" => {
                report.of(&item.title, WarningKind::LinkMissing, id);
                Some(std::mem::take(&mut element.children))
            }
            _ => {
                report.of(&item.title, WarningKind::FileMissing, id);
                Some(Vec::new())
            }
        }
    });
    dom::markdown(page, &item.title, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_is_read_from_its_end() {
        let read = item("a", "Title\n\nBody line\nkey: not meta\n\nid: 1\ntype_: 1");
        assert_eq!(read.title, "Title");
        assert_eq!(read.body, "Body line\nkey: not meta");
        assert_eq!((read.get("id"), read.get("type_")), ("1", "1"));
        assert_eq!(read.fields.len(), 2);
    }
}
