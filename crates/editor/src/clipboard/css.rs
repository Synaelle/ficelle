// SPDX-License-Identifier: AGPL-3.0-or-later

//! The little of CSS that changes what a paste says: which words are bold,
//! which are hidden, where line breaks count.

use std::collections::HashMap;

use super::html::Tag;

/// What becomes of spaces and line breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum White {
    /// Any number of them is one space.
    Fold,
    /// Only line breaks count.
    Lines,
    /// All of them count.
    Keep,
}

/// How a column of a table stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Align {
    Center,
    Right,
}

/// What an element's style says, `None` for what it does not speak of.
#[derive(Debug, Clone, Default)]
pub(super) struct Rules {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    pub mono: Option<bool>,
    pub hidden: Option<bool>,
    pub white: Option<White>,
    pub align: Option<Align>,
    /// On lines of its own.
    pub block: Option<bool>,
    /// How deep in a list of Word's it is, 0 for in none.
    pub level: Option<u8>,
    /// The bullet or number of one.
    pub marker: Option<bool>,
}

impl Rules {
    /// Reads `name: value; name: value`.
    pub fn read(css: &str) -> Self {
        let mut rules = Self::default();
        for (name, value) in css.split(';').filter_map(|rule| rule.split_once(':')) {
            rules.set(
                &name.trim().to_ascii_lowercase(),
                value.trim().to_ascii_lowercase().as_str(),
            );
        }
        rules
    }

    fn set(&mut self, name: &str, value: &str) {
        let value = value.trim_end_matches("!important").trim_end();
        match name {
            "font-weight" => {
                self.bold = match value {
                    "bold" | "bolder" => Some(true),
                    "normal" | "lighter" => Some(false),
                    _ => value.parse::<f32>().ok().map(|weight| weight >= 500.),
                }
                .or(self.bold);
            }
            "font-style" => {
                self.italic = Some(value.starts_with("italic") || value.starts_with("oblique"));
            }
            "text-decoration" | "text-decoration-line" => {
                self.underline = Some(value.contains("underline"));
                self.strike = Some(value.contains("line-through"));
            }
            "font-family" => {
                const MONO: [&str; 6] = [
                    "mono",
                    "consolas",
                    "courier",
                    "menlo",
                    "monaco",
                    "fira code",
                ];
                self.mono = Some(MONO.iter().any(|name| value.contains(name)));
            }
            "white-space" | "white-space-collapse" => {
                self.white = match value.split(' ').next().unwrap_or_default() {
                    "normal" | "nowrap" | "collapse" => Some(White::Fold),
                    "pre-line" | "preserve-breaks" => Some(White::Lines),
                    "pre" | "pre-wrap" | "break-spaces" | "preserve" => Some(White::Keep),
                    _ => self.white,
                };
            }
            "display" => {
                self.hidden = Some(value == "none" || self.hidden == Some(true));
                self.block = Some(matches!(value, "block" | "flex" | "grid" | "list-item"));
            }
            "visibility" if value != "visible" => self.hidden = Some(true),
            "mso-hide" if value == "all" => self.hidden = Some(true),
            "text-align" => self.align = align(value),
            "mso-list" => {
                if value == "ignore" {
                    self.marker = Some(true);
                    return;
                }
                let level = value.split_once("level").map(|(_, level)| {
                    let digits = level.bytes().take_while(u8::is_ascii_digit).count();
                    level[..digits].parse().unwrap_or(1)
                });
                self.level = Some(level.unwrap_or(0));
            }
            _ => {}
        }
    }

    /// Takes in what `other` says, which wins.
    pub fn add(&mut self, other: &Self) {
        self.bold = other.bold.or(self.bold);
        self.italic = other.italic.or(self.italic);
        self.underline = other.underline.or(self.underline);
        self.strike = other.strike.or(self.strike);
        self.mono = other.mono.or(self.mono);
        self.hidden = other.hidden.or(self.hidden);
        self.white = other.white.or(self.white);
        self.align = other.align.or(self.align);
        self.block = other.block.or(self.block);
        self.level = other.level.or(self.level);
        self.marker = other.marker.or(self.marker);
    }
}

pub(super) fn align(value: &str) -> Option<Align> {
    match value {
        "center" => Some(Align::Center),
        "right" | "end" => Some(Align::Right),
        _ => None,
    }
}

/// The rules of a page's `<style>` elements, for the selectors made of one
/// tag, one class or both: other apps write no more than that in a copy.
#[derive(Debug, Default)]
pub(super) struct Sheet {
    /// By tag and class, either of them empty.
    rules: HashMap<(String, String), Rules>,
}

impl Sheet {
    pub fn read(&mut self, css: &str) {
        let css = uncommented(css);
        let mut rest = css.as_str();
        while let Some((selectors, after)) = rest.split_once('{') {
            if selectors.trim_start().starts_with('@') {
                rest = past_block(after);
                continue;
            }
            let (body, after) = after.split_once('}').unwrap_or((after, ""));
            rest = after;
            let rules = Rules::read(body);
            for selector in selectors.split(',') {
                let selector = selector.trim();
                let (tag, class) = selector.split_once('.').unwrap_or((selector, ""));
                let plain = |name: &str| {
                    name.chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
                };
                if selector.is_empty() || !plain(tag) || !plain(class) {
                    continue;
                }
                let key = (tag.to_ascii_lowercase(), class.to_owned());
                self.rules.entry(key).or_default().add(&rules);
            }
        }
    }

    /// Adds to `rules` what the page says of `tag`.
    pub fn apply(&self, tag: &Tag, rules: &mut Rules) {
        if self.rules.is_empty() {
            return;
        }
        let mut add = |name: &str, class: &str| {
            if let Some(own) = self.rules.get(&(name.to_owned(), class.to_owned())) {
                rules.add(own);
            }
        };
        add(&tag.name, "");
        let classes = tag.get("class").unwrap_or_default();
        for class in classes.split_whitespace() {
            add("", class);
            add(&tag.name, class);
        }
    }
}

fn uncommented(css: &str) -> String {
    let mut out = String::new();
    let mut parts = css.split("/*");
    out.push_str(parts.next().unwrap_or_default());
    for part in parts {
        out.push_str(part.split_once("*/").map_or("", |(_, after)| after));
    }
    out.replace("<!--", "").replace("-->", "")
}

/// What comes after a block whose `{` was just read, with the ones in it.
fn past_block(css: &str) -> &str {
    let mut depth = 1;
    for (at, sign) in css.match_indices(['{', '}']) {
        depth = if sign == "{" { depth + 1 } else { depth - 1 };
        if depth == 0 {
            return &css[at + 1..];
        }
    }
    ""
}
