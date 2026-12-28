// SPDX-License-Identifier: AGPL-3.0-or-later

//! Logseq, from the folder of the graph: pages and journals as outlines,
//! `key:: value` properties, pages linked by name (`a/b` is in `a___b.md`),
//! `#[[tags]]`, tasks, and references to blocks by their id, which become
//! the text of the block.

use std::collections::HashMap;

use regex::Captures;

use super::markdown::{Family, Own, read_family};
use super::{Importer, has, paths};
use crate::dates::Moment;
use crate::export::{Export, base_name, dirs_above, extension, stem};
use crate::model::{Folder, Model, Report, WarningKind};
use crate::text::{decoded, group, re, trim, unix_lines};

pub(super) const IMPORTER: Importer = Importer {
    id: "logseq",
    app: "Logseq",
    folder: true,
    file: true,
    endings: &["zip"],
    path_keys: true,
    from_html: false,
    empty_folders: false,
    sure: |export| {
        if has(export, |path| {
            re!(r"(^|/)logseq/config\.edn$").is_match(path)
        }) {
            0.95
        } else if has(export, |path| {
            re!(r"(^|/)journals/\d{4}_\d{2}_\d{2}\.md$").is_match(path)
        }) {
            0.6
        } else {
            0.0
        }
    },
    read,
};

fn is_page(path: &str) -> bool {
    re!(r"(?i)^(?:.*/)?(pages|journals)/[^/]+\.md$").is_match(path) && !is_own(path)
}

/// The app's own files: settings, backups and older versions.
fn is_own(path: &str) -> bool {
    dirs_above(path).any(|dir| matches!(base_name(dir), "logseq" | ".recycle"))
}

/// The day of a journal as its file says it, `2025_10_27.md`.
fn day(path: &str) -> Option<[i64; 3]> {
    let found = re!(r"(\d{4})[_-](\d{2})[_-](\d{2})\.md$").captures(base_name(path))?;
    let number = |index| group(&found, index).parse().unwrap_or(0);
    is_journal(path).then(|| [number(1), number(2), number(3)])
}

fn is_journal(path: &str) -> bool {
    re!(r"(?i)(^|/)journals/[^/]+$").is_match(path)
}

/// The name of a page.
fn page_name(path: &str) -> String {
    match day(path) {
        Some([year, month, day]) => format!("{year}-{month:02}-{day:02}"),
        None => decoded(&stem(path).replace("___", "/")),
    }
}

/// The other names of a journal's page: people pick how its date is written.
fn day_names([year, month, day]: [i64; 3]) -> [String; 3] {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let index = usize::try_from(month - 1).unwrap_or(usize::MAX);
    let name = MONTHS.get(index).unwrap_or(&"");
    let end = match (day % 10, day) {
        (1, day) if day != 11 => "st",
        (2, day) if day != 12 => "nd",
        (3, day) if day != 13 => "rd",
        _ => "th",
    };
    [
        format!("{name} {day}{end}, {year}"),
        format!("{year}/{month:02}/{day:02}"),
        format!("{year}_{month:02}_{day:02}"),
    ]
}

/// The names in `a, [[b c]], #d`.
fn names(value: &str) -> Vec<String> {
    let names = value.split(',').map(|name| {
        let name = trim(name);
        let name = name.strip_prefix('#').unwrap_or(name);
        let inside = name.strip_prefix("[[").and_then(|n| n.strip_suffix("]]"));
        trim(inside.unwrap_or(name))
    });
    names
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The first line of each block that has an id.
fn blocks(export: &mut Export, pages: &[String]) -> HashMap<String, String> {
    let mut blocks = HashMap::new();
    for path in pages {
        let text = unix_lines(&export.text(path, None).unwrap_or_default());
        let mut last = String::new();
        for line in text.split('\n') {
            if let Some(id) = re!(r"(?i)^\s*id:: ([0-9a-f-]{36})\s*$").captures(line) {
                blocks.insert(id[1].to_lowercase(), last.clone());
            } else if re!(r"^\s*- ").is_match(line) {
                let line = re!(r"^\s*- (TODO|DONE|LATER|NOW|DOING) ").replace(line, "");
                last = re!(r"^\s*- ").replace(&line, "").into_owned();
            }
        }
    }
    blocks
}

/// Takes tables out of the lists they are in, where they would stay text.
fn lift_tables(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut lines = text.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        let own = line.trim_start_matches([' ', '\t']);
        let indent = &line[..line.len() - own.len()];
        let Some(first) = own
            .strip_prefix("- ")
            .filter(|row| row.starts_with('|') && row.ends_with('\n'))
        else {
            out.push_str(line);
            continue;
        };
        let in_table = |line: &&str| {
            line.strip_prefix(indent).is_some_and(|rest| {
                let row = rest.trim_start_matches([' ', '\t']);
                row.len() < rest.len() && row.starts_with('|')
            })
        };
        out.push('\n');
        out.push_str(trim(first));
        while let Some(row) = lines.next_if(in_table) {
            out.push('\n');
            out.push_str(trim(row));
        }
        out.push_str("\n\n");
    }
    out
}

