// SPDX-License-Identifier: AGPL-3.0-or-later

//! The spell checker of Windows, the one its own text fields use, with the
//! languages the user added in the settings and the words they taught it.

use std::path::Path;

use windows::System::UserProfile::GlobalizationPreferences;
use windows::Win32::Globalization::{ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IEnumString,
};
use windows::core::{HSTRING, PWSTR};

use crate::error::{Error, Result};
use crate::worker::Engine;
use crate::{Opened, SUGGESTIONS_MAX};

impl From<windows::core::Error> for Error {
    fn from(err: windows::core::Error) -> Self {
        Self::System(err.to_string())
    }
}

/// COM on this thread. It waits for jobs and handles no window messages,
/// which the other kind of COM thread must.
struct Com;

impl Com {
    fn start() -> Result<Self> {
        // SAFETY: only called on threads this crate starts, which end COM
        // when this value goes, on the same thread
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: made by the one call that succeeded in `start`
        unsafe { CoUninitialize() }
    }
}

/// One checker for each language that is on.
#[derive(Default)]
pub(crate) struct System {
    checkers: Vec<(String, ISpellChecker)>,
    missing: Vec<String>,
    errors: Vec<Error>,
    // last: the checkers must be gone before COM ends
    com: Option<Com>,
}

impl System {
    pub(crate) fn open(languages: Option<&[String]>, _words: &Path) -> Self {
        let mut system = Self::default();
        if let Err(err) = system.start(languages) {
            system.errors.push(err);
        }
        system
    }

    fn start(&mut self, languages: Option<&[String]>) -> Result<()> {
        self.com = Some(Com::start()?);
        let factory = factory()?;
        let wanted = match languages {
            Some(languages) => languages.to_vec(),
            None => GlobalizationPreferences::Languages()?
                .into_iter()
                .map(|tag| tag.to_string())
                .collect(),
        };
        for language in wanted {
            let tag = HSTRING::from(&language);
            // SAFETY: COM runs on this thread and the text outlives the call
            let made = unsafe {
                match factory.IsSupported(&tag) {
                    Ok(supported) if !supported.as_bool() => {
                        self.missing.push(language);
                        continue;
                    }
                    Ok(_) => factory.CreateSpellChecker(&tag),
                    Err(err) => Err(err),
                }
            };
            match made {
                Ok(checker) => self.checkers.push((language, checker)),
                Err(err) => self.errors.push(Error::Dictionary {
                    language,
                    reason: err.to_string(),
                }),
            }
        }
        Ok(())
    }
}

impl Engine for System {
    fn opened(&self) -> Opened {
        Opened {
            languages: self.checkers.iter().map(|(tag, _)| tag.clone()).collect(),
            missing: self.missing.clone(),
            errors: self.errors.clone(),
        }
    }

    fn knows(&self, word: &str) -> Option<bool> {
        let word = HSTRING::from(word);
        let mut answered = true;
        for (_, checker) in &self.checkers {
            match is_right(checker, &word) {
                Ok(true) => return Some(true),
                Ok(false) => {}
                Err(_) => answered = false,
            }
        }
        answered.then_some(false)
    }

    fn suggest(&self, word: &str) -> Vec<Vec<String>> {
        let word = HSTRING::from(word);
        self.checkers
            .iter()
            .map(|(_, checker)| {
                // SAFETY: COM runs on this thread and the text outlives the call
                let found = unsafe { checker.Suggest(&word) };
                // a language without an answer has nothing to suggest
                found.map_or_else(|_| Vec::new(), |found| strings(&found, SUGGESTIONS_MAX))
            })
            .collect()
    }

    /// One language is enough: a word is right when any of them knows it.
    fn learn(&mut self, word: &str) -> Result<()> {
        let (_, checker) = self.checkers.first().ok_or(Error::NoLanguage)?;
        // SAFETY: COM runs on this thread and the text outlives the call
        unsafe { checker.Add(&HSTRING::from(word)) }?;
        Ok(())
    }
}

/// The languages Windows has a spell checker for.
pub(crate) fn available() -> Result<Vec<String>> {
    let _com = Com::start()?;
    let factory = factory()?;
    // SAFETY: COM runs on this thread until `_com` goes, after the factory
    let mut found = strings(&unsafe { factory.SupportedLanguages() }?, usize::MAX);
    found.sort();
    Ok(found)
}

fn factory() -> Result<ISpellCheckerFactory> {
    // SAFETY: called after `Com::start` on the same thread
    Ok(unsafe { CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) }?)
}

fn is_right(checker: &ISpellChecker, word: &HSTRING) -> windows::core::Result<bool> {
    let mut error = None;
    // SAFETY: COM runs on this thread, the text and `error` outlive the calls
    unsafe { checker.Check(word)?.Next(&raw mut error) }.ok()?;
    Ok(error.is_none())
}

/// Up to `max` strings of a list. An error ends it like its end does.
fn strings(list: &IEnumString, max: usize) -> Vec<String> {
    let mut found = Vec::new();
    while found.len() < max {
        let mut next = [PWSTR::null()];
        // SAFETY: the list writes one string at most, ended by a zero and
        // ours to free
        unsafe {
            if list.Next(&mut next, None).is_err() || next[0].is_null() {
                break;
            }
            found.push(String::from_utf16_lossy(next[0].as_wide()));
            CoTaskMemFree(Some(next[0].as_ptr().cast()));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes in the dictionary of whoever runs it and takes the word out
    /// again, so it runs by hand only.
    #[test]
    #[ignore = "adds a word to the user's own dictionary and removes it"]
    fn a_learned_word_is_in_the_users_dictionary() {
        use windows::Win32::Globalization::ISpellChecker2;
        use windows::core::Interface;

        let word = "ficellotestage";
        let mut system = System::open(None, Path::new(""));
        assert_eq!(system.knows(word), Some(false));
        let learned = system.learn(word);
        let known = system.knows(word);
        let first: ISpellChecker2 = system.checkers[0].1.cast().unwrap();
        // SAFETY: COM runs on this thread and the text outlives the call
        unsafe { first.Remove(&HSTRING::from(word)) }.unwrap();
        assert_eq!((learned, known), (Ok(()), Some(true)));
        assert_eq!(system.knows(word), Some(false));
    }
}
