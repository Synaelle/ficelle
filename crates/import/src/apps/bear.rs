// SPDX-License-Identifier: AGPL-3.0-or-later

//! Bear: a backup (`.bear2bk`, a zip of `.textbundle` folders), or notes
//! exported as text bundles or Markdown. A bundle has the text, `info.json`
//! with dates, pin, trash and archive, and its files in `assets`. Tags are in
//! the text, `#tag`, `#a/b` and `#two words#`.

use std::collections::HashMap;

use serde_json::Value;

use super::markdown::{Family, Own, inline_tags, read_family};
use super::{Importer, has, paths};
use crate::dates;
use crate::export::{Export, base_name, dir_name, is_hidden};
use crate::links::is_markdown;
use crate::model::{Model, Report, WarningKind};
use crate::text::{group, is_space, re, replace_where, start, trim, unix_lines};

pub(super) const IMPORTER: Importer = Importer {
    id: "bear",
    app: "Bear",
    folder: true,
    file: true,
    endings: &["bear2bk", "bearbk", "zip", "textbundle"],
    path_keys: false,
    from_html: false,
    empty_folders: false,
    sure: |export| {
        if re!(r"(?i)\.bear2?bk$").is_match(export.name()) {
            0.95
        } else if has(export, in_bundle) {
            0.9
        } else {
            0.0
        }
    },
    read,
};

/// Whether an entry is the text of a bundle.
fn in_bundle(path: &str) -> bool {
    re!(r"(?i)\.textbundle/text\.(markdown|md|txt)$").is_match(path)
}

/// What `info.json` says of a note.
#[derive(Default)]
struct Info {
    created: Option<i64>,
    updated: Option<i64>,
    pinned: Option<bool>,
    trashed: bool,
    archived: bool,
    id: Option<String>,
}

/// Seconds since 2001, where Apple counts from, or a date.
fn time(value: &Value) -> Option<i64> {
    const FROM_2001: f64 = 978_307_200.0;
    match value {
        Value::Number(seconds) => super::rounded((seconds.as_f64()? + FROM_2001) * 1000.0),
        Value::String(text) => dates::any(text),
        _ => None,
    }
}

fn read_info(export: &mut Export, text: &str) -> Info {
    let path = format!("{}/info.json", dir_name(text));
    let json = export.text(&path, None).ok();
    let json: Option<Value> = json.and_then(|json| serde_json::from_str(&json).ok());
    let Some(json) = json else {
        return Info::default();
    };
    let bear = &json["net.shinyfrog.bear"];
    let flag = |name: &str| match &bear[name] {
        Value::Bool(on) => *on,
        Value::Number(on) => on.as_f64() == Some(1.0),
        on => on == "1",
    };
    Info {
        created: time(&bear["creationDate"]),
        updated: time(&bear["modificationDate"]),
        pinned: Some(flag("pinned")),
        trashed: flag("trashed"),
        archived: flag("archived"),
        id: bear["uniqueIdentifier"].as_str().map(str::to_owned),
    }
}

/// The tags of a text, `#two words#` last.
fn tags(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    // taken out first, or `#two words#` would be the tag `two` as well
    let named = re!(r"(?m)(^|\s)#([^\s#][^#\n]*?[^\s#])#");
    let rest = replace_where(text, named, |found, after| {
        if !after.is_empty() && !after.starts_with(is_space) {
            return None;
        }
        let tag = group(found, 2);
        if !tag.contains(' ') {
            return Some(found[0].to_owned());
        }
        words.push(tag.to_owned());
        Some(found[1].to_owned())
    });
    let mut tags = inline_tags(&rest);
    tags.append(&mut words);
    tags
}

fn own(text: &str, info: Option<&Info>, report: &mut Report) -> Own {
    // what Bear leaves after a picture for its size
    let text = re!(r"<!--\s*\{[^}]*\}\s*-->").replace_all(text, "");
    let mut underlined = false;
    // a single tilde underlines there, two strike as everywhere
    let text = replace_where(&text, re!(r"(^|[^~])~([^~\n]+)~"), |found, after| {
        (!after.starts_with('~')).then(|| {
            underlined = true;
            format!("{}{}", &found[1], &found[2])
        })
    });
    if underlined {
        report.add(WarningKind::Simplified, "underline");
    }
    let mut tags = tags(&text);
    if info.is_some_and(|info| info.archived) {
        tags.push("archived".to_owned());
    }
    Own {
        text: Some(text),
        title: None,
        tags,
        created: info.and_then(|info| info.created),
        updated: info.and_then(|info| info.updated),
        pinned: info.and_then(|info| info.pinned),
        trashed: info.is_some_and(|info| info.trashed),
        key: info.and_then(|info| info.id.clone()),
    }
}

fn read(export: &mut Export, report: &mut Report) -> Model {
    let notes = paths(export, |path| {
        let alone = is_markdown(path) && !path.contains(".textbundle/");
        (in_bundle(path) || alone) && !is_hidden(path)
    });
    let mut infos = HashMap::new();
    let mut aliases = Vec::new();
    for path in &notes {
        if in_bundle(path) {
            infos.insert(path.as_str(), read_info(export, path));
        }
        // links name a note by its title
        let text = unix_lines(&export.text(path, None).unwrap_or_default());
        if let Some(title) = re!(r"(?m)^#\s+(.+)$").captures(start(&text, 2000)) {
            aliases.push((trim(&title[1]).to_owned(), path.clone()));
        }
    }
    let family = Family {
        // Bear has no folders
        folders: Vec::new(),
        title_of: |path| {
            let name = if in_bundle(path) {
                dir_name(path)
            } else {
                path
            };
            let ending = re!(r"(?i)\.(textbundle|md|markdown)$");
            ending.replace(base_name(name), "").into_owned()
        },
        aliases,
        prepare: &|text, path, report| own(text, infos.get(path), report),
        ..Family::new(notes.clone(), |_| true)
    };
    read_family(export, family, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_of_two_words_are_no_headings() {
        assert_eq!(
            tags("#one and #two words# but # heading"),
            ["one", "two words"]
        );
    }
}
