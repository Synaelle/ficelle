// SPDX-License-Identifier: AGPL-3.0-or-later

//! Paragraphs, lists, tables and the rest as Markdown.

use super::css::Align;
use super::words::{Place, Say, Span, code, longest, written as words};

/// A block of a page.
#[derive(Debug)]
pub(super) enum Block {
    Words(Vec<Span>),
    Heading(u8, Vec<Span>),
    Rule,
    Code {
        language: String,
        text: String,
    },
    /// A formula on lines of its own, without its dollars.
    Maths(String),
    Quote(Vec<Block>),
    List(List),
    /// An item of a list that only says how deep in one it is.
    Loose(Loose),
    Table(Vec<Row>),
    /// A folded section, its first line and what is in it.
    Fold(Vec<Span>, Vec<Block>),
    /// An empty line.
    Blank,
}

#[derive(Debug, Default)]
pub(super) struct List {
    /// The number of its first item, `None` with bullets.
    pub first: Option<u32>,
    pub items: Vec<Item>,
}

#[derive(Debug, Default)]
pub(super) struct Item {
    /// A checkbox, ticked or not.
    pub task: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Debug)]
pub(super) struct Loose {
    pub level: u8,
    pub first: Option<u32>,
    pub item: Item,
}

#[derive(Debug, Default)]
pub(super) struct Row {
    /// It names the columns.
    pub head: bool,
    pub cells: Vec<Cell>,
}

#[derive(Debug, Default)]
pub(super) struct Cell {
    pub align: Option<Align>,
    pub blocks: Vec<Block>,
}

/// `blocks` with their loose items put in lists, and a list that only went
/// on in another one made one again.
pub(super) fn gathered(blocks: Vec<Block>) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::with_capacity(blocks.len());
    // the lists that are open, each in the last item of the one before
    let mut open: Vec<(u8, List)> = Vec::new();
    for block in blocks {
        let Block::Loose(loose) = block else {
            close(&mut open, 0, &mut out);
            add(&mut out, block);
            continue;
        };
        close(&mut open, loose.level.saturating_add(1), &mut out);
        let same = open.last().is_some_and(|(level, list)| {
            *level == loose.level && list.first.is_some() == loose.first.is_some()
        });
        if !same {
            close(&mut open, loose.level, &mut out);
            let list = List {
                first: loose.first,
                items: Vec::new(),
            };
            open.push((loose.level, list));
        }
        if let Some((_, list)) = open.last_mut() {
            list.items.push(loose.item);
        }
    }
    close(&mut open, 0, &mut out);
    out
}

/// Closes the lists at `level` and deeper.
fn close(open: &mut Vec<(u8, List)>, level: u8, out: &mut Vec<Block>) {
    while let Some((_, list)) = open.pop_if(|(own, _)| *own >= level) {
        match open
            .last_mut()
            .and_then(|(_, above)| above.items.last_mut())
        {
            Some(item) => add(&mut item.blocks, Block::List(list)),
            None => add(out, Block::List(list)),
        }
    }
}

fn add(out: &mut Vec<Block>, block: Block) {
    if let (Some(Block::List(last)), Block::List(list)) = (out.last_mut(), &block) {
        let goes_on = match (last.first, list.first) {
            (None, None) => true,
            (Some(first), Some(next)) => u32::try_from(last.items.len())
                .is_ok_and(|len| first.checked_add(len) == Some(next)),
            _ => false,
        };
        if goes_on {
            if let Block::List(list) = block {
                last.items.extend(list.items);
            }
            return;
        }
    }
    out.push(block);
}

/// `blocks` as Markdown, with no line break after the last one. With `exact`
/// they have all their empty lines, and two with none between them are on two
/// lines in a row where Markdown lets them.
pub(super) fn written(blocks: &[Block], exact: bool) -> String {
    let mut out = String::new();
    write(&mut out, blocks, "", None, exact);
    out
}

