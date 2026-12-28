// SPDX-License-Identifier: AGPL-3.0-or-later

//! Roam Research's JSON export: pages of nested blocks, which become nested
//! lists, with references to blocks replaced by what they say.

use std::collections::HashMap;
use std::fmt;

use regex::Captures;
use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, Visitor};

use super::markdown::inline_tags;
use super::{Importer, has, paths, rounded};
use crate::export::{Export, extension};
use crate::model::{Model, Note, Report, WarningKind};
use crate::text::re;

pub(super) const IMPORTER: Importer = Importer {
    id: "roam",
    app: "Roam Research",
    folder: false,
    file: true,
    endings: &["json", "zip"],
    path_keys: false,
    from_html: false,
    empty_folders: false,
    sure: |export| {
        if has(export, |path| extension(path) == "json") {
            0.2
        } else {
            0.0
        }
    },
    read,
};

/// A page or a block.
#[derive(Default)]
struct Block {
    title: Option<String>,
    text: String,
    id: Option<String>,
    created: Option<i64>,
    updated: Option<i64>,
    children: Vec<Block>,
    /// Its text comes after its children in the file. The first tag of a
    /// page is its folder, so their order counts.
    text_last: bool,
}

/// Reads the next value as a time, in milliseconds.
fn time<'de, A: MapAccess<'de>>(map: &mut A) -> Result<Option<i64>, A::Error> {
    Ok(map.next_value::<Option<f64>>()?.and_then(rounded))
}

impl<'de> Deserialize<'de> for Block {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        struct Fields;
        impl<'de> Visitor<'de> for Fields {
            type Value = Block;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a page or a block")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Block, A::Error> {
                let mut block = Block::default();
                while let Some(name) = map.next_key::<String>()? {
                    match name.as_str() {
                        "title" => block.title = map.next_value()?,
                        "string" => {
                            block.text = map.next_value::<Option<String>>()?.unwrap_or_default();
                            block.text_last = !block.children.is_empty();
                        }
                        "uid" => block.id = map.next_value()?,
                        "create-time" => block.created = time(&mut map)?,
                        "edit-time" => block.updated = time(&mut map)?,
                        "children" => {
                            block.children =
                                map.next_value::<Option<Vec<Block>>>()?.unwrap_or_default();
                        }
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(block)
            }
        }
        from.deserialize_map(Fields)
    }
}

fn read(export: &mut Export, report: &mut Report) -> Model {
    let mut notes = Vec::new();
    for path in paths(export, |path| extension(path) == "json") {
        let text = export.text(&path, Some(report)).ok();
        let pages: Option<Vec<Block>> = text.and_then(|text| serde_json::from_str(&text).ok());
        let Some(pages) = pages else {
            report.add(WarningKind::Unreadable, path);
            continue;
        };
        let mut texts = HashMap::new();
        for page in &pages {
            collect(&page.children, &mut texts);
        }
        for page in &pages {
            let title = page.title.clone().unwrap_or_default();
            let mut lines = Vec::new();
            let mut reading = Reading {
                title: &title,
                texts: &texts,
                report,
            };
            reading.list(&page.children, 0, &mut lines);
            let body = lines.join("\n");
            let mut tags = inline_tags(&body);
            named_tags(&page.children, &mut tags);
            notes.push(Note {
                key: page.id.clone().unwrap_or_else(|| title.clone()),
                title,
                body,
                tags,
                created: page.created,
                updated: page.updated,
                ..Note::default()
            });
        }
    }
    Model {
        folders: Vec::new(),
        notes,
    }
}

/// The text of every block by its id.
fn collect<'a>(blocks: &'a [Block], texts: &mut HashMap<&'a str, &'a str>) {
    for block in blocks {
        if let Some(id) = &block.id {
            texts.insert(id, &block.text);
        }
        collect(&block.children, texts);
    }
}

/// The `#[[two words]]` tags, in the order of the file.
fn named_tags(blocks: &[Block], tags: &mut Vec<String>) {
    for block in blocks {
        if block.text_last {
            named_tags(&block.children, tags);
        }
        let own = re!(r"#\[\[([^\]]+)\]\]").captures_iter(&block.text);
        tags.extend(own.map(|found| found[1].to_owned()));
        if !block.text_last {
            named_tags(&block.children, tags);
        }
    }
}

/// A page being read.
struct Reading<'a, 'r> {
    title: &'a str,
    texts: &'a HashMap<&'a str, &'a str>,
    report: &'a mut Report<'r>,
}

impl Reading<'_, '_> {
    /// Blocks as the items of a list.
    fn list(&mut self, blocks: &[Block], depth: usize, lines: &mut Vec<String>) {
        for block in blocks {
            let text = self.markdown(&block.text).replace('\n', " ");
            lines.push(format!("{}- {text}", "  ".repeat(depth)));
            self.list(&block.children, depth + 1, lines);
        }
    }

    /// The text of a block as Markdown.
    fn markdown(&mut self, text: &str) -> String {
        let (title, texts) = (self.title, self.texts);
        let report = &mut *self.report;
        // references first, since what they bring may be a task itself
        let block = re!(r"\{\{\[?\[?embed\]?\]?:\s*\(\(([\w-]{9})\)\)\}\}|\(\(([\w-]{9})\)\)");
        let text = block.replace_all(text, |found: &Captures| {
            let id = found.get(1).or(found.get(2)).map_or("", |id| id.as_str());
            texts.get(id).copied().unwrap_or_else(|| {
                report.of(title, WarningKind::LinkMissing, &found[0]);
                ""
            })
        });
        // pictures in Roam's own storage stay there, linked
        let kept = re!(r"!\[[^\]]*\]\((https://firebasestorage\.[^)\s]+)\)");
        for found in kept.captures_iter(&text) {
            report.of(title, WarningKind::Simplified, &found[1]);
        }
        let text = re!(r"\{\{(?:\[\[TODO\]\]|TODO)\}\}\s?").replace_all(&text, "[ ] ");
        let text = re!(r"\{\{(?:\[\[DONE\]\]|DONE)\}\}\s?").replace_all(&text, "[x] ");
        let text = re!(r"\{\{[^}]*\}\}").replace_all(&text, |found: &Captures| {
            report.of(title, WarningKind::Dropped, &found[0]);
            ""
        });
        let text = re!(r"(^|\s)#\[\[([^\]]+)\]\]").replace_all(&text, "$1[[$2]]");
        let text = re!(r"__([^_\n]+)__").replace_all(&text, "*$1*");
        let text = re!(r"\^\^([^^\n]+)\^\^").replace_all(&text, "$1");
        text.into_owned()
    }
}
