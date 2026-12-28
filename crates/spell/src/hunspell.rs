// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Hunspell dictionaries installed on a Linux system, those `LibreOffice`
//! and Firefox read. Each language is two files with its tag for a name,
//! `fr_FR.dic` with the words and `fr_FR.aff` with their endings.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
use spellbook::Dictionary;

use crate::error::{Error, Result};
use crate::worker::Engine;
use crate::{Opened, is_word};

/// The dictionaries of the languages that are on.
pub(crate) struct System {
    dictionaries: Vec<(String, Dictionary)>,
    missing: Vec<String>,
    errors: Vec<Error>,
    /// The file of learned words, one a line.
    words: PathBuf,
}

impl System {
    pub(crate) fn open(languages: Option<&[String]>, words: &Path) -> Self {
        let languages = languages.map_or_else(user_languages, <[String]>::to_vec);
        Self::open_in(&system_folders(), &languages, words)
    }

    pub(crate) fn open_in(folders: &[PathBuf], languages: &[String], words: &Path) -> Self {
        let (chosen, missing) = choose(&installed(folders), languages);
        let mut system = Self {
            dictionaries: Vec::new(),
            missing,
            errors: Vec::new(),
            words: words.to_path_buf(),
        };
        for (language, dic) in chosen {
            match read(&dic) {
                Ok(dictionary) => system.dictionaries.push((language, dictionary)),
                Err(reason) => system.errors.push(Error::Dictionary { language, reason }),
            }
        }
        match fs::read_to_string(words) {
            Ok(learned) => learned.lines().for_each(|word| system.add(word.trim())),
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => system.errors.push(Error::Words(err.to_string())),
        }
        system
    }

    /// One language is enough: a word is right when any of them knows it.
    fn add(&mut self, word: &str) {
        if let Some((_, dictionary)) = self.dictionaries.first_mut()
            && is_word(word)
        {
            // fails on the marks after a slash only, which no word has
            let _ = dictionary.add(word);
        }
    }

    /// Puts a word at the end of the file, on a line of its own even where
    /// the file was edited by hand and ends without one.
    fn save(&self, word: &str) -> std::io::Result<()> {
        if let Some(folder) = self.words.parent() {
            fs::create_dir_all(folder)?;
        }
        let whole = match fs::read(&self.words) {
            Ok(own) => own.is_empty() || own.ends_with(b"\n"),
            Err(err) if err.kind() == ErrorKind::NotFound => true,
            Err(err) => return Err(err),
        };
        let line = format!("{}{word}\n", if whole { "" } else { "\n" });
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.words)?
            .write_all(line.as_bytes())
    }
}

impl Engine for System {
    fn opened(&self) -> Opened {
        Opened {
            languages: self
                .dictionaries
                .iter()
                .map(|(tag, _)| tag.clone())
                .collect(),
            missing: self.missing.clone(),
            errors: self.errors.clone(),
        }
    }

    fn knows(&self, word: &str) -> Option<bool> {
        Some(self.dictionaries.iter().any(|(_, own)| own.check(word)))
    }

    fn suggest(&self, word: &str) -> Vec<Vec<String>> {
        self.dictionaries
            .iter()
            .map(|(_, own)| {
                let mut found = Vec::new();
                own.suggest(word, &mut found);
                found
            })
            .collect()
    }

    fn learn(&mut self, word: &str) -> Result<()> {
        if self.knows(word) == Some(true) {
            return Ok(());
        }
        self.save(word)
            .map_err(|err| Error::Words(err.to_string()))?;
        self.add(word);
        Ok(())
    }
}

/// The languages with a dictionary on this computer.
#[expect(clippy::unnecessary_wraps, reason = "Windows' own can fail")]
pub(crate) fn available() -> Result<Vec<String>> {
    Ok(installed(&system_folders()).into_keys().collect())
}

/// The languages of the user's session, the preferred first.
fn user_languages() -> Vec<String> {
    let own = ["LANGUAGE", "LC_ALL", "LANG"].map(|name| env::var(name).unwrap_or_default());
    languages_in(&own)
}

