// SPDX-License-Identifier: AGPL-3.0-or-later

//! The block of settings many apps write at the top of a Markdown file, and
//! the title that may come after it.

use crate::text::{group, re, trim};

/// A value of the block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    Text(String),
    List(Vec<String>),
}

/// A setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Field {
    /// In small letters.
    pub name: String,
    pub value: Value,
    /// Its lines as they are written, nested ones too.
    pub lines: String,
}

/// The settings of a file, in their order.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Front {
    pub fields: Vec<Field>,
}

impl Front {
    fn get(&self, name: &str) -> Option<&Value> {
        let field = self.fields.iter().find(|field| field.name == name)?;
        Some(&field.value)
    }

    pub fn text(&self, name: &str) -> String {
        match self.get(name) {
            Some(Value::Text(text)) => text.clone(),
            Some(Value::List(items)) => items.join(" "),
            None => String::new(),
        }
    }

    /// The names a value lists, with commas, spaces or as a list.
    pub fn list(&self, name: &str) -> Vec<String> {
        match self.get(name) {
            Some(Value::List(items)) => items.clone(),
            Some(Value::Text(text)) => {
                let names = re!(r"[,\s]+").split(text).filter(|name| !name.is_empty());
                names.map(str::to_owned).collect()
            }
            None => Vec::new(),
        }
    }

    /// The names of a value written with commas only, which may have spaces.
    pub fn listed(&self, name: &str) -> Vec<String> {
        match self.get(name) {
            Some(Value::List(items)) => items.clone(),
            Some(Value::Text(text)) => {
                let items = split_inline(text).into_iter().map(|item| unquoted(&item));
                items.filter(|item| !item.is_empty()).collect()
            }
            None => Vec::new(),
        }
    }

    /// The date in the first of `names` that is there.
    pub fn date(&self, names: &[&str]) -> Option<i64> {
        let name = names.iter().find(|name| self.get(name).is_some())?;
        crate::dates::parse(&self.text(name))
    }
}

/// The items of `a, "b, c"`, the commas inside quotes kept.
fn split_inline(list: &str) -> Vec<String> {
    let mut items = vec![String::new()];
    let mut quote = None;
    let mut letters = list.chars();
    while let Some(letter) = letters.next() {
        if quote.is_none() && letter == ',' {
            items.push(String::new());
            continue;
        }
        let Some(item) = items.last_mut() else { break };
        item.push(letter);
        match quote {
            Some('"') if letter == '\\' => item.extend(letters.next()),
            Some(open) if letter == open => quote = None,
            None if matches!(letter, '"' | '\'') => quote = Some(letter),
            _ => {}
        }
    }
    items
}

/// A value without its quotes, and what they escape as it is.
pub(crate) fn unquoted(value: &str) -> String {
    let text = trim(value);
    let inside = |quote| text.strip_prefix(quote)?.strip_suffix(quote);
    if let Some(inside) = inside('"') {
        return unescaped(inside);
    }
    inside('\'').map_or_else(|| text.to_owned(), |inside| inside.replace("''", "'"))
}

fn unescaped(text: &str) -> String {
    // in 16 bits, since two escapes can be the halves of one sign
    let mut out: Vec<u16> = Vec::with_capacity(text.len());
    let put = |out: &mut Vec<u16>, letter: char| {
        out.extend_from_slice(letter.encode_utf16(&mut [0; 2]));
    };
    let mut rest = text;
    while let Some(letter) = rest.chars().next() {
        rest = &rest[letter.len_utf8()..];
        let Some(escape) = rest.chars().next().filter(|_| letter == '\\') else {
            put(&mut out, letter);
            continue;
        };
        rest = &rest[escape.len_utf8()..];
        let length = match escape {
            'x' => 2,
            'u' => 4,
            'U' => 8,
            _ => 0,
        };
        let digits = rest.get(..length).unwrap_or_default();
        if length > 0 && digits.len() == length && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            rest = &rest[length..];
            let code = u32::from_str_radix(digits, 16).unwrap_or(0);
            match char::from_u32(code) {
                Some(sign) => put(&mut out, sign),
                None => out.push(u16::try_from(code).unwrap_or(0xfffd)),
            }
            continue;
        }
        match escape {
            'n' => put(&mut out, '\n'),
            't' => put(&mut out, '\t'),
            'r' => put(&mut out, '\r'),
            '0' => put(&mut out, '\0'),
            '"' | '\\' | '/' => put(&mut out, escape),
            _ => {
                put(&mut out, '\\');
                put(&mut out, escape);
            }
        }
    }
    String::from_utf16_lossy(&out)
}

