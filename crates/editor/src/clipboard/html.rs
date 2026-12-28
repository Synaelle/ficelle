// SPDX-License-Identifier: AGPL-3.0-or-later

//! HTML cut into tags, words and comments, as a browser cuts it: anything is
//! read as something, nothing is refused.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::OnceLock;

/// A piece of a page.
#[derive(Debug)]
pub(super) enum Token<'a> {
    Open(Tag<'a>),
    /// The name of a tag that closes.
    Close(String),
    /// Words, their entities still written.
    Words(&'a str),
    Comment(&'a str),
    /// What a `<style>` holds.
    Css(&'a str),
}

/// A tag that opens.
#[derive(Debug)]
pub(super) struct Tag<'a> {
    pub name: String,
    /// `<br/>`
    pub closed: bool,
    attributes: Vec<(String, &'a str)>,
}

impl Tag<'_> {
    /// `<name>`, with nothing said of it.
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            closed: false,
            attributes: Vec::new(),
        }
    }

    pub fn get(&self, name: &str) -> Option<Cow<'_, str>> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| decoded(value, true))
    }

    pub fn has(&self, name: &str) -> bool {
        self.attributes.iter().any(|(key, _)| key == name)
    }

    /// Whether the attribute `name` is `value`, in any case.
    pub fn is(&self, name: &str, value: &str) -> bool {
        self.get(name)
            .is_some_and(|own| own.trim().eq_ignore_ascii_case(value))
    }
}

/// Elements whose inside is not HTML. None of them says a word on a page.
const RAW: [&str; 10] = [
    "script", "style", "title", "textarea", "noscript", "iframe", "noembed", "noframes", "xmp",
    "template",
];

/// Reads a page from its start.
pub(super) struct Tokens<'a> {
    rest: &'a str,
}

impl<'a> Tokens<'a> {
    pub fn new(html: &'a str) -> Self {
        Self { rest: html }
    }

    /// Takes the next `len` bytes.
    fn take(&mut self, len: usize) -> &'a str {
        let (taken, rest) = self.rest.split_at(len);
        self.rest = rest;
        taken
    }

    /// Takes up to `end`, which is passed over, or all that is left.
    fn until(&mut self, end: &str) -> &'a str {
        let found = self.rest.find(end);
        let taken = self.take(found.unwrap_or(self.rest.len()));
        self.take(end.len().min(self.rest.len()));
        taken
    }

    fn tag(&mut self) -> Tag<'a> {
        let name = self.name(&['/', '>']);
        let mut attributes = Vec::new();
        let mut closed = false;
        loop {
            let trimmed = self
                .rest
                .trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
            let passed = self.take(self.rest.len() - trimmed.len());
            if self.rest.is_empty() {
                break;
            }
            if self.rest.starts_with('>') {
                closed = passed.ends_with('/');
                self.take(1);
                break;
            }
            let key = self.name(&['/', '>', '=']);
            self.space();
            let value = if self.rest.starts_with('=') {
                self.take(1);
                self.space();
                match self.rest.as_bytes().first() {
                    Some(b'"') => self.quoted("\""),
                    Some(b'\'') => self.quoted("'"),
                    _ => {
                        let end = |c: char| c.is_ascii_whitespace() || c == '>';
                        self.take(self.rest.find(end).unwrap_or(self.rest.len()))
                    }
                }
            } else {
                ""
            };
            attributes.push((key, value));
        }
        Tag {
            name,
            closed,
            attributes,
        }
    }

    fn quoted(&mut self, quote: &str) -> &'a str {
        self.take(1);
        self.until(quote)
    }

    fn space(&mut self) {
        let trimmed = self
            .rest
            .trim_start_matches(|c: char| c.is_ascii_whitespace());
        self.take(self.rest.len() - trimmed.len());
    }

    /// A name up to a space or one of `ends`, at least one sign long.
    fn name(&mut self, ends: &[char]) -> String {
        let end = self
            .rest
            .char_indices()
            .skip(1)
            .find(|(_, c)| c.is_ascii_whitespace() || ends.contains(c))
            .map_or(self.rest.len(), |(at, _)| at);
        self.take(end).to_ascii_lowercase()
    }

    /// Takes what is inside a raw element, and the tag that closes it.
    fn raw(&mut self, name: &str) -> &'a str {
        let all = self.rest;
        let mut at = 0;
        while let Some(found) = all[at..].find("</") {
            let start = at + found;
            at = start + 2;
            let own = all.as_bytes()[at..].get(..name.len());
            if own.is_some_and(|own| own.eq_ignore_ascii_case(name.as_bytes())) {
                self.take(start);
                self.until(">");
                return &all[..start];
            }
        }
        self.take(all.len())
    }
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        loop {
            let mut signs = self.rest.bytes();
            let first = signs.next()?;
            let second = signs.next().unwrap_or(b' ');
            if first != b'<' || !(second.is_ascii_alphabetic() || b"!?/".contains(&second)) {
                // a `<` that opens nothing is a word
                let own = usize::from(first == b'<');
                let end = self.rest[own..]
                    .find('<')
                    .map_or(self.rest.len(), |at| at + own);
                return Some(Token::Words(self.take(end)));
            }
            if second.is_ascii_alphabetic() {
                self.take(1);
                let tag = self.tag();
                if RAW.contains(&tag.name.as_str()) {
                    let inside = self.raw(&tag.name);
                    if tag.name == "style" {
                        return Some(Token::Css(inside));
                    }
                    continue;
                }
                return Some(Token::Open(tag));
            }
            if second == b'/' && signs.next().is_some_and(|b| b.is_ascii_alphabetic()) {
                self.take(2);
                return Some(Token::Close(self.tag().name));
            }
            if self.rest.starts_with("<!--") {
                self.take(4);
                if self.rest.starts_with('>') || self.rest.starts_with("->") {
                    self.until(">");
                    continue;
                }
                return Some(Token::Comment(self.until("-->")));
            }
            self.take(2);
            return Some(Token::Comment(self.until(">")));
        }
    }
}

