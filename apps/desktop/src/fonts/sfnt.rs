// SPDX-License-Identifier: AGPL-3.0-or-later

//! A downloaded font as the window reads it. It is unpacked, since GPUI reads
//! no WOFF2, the letters that came in another file are put back in, since GPUI
//! looks for a missing one only in the fonts of the system, and it gets the
//! name the app asks for it by.

mod merge;

use std::collections::BTreeMap;

use crate::session::Failure;

/// The length of the font's own head, and of what it says of each table.
const HEAD: usize = 12;
const ENTRY: usize = 16;

fn broken(what: impl std::fmt::Display) -> Failure {
    Failure::new("file", format!("the font cannot be read: {what}"))
}

/// The font packed in `woff2`, named `family`, with the letters of `further`.
pub fn read(
    woff2: &[u8],
    further: Option<&[u8]>,
    family: &str,
    bold: bool,
    italic: bool,
) -> Result<Vec<u8>, Failure> {
    let cut = || broken("a table is cut short");
    let mut font = Tables::unpacked(woff2)?;
    if let Some(further) = further {
        let further = Tables::unpacked(further)?;
        font = merge::merged(font, &further).ok_or_else(cut)?;
    }
    font.name(family, bold, italic).ok_or_else(cut)?;
    font.written().ok_or_else(cut)
}

fn short(bytes: &[u8], at: usize) -> Option<u16> {
    let bytes = bytes.get(at..at + 2)?;
    Some(u16::from_be_bytes(bytes.try_into().ok()?))
}

fn long(bytes: &[u8], at: usize) -> Option<u32> {
    let bytes = bytes.get(at..at + 4)?;
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}

fn whole(bytes: &[u8], at: usize) -> Option<usize> {
    usize::try_from(long(bytes, at)?).ok()
}

fn put(bytes: &mut [u8], at: usize, value: &[u8]) -> Option<()> {
    bytes.get_mut(at..at + value.len())?.copy_from_slice(value);
    Some(())
}

/// The sum of the words of a table, as the font keeps it to be checked by.
fn sum(table: &[u8]) -> u32 {
    table.chunks(4).fold(0_u32, |sum, chunk| {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

type Tag = [u8; 4];

/// A font as its tables.
#[derive(Clone)]
struct Tables {
    /// What kind of outlines it has.
    kind: Tag,
    tables: BTreeMap<Tag, Vec<u8>>,
}

impl Tables {
    fn unpacked(woff2: &[u8]) -> Result<Self, Failure> {
        let font = woff2_patched::convert_woff2_to_ttf(&mut &*woff2).map_err(broken)?;
        Self::of(&font).ok_or_else(|| broken("a table is cut short"))
    }

    fn of(font: &[u8]) -> Option<Self> {
        let count = usize::from(short(font, 4)?);
        let tables = (0..count).map(|index| {
            let entry = HEAD + index * ENTRY;
            let from = whole(font, entry + 8)?;
            let table = font.get(from..from + whole(font, entry + 12)?)?;
            Some((font.get(entry..entry + 4)?.try_into().ok()?, table.to_vec()))
        });
        Some(Self {
            kind: font.get(..4)?.try_into().ok()?,
            tables: tables.collect::<Option<_>>()?,
        })
    }

    fn get(&self, tag: Tag) -> Option<&[u8]> {
        self.tables.get(&tag).map(Vec::as_slice)
    }

    fn get_mut(&mut self, tag: Tag) -> Option<&mut Vec<u8>> {
        self.tables.get_mut(&tag)
    }

    /// Gives it the names that Windows and Linux look for.
    fn name(&mut self, family: &str, bold: bool, italic: bool) -> Option<()> {
        let style = match (bold, italic) {
            (false, false) => "Regular",
            (true, false) => "Bold",
            (false, true) => "Italic",
            (true, true) => "Bold Italic",
        };
        let full = format!("{family} {style}");
        let plain = full.replace(' ', "");
        let own = [(1_u16, family), (2, style), (4, &full), (6, &plain)];
        let mut table = Vec::new();
        let mut text = Vec::new();
        let count = u16::try_from(own.len()).ok()?;
        for part in [0, count, 6 + count * 12] {
            table.extend(part.to_be_bytes());
        }
        for (id, name) in own {
            let from = u16::try_from(text.len()).ok()?;
            text.extend(name.encode_utf16().flat_map(u16::to_be_bytes));
            let len = u16::try_from(text.len()).ok()? - from;
            // Windows, two bytes a letter, English
            for part in [3, 1, 0x409, id, len, from] {
                table.extend(part.to_be_bytes());
            }
        }
        table.extend(text);
        self.tables.insert(*b"name", table);
        // it tells the styles apart by names that are gone
        self.tables.remove(b"STAT");
        Some(())
    }

    /// The font as a file.
    fn written(mut self) -> Option<Vec<u8>> {
        // the sum of the whole font counts as nothing in it
        put(self.get_mut(*b"head")?, 8, &[0; 4])?;
        let count = u16::try_from(self.tables.len()).ok()?;
        let steps = u16::try_from(count.checked_ilog2()?).ok()?;
        let range = 16 << steps;
        let mut out = self.kind.to_vec();
        for part in [count, range, steps, count * 16 - range] {
            out.extend(part.to_be_bytes());
        }
        let mut at = HEAD + self.tables.len() * ENTRY;
        for (tag, table) in &self.tables {
            out.extend(tag);
            for part in [
                sum(table),
                u32::try_from(at).ok()?,
                u32::try_from(table.len()).ok()?,
            ] {
                out.extend(part.to_be_bytes());
            }
            at += table.len().next_multiple_of(4);
        }
        let mut head = None;
        for (tag, table) in &self.tables {
            if tag == b"head" {
                head = Some(out.len());
            }
            out.extend(table);
            out.resize(out.len().next_multiple_of(4), 0);
        }
        let total = 0xB1B0_AFBA_u32.wrapping_sub(sum(&out));
        put(&mut out, head? + 8, &total.to_be_bytes())?;
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::DYSLEXIC_MONO;

    #[test]
    fn a_font_is_unpacked_under_the_name_it_is_given() {
        let font = read(DYSLEXIC_MONO, None, "Some Mono", false, false).unwrap();
        // what a font sums up to when nothing in it is damaged
        assert_eq!(sum(&font), 0xB1B0_AFBA);
        let (font, plain) = (
            Tables::of(&font).unwrap(),
            Tables::unpacked(DYSLEXIC_MONO).unwrap(),
        );
        for tag in [*b"cmap", *b"glyf", *b"hmtx"] {
            assert_eq!(font.get(tag), plain.get(tag));
        }
        let wide: Vec<u8> = "Some Mono"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        let names = font.get(*b"name").unwrap();
        assert!(names.windows(wide.len()).any(|part| part == wide));
    }

    #[test]
    fn a_font_cut_short_is_refused() {
        let cut = read(&DYSLEXIC_MONO[..200], None, "Some Mono", false, false);
        assert_eq!(cut.unwrap_err().kind, "file");
    }
}
