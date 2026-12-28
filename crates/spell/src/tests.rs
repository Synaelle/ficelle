// SPDX-License-Identifier: AGPL-3.0-or-later

//! The checker as the editor uses it, first over a list of words, then over
//! what this computer has. Those skip a language that is not installed.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use super::*;

/// Knows a few words and counts what it is asked.
struct List {
    known: Vec<String>,
    asked: Arc<AtomicUsize>,
}

impl Engine for List {
    fn opened(&self) -> Opened {
        Opened {
            languages: vec!["fr-FR".into()],
            ..Opened::default()
        }
    }

    fn knows(&self, word: &str) -> Option<bool> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        (word != "muet").then(|| self.known.iter().any(|own| own == word))
    }

    fn suggest(&self, _: &str) -> Vec<Vec<String>> {
        let list = |own: &[&str]| own.iter().map(|own| (*own).to_string()).collect();
        vec![
            list(&["l'an", "faute", "lent", "élan"]),
            list(&["lane", "l'an", "land", "lawn"]),
            Vec::new(),
        ]
    }

    fn learn(&mut self, word: &str) -> Result<()> {
        self.known.push(word.into());
        Ok(())
    }
}

fn list(known: &str) -> (Checker, Arc<AtomicUsize>) {
    let asked = Arc::<AtomicUsize>::default();
    let engine = List {
        known: known.split(' ').map(String::from).collect(),
        asked: Arc::clone(&asked),
    };
    (Checker::start(move || engine), asked)
}

fn wrong<'a>(checker: &Checker, text: &'a str) -> Vec<&'a str> {
    checker
        .check(text)
        .into_iter()
        .map(|place| &text[place])
        .collect()
}

#[test]
fn a_word_is_asked_once() {
    let (checker, asked) = list("le chat dort");
    let text = "le chat dort, le chien dort, le chien";
    assert_eq!(wrong(&checker, text), ["chien", "chien"]);
    assert_eq!(asked.load(Ordering::Relaxed), 4);
    assert_eq!(wrong(&checker.clone(), text), ["chien", "chien"]);
    assert_eq!(asked.load(Ordering::Relaxed), 4);
}

#[test]
fn a_part_is_right_where_the_whole_word_is() {
    let (checker, _) = list("un week-end quelqu'un aujourd'hui prud'homme c'mon Marie's");
    let text = "week-end l’week-end quelqu’un aujourd’hui d’aujourd'hui c'mon Marie's";
    assert_eq!(wrong(&checker, text), [""; 0]);
    assert_eq!(
        wrong(&checker, "week-and un-un-deux"),
        ["week", "and", "deux"]
    );
}

#[test]
fn a_learned_word_is_right_at_once() {
    let (checker, _) = list("une");
    assert_eq!(wrong(&checker, "une ficelle"), ["ficelle"]);
    checker.learn("ficelle").unwrap();
    assert_eq!(wrong(&checker, "une ficelle"), [""; 0]);
    for no_word in ["", " ", "deux mots", "a/b", "deux\nlignes", "--"] {
        assert_eq!(checker.learn(no_word), Err(Error::NotAWord), "{no_word:?}");
    }
}

#[test]
fn a_word_without_an_answer_is_right_and_asked_again() {
    let (checker, asked) = list("une");
    assert_eq!(wrong(&checker, "muet"), [""; 0]);
    assert_eq!(wrong(&checker, "muet"), [""; 0]);
    assert_eq!(asked.load(Ordering::Relaxed), 2);
}

#[test]
fn other_alphabets_than_that_of_the_language_are_left_alone() {
    let (checker, _) = list("une");
    assert_eq!(
        wrong(&checker, "une заметка σημείωση 日本語 הערה nota"),
        ["nota"]
    );
}

#[test]
fn suggestions_take_turns_between_languages_and_end_at_five() {
    let (checker, _) = list("");
    assert_eq!(
        checker.suggest("lan"),
        ["l'an", "lane", "faute", "lent", "land"]
    );
    assert_eq!(checker.suggest("faute")[..2], ["l'an", "lane"]);
    assert_eq!(checker.suggest("l’ane")[0], "l’an");
}

#[test]
fn a_checker_whose_thread_ended_underlines_nothing_and_says_so() {
    let checker = Checker::start(|| -> List { std::panic::resume_unwind(Box::new(())) });
    assert_eq!(checker.opened().errors, [Error::Stopped]);
    assert_eq!(wrong(&checker, "rien nest faux"), [""; 0]);
    assert_eq!(checker.suggest("nest"), [""; 0]);
    assert_eq!(checker.learn("nest"), Err(Error::Stopped));
}

#[test]
fn clones_work_from_several_threads() {
    let (checker, _) = list("le chat dort");
    thread::scope(|scope| {
        for _ in 0..4 {
            let own = checker.clone();
            scope.spawn(move || {
                for n in 0..200 {
                    let text = format!("le chat{} dort", "s".repeat(n % 20));
                    assert_eq!(own.check(&text).len(), usize::from(n % 20 > 0));
                }
            });
        }
    });
}

