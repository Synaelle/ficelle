// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reads what a LevelDB folder holds, and nothing more: the tables, their
//! blocks as they are or packed with Snappy, and the log of what was written
//! last. Of each name the entry written last counts.

use std::collections::HashMap;
use std::io::{Error, ErrorKind, Result};
use std::path::Path;

/// Closes every table.
const MAGIC: u64 = 0xdb47_7524_8b80_fb57;
/// Two places in the file, padded, and [`MAGIC`].
const FOOTER: usize = 48;
/// The log is written in pieces of this size.
const PIECE: usize = 32 * 1024;
/// A piece's header: a checksum, the length, and which part it is.
const HEADER: usize = 7;
/// Far more than choices take. A damaged length asks for no more memory.
const MOST: usize = 64 * 1024 * 1024;

/// What was written under a name: when, and `None` for one that was deleted.
type Entries = HashMap<Vec<u8>, (u64, Option<Vec<u8>>)>;

fn damaged(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, format!("leveldb: {what}"))
}

/// Whether a file of the folder is one that has entries.
pub fn holds_entries(path: &Path) -> bool {
    let end = path.extension().and_then(|end| end.to_str());
    matches!(end, Some("ldb" | "sst" | "log"))
}

/// Every entry of the folder. The files are not in the order of what is in
/// them: each entry says when it was written.
pub fn read(folder: &Path) -> Result<HashMap<Vec<u8>, Vec<u8>>> {
    let mut entries = Entries::new();
    for file in std::fs::read_dir(folder)? {
        let path = file?.path();
        if !holds_entries(&path) {
            continue;
        }
        let bytes = std::fs::read(&path)?;
        if path.extension().is_some_and(|end| end == "log") {
            log(&bytes, &mut entries)?;
        } else {
            table(&bytes, &mut entries)?;
        }
    }
    let there = entries
        .into_iter()
        .filter_map(|(name, (_, value))| Some((name, value?)));
    Ok(there.collect())
}

fn keep(entries: &mut Entries, name: &[u8], at: u64, value: Option<&[u8]>) {
    if entries.get(name).is_none_or(|(before, _)| *before <= at) {
        entries.insert(name.to_vec(), (at, value.map(<[u8]>::to_vec)));
    }
}

/// Takes the bytes of a file one thing after the other.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        let (own, rest) = self
            .0
            .split_at_checked(count)
            .ok_or_else(|| damaged("it ends too early"))?;
        self.0 = rest;
        Ok(own)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    /// A number with its low byte first.
    fn fixed(&mut self, bytes: usize) -> Result<u64> {
        let own = self.take(bytes)?.iter().rev();
        Ok(own.fold(0, |number, byte| number << 8 | u64::from(*byte)))
    }

    /// A number of seven bits a byte, the last one without its top bit.
    fn varint(&mut self) -> Result<usize> {
        let mut number = 0u64;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            number |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return usize::try_from(number).map_err(|_| damaged("a length is too large"));
            }
        }
        Err(damaged("a number does not end"))
    }

    fn named(&mut self) -> Result<&'a [u8]> {
        let length = self.varint()?;
        self.take(length)
    }
}

// --- a table

fn table(bytes: &[u8], entries: &mut Entries) -> Result<()> {
    let Some(start) = bytes.len().checked_sub(FOOTER) else {
        return Err(damaged("a table is too short"));
    };
    let mut footer = Bytes(&bytes[start..]);
    let _filters = (footer.varint()?, footer.varint()?);
    let index = (footer.varint()?, footer.varint()?);
    if Bytes(&bytes[bytes.len() - 8..]).fixed(8)? != MAGIC {
        return Err(damaged("not a table"));
    }
    for (_, place) in rows(&block(bytes, index)?)? {
        let mut place = Bytes(&place);
        let place = (place.varint()?, place.varint()?);
        for (name, value) in rows(&block(bytes, place)?)? {
            // the name, then when it was written and whether it was deleted
            let Some(end) = name.len().checked_sub(8) else {
                return Err(damaged("a name is too short"));
            };
            let mark = Bytes(&name[end..]).fixed(8)?;
            let value = (mark & 0xff == 1).then_some(value.as_slice());
            keep(entries, &name[..end], mark >> 8, value);
        }
    }
    Ok(())
}

/// The block at a place of the file, unpacked.
fn block(bytes: &[u8], (at, size): (usize, usize)) -> Result<Vec<u8>> {
    let mut rest = Bytes(bytes);
    rest.take(at)?;
    let block = rest.take(size)?;
    match rest.byte()? {
        0 => Ok(block.to_vec()),
        1 => unpacked(block),
        _ => Err(damaged("a block is packed in a way that is not known")),
    }
}

/// The rows of a block. Each name leaves out what it shares with the one
/// before it.
fn rows(block: &[u8]) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
    let wrong = || damaged("a block is too short");
    // places to search from close it, and how many they are
    let count = block.len().checked_sub(4).ok_or_else(wrong)?;
    let places = usize::try_from(Bytes(&block[count..]).fixed(4)?).map_err(|_| wrong())?;
    let end = places
        .checked_mul(4)
        .and_then(|size| count.checked_sub(size))
        .ok_or_else(wrong)?;
    let mut rest = Bytes(&block[..end]);
    let mut rows: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    while !rest.0.is_empty() {
        let (shared, own, size) = (rest.varint()?, rest.varint()?, rest.varint()?);
        let before = rows.last().map_or(&[][..], |(name, _)| name);
        let mut name = before.get(..shared).ok_or_else(wrong)?.to_vec();
        name.extend_from_slice(rest.take(own)?);
        rows.push((name, rest.take(size)?.to_vec()));
    }
    Ok(rows)
}