/// Tags out of `fr_FR.UTF-8` and `fr_CA:fr:en`.
fn languages_in(variables: &[String]) -> Vec<String> {
    variables
        .iter()
        .flat_map(|own| own.split(':'))
        .map(|locale| tag(locale.split(['.', '@']).next().unwrap_or_default()))
        .filter(|tag| !matches!(tag.as_str(), "" | "C" | "POSIX"))
        .collect()
}

fn tag(name: &str) -> String {
    name.replace('_', "-")
}

fn system_folders() -> Vec<PathBuf> {
    let own = |name| env::var_os(name).filter(|value| !value.is_empty());
    let home = own("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(Path::new(&own("HOME")?).join(".local/share")));
    let shared = own("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share".into());
    // in a Flatpak /usr is its runtime, which has dictionaries, and the ones
    // of the system are under /run/host where it may see them
    let always = ["/usr/share", "/app/share", "/run/host/usr/share"];
    home.into_iter()
        .chain(env::split_paths(&shared))
        .chain(always.map(PathBuf::from))
        .flat_map(|data| ["hunspell", "myspell", "myspell/dicts"].map(|own| data.join(own)))
        .collect()
}

/// The word files of these folders by language. The first folder wins, so the
/// user's own dictionary goes before the system's.
fn installed(folders: &[PathBuf]) -> BTreeMap<String, PathBuf> {
    let mut found = BTreeMap::new();
    for folder in folders {
        // most of these folders are missing on any one system
        let Ok(files) = fs::read_dir(folder) else {
            continue;
        };
        for dic in files.flatten().map(|file| file.path()) {
            let name = dic.file_stem().and_then(|name| name.to_str());
            if let Some(name) = name
                && dic.extension().is_some_and(|end| end == "dic")
                && is_language(name)
                // a runtime has links to languages that are not installed
                && dic.exists()
                && dic.with_extension("aff").exists()
            {
                found.entry(tag(name)).or_insert(dic);
            }
        }
    }
    found
}

/// `fr`, `fr_FR` or `sr-Latn`, not the hyphenation rules older systems keep
/// in the same folder.
fn is_language(name: &str) -> bool {
    let language = name.split(['_', '-']).next().unwrap_or_default();
    (2..=3).contains(&language.len()) && language.bytes().all(|c| c.is_ascii_lowercase())
}

/// A dictionary for each wanted language, each once, and the languages that
/// have none.
fn choose(
    installed: &BTreeMap<String, PathBuf>,
    wanted: &[String],
) -> (Vec<(String, PathBuf)>, Vec<String>) {
    let mut chosen: Vec<(String, PathBuf)> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    let mut files = Vec::new();
    for wanted in wanted.iter().map(|own| tag(own)) {
        let language = wanted.split('-').next().unwrap_or_default();
        // "fr-FR" was chosen and "fr" comes after it, as LANGUAGE has them
        let general = language == wanted;
        if general
            && chosen
                .iter()
                .any(|(tag, _)| tag.split('-').next() == Some(language))
        {
            continue;
        }
        let Some(tag) = closest(installed, &wanted, language) else {
            let same = |own: &String| own.split('-').next() == Some(language);
            if !missing.iter().any(same) {
                missing.push(wanted);
            }
            continue;
        };
        // often fr_BE.dic is a link to fr_FR.dic
        let file = fs::canonicalize(&installed[tag]).unwrap_or_else(|_| installed[tag].clone());
        if !files.contains(&file) {
            chosen.push((tag.clone(), installed[tag].clone()));
            files.push(file);
        }
    }
    (chosen, missing)
}

/// The language as it was asked for, else without its country, else that of
/// the country it is named after or the first one: Swiss French is closer to
/// French than to nothing.
fn closest<'a>(
    installed: &'a BTreeMap<String, PathBuf>,
    wanted: &str,
    language: &str,
) -> Option<&'a String> {
    let home = match language {
        "en" => "en-US".to_string(),
        _ => format!("{language}-{}", language.to_uppercase()),
    };
    let is = |own: &str| installed.keys().find(|tag| tag.eq_ignore_ascii_case(own));
    is(wanted)
        .or_else(|| is(language))
        .or_else(|| is(&home))
        .or_else(|| {
            installed
                .keys()
                .find(|tag| tag.split('-').next() == Some(language))
        })
}

