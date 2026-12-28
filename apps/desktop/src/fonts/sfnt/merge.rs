// SPDX-License-Identifier: AGPL-3.0-or-later

//! Puts the two files of one font together. The letters of the second go
//! after those of the first, which keep their numbers, and with them their
//! kerning and their ligatures.

use std::collections::BTreeMap;

use super::{Tables, long, put, short, whole};

/// The tables that count every letter of one file, or are for old screens.
/// The font does without them.
const LEFT_OUT: [[u8; 4]; 5] = [*b"hdmx", *b"VDMX", *b"LTSH", *b"kern", *b"DSIG"];

/// `font` with the letters of `further`. `None` when either is not whole, or
/// has outlines of another kind.
pub fn merged(mut font: Tables, further: &Tables) -> Option<Tables> {
    let own = count(&font)?;
    let total = own.checked_add(count(further)?)?;
    let mut letters = characters(&font)?;
    for (letter, glyph) in characters(further)? {
        letters.entry(letter).or_insert(glyph.checked_add(own)?);
    }

    let mut glyphs = Vec::new();
    let mut places = vec![0_u32];
    for glyph in outlines(&font)? {
        glyphs.extend(glyph);
        glyphs.resize(glyphs.len().next_multiple_of(4), 0);
        places.push(u32::try_from(glyphs.len()).ok()?);
    }
    for glyph in outlines(further)? {
        glyphs.extend(moved(glyph, own)?);
        glyphs.resize(glyphs.len().next_multiple_of(4), 0);
        places.push(u32::try_from(glyphs.len()).ok()?);
    }
    let widths = [metrics(&font)?, metrics(further)?].concat();

    // the largest of each, for what draws it to have the room
    let most = further.get(*b"maxp")?.to_vec();
    let maxp = font.get_mut(*b"maxp")?;
    for at in (6..most.len().min(maxp.len())).step_by(2) {
        let larger = short(maxp, at)?.max(short(&most, at)?);
        put(maxp, at, &larger.to_be_bytes())?;
    }
    put(maxp, 4, &total.to_be_bytes())?;

    let theirs = further.get(*b"head")?.to_vec();
    let head = font.get_mut(*b"head")?;
    // the box around every letter, its left, its foot, its right and its top
    for (at, larger) in [(36, false), (38, false), (40, true), (42, true)] {
        let (a, b) = (
            short(head, at)?.cast_signed(),
            short(&theirs, at)?.cast_signed(),
        );
        let edge = if larger { a.max(b) } else { a.min(b) };
        put(head, at, &edge.to_be_bytes())?;
    }
    // the places of the outlines have four bytes each
    put(head, 50, &1_u16.to_be_bytes())?;
    put(font.get_mut(*b"hhea")?, 34, &total.to_be_bytes())?;

    let theirs = further.get(*b"OS/2")?.to_vec();
    let about = font.get_mut(*b"OS/2")?;
    // which scripts it has
    for at in (42..58).step_by(4) {
        let both = long(about, at)? | long(&theirs, at)?;
        put(about, at, &both.to_be_bytes())?;
    }
    // with no names of letters: there would be too few
    let post = font.get_mut(*b"post")?;
    post.truncate(32);
    put(post, 0, &0x0003_0000_u32.to_be_bytes())?;

    let places = places.into_iter().flat_map(u32::to_be_bytes).collect();
    font.tables.insert(*b"glyf", glyphs);
    font.tables.insert(*b"loca", places);
    font.tables.insert(*b"hmtx", widths);
    font.tables.insert(*b"cmap", written(&letters)?);
    for tag in LEFT_OUT {
        font.tables.remove(&tag);
    }
    Some(font)
}

fn count(font: &Tables) -> Option<u16> {
    short(font.get(*b"maxp")?, 4)
}

/// The outline of each glyph.
fn outlines(font: &Tables) -> Option<Vec<&[u8]>> {
    let (glyf, loca) = (font.get(*b"glyf")?, font.get(*b"loca")?);
    let wide = short(font.get(*b"head")?, 50)? == 1;
    let place = |glyph: usize| {
        if wide {
            whole(loca, glyph * 4)
        } else {
            short(loca, glyph * 2).map(|half| usize::from(half) * 2)
        }
    };
    (0..usize::from(count(font)?))
        .map(|glyph| glyf.get(place(glyph)?..place(glyph + 1)?))
        .collect()
}

