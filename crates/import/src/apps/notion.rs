// SPDX-License-Identifier: AGPL-3.0-or-later

//! Notion's exports, as "Markdown & CSV" or as HTML: a zip, with zips inside
//! for a large workspace, of pages named `Title <32 hex digits>`, each page's
//! subpages in a folder of the same name and databases as CSV beside a
//! folder of their rows. The digits are the page's key. A page's title is its
//! first heading, since file names are cut short, and the lines under it are
//! its properties.

use std::collections::HashSet;

use super::markdown::{Family, Own, folder_of, in_tree_order, read_family};
use super::{Importer, notion_html, paths};
use crate::dates;
use crate::export::{Export, base_name, dirs_above, extension, stem, without_extension};
use crate::front::take_heading;
use crate::links::is_markdown;
use crate::model::{Folder, Model, Report, WarningKind};
use crate::text::{re, trim};

pub(super) const IMPORTER: Importer = Importer {
    id: "notion",
    app: "Notion",
    folder: true,
    file: true,
    endings: &["zip"],
    path_keys: false,
    from_html: false,
    empty_folders: false,
    sure: |export| {
        if notes(export).next().is_some() || notion_html::notes(export).next().is_some() {
            0.9
        } else {
            0.0
        }
    },
    read: |export, report| {
        let markdown = notes(export).count();
        // whichever the export has more of
        if notion_html::notes(export).count() > markdown {
            notion_html::read(export, report)
        } else {
            read(export, report)
        }
    },
};

/// The pages in Markdown.
fn notes(export: &Export) -> impl Iterator<Item = &String> {
    let paths = export.paths().iter();
    paths.filter(|path| is_markdown(path) && id(path).is_some())
}

/// Where the id at the end of a name starts, at the space before it.
fn id_at(name: &str) -> Option<usize> {
    re!(r"(?i)\s[0-9a-f]{32}$").find(name).map(|id| id.start())
}

/// The id at the end of the name of a page.
pub(super) fn id(path: &str) -> Option<String> {
    let name = stem(path);
    id_at(name).map(|at| trim(&name[at..]).to_lowercase())
}

/// A name without its id.
pub(super) fn without_id(name: &str) -> &str {
    match trim(&name[..id_at(name).unwrap_or(name.len())]) {
        "" => name,
        own => own,
    }
}

fn read(export: &mut Export, report: &mut Report) -> Model {
    let notes = paths(export, |path| {
        let table = extension(path) == "csv" && !path.to_lowercase().ends_with("_all.csv");
        (is_markdown(path) || table) && id(path).is_some()
    });
    let folders = folders(&notes);
    let kept: HashSet<String> = super::markdown::keys(&folders);
    let family = Family {
        folders,
        folder_of: Some(&|path| folder_of_page(path, &kept)),
        title_of: |path| without_id(stem(path)).to_owned(),
        prepare: &own,
        ..Family::new(notes, |_| true)
    };
    read_family(export, family, report)
}

/// The folders of the pages. The zips an export is split into are none.
pub(super) fn folders(notes: &[String]) -> Vec<Folder> {
    let above = notes.iter().flat_map(|path| dirs_above(path));
    let zip = |dir: &str| base_name(dir).to_lowercase().ends_with(".zip");
    let dirs = in_tree_order(above.filter(|dir| !zip(dir)));
    let kept: HashSet<String> = dirs.iter().map(|&dir| dir.to_owned()).collect();
    let folders = dirs.into_iter().map(|dir| Folder {
        key: dir.to_owned(),
        parent: folder_of(dir, &kept),
        name: without_id(base_name(dir)).to_owned(),
    });
    folders.collect()
}

/// The folder a page is in: that of its own subpages if it has some, so that
/// the two are one.
pub(super) fn folder_of_page(path: &str, kept: &HashSet<String>) -> Option<String> {
    let own = without_extension(path);
    if kept.contains(own) {
        Some(own.to_owned())
    } else {
        folder_of(path, kept)
    }
}

fn own(text: &str, path: &str, report: &mut Report) -> Own {
    let key = id(path);
    if extension(path) == "csv" {
        let title = without_id(stem(path)).to_owned();
        report.of(&title, WarningKind::Simplified, "database");
        return Own {
            text: Some(table(&csv(text))),
            title: Some(title),
            key: key.map(|key| format!("csv:{key}")),
            ..Own::default()
        };
    }
    let (title, body) = take_heading(text);
    Own {
        title: title.map(str::to_owned),
        key,
        ..properties(body)
    }
}