/// What numbers 128 to 159 stand for: old pages mean the Windows signs.
const WINDOWS: &str = "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ";

/// The names of the signs from 160 to 255, in order.
const LATIN: &str = "nbsp iexcl cent pound curren yen brvbar sect uml copy ordf laquo not shy reg \
    macr deg plusmn sup2 sup3 acute micro para middot cedil sup1 ordm raquo frac14 frac12 frac34 \
    iquest Agrave Aacute Acirc Atilde Auml Aring AElig Ccedil Egrave Eacute Ecirc Euml Igrave \
    Iacute Icirc Iuml ETH Ntilde Ograve Oacute Ocirc Otilde Ouml times Oslash Ugrave Uacute Ucirc \
    Uuml Yacute THORN szlig agrave aacute acirc atilde auml aring aelig ccedil egrave eacute ecirc \
    euml igrave iacute icirc iuml eth ntilde ograve oacute ocirc otilde ouml divide oslash ugrave \
    uacute ucirc uuml yacute thorn yuml";

/// Names and their signs, one after the other.
const SIGNS: &str = "apos ' OElig Œ oelig œ Scaron Š scaron š Yuml Ÿ fnof ƒ circ ˆ tilde ˜ \
    Alpha Α Beta Β Gamma Γ Delta Δ Epsilon Ε Zeta Ζ Eta Η Theta Θ Iota Ι Kappa Κ Lambda Λ Mu Μ \
    Nu Ν Xi Ξ Omicron Ο Pi Π Rho Ρ Sigma Σ Tau Τ Upsilon Υ Phi Φ Chi Χ Psi Ψ Omega Ω alpha α \
    beta β gamma γ delta δ epsilon ε zeta ζ eta η theta θ iota ι kappa κ lambda λ mu μ nu ν xi ξ \
    omicron ο pi π rho ρ sigmaf ς sigma σ tau τ upsilon υ phi φ chi χ psi ψ omega ω thetasym ϑ \
    upsih ϒ piv ϖ ndash – mdash — lsquo ‘ rsquo ’ sbquo ‚ ldquo “ rdquo ” bdquo „ dagger † \
    Dagger ‡ bull • hellip … permil ‰ prime ′ Prime ″ lsaquo ‹ rsaquo › oline ‾ frasl ⁄ euro € \
    image ℑ weierp ℘ real ℜ trade ™ alefsym ℵ larr ← uarr ↑ rarr → darr ↓ harr ↔ crarr ↵ lArr ⇐ \
    uArr ⇑ rArr ⇒ dArr ⇓ hArr ⇔ forall ∀ part ∂ exist ∃ empty ∅ nabla ∇ isin ∈ notin ∉ ni ∋ \
    prod ∏ sum ∑ minus − lowast ∗ radic √ prop ∝ infin ∞ ang ∠ and ∧ or ∨ cap ∩ cup ∪ int ∫ \
    there4 ∴ sim ∼ cong ≅ asymp ≈ ne ≠ equiv ≡ le ≤ ge ≥ sub ⊂ sup ⊃ nsub ⊄ sube ⊆ supe ⊇ \
    oplus ⊕ otimes ⊗ perp ⊥ sdot ⋅ lceil ⌈ rceil ⌉ lfloor ⌊ rfloor ⌋ lang ⟨ rang ⟩ loz ◊ \
    spades ♠ clubs ♣ hearts ♥ diams ♦ check ✓ cross ✗ star ☆ starf ★ num # dollar $ percnt % \
    lpar ( rpar ) ast * plus + comma , period . sol / colon : semi ; equals = quest ? excl ! \
    commat @ lsqb [ lbrack [ rsqb ] rbrack ] bsol \\ Hat ^ lowbar _ grave ` lcub { lbrace { \
    rcub } rbrace } vert | verbar | hyphen ‐";