/// The languages of this computer that a test needs, or `None` to skip it.
fn system(languages: &[&str]) -> Option<Checker> {
    let available = available().unwrap();
    println!("available: {available:?}");
    let missing = languages
        .iter()
        .find(|own| !available.iter().any(|tag| tag == *own));
    if let Some(missing) = missing {
        println!("skipped: no {missing} here");
        return None;
    }
    let languages: Vec<String> = languages.iter().map(|own| (*own).to_string()).collect();
    let checker = Checker::open(Some(&languages), Path::new("no file of learned words"));
    assert_eq!(
        checker.opened(),
        Opened {
            languages,
            ..Opened::default()
        }
    );
    Some(checker)
}

#[test]
fn a_language_nobody_has_leaves_everything_alone() {
    let checker = Checker::open(Some(&["tlh-Zz".into()]), Path::new("none"));
    let missing = vec!["tlh-Zz".into()];
    assert_eq!(
        checker.opened(),
        Opened {
            missing,
            ..Opened::default()
        }
    );
    assert_eq!(wrong(&checker, "nuqneH xqzw"), [""; 0]);
    assert_eq!(checker.suggest("xqzw"), [""; 0]);
}

#[test]
fn the_languages_of_the_user_open_without_an_error() {
    let opened = Checker::open(None, Path::new("none")).opened();
    println!("{opened:?}");
    assert_eq!(opened.errors, []);
}

#[test]
fn the_system_checks_english() {
    let Some(checker) = system(&["en-US"]) else {
        return;
    };
    let text =
        "I recieve nice letters, it isn't late, we'll stay at Marie's house. A well-known freind";
    assert_eq!(wrong(&checker, text), ["recieve", "freind"]);
    assert!(checker.suggest("freind").contains(&"friend".to_string()));
    assert!(checker.suggest("qzxwvkj").len() <= 5);
}

#[test]
fn the_system_checks_french() {
    let Some(checker) = system(&["fr-FR"]) else {
        return;
    };
    let text = "Aujourd’hui l'été s'achève, quelqu’un a oublié son parapluie jusqu'à demain. \
        Peut-être qu'il reviendra après-midi, dit-elle à l'arc-en-ciel du week-end, \
        c'est-à-dire presqu'île, prud'homme et lorsqu'elle vint. L'Écosse, l'œuvre, le cœur.";
    assert_eq!(wrong(&checker, text), [""; 0]);
    let text = "Une ficele à l'étte, apelle-moi";
    assert_eq!(wrong(&checker, text), ["ficele", "étte", "apelle"]);
    assert!(checker.suggest("ficele").contains(&"ficelle".to_string()));
}

#[test]
fn a_note_in_two_languages_has_only_its_mistakes_marked() {
    let Some(checker) = system(&["fr-FR", "en-US"]) else {
        return;
    };
    let text = "Réunion demain with the whole team, on parle du planning and the next relese";
    assert_eq!(wrong(&checker, text), ["relese"]);
}

/// Memory of this process in use, in kilobytes.
#[cfg(target_os = "linux")]
fn memory() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find_map(|line| line.strip_prefix("VmRSS:"));
    line.unwrap().trim_end_matches("kB").trim().parse().unwrap()
}

/// A note of 10,000 lines with about 10,000 different words.
fn long_note() -> String {
    let endings = ["", "s", "e", "es", "er", "ait", "ing", "ed", "ment", "ly"];
    let stems = [
        "maison", "travers", "demand", "regard", "paper", "window", "garden", "letter", "planche",
        "ficelle",
    ];
    let starts = [
        "", "re", "dé", "un", "pré", "sur", "over", "out", "in", "contre",
    ];
    let vowels = ["", "a", "o", "i", "u", "é", "ou", "ai", "en", "on"];
    let mut note = String::new();
    for line in 0..10_000_usize {
        note.push_str("Le chat dort dans l'herbe and the paper is on the table ");
        for (sign, list) in [(1, starts), (10, stems), (100, vowels), (1000, endings)] {
            note.push_str(list[line / sign % 10]);
        }
        note.push('\n');
    }
    note
}

#[test]
#[ignore = "measurement, run by hand"]
fn speed_and_memory() {
    #[cfg(target_os = "linux")]
    let before = memory();
    let start = Instant::now();
    let Some(checker) = system(&["fr-FR", "en-US"]).or_else(|| system(&["en-US"])) else {
        return;
    };
    println!("open {:?}", start.elapsed());
    #[cfg(target_os = "linux")]
    println!("dictionaries {} kB", memory() - before);
    let note = long_note();
    let count = words::words(&note).len();
    let start = Instant::now();
    let split = words::words(&note).len();
    println!(
        "split {split} words of {} bytes {:?}",
        note.len(),
        start.elapsed()
    );
    for turn in ["first", "again", "again"] {
        let start = Instant::now();
        let found = checker.check(&note).len();
        println!(
            "{turn} {:?}, {found} of {count} misspelled",
            start.elapsed()
        );
    }
    let start = Instant::now();
    checker.check("Le chat dort dans l'herbe and the paper is on the tablle");
    println!("a line with a new word {:?}", start.elapsed());
    for word in ["ficele", "freind", "anticonstitutionelement"] {
        let start = Instant::now();
        let found = checker.suggest(word);
        println!("suggest {word} {found:?} {:?}", start.elapsed());
    }
    #[cfg(target_os = "linux")]
    println!("in all {} kB", memory() - before);
}
