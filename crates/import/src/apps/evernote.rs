// SPDX-License-Identifier: AGPL-3.0-or-later

//! Evernote: an `.enex` file of XML for each notebook. A note has its title,
//! dates and tags, its text in ENML (HTML with elements of Evernote's own)
//! and its files in base64, which the text names by the MD5 of their bytes.
//! Links between notes have an id that is nowhere else in the file: they are
//! found by title.

use std::collections::HashMap;

use roxmltree::{Document, Node as Xml};

use super::{Importer, has, paths};
use crate::dates;
use crate::dom::{self, Element, Node, Task};
use crate::export::{Export, base_name, extension, stem, without_extension};
use crate::links::NoteFiles;
use crate::model::{Folder, Model, Note, Report, WarningKind, file_ref, note_ref};
use crate::text::{re, trim};
use crate::xml::{self, child, child_text, named};

pub(super) const IMPORTER: Importer = Importer {
    id: "evernote",
    app: "Evernote",
    folder: true,
    file: true,
    endings: &["enex", "zip"],
    path_keys: false,
    from_html: false,
    empty_folders: false,
    sure: |export| if has(export, is_notebook) { 0.95 } else { 0.0 },
    read,
};

fn is_notebook(path: &str) -> bool {
    extension(path) == "enex"
}

/// What a note is known by, and its title.
fn known_by(note: Xml, book: &str) -> (String, String) {
    let title = child_text(note, "title");
    let created = child_text(note, "created");
    (format!("{}\n{title}\n{created}", base_name(book)), title)
}

fn read(export: &mut Export, report: &mut Report) -> Model {
    let books = paths(export, is_notebook);
    let folders: Vec<Folder> = if books.len() > 1 {
        let folders = books.iter().map(|path| Folder {
            key: path.clone(),
            parent: None,
            name: stem(path).to_owned(),
        });
        folders.collect()
    } else {
        Vec::new()
    };
    // links lead to notes of the other notebooks too, so the titles of all
    // come first. The files are read twice rather than held all at once
    let total = books.len() * 2;
    let mut titles: HashMap<String, String> = HashMap::new();
    let mut whole = Vec::new();
    for (done, book) in books.iter().enumerate() {
        report.progress(done, total);
        let text = export.text(book, Some(report)).unwrap_or_default();
        let Some(document) = xml::parse(&text) else {
            report.add(WarningKind::Unreadable, book);
            continue;
        };
        for note in named(document.root(), "note") {
            let (key, title) = known_by(note, book);
            titles.entry(title.to_lowercase()).or_insert(key);
        }
        whole.push(book);
    }
    let mut notes = Vec::new();
    for (done, book) in whole.into_iter().enumerate() {
        report.progress(books.len() + done, total);
        let text = export.text(book, None).unwrap_or_default();
        let document: Option<Document> = xml::parse(&text);
        for xml in document.iter().flat_map(|file| named(file.root(), "note")) {
            let (key, title) = known_by(xml, book);
            notes.push(Note {
                key,
                folder: (!folders.is_empty()).then(|| book.clone()),
                ..note(xml, &title, &titles, report)
            });
        }
    }
    report.progress(total, total);
    Model { folders, notes }
}

/// A file of a note, before the text says where it goes.
struct Resource {
    name: String,
    mime: String,
    bytes: Vec<u8>,
}

/// The files of a note by the MD5 of their bytes.
fn resources(note: Xml, title: &str, report: &mut Report) -> HashMap<String, Resource> {
    let mut found = HashMap::new();
    for resource in named(note, "resource") {
        let mime = match child_text(resource, "mime") {
            mime if mime.is_empty() => "application/octet-stream".to_owned(),
            mime => mime,
        };
        let own = child(resource, "resource-attributes").map(|own| child_text(own, "file-name"));
        let name = own.filter(|name| !name.is_empty()).unwrap_or_else(|| {
            let kind = mime
                .split('/')
                .nth(1)
                .unwrap_or("bin")
                .replace("jpeg", "jpg");
            format!("file.{}", re!(r"[^\w].*$").replace(&kind, ""))
        });
        let data = child(resource, "data").map_or_else(String::new, xml::text);
        match dom::base64(&data) {
            Some(bytes) => {
                let hash = format!("{:x}", md5::compute(&bytes));
                found.insert(hash, Resource { name, mime, bytes });
            }
            None => report.of(title, WarningKind::Unreadable, name),
        }
    }
    found
}