/// The signs that have a name, and whether it is old enough to be read
/// without its `;`.
fn names() -> &'static HashMap<&'static str, (char, bool)> {
    static NAMES: OnceLock<HashMap<&str, (char, bool)>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names = HashMap::new();
        let old = [("quot", '"'), ("amp", '&'), ("lt", '<'), ("gt", '>')];
        names.extend(old.map(|(name, sign)| (name, (sign, true))));
        for (name, sign) in LATIN.split_whitespace().zip('\u{a0}'..) {
            names.insert(name, (sign, true));
        }
        let mut words = SIGNS.split_whitespace();
        while let (Some(name), Some(sign)) = (words.next(), words.next()) {
            names.extend(sign.chars().next().map(|sign| (name, (sign, false))));
        }
        // the ones nobody could see above
        let blank = [
            ("ensp", '\u{2002}'),
            ("emsp", '\u{2003}'),
            ("thinsp", '\u{2009}'),
            ("zwnj", '\u{200c}'),
            ("zwj", '\u{200d}'),
            ("lrm", '\u{200e}'),
            ("rlm", '\u{200f}'),
            ("Tab", '\t'),
            ("NewLine", '\n'),
        ];
        names.extend(blank.map(|(name, sign)| (name, (sign, false))));
        names
    })
}

/// `text` with its entities read. In an attribute they need their `;`, or
/// addresses with `&copy=` in them would break.
pub(super) fn decoded(text: &str, attribute: bool) -> Cow<'_, str> {
    let Some((before, rest)) = text.split_once('&') else {
        return Cow::Borrowed(text);
    };
    let mut out = before.to_owned();
    for part in rest.split('&') {
        if let Some((sign, len)) = entity(part, attribute) {
            out.push(sign);
            out.push_str(&part[len..]);
        } else {
            out.push('&');
            out.push_str(part);
        }
    }
    Cow::Owned(out)
}

/// The sign an entity stands for and its length, `text` being what comes
/// after the `&`.
fn entity(text: &str, attribute: bool) -> Option<(char, usize)> {
    let end = |len: usize| len + usize::from(text[len..].starts_with(';'));
    if let Some(number) = text.strip_prefix('#') {
        let hex = number.starts_with(['x', 'X']);
        let radix = if hex { 16 } else { 10 };
        let digits = &number[usize::from(hex)..];
        let len = digits.chars().take_while(|c| c.is_digit(radix)).count();
        if len == 0 {
            return None;
        }
        let code = u32::from_str_radix(&digits[..len], radix).unwrap_or(0);
        let sign = match code {
            0 => None,
            128..=159 => WINDOWS.chars().nth(code as usize - 128),
            _ => char::from_u32(code),
        };
        let len = 1 + usize::from(hex) + len;
        return Some((sign.unwrap_or(char::REPLACEMENT_CHARACTER), end(len)));
    }
    let len = text
        .bytes()
        .take(32)
        .take_while(u8::is_ascii_alphanumeric)
        .count();
    let (sign, old) = *names().get(&text[..len])?;
    let closed = text[len..].starts_with(';');
    (closed || old && !attribute).then(|| (sign, end(len)))
}