/// Writes `blocks`, each line after the first one starting with `indent`.
/// `item`: they are in a list item, with this bullet or number before them.
fn write(out: &mut String, blocks: &[Block], indent: &str, item: Option<&str>, exact: bool) {
    let bare = indent.trim_end();
    let mut above: Option<&Block> = None;
    // the sign of the last list, so that the next one is not taken for more
    // of it
    let mut sign = None;
    let mut blanks = 0;
    for block in blocks {
        if matches!(block, Block::Blank) {
            blanks += usize::from(item.is_none());
            continue;
        }
        if let Some(above) = above {
            if item.is_none() || !tight(above, block) {
                let words = |block: &Block| matches!(block, Block::Words(_) | Block::Heading(..));
                let close = exact && item.is_none() && words(above) && words(block);
                for _ in 0..blanks.max(usize::from(!close)) {
                    out.push('\n');
                    out.push_str(bare);
                }
            }
            out.push('\n');
            out.push_str(indent);
        }
        blanks = 0;
        match block {
            Block::Words(spans) => lines(out, &words(spans, Place::Paragraph), indent),
            Block::Heading(depth, spans) => {
                out.push_str(&"#".repeat(usize::from(*depth)));
                out.push(' ');
                out.push_str(&words(spans, Place::Heading));
            }
            // `- ---` is a rule and no item
            Block::Rule => out.push_str(if item == Some("-") { "***" } else { "---" }),
            Block::Code { language, text } => {
                let fence = "`".repeat((longest(text) + 1).max(3));
                lines(out, &format!("{fence}{language}\n{text}\n{fence}"), indent);
            }
            Block::Maths(text) => lines(out, &format!("$$\n{text}\n$$"), indent),
            Block::Quote(inside) => {
                out.push_str("> ");
                write(out, inside, &format!("{indent}> "), None, exact);
            }
            Block::List(own) => {
                sign = Some(list(out, own, indent, sign));
            }
            Block::Loose(loose) => write(out, &loose.item.blocks, indent, item, exact),
            Block::Table(rows) => lines(out, &table(rows), indent),
            Block::Fold(summary, inside) => {
                out.push_str("<details>\n<summary>");
                out.push_str(&words(summary, Place::Heading));
                out.push_str("</summary>\n\n");
                write(out, inside, "", None, exact);
                out.push_str("\n\n</details>");
            }
            Block::Blank => {}
        }
        if !matches!(block, Block::List(_)) {
            sign = None;
        }
        above = Some(block);
    }
}

/// Whether `block` needs no empty line under `above` in a list item.
fn tight(above: &Block, block: &Block) -> bool {
    let Block::List(list) = block else {
        return false;
    };
    // right under words, a list numbered from 2 or whose first item is empty
    // would be more words
    let starts = list.first.is_none_or(|first| first == 1)
        && list
            .items
            .first()
            .is_some_and(|item| !item.blocks.is_empty());
    matches!(above, Block::Heading(..)) || matches!(above, Block::Words(_)) && starts
}

fn lines(out: &mut String, text: &str, indent: &str) {
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
            out.push_str(if line.is_empty() {
                indent.trim_end()
            } else {
                indent
            });
        }
        out.push_str(line);
    }
}

/// Writes a list after one whose items had the sign `above`, and gives its own.
fn list(out: &mut String, list: &List, indent: &str, above: Option<char>) -> char {
    let sign = match (list.first, above) {
        (None, Some('-')) => '*',
        (None, _) => '-',
        (Some(_), Some('.')) => ')',
        (Some(_), _) => '.',
    };
    // longer numbers are no list
    let first = list.first.unwrap_or(1).min(900_000_000);
    for (number, item) in (first..).zip(&list.items) {
        if number > first {
            out.push('\n');
            out.push_str(indent);
        }
        let marker = match list.first {
            Some(_) => format!("{number}{sign}"),
            None => sign.to_string(),
        };
        out.push_str(&marker);
        out.push(' ');
        if let Some(ticked) = item.task {
            out.push_str(if ticked { "[x] " } else { "[ ] " });
        }
        let indent = format!("{indent}{}", " ".repeat(marker.len() + 1));
        write(out, &item.blocks, &indent, Some(&marker), false);
    }
    sign
}

fn table(rows: &[Row]) -> String {
    let columns = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
    let named = rows.first().is_some_and(|row| row.head);
    let mut out = String::new();
    // Markdown has no table without a header, an empty one shows as none
    let head = if named { rows[0].cells.as_slice() } else { &[] };
    for index in 0..columns {
        put_cell(&mut out, &head.get(index).map_or_default(cell));
    }
    out.push_str("|\n");
    let mut aligns = vec![None; columns];
    for row in rows {
        for (align, cell) in aligns.iter_mut().zip(&row.cells) {
            *align = align.or(cell.align);
        }
    }
    for align in aligns {
        put_cell(
            &mut out,
            match align {
                None => "---",
                Some(Align::Center) => ":---:",
                Some(Align::Right) => "---:",
            },
        );
    }
    out.push('|');
    for row in &rows[usize::from(named)..] {
        out.push('\n');
        for own in &row.cells {
            put_cell(&mut out, &cell(own));
        }
        out.push('|');
    }
    out
}