fn note(xml: Xml, title: &str, titles: &HashMap<String, String>, report: &mut Report) -> Note {
    let mut resources = resources(xml, title, report);
    // HTML does not close these by themselves
    let alone = re!(r"<(en-media|en-todo|en-crypt)((?:\s[^>]*?)?)/>");
    let content = child_text(xml, "content");
    let mut page = dom::body(&alone.replace_all(&content, "<$1$2></$1>"));
    let mut root = page.take(|e| e.name == "en-note").unwrap_or(page);
    tasks(&mut root);
    let mut files = NoteFiles::default();
    let mut names: HashMap<String, String> = HashMap::new();
    root.replace(&mut |element| match element.name.as_str() {
        "en-crypt" => {
            report.of(title, WarningKind::Encrypted, "");
            Some(Vec::new())
        }
        "en-media" => {
            let hash = element.get("hash").unwrap_or_default().to_lowercase();
            let Some(own) = resources.get_mut(&hash) else {
                let kind = element.get("type").unwrap_or_default();
                report.of(title, WarningKind::FileMissing, kind);
                return Some(Vec::new());
            };
            // shown twice, it is one file still
            let name = names.entry(hash).or_insert_with(|| {
                files.add_bytes(&own.name, &own.mime, std::mem::take(&mut own.bytes))
            });
            let address = file_ref(name);
            let shown = if own.mime.starts_with("image/") {
                let picture = Element::new("img", Vec::new()).with("src", &address);
                picture.with("alt", without_extension(name))
            } else {
                Element::saying("a", name).with("href", &address)
            };
            Some(vec![shown.into()])
        }
        "a" if element.get("href").is_some_and(leads_to_note) => {
            let text = trim(&element.text()).to_owned();
            let key = titles.get(&text.to_lowercase()).cloned();
            let key = key.unwrap_or_else(|| format!("missing:{text}"));
            Some(vec![dom::note_link(&note_ref(&key, &text), "").into()])
        }
        _ => None,
    });
    let mut body = dom::markdown(root, title, report);
    // where a clip is from
    let url = child(xml, "note-attributes").map(|own| child_text(own, "source-url"));
    if let Some(url) = url.filter(|url| !url.is_empty() && !body.contains(url.as_str())) {
        body = format!("{body}\n\n<{url}>");
    }
    Note {
        title: title.to_owned(),
        body,
        tags: named(xml, "tag")
            .map(|tag| trim(&xml::text(tag)).to_owned())
            .collect(),
        created: dates::parse(&child_text(xml, "created")),
        updated: dates::parse(&child_text(xml, "updated")),
        files: files.files,
        ..Note::default()
    }
}

/// Whether an address is one of Evernote's for its notes.
fn leads_to_note(url: &str) -> bool {
    re!(r"(?i)^(evernote:///view/|https?://(www\.)?evernote\.com/(shard|l)/)").is_match(url)
}

/// Evernote's boxes to tick, each in a line of its own, as task lists.
fn tasks(root: &mut Element) {
    let is_box = |element: &Element| element.name == "en-todo";
    while let Some(path) = root.path_to(&is_box) {
        // the line it is in: the nearest block, else what it is right in
        let above = path.len() - 1;
        let line = (1..=above).rev().find(|&depth| {
            let element = root.at(&path[..depth]);
            element.is_some_and(|element| element.is(&["div", "p", "li"]))
        });
        let line = line.unwrap_or(above);
        let ticked = |todo: &Element| todo.get("checked") == Some("true");
        let done = root.at(&path).is_some_and(|todo| ticked(todo));
        let last = path[above];
        if line == 0 {
            let mark = if done { "[x] " } else { "[ ] " };
            root.children[last] = Node::Text(mark.to_owned());
            continue;
        }
        let mut after = Vec::new();
        if let Some(holder) = root.at(&path[..above]) {
            holder.children.remove(last);
            // a second box in the line is a task of its own
            let boxed = |node: &Node| matches!(node, Node::Element(e) if is_box(e));
            if let Some(next) = holder.children[last..].iter().position(boxed) {
                after = holder.children.split_off(last + next);
            }
        }
        if let Some(line) = root.at(&path[..line]) {
            let content = std::mem::take(&mut line.children);
            let mut tasks = vec![Task { done, content }];
            for node in after {
                match (node, tasks.last_mut()) {
                    (Node::Element(own), _) if is_box(&own) => tasks.push(Task {
                        done: ticked(&own),
                        content: Vec::new(),
                    }),
                    (node, Some(task)) => task.content.push(node),
                    _ => {}
                }
            }
            *line = dom::task_list(tasks);
        }
    }
    // the lists of Evernote 10, told by their style
    root.replace(&mut |list| {
        let style = list.get("style").unwrap_or_default();
        if list.name != "ul" || !style.contains("--en-todo:true") {
            return None;
        }
        let items = std::mem::take(&mut list.children).into_iter();
        let items = items.filter_map(|node| match node {
            Node::Element(item) => Some(Task {
                done: re!(r"--en-checked:\s*true").is_match(item.get("style").unwrap_or_default()),
                content: item.children,
            }),
            Node::Text(_) => None,
        });
        Some(vec![dom::task_list(items).into()])
    });
    dom::join_task_lists(root);
}