/// Reads a language, given its words. The reason of a failure is in English.
fn read(dic: &Path) -> std::result::Result<Dictionary, String> {
    let file = |path: &Path| fs::read(path).map_err(|err| format!("{}: {err}", path.display()));
    let aff = file(&dic.with_extension("aff"))?;
    let encoding = encoding(&aff)?;
    let (aff, _, _) = encoding.decode(&aff);
    let words = file(dic)?;
    let (words, _, _) = encoding.decode(&words);
    Dictionary::new(&aff, &words).map_err(|err| format!("{}: {err}", dic.display()))
}

/// The encoding both files are in, from the line `SET` of the first. Without
/// one it is Latin 1, as in Hunspell.
fn encoding(aff: &[u8]) -> std::result::Result<&'static Encoding, String> {
    if aff.starts_with(b"\xef\xbb\xbf") {
        return Ok(UTF_8);
    }
    let Some(name) = aff
        .split(|c| matches!(c, b'\n' | b'\r'))
        .find_map(|line| line.strip_prefix(b"SET"))
        .map(<[u8]>::trim_ascii)
    else {
        return Ok(WINDOWS_1252);
    };
    let own = name.strip_prefix(b"microsoft-").unwrap_or(name);
    Encoding::for_label(own)
        .ok_or_else(|| format!("unknown encoding {}", String::from_utf8_lossy(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AFF: &str = "SET UTF-8\nTRY esaitnrlu\nSFX S Y 1\nSFX S 0 s .\n";

    fn put(folder: &Path, name: &str, aff: &[u8], dic: &[u8]) {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join(format!("{name}.aff")), aff).unwrap();
        fs::write(folder.join(format!("{name}.dic")), dic).unwrap();
    }

    fn list(own: &[&str]) -> Vec<String> {
        own.iter().map(|own| (*own).to_string()).collect()
    }

    fn chosen(installed: &[&str], wanted: &[&str]) -> Vec<String> {
        let installed = installed
            .iter()
            .map(|tag| ((*tag).to_string(), PathBuf::from(tag)))
            .collect();
        choose(&installed, &list(wanted))
            .0
            .into_iter()
            .map(|(tag, _)| tag)
            .collect()
    }

    #[test]
    fn the_languages_are_those_of_the_session() {
        let own = list(&["fr_CA:fr:en_US", "", "fr_FR.UTF-8"]);
        assert_eq!(languages_in(&own), ["fr-CA", "fr", "en-US", "fr-FR"]);
        assert_eq!(languages_in(&list(&["", "C.UTF-8", "POSIX"])), [""; 0]);
        assert_eq!(languages_in(&list(&["ca_ES@valencia"])), ["ca-ES"]);
    }

    #[test]
    fn each_language_gets_the_closest_dictionary_once() {
        let all = ["de-DE", "en-GB", "en-US", "fr", "fr-FR"];
        assert_eq!(
            chosen(&all, &["fr-FR", "fr", "en-US", "en"]),
            ["fr-FR", "en-US"]
        );
        assert_eq!(chosen(&all, &["fr-CH", "de-AT"]), ["fr", "de-DE"]);
        assert_eq!(chosen(&all, &["en"]), ["en-US"]);
        assert_eq!(chosen(&["en-AU", "en-GB"], &["en-US"]), ["en-AU"]);
        assert_eq!(chosen(&all, &["EN_gb", "ja-JP"]), ["en-GB"]);
        assert_eq!(chosen(&[], &["fr"]), [""; 0]);
    }

    #[test]
    fn languages_without_a_dictionary_are_told_once() {
        let installed = BTreeMap::from([("en-US".to_string(), PathBuf::from("en-US"))]);
        let (_, missing) = choose(&installed, &list(&["fr-FR", "fr", "en", "de-DE"]));
        assert_eq!(missing, ["fr-FR", "de-DE"]);
    }

    #[test]
    fn dictionaries_are_found_with_both_files_and_the_first_folder_wins() {
        let home = tempfile::tempdir().unwrap();
        let (own, shared) = (home.path().join("own"), home.path().join("shared"));
        put(&own, "fr_FR", AFF.as_bytes(), b"1\nficelle\n");
        put(&shared, "fr_FR", AFF.as_bytes(), b"1\nmaison\n");
        put(&shared, "en_US", AFF.as_bytes(), b"1\nhouse\n");
        put(&shared, "hyph_fr", AFF.as_bytes(), b"");
        fs::write(shared.join("de_DE.dic"), "0\n").unwrap();
        let found = installed(&[own.clone(), home.path().join("missing"), shared]);
        assert_eq!(found.keys().collect::<Vec<_>>(), ["en-US", "fr-FR"]);
        assert_eq!(found["fr-FR"], own.join("fr_FR.dic"));
    }

    #[test]
    fn a_link_to_the_same_dictionary_is_read_once() {
        let home = tempfile::tempdir().unwrap();
        put(home.path(), "fr_FR", AFF.as_bytes(), b"1\nmaison\n");
        for end in ["aff", "dic"] {
            let to = home.path().join(format!("fr_BE.{end}"));
            std::os::unix::fs::symlink(home.path().join(format!("fr_FR.{end}")), to).unwrap();
        }
        let (found, _) = choose(
            &installed(&[home.path().into()]),
            &list(&["fr-BE", "fr-FR"]),
        );
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn dictionaries_older_than_utf_8_are_read() {
        let home = tempfile::tempdir().unwrap();
        put(home.path(), "fr", b"SET ISO8859-1\n", b"1\n\xe9t\xe9\n");
        put(home.path(), "ru", b"SET KOI8-R\n", b"1\n\xc4\xcf\xcd\n");
        put(
            home.path(),
            "uk",
            b"SET microsoft-cp1251\n",
            b"1\n\xe4\xb3\xec\n",
        );
        put(home.path(), "de", b"\n", b"1\n\xfcber\n");
        let system = System::open_in(
            &[home.path().into()],
            &list(&["fr", "ru", "uk", "de"]),
            &home.path().join("words.txt"),
        );
        assert_eq!(system.errors, []);
        for word in ["été", "дом", "дім", "über"] {
            assert_eq!(system.knows(word), Some(true), "{word}");
        }
    }

    #[test]
    fn a_broken_dictionary_is_told_and_the_others_work() {
        let home = tempfile::tempdir().unwrap();
        put(home.path(), "fr", b"SET EBCDIC\n", b"1\nmaison\n");
        put(home.path(), "de", AFF.as_bytes(), b"no number\n");
        put(home.path(), "en", AFF.as_bytes(), b"1\nhouse/S\n");
        let system = System::open_in(
            &[home.path().into()],
            &list(&["fr", "de", "en"]),
            &home.path().join("words.txt"),
        );
        let opened = system.opened();
        assert_eq!(opened.languages, ["en"]);
        assert_eq!(opened.errors.len(), 2);
        assert_eq!(system.knows("houses"), Some(true));
    }

    #[test]
    fn learned_words_are_kept_in_their_file() {
        let home = tempfile::tempdir().unwrap();
        put(home.path(), "fr", AFF.as_bytes(), b"1\nmaison\n");
        let words = home.path().join("new folder/words.txt");
        let open = || System::open_in(&[home.path().into()], &list(&["fr"]), &words);
        let mut system = open();
        assert_eq!(system.knows("ficelle"), Some(false));
        system.learn("ficelle").unwrap();
        system.learn("ficelle").unwrap();
        system.learn("maison").unwrap();
        assert_eq!(system.knows("Ficelle"), Some(true));
        assert_eq!(fs::read_to_string(&words).unwrap(), "ficelle\n");
        // edited by hand, without an end of line and with nonsense
        fs::write(&words, "ficelle\n\na/b\nnœud").unwrap();
        let mut system = open();
        assert_eq!(system.opened().errors, []);
        system.learn("baguette").unwrap();
        let system = open();
        for word in ["ficelle", "nœud", "baguette"] {
            assert_eq!(system.knows(word), Some(true), "{word}");
        }
        assert_eq!(system.suggest("ficele")[0], ["ficelle"]);
    }

    #[test]
    fn a_file_of_words_that_cannot_be_used_is_told() {
        let home = tempfile::tempdir().unwrap();
        put(home.path(), "fr", AFF.as_bytes(), b"1\nmaison\n");
        // a folder where the file should be
        let mut system = System::open_in(&[home.path().into()], &list(&["fr"]), home.path());
        assert!(matches!(system.opened().errors[..], [Error::Words(_)]));
        assert!(matches!(system.learn("ficelle"), Err(Error::Words(_))));
        assert_eq!(system.knows("maison"), Some(true));
    }
}
