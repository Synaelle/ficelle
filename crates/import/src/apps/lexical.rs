// SPDX-License-Identifier: AGPL-3.0-or-later

//! The documents of the Lexical editor, which Standard Notes keeps its
//! "Super" notes as, written as Markdown.

use std::collections::BTreeSet;

use serde_json::Value;

use super::{is_true, items, said};
use crate::text::{re, trim};

/// A document as Markdown. The blocks it has no form for are left as their
/// words, their names added to `unknown`.
pub(super) fn markdown(document: &Value, unknown: &mut BTreeSet<String>) -> String {
    let blocks = items(&document["children"]).iter();
    let blocks: Vec<String> = blocks.map(|node| block(node, 0, unknown)).collect();
    let text = blocks.join("\n\n");
    let text = re!(r"\n{3,}").replace_all(&text, "\n\n");
    trim(&text).to_owned()
}

fn kind(node: &Value) -> &str {
    node["type"].as_str().unwrap_or_default()
}

fn inline(nodes: &[Value]) -> String {
    nodes.iter().map(words).collect()
}

fn words(node: &Value) -> String {
    let inside = || inline(items(&node["children"]));
    match kind(node) {
        "text" | "code-highlight" => {
            let mut text = said(&node["text"]);
            let format = node["format"].as_u64().unwrap_or(0);
            if format & 16 != 0 {
                return format!("`{text}`");
            }
            for (mark, sign) in [(1, "**"), (2, "*"), (4, "~~")] {
                if format & mark != 0 {
                    text = format!("{sign}{text}{sign}");
                }
            }
            text
        }
        "linebreak" => "\n".to_owned(),
        "link" | "autolink" => format!("[{}]({})", inside(), said(&node["url"])),
        _ => inside(),
    }
}

fn block(node: &Value, depth: usize, unknown: &mut BTreeSet<String>) -> String {
    let children = items(&node["children"]);
    match kind(node) {
        "paragraph" => inline(children),
        "heading" => {
            let tag = node["tag"].as_str().and_then(|tag| tag.get(1..));
            let level = tag
                .and_then(|level| level.parse().ok())
                .filter(|l| (1..=6).contains(l));
            format!("{} {}", "#".repeat(level.unwrap_or(1)), inline(children))
        }
        "quote" => format!("> {}", inline(children)),
        "code" => format!("```{}\n{}\n```", said(&node["language"]), inline(children)),
        "horizontalrule" => "---".to_owned(),
        "table" => table(children),
        "list" => {
            let lines = children.iter().enumerate();
            let lines = lines
                .map(|(index, item)| list_item(item, &marker(node, item, index), depth, unknown));
            lines.collect::<Vec<_>>().join("\n")
        }
        name => {
            if !name.is_empty() {
                unknown.insert(name.to_owned());
            }
            inline(children)
        }
    }
}

fn marker(list: &Value, item: &Value, index: usize) -> String {
    match list["listType"].as_str() {
        Some("number") => format!("{}.", index + 1),
        Some("check") if is_true(&item["checked"]) => "- [x]".to_owned(),
        Some("check") => "- [ ]".to_owned(),
        _ => "-".to_owned(),
    }
}

fn list_item(item: &Value, marker: &str, depth: usize, unknown: &mut BTreeSet<String>) -> String {
    let (lists, own): (Vec<&Value>, Vec<&Value>) = items(&item["children"])
        .iter()
        .partition(|child| kind(child) == "list");
    let own: String = own.into_iter().map(words).collect();
    let mut lines = vec![format!("{}{marker} {own}", "  ".repeat(depth))];
    lines.extend(
        lists
            .into_iter()
            .map(|list| block(list, depth + 1, unknown)),
    );
    lines.join("\n")
}

fn table(rows: &[Value]) -> String {
    let cell = |cell: &Value| {
        let blocks = items(&cell["children"]).iter().map(|block| {
            if block["children"].is_array() {
                inline(items(&block["children"]))
            } else {
                words(block)
            }
        });
        let text = blocks.collect::<Vec<_>>().join(" ");
        trim(&text.replace('\n', " ").replace('|', "\\|")).to_owned()
    };
    let rows = rows
        .iter()
        .map(|row| items(&row["children"]).iter().map(cell).collect());
    let mut rows: Vec<Vec<String>> = rows.collect();
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 {
        return String::new();
    }
    for row in &mut rows {
        row.resize(width, String::new());
    }
    rows.insert(1, vec!["---".to_owned(); width]);
    let lines = rows.iter().map(|row| format!("| {} |", row.join(" | ")));
    lines.collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn read(children: &Value) -> String {
        markdown(&json!({ "children": children }), &mut BTreeSet::new())
    }

    #[test]
    fn lists_go_under_their_items() {
        let text = |text: &str| json!({ "type": "text", "text": text });
        let inner = json!({
            "type": "list",
            "children": [{ "type": "listitem", "children": [text("b")] }],
        });
        let list = json!([{
            "type": "list",
            "listType": "number",
            "children": [{ "type": "listitem", "children": [text("a"), inner] }],
        }]);
        assert_eq!(read(&list), "1. a\n  - b");
    }

    #[test]
    fn a_table_has_its_first_row_as_header() {
        let cell = |text: &str| {
            json!({
                "type": "tablecell",
                "children": [{
                    "type": "paragraph",
                    "children": [{ "type": "text", "text": text }],
                }],
            })
        };
        let row = |cells: [&str; 2]| json!({ "type": "tablerow", "children": cells.map(cell) });
        let table = json!([{
            "type": "table",
            "children": [row(["Day", "Place"]), row(["Lundi", "Lyon"])],
        }]);
        assert_eq!(
            read(&table),
            "| Day | Place |\n| --- | --- |\n| Lundi | Lyon |"
        );
    }
}
