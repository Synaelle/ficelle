// SPDX-License-Identifier: AGPL-3.0-or-later

//! Standard Notes: a decrypted backup, alone or in its zip. Tags list the
//! notes they are on. Files are not in it.

use std::collections::{BTreeSet, HashMap};

use serde_json::Value;

use super::{Importer, date, is_true, items, json, lexical, said};
use crate::export::{Export, base_name, extension};
use crate::model::{Model, Note, Report, WarningKind};
use crate::text::unix_lines;

pub(super) const IMPORTER: Importer = Importer {
    id: "standard-notes",
    app: "Standard Notes",
    folder: false,
    file: true,
    endings: &["txt", "json", "zip"],
    path_keys: false,
    from_html: false,
    empty_folders: false,
    sure: |export| if file(export).is_some() { 0.9 } else { 0.0 },
    read,
};

fn file(export: &Export) -> Option<String> {
    let backup = |path: &&String| {
        base_name(path).to_lowercase().contains("standard notes")
            && matches!(extension(path).as_str(), "txt" | "json")
    };
    export.paths().iter().find(backup).cloned()
}

fn read(export: &mut Export, report: &mut Report) -> Model {
    let path = file(export);
    let json = path.and_then(|path| json(export, &path, report));
    let json = json.unwrap_or_default();
    let all = || {
        items(&json["items"])
            .iter()
            .filter(|item| !is_true(&item["deleted"]))
    };

    let mut tags: HashMap<&str, Vec<String>> = HashMap::new();
    for tag in all().filter(|item| item["content_type"] == "Tag") {
        for note in items(&tag["content"]["references"]) {
            if let Some(id) = note["uuid"].as_str() {
                tags.entry(id)
                    .or_default()
                    .push(said(&tag["content"]["title"]));
            }
        }
    }
    let mut notes: Vec<Note> = Vec::new();
    for item in all() {
        let id = item["uuid"].as_str();
        let content = &item["content"];
        match item["content_type"].as_str() {
            Some("Note") if content.is_string() => {
                report.add(WarningKind::Encrypted, id.unwrap_or_default());
            }
            Some("Note") => {
                let own = id.and_then(|id| tags.get(id)).cloned().unwrap_or_default();
                let key = id.map_or_else(|| notes.len().to_string(), str::to_owned);
                notes.push(Note {
                    key,
                    ..note(item, own, report)
                });
            }
            Some("SN|FileItem") if !content.is_string() => {
                let name = content["name"].as_str().or(id);
                report.add(WarningKind::FileMissing, name.unwrap_or_default());
            }
            _ => {}
        }
    }
    Model {
        folders: Vec::new(),
        notes,
    }
}

fn note(item: &Value, mut tags: Vec<String>, report: &mut Report) -> Note {
    let content = &item["content"];
    let title = said(&content["title"]);
    let mut body = said(&content["text"]);
    if content["noteType"] == "super" {
        if let Ok(document) = serde_json::from_str::<Value>(&body) {
            let mut unknown = BTreeSet::new();
            body = lexical::markdown(&document["root"], &mut unknown);
            for name in unknown {
                report.of(&title, WarningKind::Simplified, name);
            }
        } else {
            report.of(&title, WarningKind::Unreadable, "");
        }
    }
    let app = &content["appData"]["org.standardnotes.sn"];
    if is_true(&app["archived"]) {
        tags.push("archived".to_owned());
    }
    Note {
        title,
        body: unix_lines(&body),
        tags,
        created: date(&item["created_at"]),
        updated: date(&app["client_updated_at"]).or_else(|| date(&item["updated_at"])),
        pinned: is_true(&app["pinned"]),
        trashed: is_true(&content["trashed"]),
        ..Note::default()
    }
}