/// The text of a page as plain Markdown, and the tags it has.
fn clean(
    text: &str,
    title: &str,
    blocks: &HashMap<String, String>,
    report: &mut Report,
) -> (String, Vec<String>) {
    let mut tags = Vec::new();
    // the properties of blocks are for the app: ids, what is folded
    let text = re!(r"(?m)^[ \t]*[\w-]+:: .*(?:\n|$)").replace_all(text, |found: &Captures| {
        if let Some(own) = re!(r"^\s*tags:: (.*)$").captures(found[0].trim_end()) {
            tags.extend(names(&own[1]));
        }
        ""
    });
    let text = lift_tables(&text);
    let text = re!(r"(?m)^(\s*- )(?:TODO|LATER|NOW|DOING|WAITING) ").replace_all(&text, "$1[ ] ");
    let text = re!(r"(?m)^(\s*- )DONE ").replace_all(&text, "$1[x] ");
    let text = re!(r"(?m)^(\s*- )CANCELL?ED (.*)$").replace_all(&text, "$1~~$2~~");
    let block = re!(r"(?i)\{\{embed \(\(([0-9a-f-]{36})\)\)\}\}|\(\(([0-9a-f-]{36})\)\)");
    let text = block.replace_all(&text, |found: &Captures| {
        let id = found.get(1).or(found.get(2)).map_or("", |id| id.as_str());
        blocks.get(&id.to_lowercase()).cloned().unwrap_or_else(|| {
            report.of(title, WarningKind::LinkMissing, &found[0]);
            String::new()
        })
    });
    let text = re!(r"\{\{embed \[\[([^\]]+)\]\]\}\}").replace_all(&text, "[[$1]]");
    let text = re!(r"\{\{[^}\n]*\}\}").replace_all(&text, |found: &Captures| {
        report.of(title, WarningKind::Dropped, &found[0]);
        ""
    });
    let text = re!(r"(^|\s)#\[\[([^\]\n]+)\]\]").replace_all(&text, |found: &Captures| {
        tags.push(found[2].to_owned());
        format!("{}[[{}]]", &found[1], &found[2])
    });
    (text.into_owned(), tags)
}

fn own(text: &str, path: &str, blocks: &HashMap<String, String>, report: &mut Report) -> Own {
    // the lines at the top of a page are its properties
    let mut rest = text;
    let (mut title, mut tags, mut alias) = (String::new(), String::new(), String::new());
    while !rest.is_empty() {
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        let Some(found) = re!(r"^\s*(?:- )?([\w-]+):: ?(.*)$").captures(line) else {
            break;
        };
        let value = trim(&found[2]);
        match found[1].to_lowercase().as_str() {
            "title" => value.clone_into(&mut title),
            "tags" => value.clone_into(&mut tags),
            "alias" => value.clone_into(&mut alias),
            _ => {}
        }
        rest = after;
    }
    if title.is_empty() {
        title = page_name(path);
    }
    if !alias.is_empty() {
        report.of(&title, WarningKind::Dropped, format!("alias:: {alias}"));
    }
    let (text, more) = clean(rest, &title, blocks, report);
    let text = re!(r"(?m)^\s*-\s*$").replace_all(&text, "");
    let text = re!(r"\n{3,}").replace_all(&text, "\n\n");
    Own {
        text: Some(text.into_owned()),
        title: Some(title),
        tags: [names(&tags), more].concat(),
        created: day(path).and_then(|day| Moment::of(&day).local()),
        ..Own::default()
    }
}

fn read(export: &mut Export, report: &mut Report) -> Model {
    let pages = paths(export, is_page);
    for path in paths(export, |path| extension(path) == "org" && !is_own(path)) {
        report.add(WarningKind::Unreadable, path);
    }
    let blocks = blocks(export, &pages);
    let mut aliases = Vec::new();
    for path in &pages {
        aliases.push((page_name(path), path.clone()));
        if let Some(day) = day(path) {
            aliases.extend(day_names(day).map(|name| (name, path.clone())));
        }
    }
    let journals = pages.iter().any(|path| is_journal(path)).then(|| Folder {
        key: "journals".to_owned(),
        parent: None,
        name: "Journals".to_owned(),
    });
    let family = Family {
        folders: journals.into_iter().collect(),
        folder_of: Some(&|path| is_journal(path).then(|| "journals".to_owned())),
        inline_tags: true,
        title_of: page_name,
        aliases,
        prepare: &|text, path, report| own(text, path, &blocks, report),
        ..Family::new(pages, |_| true)
    };
    read_family(export, family, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_pages_are_read_from_their_files() {
        assert_eq!(page_name("pages/a%3Fb___c.md"), "a?b/c");
        assert_eq!(page_name("journals/2025_10_27.md"), "2025-10-27");
        assert_eq!(
            day_names([2025, 10, 27]),
            ["Oct 27th, 2025", "2025/10/27", "2025_10_27"]
        );
        assert_eq!(names("a, [[b c]], #d,"), ["a", "b c", "d"]);
    }

    #[test]
    fn text_it_does_not_know_is_kept() {
        let mut progress = |_, _| {};
        let mut report = Report::new(&mut progress);
        let text = "- NOW write\n- CANCELED old plan";
        let (text, _) = clean(text, "t", &HashMap::new(), &mut report);
        assert_eq!(text, "- [ ] write\n- ~~old plan~~");
    }

    #[test]
    fn a_table_leaves_the_list_it_is_in() {
        let text = "- beds\n\t- | a | b |\n\t  | --- | --- |\n\t  | 1 | 2 |\n- after";
        assert_eq!(
            lift_tables(text),
            "- beds\n\n| a | b |\n| --- | --- |\n| 1 | 2 |\n\n- after"
        );
        assert_eq!(lift_tables("- | alone |"), "- | alone |");
    }
}