/// `glyph` with the glyphs it is made of `by` further.
fn moved(glyph: &[u8], by: u16) -> Option<Vec<u8>> {
    const WIDE: u16 = 0x1;
    const ONE_SCALE: u16 = 0x8;
    const MORE: u16 = 0x20;
    const TWO_SCALES: u16 = 0x40;
    const FOUR_SCALES: u16 = 0x80;
    let mut glyph = glyph.to_vec();
    // a space has no outline, and one drawn by itself says how many lines
    if glyph.is_empty() || short(&glyph, 0)?.cast_signed() >= 0 {
        return Some(glyph);
    }
    let mut at = 10;
    loop {
        let flags = short(&glyph, at)?;
        let part = short(&glyph, at + 2)?.checked_add(by)?;
        put(&mut glyph, at + 2, &part.to_be_bytes())?;
        if flags & MORE == 0 {
            return Some(glyph);
        }
        at += 4 + if flags & WIDE == 0 { 2 } else { 4 };
        at += match flags {
            _ if flags & ONE_SCALE != 0 => 2,
            _ if flags & TWO_SCALES != 0 => 4,
            _ if flags & FOUR_SCALES != 0 => 8,
            _ => 0,
        };
    }
}

/// The width of each glyph and the room on its left. A file writes the width
/// of the last ones once.
fn metrics(font: &Tables) -> Option<Vec<u8>> {
    let hmtx = font.get(*b"hmtx")?;
    let full = usize::from(short(font.get(*b"hhea")?, 34)?);
    let mut out = Vec::new();
    for glyph in 0..usize::from(count(font)?) {
        let last = glyph.min(full.checked_sub(1)?);
        out.extend(short(hmtx, last * 4)?.to_be_bytes());
        let room = if glyph < full {
            glyph * 4 + 2
        } else {
            full * 4 + (glyph - full) * 2
        };
        out.extend(short(hmtx, room)?.to_be_bytes());
    }
    Some(out)
}

/// The glyph of each letter.
fn characters(font: &Tables) -> Option<BTreeMap<u32, u16>> {
    let cmap = font.get(*b"cmap")?;
    let tables = (0..usize::from(short(cmap, 2)?)).map(|index| whole(cmap, 4 + index * 8 + 4));
    let mut found = BTreeMap::new();
    for at in tables {
        let table = cmap.get(at?..)?;
        match short(table, 0)? {
            4 => by_segments(table, &mut found)?,
            12 => {
                for group in 0..whole(table, 12)? {
                    let at = 16 + group * 12;
                    let (from, to) = (long(table, at)?, long(table, at + 4)?);
                    let first = long(table, at + 8)?;
                    for letter in from..=to {
                        let glyph = u16::try_from(first + (letter - from)).ok()?;
                        found.insert(letter, glyph);
                    }
                }
            }
            // for systems of another time
            _ => {}
        }
    }
    found.retain(|_, glyph| *glyph != 0);
    Some(found)
}

fn by_segments(table: &[u8], found: &mut BTreeMap<u32, u16>) -> Option<()> {
    let segments = usize::from(short(table, 6)?) / 2;
    let field = |part: usize, segment: usize| {
        // a word of nothing is between the ends and the starts
        let gap = if part > 0 { 2 } else { 0 };
        14 + gap + (part * segments + segment) * 2
    };
    for segment in 0..segments {
        let end = short(table, field(0, segment))?;
        let start = short(table, field(1, segment))?;
        let delta = short(table, field(2, segment))?;
        let place = field(3, segment);
        let offset = usize::from(short(table, place)?);
        for letter in start..=end {
            if letter == u16::MAX {
                break;
            }
            let glyph = if offset == 0 {
                letter.wrapping_add(delta)
            } else {
                let at = place + offset + usize::from(letter - start) * 2;
                match short(table, at)? {
                    0 => 0,
                    glyph => glyph.wrapping_add(delta),
                }
            };
            found.insert(letter.into(), glyph);
        }
    }
    Some(())
}

