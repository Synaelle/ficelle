// SPDX-License-Identifier: AGPL-3.0-or-later

//! A downloaded font as the window reads it: unpacked, since GPUI reads no
//! WOFF2, and under the name the app asks for it by.

use crate::session::Failure;

/// The length of the font's own head, and of what it says of each table.
const HEAD: usize = 12;
const ENTRY: usize = 16;

fn broken(what: impl std::fmt::Display) -> Failure {
    Failure::new("file", format!("the font cannot be read: {what}"))
}

/// The font packed in `woff2`, named `family`.
pub fn read(woff2: &[u8], family: &str, bold: bool, italic: bool) -> Result<Vec<u8>, Failure> {
    let font = woff2_patched::convert_woff2_to_ttf(&mut &*woff2).map_err(broken)?;
    renamed(&font, family, bold, italic).ok_or_else(|| broken("a table is cut short"))
}

fn short(font: &[u8], at: usize) -> Option<u16> {
    let bytes = font.get(at..at + 2)?;
    Some(u16::from_be_bytes(bytes.try_into().ok()?))
}

fn long(font: &[u8], at: usize) -> Option<u32> {
    let bytes = font.get(at..at + 4)?;
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}

fn whole(font: &[u8], at: usize) -> Option<usize> {
    usize::try_from(long(font, at)?).ok()
}

/// The sum of the words of a table, as the font keeps it to be checked by.
fn sum(table: &[u8]) -> u32 {
    table.chunks(4).fold(0_u32, |sum, chunk| {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// The names of the font, as Windows and Linux look for them.
fn names(family: &str, bold: bool, italic: bool) -> Option<Vec<u8>> {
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
    Some(table)
}

/// `font` with other names, `None` when it is not whole.
fn renamed(font: &[u8], family: &str, bold: bool, italic: bool) -> Option<Vec<u8>> {
    let count = usize::from(short(font, 4)?);
    let own = names(family, bold, italic)?;
    let mut out = font.get(..HEAD + count * ENTRY)?.to_vec();
    let mut head = None;
    for index in 0..count {
        let entry = HEAD + index * ENTRY;
        let tag = font.get(entry..entry + 4)?;
        let from = whole(font, entry + 8)?;
        let mut table = font.get(from..from + whole(font, entry + 12)?)?;
        if tag == b"name" {
            table = &own;
        }
        let at = out.len();
        if tag == b"head" {
            head = Some(at + 8);
        }
        out.extend(table);
        out.resize(out.len().next_multiple_of(4), 0);
        if tag == b"head" {
            // the sum of the whole font counts as nothing in its own table's
            out.get_mut(at + 8..at + 12)?.fill(0);
        }
        let said = [
            sum(&out[at..]),
            u32::try_from(at).ok()?,
            u32::try_from(table.len()).ok()?,
        ];
        for (part, word) in said.into_iter().enumerate() {
            let place = entry + 4 + part * 4;
            out[place..place + 4].copy_from_slice(&word.to_be_bytes());
        }
    }
    let total = 0xB1B0_AFBA_u32.wrapping_sub(sum(&out));
    let head = head?;
    out[head..head + 4].copy_from_slice(&total.to_be_bytes());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::DYSLEXIC_MONO;

    fn table<'a>(font: &'a [u8], tag: &[u8]) -> &'a [u8] {
        let count = usize::from(short(font, 4).unwrap());
        let entry = (0..count)
            .map(|index| HEAD + index * ENTRY)
            .find(|entry| &font[*entry..entry + 4] == tag)
            .unwrap();
        let from = whole(font, entry + 8).unwrap();
        &font[from..from + whole(font, entry + 12).unwrap()]
    }

    #[test]
    fn a_font_is_unpacked_under_the_name_it_is_given() {
        let font = read(DYSLEXIC_MONO, "Some Mono", false, false).unwrap();
        let plain = woff2_patched::convert_woff2_to_ttf(&mut &*DYSLEXIC_MONO).unwrap();
        for tag in [b"cmap", b"glyf", b"hmtx"] {
            assert_eq!(table(&font, tag), table(&plain, tag));
        }
        let wide: Vec<u8> = "Some Mono"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        let names = table(&font, b"name");
        assert!(names.windows(wide.len()).any(|part| part == wide));
        // what a font sums up to when nothing in it is damaged
        assert_eq!(sum(&font), 0xB1B0_AFBA);
    }

    #[test]
    fn a_font_cut_short_is_refused() {
        assert_eq!(
            read(&DYSLEXIC_MONO[..200], "Some Mono", false, false)
                .unwrap_err()
                .kind,
            "file"
        );
    }
}
