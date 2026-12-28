// SPDX-License-Identifier: AGPL-3.0-or-later

//! Spell check for the desktop app, with no window code in it. Windows has a
//! checker of its own, Linux the Hunspell dictionaries `LibreOffice` uses. A
//! word is right when one of the languages that are on knows it, since many
//! people write in two.
//!
//! ```no_run
//! let words = std::path::Path::new("learned-words.txt");
//! let checker = app_spell::Checker::open(None, words);
//! let text = "The wether is nice";
//! for place in checker.check(text) {
//!     println!("{} {:?}", &text[place.clone()], checker.suggest(&text[place]));
//! }
//! ```

mod cache;
mod error;
#[cfg(not(windows))]
mod hunspell;
#[cfg(test)]
mod tests;
#[cfg(windows)]
#[expect(unsafe_code, reason = "every call of the Windows checker is unsafe")]
mod windows;
mod words;
mod worker;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

#[cfg(not(windows))]
use self::hunspell as system;
#[cfg(windows)]
use self::windows as system;
use cache::Cache;
pub use error::{Error, Result};
use words::plain;
use worker::{Engine, Job};

/// How many suggestions a word gets at most.
const SUGGESTIONS_MAX: usize = 5;

/// Words sent to the checking thread at once. A long note is sent in many
/// turns, so the suggestions of a menu wait for one of them and not for all.
const TURN: usize = 256;

/// What a checker found to work with.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Opened {
    /// The languages that are on, as `fr-FR`. With none, nothing is ever
    /// misspelled.
    pub languages: Vec<String>,
    /// The languages asked for that this computer has no dictionary of. On
    /// Windows they come with the language's typing features.
    pub missing: Vec<String>,
    /// What did not work. The languages above work all the same.
    pub errors: Vec<Error>,
}

/// A spell checker on a thread of its own, which ends with the last clone.
/// Every call waits for that thread, the first ones until the dictionaries
/// are read, so none belongs on the thread that draws.
#[derive(Clone)]
pub struct Checker {
    jobs: Sender<Job>,
    cache: Arc<Mutex<Cache>>,
}

impl Checker {
    /// Starts a checker and returns at once. `languages` are tags such as
    /// `fr-FR` or `fr`, `None` for those the user set in the system. `words`
    /// is the file learned words are kept in, one a line. Windows has its own
    /// and leaves it alone.
    pub fn open(languages: Option<&[String]>, words: &Path) -> Self {
        let languages = languages.map(<[String]>::to_vec);
        let words = words.to_path_buf();
        Self::start(move || system::System::open(languages.as_deref(), &words))
    }

    /// The engine is made on the thread it works on: Windows' checker may not
    /// leave it.
    fn start<E: Engine>(open: impl FnOnce() -> E + Send + 'static) -> Self {
        let (jobs, received) = channel();
        // where no thread can start, the jobs have no receiver and every
        // answer is that of a checker that has stopped
        let _ = thread::Builder::new()
            .name("spell check".into())
            .spawn(move || worker::work(open(), &received));
        Self {
            jobs,
            cache: Arc::default(),
        }
    }

    /// The languages that are on and what went wrong, once all are read.
    pub fn opened(&self) -> Opened {
        self.ask(Job::Opened).unwrap_or_else(|| Opened {
            errors: vec![Error::Stopped],
            ..Opened::default()
        })
    }

    /// The misspelled words of `text`, as byte ranges in order. A word the
    /// system gives no answer for counts as right.
    pub fn check(&self, text: &str) -> Vec<Range<usize>> {
        let words = words::words(text);
        let own = |range: &Range<usize>| plain(&text[range.clone()]);
        let known = self.known(
            &words
                .iter()
                .map(|word| own(&word.range))
                .collect::<Vec<_>>(),
        );
        let unknown: Vec<_> = words
            .iter()
            .zip(known)
            .filter_map(|(word, right)| (!right).then_some(word))
            .collect();
        // "week" is no French word and "week-end" is
        let around: Vec<_> = unknown
            .iter()
            .flat_map(|word| [own(&word.joined), own(&word.full)])
            .collect();
        unknown
            .iter()
            .zip(self.known(&around).chunks(2))
            .filter(|(_, around)| !around.contains(&true))
            .map(|(word, _)| word.range.clone())
            .collect()
    }

