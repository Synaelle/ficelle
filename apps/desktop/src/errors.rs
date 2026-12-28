// SPDX-License-Identifier: AGPL-3.0-or-later

//! Errors as the app says them: why, in words, and a short code to send
//! back. The code says where it happened and what went wrong, `SAVE-DATABASE`
//! for an edit the database refused.

use gpui_kit::SharedString;

use crate::session::Failure;
use crate::text::{fill, t};

/// Kinds that name no reason: their message is the reason.
const UNNAMED: [&str; 2] = ["unknown", "internal"];

/// Mistakes the person mends alone: the reason says it all, a code would only
/// be noise.
const PLAIN: [&str; 10] = [
    "cancelled",
    "notAnExport",
    "notBackup",
    "notMarkdown",
    "notRemembered",
    "notText",
    "passwordCancelled",
    "program",
    "tooLarge",
    "wrongPassword",
];

/// The longest message shown.
const DETAIL_MAX: usize = 160;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub reason: SharedString,
    /// `None` for a mistake that needs none.
    pub code: Option<SharedString>,
}

impl Shown {
    /// The reason and the code in one line.
    pub fn said(&self) -> SharedString {
        match &self.code {
            Some(code) => {
                let code = fill("common.errorCode", &[("code", code)]);
                format!("{} {code}", self.reason).into()
            }
            None => self.reason.clone(),
        }
    }
}

/// SAVE and wrongKey make SAVE-WRONG-KEY.
pub fn code(area: &str, kind: &str) -> String {
    let mut code = format!("{area}-");
    for letter in kind.chars() {
        if letter.is_uppercase() {
            code.push('-');
        }
        code.extend(letter.to_uppercase());
    }
    code
}

/// `failure` as it is said, for something that failed in `area`.
pub fn shown(failure: &Failure, area: &str) -> Shown {
    let named = |key: &str| {
        let text = t(key);
        (text != key).then_some(text)
    };
    let kind = failure.kind;
    let known = !UNNAMED.contains(&kind) && named(&format!("errors.{kind}")).is_some();
    let base = if known { kind } else { "unknown" };
    let words: Vec<_> = failure.detail.split_whitespace().collect();
    let detail: String = words.join(" ").chars().take(DETAIL_MAX).collect();
    let key = format!("errors.{base}Detail");
    let detailed = named(&key).filter(|_| !detail.is_empty());
    let reason = detailed.map_or_else(
        || t(&format!("errors.{base}")),
        |_| fill(&key, &[("detail", &detail)]),
    );
    Shown {
        reason,
        code: (!PLAIN.contains(&kind)).then(|| code(area, kind).into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_says_why_and_carries_its_code() {
        let full = shown(&Failure::new("diskFull", "write failed"), "SAVE");
        assert!(full.reason.starts_with("The disk is full"));
        assert_eq!(full.code.unwrap(), "SAVE-DISK-FULL");
        let odd = shown(&Failure::new("somethingNew", "it\n broke"), "OPEN");
        assert!(odd.reason.contains("it broke"));
        assert_eq!(odd.code.unwrap(), "OPEN-SOMETHING-NEW");
        assert_eq!(shown(&Failure::new("notMarkdown", ""), "IMPORT").code, None);
    }
}