/// The table of `letters`, once in the way every system reads and once with
/// the letters past the first 65,536.
fn written(letters: &BTreeMap<u32, u16>) -> Option<Vec<u8>> {
    // letters in a row whose glyphs are in a row
    let mut groups: Vec<(u32, u32, u16)> = Vec::new();
    for (&letter, &glyph) in letters {
        match groups.last_mut() {
            Some((from, to, first))
                if *to + 1 == letter
                    // a group does not go past the first ones
                    && letter != 0x1_0000
                    && u32::from(*first) + (letter - *from) == u32::from(glyph) =>
            {
                *to = letter;
            }
            _ => groups.push((letter, letter, glyph)),
        }
    }
    let mut near: Vec<(u16, u16, u16)> = groups
        .iter()
        .filter_map(|&(from, to, first)| {
            let from = u16::try_from(from).ok()?;
            Some((from, u16::try_from(to).ok()?, first.wrapping_sub(from)))
        })
        .collect();
    near.push((u16::MAX, u16::MAX, 1));
    let segments = u16::try_from(near.len()).ok()?;
    let steps = u16::try_from(segments.checked_ilog2()?).ok()?;
    let range = 2 << steps;
    let mut short_table = Vec::new();
    let len = 16 + segments.checked_mul(8)?;
    for part in [4, len, 0, segments * 2, range, steps, segments * 2 - range] {
        short_table.extend(part.to_be_bytes());
    }
    short_table.extend(near.iter().flat_map(|(_, to, _)| to.to_be_bytes()));
    short_table.extend([0, 0]);
    short_table.extend(near.iter().flat_map(|(from, ..)| from.to_be_bytes()));
    short_table.extend(near.iter().flat_map(|(_, _, delta)| delta.to_be_bytes()));
    short_table.extend(near.iter().flat_map(|_| [0, 0]));

    let count = u32::try_from(groups.len()).ok()?;
    let mut full_table = vec![0, 12, 0, 0];
    for part in [16 + count * 12, 0, count] {
        full_table.extend(part.to_be_bytes());
    }
    for (from, to, first) in groups {
        for part in [from, to, first.into()] {
            full_table.extend(part.to_be_bytes());
        }
    }

    let mut out = Vec::new();
    let first = 4 + 2 * 8;
    let second = first + u32::from(len);
    for part in [0_u16, 2] {
        out.extend(part.to_be_bytes());
    }
    for (kind, at) in [(1_u16, first), (10, second)] {
        out.extend(3_u16.to_be_bytes());
        out.extend(kind.to_be_bytes());
        out.extend(at.to_be_bytes());
    }
    out.extend(short_table);
    out.extend(full_table);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::DYSLEXIC_MONO;

    /// The font without the letters that `leave` says.
    fn part(leave: impl Fn(u32) -> bool) -> Tables {
        let mut font = Tables::unpacked(DYSLEXIC_MONO).unwrap();
        let mut letters = characters(&font).unwrap();
        letters.retain(|letter, _| !leave(*letter));
        font.tables.insert(*b"cmap", written(&letters).unwrap());
        font
    }

    #[test]
    fn the_letters_are_written_as_they_are_read() {
        let whole = Tables::unpacked(DYSLEXIC_MONO).unwrap();
        let letters = characters(&whole).unwrap();
        assert!(letters.contains_key(&u32::from('é')));
        assert_eq!(characters(&part(|_| false)).unwrap(), letters);
    }

    #[test]
    fn the_letters_of_both_files_are_in_one_font() {
        let far = |letter| letter > 0xFF;
        let (near, further) = (part(far), part(|letter| !far(letter)));
        let own = count(&near).unwrap();
        let before = characters(&further).unwrap();
        let both = merged(near.clone(), &further).unwrap();
        assert_eq!(count(&both), Some(own * 2));
        let letters = characters(&both).unwrap();
        let near = characters(&near).unwrap();
        assert_eq!(letters.len(), near.len() + before.len());
        assert_eq!(letters[&u32::from('a')], near[&u32::from('a')]);
        // each has the outline and the width that it had
        let (outline, width) = (outlines(&both).unwrap(), metrics(&both).unwrap());
        assert_eq!(width.len(), usize::from(own) * 8);
        for (letter, glyph) in &before {
            let (then, now) = (usize::from(*glyph), usize::from(letters[letter]));
            assert_eq!(now, then + usize::from(own));
            assert_eq!(width[then * 4..then * 4 + 4], width[now * 4..now * 4 + 4]);
            assert_eq!(outline[then].len(), outline[now].len());
        }
    }

    #[test]
    fn a_letter_made_of_others_finds_them_again() {
        let whole = Tables::unpacked(DYSLEXIC_MONO).unwrap();
        // made of two, the second put with bytes and no scale
        let mut glyph = vec![0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0];
        glyph.extend([0, 0x21, 0, 5, 0, 0, 0, 0]);
        glyph.extend([0, 0x02, 0, 7, 0, 0]);
        let moved = moved(&glyph, 100).unwrap();
        assert_eq!(
            (short(&moved, 12), short(&moved, 20)),
            (Some(105), Some(107))
        );
        assert_eq!(moved.len(), glyph.len());
        assert!(outlines(&whole).unwrap().iter().any(|own| !own.is_empty()));
    }
}
