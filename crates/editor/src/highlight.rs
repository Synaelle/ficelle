// SPDX-License-Identifier: AGPL-3.0-or-later

//! The colours of the code in a code block. It is read anew at every key, so
//! each language has a small reader that goes over the code once, and no
//! parser that knows if the code is right.

mod code;
mod curly;
mod data;
mod dynamic;
mod markup;
mod scan;
mod script;
mod shell;
mod style;
#[cfg(test)]
mod tests;
mod words;

use std::ops::Range;

use scan::Scan;
use style::Sheet;

/// What a stretch of code is, for its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    /// A word of the language, or a name that comes with it.
    Keyword,
    /// A text in quotes, a pattern, or an added line.
    Text,
    /// A number, `true` and the like, a constant or a key.
    Number,
    /// A comment, or a note to the compiler.
    Comment,
    /// The name of a function, a type, a tag or a section.
    Title,
    /// A removed line.
    Deletion,
    /// Words in italic.
    Emphasis,
    /// Words in bold.
    Strong,
}

/// The languages to pick from, in order: what each is called, and its id, the
/// word written in the note.
pub const LANGUAGES: &[(&str, &str)] = &[
    ("Bash", "bash"),
    ("C", "c"),
    ("C++", "cpp"),
    ("C#", "csharp"),
    ("CSS", "css"),
    ("Diff", "diff"),
    ("Dockerfile", "dockerfile"),
    ("Go", "go"),
    ("HTML / XML", "xml"),
    ("INI / TOML", "ini"),
    ("Java", "java"),
    ("JavaScript", "javascript"),
    ("JSON", "json"),
    ("Kotlin", "kotlin"),
    ("Lua", "lua"),
    ("Markdown", "markdown"),
    ("PHP", "php"),
    ("PowerShell", "powershell"),
    ("Python", "python"),
    ("Ruby", "ruby"),
    ("Rust", "rust"),
    ("SCSS", "scss"),
    ("SQL", "sql"),
    ("Swift", "swift"),
    ("TypeScript", "typescript"),
    ("YAML", "yaml"),
];

/// Other words for some of them, with the id each means.
const ALIASES: &[(&str, &str)] = &[
    ("sh", "bash"),
    ("shell", "bash"),
    ("zsh", "bash"),
    ("h", "c"),
    ("c++", "cpp"),
    ("cc", "cpp"),
    ("hpp", "cpp"),
    ("cs", "csharp"),
    ("c#", "csharp"),
    ("patch", "diff"),
    ("docker", "dockerfile"),
    ("golang", "go"),
    ("html", "xml"),
    ("svg", "xml"),
    ("svelte", "xml"),
    ("vue", "xml"),
    ("toml", "ini"),
    ("conf", "ini"),
    ("js", "javascript"),
    ("jsx", "javascript"),
    ("mjs", "javascript"),
    ("jsonc", "json"),
    ("kt", "kotlin"),
    ("kts", "kotlin"),
    ("md", "markdown"),
    ("ps1", "powershell"),
    ("pwsh", "powershell"),
    ("py", "python"),
    ("rb", "ruby"),
    ("rs", "rust"),
    ("ts", "typescript"),
    ("tsx", "typescript"),
    ("yml", "yaml"),
];

/// The id of the language `word` means, the text after a fence. `None` for
/// one that is not known, which gets no colours.
#[must_use]
pub fn language(word: &str) -> Option<&'static str> {
    let word = word.trim();
    LANGUAGES
        .iter()
        .map(|(_, id)| (*id, *id))
        .chain(ALIASES.iter().copied())
        .find(|(name, _)| name.eq_ignore_ascii_case(word))
        .map(|(_, id)| id)
}

/// The stretches of `code` with a colour, in order and apart from each other.
/// `language` is an id from [`language`], any other gives none.
#[must_use]
pub fn colours(language: &str, code: &str) -> Vec<(Range<usize>, Token)> {
    let mut scan = Scan::new(code);
    let grammar = match language {
        "c" => &curly::C,
        "cpp" => &curly::CPP,
        "csharp" => &curly::CSHARP,
        "go" => &curly::GO,
        "java" => &curly::JAVA,
        "javascript" => &script::JAVASCRIPT,
        "kotlin" => &curly::KOTLIN,
        "lua" => &dynamic::LUA,
        "php" => &dynamic::PHP,
        "python" => &dynamic::PYTHON,
        "ruby" => &dynamic::RUBY,
        "rust" => &curly::RUST,
        "sql" => &dynamic::SQL,
        "swift" => &curly::SWIFT,
        "typescript" => &script::TYPESCRIPT,
        other => {
            match other {
                "bash" => shell::bash(&mut scan),
                "css" => style::css(&mut scan, Sheet::Css),
                "diff" => data::diff(&mut scan),
                "dockerfile" => data::dockerfile(&mut scan),
                "ini" => data::ini(&mut scan),
                "json" => data::json(&mut scan),
                "markdown" => markup::markdown(&mut scan),
                "powershell" => shell::powershell(&mut scan),
                "scss" => style::css(&mut scan, Sheet::Scss),
                "xml" => markup::xml(&mut scan),
                "yaml" => data::yaml(&mut scan),
                _ => {}
            }
            return scan.found;
        }
    };
    code::colour(&mut scan, grammar);
    scan.found
}
