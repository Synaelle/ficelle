// SPDX-License-Identifier: AGPL-3.0-or-later

//! What can go wrong with the spell check.

/// Everything that can go wrong in the spell check.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The spell checker of the system refused a call.
    #[error("system spell checker: {0}")]
    System(String),

    /// The dictionary of one language could not be read. The others work.
    #[error("dictionary {language}: {reason}")]
    Dictionary {
        /// The language, as `fr-FR`.
        language: String,
        /// Why, in English.
        reason: String,
    },

    /// The file of learned words could not be read or written.
    #[error("learned words: {0}")]
    Words(String),

    /// What was to be learned is empty or more than one word.
    #[error("only a single word can be learned")]
    NotAWord,

    /// A word was to be learned and no language is on.
    #[error("no language to learn the word in")]
    NoLanguage,

    /// The thread of the spell check is gone.
    #[error("the spell check has stopped")]
    Stopped,
}

impl Error {
    /// The kind of error, as the interface names it.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::System(_) => "system",
            Self::Dictionary { .. } => "dictionary",
            Self::Words(_) => "words",
            Self::NotAWord => "notAWord",
            Self::NoLanguage => "noLanguage",
            Self::Stopped => "stopped",
        }
    }
}

/// Result alias used across the crate.
pub type Result<T> = std::result::Result<T, Error>;