    /// Up to five words that could be meant, the likeliest first. `word` is
    /// one that [`check`](Self::check) gave.
    pub fn suggest(&self, word: &str) -> Vec<String> {
        let own = plain(word).into_owned();
        let lists = self
            .ask(|answer| Job::Suggest(own.clone(), answer))
            .unwrap_or_default();
        let mut found: Vec<String> = Vec::new();
        // the first of each language, then the second of each: which one the
        // word was meant in is not known
        let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
        for suggestion in
            (0..longest).flat_map(|at| lists.iter().filter_map(move |own| own.get(at)))
        {
            if found.len() < SUGGESTIONS_MAX && *suggestion != own && !found.contains(suggestion) {
                found.push(suggestion.clone());
            }
        }
        if word.contains('’') {
            for suggestion in &mut found {
                *suggestion = suggestion.replace('\'', "’");
            }
        }
        found
    }

    /// Adds a word to the user's dictionary: that of Windows, or the file
    /// given to [`open`](Self::open). It is right from the next check on.
    ///
    /// # Errors
    ///
    /// [`Error::NotAWord`] for anything but a single word,
    /// [`Error::NoLanguage`] on Windows when no language is on, otherwise the
    /// reason the word could not be saved.
    pub fn learn(&self, word: &str) -> Result<()> {
        let word = plain(word).into_owned();
        if !is_word(&word) {
            return Err(Error::NotAWord);
        }
        let cache = Arc::clone(&self.cache);
        self.ask(|answer| Job::Learn(word, cache, answer))
            .unwrap_or(Err(Error::Stopped))
    }

    /// Whether each word is right, from the cache or the checking thread.
    fn known(&self, words: &[Cow<'_, str>]) -> Vec<bool> {
        let cached: Vec<Option<bool>> = {
            let mut cache = lock(&self.cache);
            words.iter().map(|word| cache.get(word)).collect()
        };
        let mut seen = HashSet::new();
        let new: Vec<&str> = words
            .iter()
            .zip(&cached)
            .filter(|&(word, right)| right.is_none() && seen.insert(word.as_ref()))
            .map(|(word, _)| word.as_ref())
            .collect();
        let mut answers: HashMap<&str, bool> = HashMap::new();
        for turn in new.chunks(TURN) {
            let asked = turn.iter().map(|word| (*word).to_string()).collect();
            let cache = Arc::clone(&self.cache);
            let Some(rights) = self.ask(|answer| Job::Know(asked, cache, answer)) else {
                break;
            };
            answers.extend(turn.iter().copied().zip(rights));
        }
        words
            .iter()
            .zip(cached)
            .map(|(word, right)| {
                right
                    .or_else(|| answers.get(word.as_ref()).copied())
                    .unwrap_or(true)
            })
            .collect()
    }

    /// Sends a job and waits for its answer, `None` when the thread is gone.
    fn ask<T>(&self, job: impl FnOnce(Sender<T>) -> Job) -> Option<T> {
        let (answer, received) = channel();
        self.jobs.send(job(answer)).ok()?;
        received.recv().ok()
    }
}

/// The languages this computer can check, as `fr-FR`, sorted. It reads
/// folders or asks Windows, so it can take a moment.
///
/// # Errors
///
/// [`Error::System`] when Windows' checker does not answer.
pub fn available() -> Result<Vec<String>> {
    // the thread that asks may use Windows' objects in another way already
    thread::spawn(system::available)
        .join()
        .unwrap_or(Err(Error::Stopped))
}

/// Whether this is a single word, as a file with one a line can keep it.
fn is_word(word: &str) -> bool {
    word.contains(char::is_alphanumeric)
        && !word.contains(|c: char| c.is_whitespace() || c.is_control() || c == '/' || c == '\\')
}

/// The cache holds nothing half written, so a panic elsewhere changes nothing.
fn lock(cache: &Mutex<Cache>) -> std::sync::MutexGuard<'_, Cache> {
    cache.lock().unwrap_or_else(PoisonError::into_inner)
}
