// SPDX-License-Identifier: AGPL-3.0-or-later

//! The thread that checks. It owns the checker of the system and is the only
//! one to write in the cache, so a word learned is never followed by an
//! answer from before.

use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::cache::Cache;
use crate::error::Result;
use crate::{Opened, lock};

/// The spell checker of a system.
pub(crate) trait Engine: 'static {
    /// The languages that are on and what went wrong.
    fn opened(&self) -> Opened;
    /// Whether a language knows the word, `None` without an answer.
    fn knows(&self, word: &str) -> Option<bool>;
    /// What each language suggests, the likeliest first.
    fn suggest(&self, word: &str) -> Vec<Vec<String>>;
    /// Adds a word to the user's own.
    fn learn(&mut self, word: &str) -> Result<()>;
}

/// What the thread is asked, with where to answer.
pub(crate) enum Job {
    Opened(Sender<Opened>),
    Know(Vec<String>, Arc<Mutex<Cache>>, Sender<Vec<bool>>),
    Suggest(String, Sender<Vec<Vec<String>>>),
    Learn(String, Arc<Mutex<Cache>>, Sender<Result<()>>),
}

/// Answers until the last checker is gone. An answer nobody waits for any
/// more is no failure.
pub(crate) fn work(mut engine: impl Engine, jobs: &Receiver<Job>) {
    let opened = engine.opened();
    let scripts: Vec<Script> = opened.languages.iter().map(|tag| script_of(tag)).collect();
    for job in jobs {
        match job {
            Job::Opened(answer) => {
                let _ = answer.send(opened.clone());
            }
            Job::Know(words, cache, answer) => {
                // a Russian sentence is not misspelled French
                let written = |word: &str| scripts.contains(&script(word));
                let answers: Vec<Option<bool>> = words
                    .iter()
                    .map(|word| {
                        if written(word) {
                            engine.knows(word)
                        } else {
                            Some(true)
                        }
                    })
                    .collect();
                let rights = answers.iter().map(|right| right.unwrap_or(true)).collect();
                {
                    let mut cache = lock(&cache);
                    for (word, right) in words.into_iter().zip(answers) {
                        if let Some(right) = right {
                            cache.insert(word, right);
                        }
                    }
                }
                // after the cache: the next check may come at once
                let _ = answer.send(rights);
            }
            Job::Suggest(word, answer) => {
                let _ = answer.send(engine.suggest(&word));
            }
            Job::Learn(word, cache, answer) => {
                let learned = engine.learn(&word);
                lock(&cache).forget_wrong();
                let _ = answer.send(learned);
            }
        }
    }
}

/// The letters a word is written in, as far as languages are told apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Script {
    Latin,
    Greek,
    Cyrillic,
    Other,
}

/// The script of the first letter that is not Latin, if any.
fn script(word: &str) -> Script {
    word.chars()
        .filter(|c| c.is_alphabetic())
        .map(|c| match c {
            '\0'..='\u{24f}' | '\u{1e00}'..='\u{1eff}' | '\u{fb00}'..='\u{fb06}' => Script::Latin,
            '\u{370}'..='\u{3ff}' | '\u{1f00}'..='\u{1fff}' => Script::Greek,
            '\u{400}'..='\u{52f}' => Script::Cyrillic,
            _ => Script::Other,
        })
        .find(|script| *script != Script::Latin)
        .unwrap_or(Script::Latin)
}

/// The script a language is written in, from its tag.
fn script_of(tag: &str) -> Script {
    let tag = tag.to_lowercase();
    let language = tag.split('-').next().unwrap_or_default();
    match language {
        _ if tag.contains("-latn") => Script::Latin,
        _ if tag.contains("-cyrl") => Script::Cyrillic,
        "el" => Script::Greek,
        "be" | "bg" | "kk" | "ky" | "mk" | "mn" | "ru" | "sr" | "tg" | "tt" | "uk" => {
            Script::Cyrillic
        }
        "am" | "ar" | "as" | "bn" | "bo" | "dz" | "fa" | "gu" | "he" | "hi" | "hy" | "ja"
        | "ka" | "km" | "kn" | "ko" | "kok" | "lo" | "ml" | "mr" | "my" | "ne" | "or" | "pa"
        | "ps" | "sa" | "sd" | "si" | "ta" | "te" | "th" | "ti" | "ug" | "ur" | "yi" | "zh" => {
            Script::Other
        }
        _ => Script::Latin,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_languages_are_told_apart_by_their_letters() {
        assert_eq!(script("œuvre"), script_of("fr-FR"));
        assert_eq!(script("Straße"), script_of("de"));
        assert_eq!(script("Việt"), script_of("vi-VN"));
        assert_eq!(script("заметка"), script_of("ru-RU"));
        assert_eq!(script("σημείωση"), script_of("el-GR"));
        assert_eq!(script("הערה"), script_of("he-IL"));
        assert_eq!(script("don't"), Script::Latin);
        assert_eq!(script_of("sr-Latn-RS"), Script::Latin);
        assert_eq!(script_of("sr-RS"), Script::Cyrillic);
    }
}