/// The rows of a CSV file, empty ones left out.
fn csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '"' if quoted => {
                quoted = letters.next_if_eq(&'"').is_some();
                if quoted {
                    cell.push('"');
                }
            }
            _ if quoted => cell.push(letter),
            '"' => quoted = true,
            ',' => row.push(std::mem::take(&mut cell)),
            '\n' | '\r' => {
                if letter == '\r' {
                    letters.next_if_eq(&'\n');
                }
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            _ => cell.push(letter),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows.retain(|row| row.iter().any(|cell| !trim(cell).is_empty()));
    rows
}

/// Rows as a table, as wide as the first of them.
fn table(rows: &[Vec<String>]) -> String {
    let Some(head) = rows.first() else {
        return String::new();
    };
    let line = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
    let mut lines = Vec::with_capacity(rows.len() + 1);
    for row in rows {
        let cells = (0..head.len()).map(|at| {
            let text = row.get(at).map_or("", String::as_str);
            let text = text
                .replace('\\', "\\\\")
                .replace('|', "\\|")
                .replace('\n', " ");
            match trim(&text) {
                "" => " ".to_owned(),
                text => text.to_owned(),
            }
        });
        lines.push(line(cells.collect()));
    }
    lines.insert(1, line(vec!["---".to_owned(); head.len()]));
    lines.join("\n")
}

/// The date of a property, `January 15, 2024 10:30 AM (GMT+1)` say.
pub(super) fn date(value: &str) -> Option<i64> {
    dates::any(&re!(r"\s*\([^)]*\)$").replace(value, ""))
}

// the names people and Notion give to these properties
const CREATED: [&str; 4] = ["created", "created time", "date created", "created at"];
const EDITED: [&str; 5] = [
    "last edited time",
    "last edited",
    "edited",
    "updated",
    "last updated",
];
const TAGS: [&str; 5] = ["tag", "tags", "label", "labels", "keywords"];

/// The `Key: Value` lines under the title of a page, as a list, and what
/// they say of the note.
fn properties(body: &str) -> Own {
    let text = body.trim_start_matches('\n');
    let mut rest = text;
    let mut tags = Vec::new();
    let mut found = Vec::new();
    while !rest.is_empty() {
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        let Some(line) = re!(r"^([^:*#>\-\[`|]{1,40}): (.+)$").captures(line) else {
            break;
        };
        found.push((trim(&line[1]).to_owned(), trim(&line[2]).to_owned()));
        rest = after;
    }
    let is = |name: &str, names: &[&str]| names.contains(&name.to_lowercase().as_str());
    let date_of = |names: &[&str]| {
        let own = found.iter().find(|(name, _)| is(name, names));
        own.and_then(|(_, value)| date(value))
    };
    for (_, value) in found.iter().filter(|(name, _)| is(name, &TAGS)) {
        let names = value.split(',').map(trim).filter(|tag| !tag.is_empty());
        tags.extend(names.map(str::to_owned));
    }
    let list = found
        .iter()
        .map(|(name, value)| format!("- **{name}:** {value}"));
    let list: Vec<String> = list.collect();
    Own {
        text: Some(if list.is_empty() {
            body.to_owned()
        } else {
            format!("{}\n\n{}", list.join("\n"), rest.trim_start_matches('\n'))
        }),
        tags,
        created: date_of(&CREATED),
        updated: date_of(&EDITED),
        ..Own::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_keeps_quotes_and_line_breaks_in_cells() {
        let rows = csv("a,\"b \"\"c\"\"\nd\",e\r\n\n1,2,3");
        assert_eq!(rows, [["a", "b \"c\"\nd", "e"], ["1", "2", "3"]]);
        let rows = [["a|b"], ["x"]].map(|row| row.map(str::to_owned).to_vec());
        assert_eq!(table(&rows), "| a\\|b |\n| --- |\n| x |");
        assert_eq!(table(&[]), "");
    }

    #[test]
    fn lines_with_a_name_are_properties_and_lists_are_not() {
        let own = properties("Just text: with a colon later");
        assert_eq!(
            own.text.as_deref(),
            Some("- **Just text:** with a colon later\n\n")
        );
        let own = properties("- list: item");
        assert_eq!(own.text.as_deref(), Some("- list: item"));
        assert!(own.tags.is_empty());
    }
}
