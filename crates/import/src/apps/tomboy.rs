// SPDX-License-Identifier: AGPL-3.0-or-later

//! Tomboy and Gnote: a `.note` file of XML for each note, notebooks being
//! tags with a name of their own.

use std::collections::HashSet;

use roxmltree::Node as Xml;

use super::{Importer, has, paths};
use crate::dates;
use crate::export::{Export, extension, stem};
use crate::model::{Folder, Model, Note, Report, WarningKind};
use crate::text::{re, trim, trim_end};
use crate::xml::{self, named};

pub(super) const IMPORTER: Importer = Importer {
    id: "tomboy",
    app: "Tomboy, Gnote",
    folder: true,
    file: true,
    endings: &["zip", "note"],
    path_keys: false,
    from_html: false,
    empty_folders: false,
    sure: |export| if has(export, is_note) { 0.9 } else { 0.0 },
    read,
};

/// What the tag of a notebook starts with.
const NOTEBOOK: &str = "system:notebook:";

fn is_note(path: &str) -> bool {
    extension(path) == "note"
}

fn read(export: &mut Export, report: &mut Report) -> Model {
    let mut files = Vec::new();
    for path in paths(export, is_note) {
        files.push((export.text(&path, Some(report)).unwrap_or_default(), path));
    }
    let mut read = Vec::new();
    for (text, path) in &files {
        match xml::parse(text) {
            Some(document) => read.push((path, document)),
            None => report.add(WarningKind::Unreadable, path),
        }
    }
    let title = |root| first(root, "title").map_or_else(String::new, |t| trim(&t).to_owned());
    let titles = read
        .iter()
        .map(|(_, file)| title(file.root()).to_lowercase());
    let titles: HashSet<String> = titles.collect();
    let mut folders: Vec<Folder> = Vec::new();
    let mut notes = Vec::new();
    for (path, file) in &read {
        let root = file.root();
        let tags: Vec<String> = named(root, "tag").map(xml::text).collect();
        // templates are the app's own
        if tags.iter().any(|tag| tag.contains("system:template")) {
            continue;
        }
        let book = tags.iter().find_map(|tag| tag.strip_prefix(NOTEBOOK));
        let book = book.filter(|book| !book.is_empty()).map(str::to_owned);
        if let Some(book) = &book
            && !folders.iter().any(|folder| folder.key == *book)
        {
            folders.push(Folder {
                key: book.clone(),
                parent: None,
                name: book.clone(),
            });
        }
        let content = named(root, "note-content").next();
        let text = content.map_or_else(String::new, |content| markdown(content, &titles));
        // the text starts with the title again
        let body = text.split_once('\n').map_or("", |(_, body)| body);
        notes.push(Note {
            key: stem(path).to_owned(),
            folder: book,
            title: title(root),
            body: trim_end(body.trim_start_matches('\n')).to_owned(),
            created: time(root, "create-date"),
            updated: time(root, "last-change-date"),
            tags: tags
                .into_iter()
                .filter(|tag| !tag.starts_with("system:"))
                .collect(),
            ..Note::default()
        });
    }
    Model { folders, notes }
}

/// The text of the first element of a name.
fn first(root: Xml, name: &str) -> Option<String> {
    named(root, name).next().map(xml::text)
}

/// A date, which has more digits after the second than any other app's.
fn time(root: Xml, name: &str) -> Option<i64> {
    let text = first(root, name)?;
    dates::any(&re!(r"(\.\d{3})\d+").replace(&text, "$1"))
}

fn markdown(node: Xml, titles: &HashSet<String>) -> String {
    if node.is_text() {
        return node.text().unwrap_or_default().to_owned();
    }
    let inside = || -> String { node.children().map(|n| markdown(n, titles)).collect() };
    match node.tag_name().name() {
        "bold" => format!("**{}**", inside()),
        "italic" => format!("*{}*", inside()),
        "strikethrough" => format!("~~{}~~", inside()),
        "monospace" => format!("`{}`", inside()),
        "internal" => {
            let title = xml::text(node);
            if titles.contains(&title.to_lowercase()) {
                format!("[[{title}]]")
            } else {
                title
            }
        }
        "url" => {
            let url = xml::text(node);
            let scheme = if re!(r"^\w+:").is_match(&url) {
                ""
            } else {
                "https://"
            };
            format!("[{url}]({scheme}{url})")
        }
        "list" => {
            let items = node.children().filter(Xml::is_element);
            let items = items.map(|item| format!("- {}", trim(&markdown(item, titles))));
            format!("\n{}\n", items.collect::<Vec<_>>().join("\n"))
        }
        _ => inside(),
    }
}