fn put_cell(out: &mut String, text: &str) {
    out.push_str("| ");
    if !text.is_empty() {
        out.push_str(text);
        out.push(' ');
    }
}

/// What a cell holds, on the one line it has.
fn cell(cell: &Cell) -> String {
    let mut lines = Vec::new();
    flat(&cell.blocks, &mut lines);
    let edge = |line: &String| line.is_empty();
    let from = lines.iter().take_while(|line| edge(line)).count();
    let to = lines.len() - lines.iter().rev().take_while(|line| edge(line)).count();
    let text = lines.get(from..to).unwrap_or_default().join("<br>");
    text.replace('|', "\\|")
}

fn flat(blocks: &[Block], lines: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Words(spans) | Block::Heading(_, spans) => {
                lines.push(words(spans, Place::Cell));
            }
            Block::Code { text, .. } => {
                lines.extend(text.lines().map(|line| match line.trim() {
                    "" => String::new(),
                    line => code(line),
                }));
            }
            Block::Maths(text) => lines.push(format!("${}$", text.trim().replace('\n', " "))),
            Block::Quote(inside) => flat(inside, lines),
            Block::Fold(summary, inside) => {
                lines.push(words(summary, Place::Cell));
                flat(inside, lines);
            }
            Block::List(list) => {
                for (index, item) in list.items.iter().enumerate() {
                    flat_item(item, list.first.map(|first| first as usize + index), lines);
                }
            }
            Block::Loose(loose) => flat_item(&loose.item, loose.first.map(|n| n as usize), lines),
            Block::Table(rows) => {
                for cell in rows.iter().flat_map(|row| &row.cells) {
                    flat(&cell.blocks, lines);
                }
            }
            Block::Rule => {}
            Block::Blank => lines.push(String::new()),
        }
    }
}

fn flat_item(item: &Item, number: Option<usize>, lines: &mut Vec<String>) {
    let at = lines.len();
    flat(&item.blocks, lines);
    let marker = match (item.task, number) {
        (Some(true), _) => "☑ ".to_owned(),
        (Some(false), _) => "☐ ".to_owned(),
        (None, Some(number)) => format!("{number}. "),
        (None, None) => "- ".to_owned(),
    };
    match lines.get_mut(at) {
        Some(line) => line.insert_str(0, &marker),
        None => lines.push(marker.trim_end().to_owned()),
    }
}

impl Block {
    /// How many lines of text it is, at least.
    pub fn height(&self) -> usize {
        let lines = match self {
            Self::Code { text, .. } | Self::Maths(text) => text.lines().count(),
            Self::List(list) => list.items.len(),
            Self::Table(rows) => rows.len(),
            _ => 1,
        };
        lines.max(1)
    }

    /// The words a page shows first for it, up to a line break.
    pub fn start(&self) -> String {
        let of = |spans: &[Span]| {
            let line = spans.iter().skip_while(|span| span.blank());
            let words = line.take_while(|span| span.say != Say::Break);
            words.filter_map(Span::text).collect::<String>()
        };
        let first = |blocks: &[Self]| {
            let mut starts = blocks.iter().map(Self::start);
            starts.find(|start| !start.trim().is_empty())
        };
        match self {
            Self::Words(spans) | Self::Heading(_, spans) | Self::Fold(spans, _) => of(spans),
            Self::Code { text, .. } | Self::Maths(text) => {
                let line = text.lines().find(|line| !line.trim().is_empty());
                line.unwrap_or_default().to_owned()
            }
            Self::Quote(inside) => first(inside).unwrap_or_default(),
            Self::Loose(loose) => first(&loose.item.blocks).unwrap_or_default(),
            Self::List(list) => {
                let mut starts = list.items.iter().filter_map(|item| first(&item.blocks));
                starts.next().unwrap_or_default()
            }
            Self::Table(rows) => {
                let mut cells = rows.iter().flat_map(|row| &row.cells);
                cells
                    .find_map(|cell| first(&cell.blocks))
                    .unwrap_or_default()
            }
            Self::Rule | Self::Blank => String::new(),
        }
    }
}
