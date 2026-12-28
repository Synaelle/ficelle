// SPDX-License-Identifier: AGPL-3.0-or-later

//! The words already checked. A note is checked again at each key, and all
//! its words but one are the same.

use std::collections::HashMap;

/// Half of what is kept. A long novel has about 20,000 different words.
const HALF: usize = 20_000;

/// Two halves: when the recent one is full it takes the place of the older
/// one, so words nobody asked for lately go and the size has a bound.
#[derive(Default)]
pub(crate) struct Cache {
    recent: HashMap<String, bool>,
    older: HashMap<String, bool>,
}

impl Cache {
    /// Whether the word is right, `None` when it was not checked yet.
    pub(crate) fn get(&mut self, word: &str) -> Option<bool> {
        if let Some(&right) = self.recent.get(word) {
            return Some(right);
        }
        let (word, right) = self.older.remove_entry(word)?;
        self.insert(word, right);
        Some(right)
    }

    pub(crate) fn insert(&mut self, word: String, right: bool) {
        if self.recent.len() >= HALF {
            self.older = std::mem::take(&mut self.recent);
        }
        self.recent.insert(word, right);
    }

    /// Forgets the misspelled words: a word was learned, and it can make
    /// others right, such as itself with a capital.
    pub(crate) fn forget_wrong(&mut self) {
        self.recent.retain(|_, right| *right);
        self.older.retain(|_, right| *right);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cache_has_a_bound_and_keeps_the_words_in_use() {
        let mut cache = Cache::default();
        cache.insert("maison".into(), true);
        for n in 0..HALF * 5 {
            cache.insert(format!("word{n}"), false);
            assert_eq!(cache.get("maison"), Some(true));
            assert!(cache.recent.len() + cache.older.len() <= HALF * 2);
        }
        assert_eq!(cache.get("word0"), None);
    }

    #[test]
    fn learning_forgets_the_misspelled_words_only() {
        let mut cache = Cache::default();
        cache.insert("maison".into(), true);
        cache.insert("ficele".into(), false);
        cache.forget_wrong();
        assert_eq!(cache.get("maison"), Some(true));
        assert_eq!(cache.get("ficele"), None);
    }
}
