// SPDX-License-Identifier: AGPL-3.0-or-later

//! Google Keep, from Google Takeout. `Takeout/Keep` has a `.json` for each
//! note, with its text or its checklist, and its files beside it, whose
//! ending can be another than the one the note says (`.jpg` for `.jpeg`).

use std::collections::HashMap;

use serde_json::Value;

use super::{Importer, has, is_true, items, json, paths, rounded, said};
use crate::dom;
use crate::export::{Export, base_name, dir_name, extension, without_extension};
use crate::links::NoteFiles;
use crate::model::{Model, Note, Report, WarningKind, file_ref};
use crate::text::{re, trim};

pub(super) const IMPORTER: Importer = Importer {
    id: "keep",
    app: "Google Keep",
    folder: true,
    file: true,
    endings: &["zip", "tgz"],
    path_keys: true,
    from_html: true,
    empty_folders: false,
    sure: |export| if has(export, is_note) { 0.95 } else { 0.0 },
    read,
};

fn is_note(path: &str) -> bool {
    re!(r"(?i)(^|/)Keep/[^/]+\.json$").is_match(path)
        && !path.to_lowercase().ends_with("labels.json")
}

/// The files beside the notes, by their path and by it without its ending.
struct Beside {
    whole: HashMap<String, String>,
    stems: HashMap<String, String>,
}

impl Beside {
    fn new(export: &Export) -> Self {
        let mut own = Self {
            whole: HashMap::new(),
            stems: HashMap::new(),
        };
        for path in export.paths() {
            own.whole.insert(path.clone(), path.clone());
            if extension(path) != "json" {
                let stem = without_extension(path).to_owned();
                own.stems.entry(stem).or_insert_with(|| path.clone());
            }
        }
        own
    }

    /// The file a note in `dir` names.
    fn find(&self, dir: &str, name: &str) -> Option<&String> {
        let inside = |name: &str| {
            if dir.is_empty() {
                name.to_owned()
            } else {
                format!("{dir}/{name}")
            }
        };
        let whole = self.whole.get(&inside(name));
        whole.or_else(|| self.stems.get(&inside(without_extension(base_name(name)))))
    }
}

fn read(export: &mut Export, report: &mut Report) -> Model {
    let beside = Beside::new(export);
    let own = paths(export, is_note);
    let mut notes = Vec::with_capacity(own.len());
    for (done, path) in own.iter().enumerate() {
        report.progress(done, own.len());
        if let Some(keep) = json(export, path, report) {
            notes.push(note(&keep, path, &beside, report));
        }
    }
    report.progress(own.len(), own.len());
    Model {
        folders: Vec::new(),
        notes,
    }
}

/// Microseconds, as Google counts.
fn time(value: &Value) -> Option<i64> {
    let micros = value.as_f64().or_else(|| value.as_str()?.parse().ok());
    rounded(micros.filter(|micros| *micros != 0.0)? / 1000.0)
}

fn note(keep: &Value, path: &str, beside: &Beside, report: &mut Report) -> Note {
    let title = trim(&said(&keep["title"])).to_owned();
    let mut parts = Vec::new();
    let list = items(&keep["listContent"]);
    let (html, text) = (said(&keep["textContentHtml"]), said(&keep["textContent"]));
    if !list.is_empty() {
        let lines = list.iter().map(|item| {
            let tick = if is_true(&item["isChecked"]) {
                'x'
            } else {
                ' '
            };
            format!("- [{tick}] {}", said(&item["text"]).replace('\n', " "))
        });
        parts.push(lines.collect::<Vec<_>>().join("\n"));
    } else if !html.is_empty() {
        parts.push(dom::markdown(dom::body(&html), &title, report));
    } else if !text.is_empty() {
        // line breaks stay as they were typed
        parts.push(text.replace('\n', "  \n"));
    }
    let mut files = NoteFiles::default();
    for attachment in items(&keep["attachments"]) {
        let named = said(&attachment["filePath"]);
        let Some(entry) = beside.find(dir_name(path), &named) else {
            report.of(&title, WarningKind::FileMissing, named);
            continue;
        };
        let name = files.add(entry);
        let picture = said(&attachment["mimetype"]).starts_with("image/")
            || matches!(
                extension(entry).as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp"
            );
        let address = file_ref(&name);
        parts.push(if picture {
            format!("![]({address})")
        } else {
            format!("[{name}]({address})")
        });
    }
    // the links Keep found in the text
    let links = items(&keep["annotations"]).iter().filter_map(|link| {
        let url = link["url"].as_str().filter(|url| !url.is_empty())?;
        let title = link["title"].as_str().filter(|title| !title.is_empty());
        Some(format!("- [{}]({url})", title.unwrap_or(url)))
    });
    let links: Vec<String> = links.collect();
    if !links.is_empty() {
        parts.push(links.join("\n"));
    }
    let labels = items(&keep["labels"])
        .iter()
        .map(|label| said(&label["name"]));
    let mut tags: Vec<String> = labels.filter(|name| !name.is_empty()).collect();
    if is_true(&keep["isArchived"]) {
        tags.push("archived".to_owned());
    }
    Note {
        key: base_name(path).to_owned(),
        title,
        body: parts.join("\n\n"),
        tags,
        created: time(&keep["createdTimestampUsec"]),
        updated: time(&keep["userEditedTimestampUsec"]),
        pinned: is_true(&keep["isPinned"]),
        trashed: is_true(&keep["isTrashed"]),
        files: files.files,
        ..Note::default()
    }
}