/// Takes the settings off the top of a file: `key: value`, lists in brackets
/// or a line for each item. Nested ones are not read, their lines are kept.
/// A block that is none stays in the text: a rule, a line and a rule.
pub(crate) fn split(text: &str) -> (Front, &str) {
    let none = (Front::default(), text);
    let block = re!(r"^---[ \t]*\n([^]*?)\n(?:---|\.\.\.)[ \t]*(?:\n|$)");
    let Some(found) = block.captures(text) else {
        return none;
    };
    let field_line = re!(r"^([A-Za-z_][\w -]*?)\s*:\s?(.*)$");
    let lines: Vec<&str> = group(&found, 1).split('\n').collect();
    let first = lines.iter().find(|line| !trim(line).is_empty());
    let nested = re!(r"^(\s|-\s|$)");
    let settings = first.is_none_or(|first| field_line.is_match(first))
        && lines
            .iter()
            .all(|line| nested.is_match(line) || field_line.is_match(line));
    if !settings {
        return none;
    }
    let mut front = Front::default();
    // the field being read, and whether the lines after it are its items
    let mut current: Option<(usize, bool)> = None;
    for line in lines {
        let Some(field) = field_line.captures(line) else {
            let Some((at, listing)) = &mut current else {
                continue;
            };
            let own = &mut front.fields[*at];
            if !trim(line).is_empty() {
                own.lines.push('\n');
                own.lines.push_str(line);
            }
            let item = re!(r"^\s*-\s+(.*)$").captures(line);
            match (item, &mut own.value) {
                (Some(item), Value::List(items)) if *listing => items.push(unquoted(&item[1])),
                _ => *listing = false,
            }
            continue;
        };
        let raw = trim(group(&field, 2));
        let inside = raw.strip_prefix('[').and_then(|raw| raw.strip_suffix(']'));
        let value = if raw.is_empty() {
            Value::List(Vec::new())
        } else if let Some(inside) = inside {
            let items = split_inline(inside);
            let items = items.iter().map(|item| unquoted(item));
            Value::List(items.filter(|item| !item.is_empty()).collect())
        } else {
            Value::Text(unquoted(raw))
        };
        let new = Field {
            name: field[1].to_lowercase(),
            value,
            lines: line.to_owned(),
        };
        // the last of two of one name counts
        let same = front.fields.iter().position(|field| field.name == new.name);
        let at = same.unwrap_or(front.fields.len());
        if same.is_some() {
            front.fields[at] = new;
        } else {
            front.fields.push(new);
        }
        current = Some((at, raw.is_empty()));
    }
    let end = found.get_match().end();
    (front, &text[end..])
}

/// Takes a first `# Title` line out of a text.
pub(crate) fn take_heading(text: &str) -> (Option<&str>, &str) {
    let start = re!(r"^\s*\n").find(text).map_or(0, |blank| blank.end());
    let own = &text[start..];
    let Some(found) = re!(r"^[ \t]*#[ \t]+(.+?)[ \t#]*(?:\n|$)").captures(own) else {
        return (None, text);
    };
    let rest = &own[found.get_match().end()..];
    let title = found.get(1).map(|title| title.as_str());
    (title, rest.trim_start_matches('\n'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    fn list(items: &[&str]) -> Value {
        Value::List(items.iter().map(|&item| item.to_owned()).collect())
    }

    #[test]
    fn quoted_values_read_as_the_export_writes_them() {
        let yaml = [
            "---",
            r#"title: "Say \"hi\" \\ back\nslash \u00e9 \ud83c\udf31""#,
            r#"tags: ["a, b", 'it''s', plain]"#,
            "---",
            "",
        ];
        let yaml = yaml.join("\n");
        let (front, _) = split(&yaml);
        assert_eq!(front.text("title"), "Say \"hi\" \\ back\nslash é 🌱");
        assert_eq!(front.list("tags"), ["a, b", "it's", "plain"]);
    }

    #[test]
    fn values_lists_in_brackets_and_lists_of_lines() {
        let (front, body) = split(
            "---\ntitle: \"Plan: v2\"\ntags: [a, \"b c\"]\naliases:\n  - one\n  - two\ncreated: 2025-01-15\n---\nText",
        );
        assert_eq!(front.get("title"), Some(&text("Plan: v2")));
        assert_eq!(front.get("tags"), Some(&list(&["a", "b c"])));
        assert_eq!(front.get("aliases"), Some(&list(&["one", "two"])));
        assert_eq!(front.get("created"), Some(&text("2025-01-15")));
        assert_eq!(front.fields.len(), 4);
        assert_eq!(body, "Text");
    }

    #[test]
    fn the_lines_of_every_field_are_kept() {
        let (front, _) = split(
            "---\ntitle: Plan\nsummary: |\n  Two lines\n  of text\nproject:\n  name: Garden\n---\nBody",
        );
        let lines: Vec<_> = front.fields.iter().map(|f| f.lines.as_str()).collect();
        assert_eq!(
            lines,
            [
                "title: Plan",
                "summary: |\n  Two lines\n  of text",
                "project:\n  name: Garden"
            ]
        );
    }

    #[test]
    fn a_rule_a_line_and_a_rule_stay_in_the_text() {
        for text in [
            "---\nShopping list\n---\nmilk",
            "---\n- milk\n- eggs\n---\nbread",
            "---\nno end: here",
        ] {
            assert_eq!(split(text), (Front::default(), text));
        }
    }

    #[test]
    fn a_first_heading_is_the_title() {
        let taken = take_heading("\n \n# Garden log #\n\nFirst line\n## Kept\n");
        assert_eq!(taken, (Some("Garden log"), "First line\n## Kept\n"));
        for text in ["## Sub\ntext", "intro\n# Late", "#tag first"] {
            assert_eq!(take_heading(text), (None, text));
        }
    }
}