/// Snappy: bytes as they are, and pieces copied from what is there already.
fn unpacked(packed: &[u8]) -> Result<Vec<u8>> {
    let mut rest = Bytes(packed);
    let size = rest.varint()?;
    if size > MOST {
        return Err(damaged("a block is too large"));
    }
    let mut out = Vec::with_capacity(size);
    while !rest.0.is_empty() {
        let tag = rest.byte()?;
        let high = usize::from(tag >> 2);
        let wrong = |_| damaged("a length is too large");
        let (length, back) = match tag & 3 {
            0 => {
                let length = match high {
                    // the length is in the one to four bytes after it
                    60.. => usize::try_from(rest.fixed(high - 59)?).map_err(wrong)?,
                    short => short,
                };
                out.extend_from_slice(rest.take(length + 1)?);
                continue;
            }
            1 => {
                let low = usize::from(rest.byte()?);
                ((high & 7) + 4, (high >> 3) << 8 | low)
            }
            2 => (high + 1, usize::try_from(rest.fixed(2)?).map_err(wrong)?),
            _ => (high + 1, usize::try_from(rest.fixed(4)?).map_err(wrong)?),
        };
        let from = out.len().checked_sub(back).filter(|_| back > 0);
        let from = from.ok_or_else(|| damaged("a copy from before the start"))?;
        // it may run into what it writes itself
        for at in from..from + length {
            out.push(out[at]);
        }
    }
    if out.len() == size {
        Ok(out)
    } else {
        Err(damaged("a block has another size"))
    }
}

// --- the log

/// What was written since the last table. A crash cuts it anywhere: what is
/// whole counts.
fn log(bytes: &[u8], entries: &mut Entries) -> Result<()> {
    let mut batch = Vec::new();
    for piece in bytes.chunks(PIECE) {
        let mut rest = Bytes(piece);
        // what is left is too short for another part
        while rest.0.len() >= HEADER {
            rest.take(4)?;
            let length = usize::try_from(rest.fixed(2)?).unwrap_or_default();
            let part = rest.byte()?;
            let Ok(own) = rest.take(length) else {
                return Ok(());
            };
            match part {
                // whole, or the first part of one over several pieces
                1 | 2 => batch = own.to_vec(),
                3 | 4 => batch.extend_from_slice(own),
                // room that was made before it was written in
                _ => break,
            }
            if matches!(part, 1 | 4) {
                written(&batch, entries)?;
            }
        }
    }
    Ok(())
}

/// The entries that were written together.
fn written(batch: &[u8], entries: &mut Entries) -> Result<()> {
    let mut rest = Bytes(batch);
    let first = rest.fixed(8)?;
    let count = rest.fixed(4)?;
    for at in first..first.saturating_add(count) {
        match rest.byte()? {
            1 => {
                let name = rest.named()?;
                keep(entries, name, at, Some(rest.named()?));
            }
            0 => keep(entries, rest.named()?, at, None),
            _ => return Err(damaged("an entry of a kind that is not known")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snappy_copies_what_is_there_already() {
        // "cedar ", then six bytes from its start, then a copy that runs
        // into itself
        let packed = [
            &[18, 5 << 2][..],
            b"cedar ",
            &[(6 - 4) << 2 | 1, 6],
            &[(6 - 1) << 2 | 2, 1, 0],
        ];
        let out = unpacked(&packed.concat()).unwrap();
        assert_eq!(out, b"cedar cedar       ");
        // more than sixty bytes have their length beside them
        let long = [&[70, 60 << 2, 69][..], &[b'x'; 70]].concat();
        assert_eq!(unpacked(&long).unwrap(), [b'x'; 70]);
    }

    #[test]
    fn a_damaged_block_is_a_failure_and_no_crash() {
        assert!(unpacked(&[4, 1, 9]).is_err());
        assert!(unpacked(&[4, 1 << 2, b'a', b'b']).is_err());
        assert!(unpacked(&[0xff; 12]).is_err());
        assert!(rows(&[1, 2]).is_err());
        assert!(rows(&[9, 9, 9, 0xff, 0xff, 0xff, 0xff]).is_err());
        assert!(table(&[0; 60], &mut Entries::new()).is_err());
    }

    #[test]
    fn a_log_cut_short_keeps_what_is_whole() {
        let batch = |at: u8, value: &[u8]| {
            let mut own = vec![at, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1, b'a'];
            own.push(u8::try_from(value.len()).unwrap());
            own.extend_from_slice(value);
            let length = u8::try_from(own.len()).unwrap();
            [&[0, 0, 0, 0, length, 0, 1][..], &own].concat()
        };
        let mut bytes = batch(4, b"old");
        bytes.extend(batch(5, b"new"));
        let mut entries = Entries::new();
        log(&bytes, &mut entries).unwrap();
        assert_eq!(entries[&b"a"[..]], (5, Some(b"new".to_vec())));
        let mut entries = Entries::new();
        log(&bytes[..bytes.len() - 2], &mut entries).unwrap();
        assert_eq!(entries[&b"a"[..]], (4, Some(b"old".to_vec())));
    }
}
