// SPDX-License-Identifier: AGPL-3.0-or-later

//! GitHub's names for emoji, `:smile:` without its colons. The common ones
//! only, from the list the core reads too.

use std::collections::HashMap;
use std::sync::OnceLock;

/// A flat map of names to emoji, with nothing escaped in it.
const NAMES: &str = include_str!("../../core/src/emoji.json");

/// The emoji called `name`, case counting.
#[must_use]
pub fn emoji(name: &str) -> Option<&'static str> {
    static TABLE: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        // every other piece between quotes is a string: a name, its emoji
        let mut strings = NAMES.split('"').skip(1).step_by(2);
        std::iter::from_fn(|| Some((strings.next()?, strings.next()?))).collect()
    });
    table.get(name).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_common_ones() {
        assert_eq!(emoji("smile"), Some("😄"));
        assert_eq!(emoji("100"), Some("💯"));
        assert_eq!(emoji("+1"), emoji("thumbsup"));
        assert_eq!(emoji("zzz"), Some("💤"));
        assert_eq!(emoji("SMILE"), None);
        assert_eq!(emoji("notanemoji"), None);
        assert_eq!(emoji(""), None);
    }

    #[test]
    fn every_line_of_the_list_is_read() {
        assert!(!NAMES.contains('\\'));
        let lines = NAMES.lines().filter(|line| line.contains(':'));
        for line in lines {
            let (name, sign) = line.trim().trim_end_matches(',').split_once(": ").unwrap();
            assert_eq!(emoji(name.trim_matches('"')), Some(sign.trim_matches('"')));
        }
    }
}
