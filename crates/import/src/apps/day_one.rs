// SPDX-License-Identifier: AGPL-3.0-or-later

//! Day One's JSON export: a file for each journal, and the pictures, films,
//! sounds and PDFs of the entries in folders beside it, named by their MD5.

use std::collections::HashMap;

use regex::Captures;
use serde_json::Value;

use super::{Importer, has, is_true, items, json, paths, rounded, said};
use crate::dates;
use crate::export::{Export, base_name, dir_name, dirs_above, extension, stem};
use crate::front::take_heading;
use crate::links::NoteFiles;
use crate::model::{Folder, Model, Note, Report, WarningKind, file_ref};
use crate::text::{re, unix_lines, wide_len};

pub(super) const IMPORTER: Importer = Importer {
    id: "day-one",
    app: "Day One",
    folder: true,
    file: true,
    endings: &["zip", "json"],
    path_keys: false,
    from_html: false,
    empty_folders: false,
    sure: |export| {
        let media = |path: &str| {
            dirs_above(path).any(|dir| MEDIA.iter().any(|(own, _)| *own == base_name(dir)))
        };
        if !has(export, |path| extension(path) == "json") {
            0.0
        } else if has(export, |path| {
            media(path) || base_name(path) == "Journal.json"
        }) {
            0.8
        } else {
            0.1
        }
    },
    read,
};

/// The folders of files, and what an entry calls them.
const MEDIA: [(&str, &str); 4] = [
    ("photos", "photos"),
    ("videos", "videos"),
    ("audios", "audios"),
    ("pdfs", "pdfAttachments"),
];

/// A first line longer than this is no title.
const TITLE: usize = 120;

fn read(export: &mut Export, report: &mut Report) -> Model {
    let journals = paths(export, |path| {
        extension(path) == "json" && !path.contains("/photos/")
    });
    let folder = |path: &String| Folder {
        key: path.clone(),
        parent: None,
        name: stem(path).to_owned(),
    };
    let folders: Vec<Folder> = if journals.len() > 1 {
        journals.iter().map(folder).collect()
    } else {
        Vec::new()
    };
    let mut notes: Vec<Note> = Vec::new();
    for journal in &journals {
        let Some(json) = json(export, journal, report) else {
            continue;
        };
        for entry in items(&json["entries"]) {
            let key = entry["uuid"].as_str().map(str::to_owned);
            notes.push(Note {
                key: key.unwrap_or_else(|| format!("{journal}:{}", notes.len())),
                folder: (!folders.is_empty()).then(|| journal.clone()),
                ..note(entry, dir_name(journal), export, report)
            });
        }
    }
    Model { folders, notes }
}

fn time(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) => rounded(number.as_f64()?),
        Value::String(text) => dates::any(&re!(r"(\.\d{3})\d+").replace(text, "$1")),
        _ => None,
    }
}

fn note(entry: &Value, dir: &str, export: &Export, report: &mut Report) -> Note {
    let mut files = NoteFiles::default();
    // the files by the id the text has for them, and whether it shows them
    let mut media: HashMap<&str, (String, bool)> = HashMap::new();
    for (folder, name) in MEDIA {
        for item in items(&entry[name]) {
            let (Some(id), Some(md5)) = (item["identifier"].as_str(), item["md5"].as_str()) else {
                continue;
            };
            let start = if dir.is_empty() {
                format!("{folder}/{md5}")
            } else {
                format!("{dir}/{folder}/{md5}")
            };
            let Some(found) = export.paths().iter().find(|path| path.starts_with(&start)) else {
                continue;
            };
            // a PDF says its own name
            let own = item["pdfName"].as_str().filter(|name| !name.is_empty());
            let name = files.add_as(found, own.unwrap_or_else(|| base_name(found)));
            media.insert(id, (name, folder == "photos"));
        }
    }
    let text = unix_lines(&said(&entry["text"]));
    let (first, rest) = text.split_once('\n').unwrap_or((&text, ""));
    let (title, body) = match take_heading(&text) {
        (Some(title), body) => (title.to_owned(), body),
        _ if wide_len(first) > TITLE => {
            let start = crate::text::start(first, TITLE);
            (start.to_owned(), text.as_str())
        }
        _ => (first.to_owned(), rest.trim_start_matches('\n')),
    };
    let moment = re!(r"!\[([^\]]*)\]\(dayone-moment:/*(?:\w+/)?([\w-]+)\)");
    let body = moment.replace_all(body, |found: &Captures| {
        let (alt, id) = (&found[1], &found[2]);
        match media.get(id) {
            Some((name, true)) => format!("![{alt}]({})", file_ref(name)),
            Some((name, false)) => {
                let label = if alt.is_empty() { name } else { alt };
                format!("[{label}]({})", file_ref(name))
            }
            None => {
                report.of(&title, WarningKind::FileMissing, id);
                String::new()
            }
        }
    });
    Note {
        body: body.into_owned(),
        title: title.clone(),
        tags: items(&entry["tags"]).iter().map(said).collect(),
        created: time(&entry["creationDate"]),
        updated: time(&entry["modifiedDate"]),
        pinned: is_true(&entry["starred"]),
        files: files.files,
        ..Note::default()
    }
}
