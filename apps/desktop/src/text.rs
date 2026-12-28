// SPDX-License-Identifier: AGPL-3.0-or-later

//! The texts of the app, from the files every interface shares. English
//! stands in for a text another language does not have yet.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use gpui_kit::SharedString;

type Table = HashMap<String, SharedString>;

static ENGLISH: LazyLock<Table> =
    LazyLock::new(|| read(include_str!("../../../packages/locales/en.toml")));
static FRENCH: LazyLock<Table> =
    LazyLock::new(|| read(include_str!("../../../packages/locales/fr.toml")));

/// Whether the app speaks French, and not English.
static IN_FRENCH: AtomicBool = AtomicBool::new(false);

/// Reads a language file. They only ever have sections and one line texts,
/// which TOML writes as JSON does.
fn read(source: &str) -> Table {
    let mut section = "";
    let mut table = Table::new();
    for line in source.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name;
        } else if !line.starts_with('#')
            && let Some((key, value)) = line.split_once('=')
            && let Ok(text) = serde_json::from_str::<String>(value.trim())
        {
            let text = text.replace("{appName}", app_brand::DISPLAY_NAME);
            let key = key.trim().trim_matches('"');
            table.insert(format!("{section}.{key}"), text.into());
        }
    }
    table
}

/// Speaks `language`, a code such as `fr`, or the system's language.
pub fn speak(language: Option<&str>) {
    let system = sys_locale::get_locale();
    let code = language.or(system.as_deref()).unwrap_or("en");
    IN_FRENCH.store(code.to_lowercase().starts_with("fr"), Ordering::Relaxed);
}

/// Whether the app speaks French.
pub fn french() -> bool {
    IN_FRENCH.load(Ordering::Relaxed)
}

/// How much of the app is in French, in percent.
pub fn french_done() -> usize {
    static DONE: LazyLock<usize> = LazyLock::new(|| {
        let done = ENGLISH.keys().filter(|key| FRENCH.contains_key(*key));
        done.count() * 100 / ENGLISH.len()
    });
    *DONE
}

fn find(key: &str) -> Option<SharedString> {
    let own = french().then(|| FRENCH.get(key)).flatten();
    own.or_else(|| ENGLISH.get(key)).cloned()
}

/// The text called `key`. A gap shows its key, so that it is seen.
pub fn t(key: &str) -> SharedString {
    find(key).unwrap_or_else(|| key.to_owned().into())
}

/// The text called `key`, with each `{name}` in it filled in.
pub fn fill(key: &str, values: &[(&str, &str)]) -> SharedString {
    filled(&t(key), values)
}

/// The text called `key` for a number of things, which is its `{count}`.
pub fn count(key: &str, count: usize, values: &[(&str, &str)]) -> SharedString {
    let form = |one: bool| format!("{key}.{}", if one { "one" } else { "other" });
    // French has one for none too. A text not translated yet goes by English
    let own = french().then(|| FRENCH.get(&form(count < 2))).flatten();
    let text = own
        .or_else(|| ENGLISH.get(&form(count == 1)))
        .cloned()
        .unwrap_or_else(|| key.to_owned().into());
    let number = count.to_string();
    let mut all = vec![("count", number.as_str())];
    all.extend_from_slice(values);
    filled(&text, &all)
}

/// Fills in each `{name}` once: what is put in may have braces of its own.
fn filled(text: &str, values: &[(&str, &str)]) -> SharedString {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let named = rest.find('}').and_then(|end| {
            let (_, value) = values.iter().find(|(name, _)| *name == &rest[1..end])?;
            Some((value, end + 1))
        });
        let (value, size) = named.map_or((&rest[..1], 1), |(value, size)| (*value, size));
        out.push_str(value);
        rest = &rest[size..];
    }
    out.push_str(rest);
    out.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_of_the_language_files_is_read() {
        for source in [
            include_str!("../../../packages/locales/en.toml"),
            include_str!("../../../packages/locales/fr.toml"),
        ] {
            let lines = source.lines().map(str::trim);
            let texts = lines.filter(|l| !l.is_empty() && !l.starts_with(['#', '[']));
            assert_eq!(read(source).len(), texts.count());
        }
    }

    #[test]
    fn a_text_is_filled_in_once() {
        assert_eq!(
            filled("{a} and {b}, {c}", &[("a", "{b}"), ("b", "two")]),
            "{b} and two, {c}"
        );
        assert_eq!(filled("a { b", &[]), "a { b");
    }

    #[test]
    fn a_number_picks_its_form() {
        assert_eq!(count("list.count", 1, &[]), "1 note");
        assert_eq!(count("list.count", 0, &[]), "0 notes");
        assert_eq!(count("list.count", 12, &[]), "12 notes");
    }
}
