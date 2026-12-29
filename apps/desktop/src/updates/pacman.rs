// SPDX-License-Identifier: AGPL-3.0-or-later

//! Installing the Arch package's update: the checked file written to a
//! folder of its own that only this user reads, handed to
//! `pkexec pacman -U`, then removed whether it installed or not.

use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::process::{Command, Stdio};

use super::failed;
use crate::session::Failure;

const PACMAN: &str = "/usr/bin/pacman";
const PKEXEC: &str = "/usr/bin/pkexec";

/// pkexec's own exit codes: the password window was closed, and it was
/// refused or could not ask (no polkit agent).
const CANCELLED: i32 = 126;
const NOT_AUTHORIZED: i32 = 127;

/// What runs pacman as root: pkexec, or nothing when the app already is.
fn elevation() -> Vec<&'static OsStr> {
    let root = fs::metadata("/proc/self").is_ok_and(|m| m.uid() == 0);
    if root {
        vec![OsStr::new(PACMAN)]
    } else {
        vec![OsStr::new(PKEXEC), OsStr::new(PACMAN)]
    }
}

/// Gets each line as it is said, errors from another thread.
type Said<'a> = &'a (dyn Fn(&str) + Sync);

/// Installs `bytes`, the package of `version`, already checked against
/// its signature.
pub fn install(bytes: &[u8], version: &str, said: Said) -> Result<(), Failure> {
    install_with(&elevation(), &std::env::temp_dir(), bytes, version, said)
}

/// [`install`] with `program` (pacman and what runs it as root) and the
/// folder the file is written in, for the tests.
pub(super) fn install_with(
    program: &[&OsStr],
    temp: &Path,
    bytes: &[u8],
    version: &str,
    said: Said,
) -> Result<(), Failure> {
    // a package is a zstd archive
    if !bytes.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        return Err(failed("update", "the download is not an Arch package"));
    }
    let dir = temp.join(format!(
        "{}-update-{}-{}",
        app_brand::SLUG,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    // made here, never one that was waiting under this name
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| failed("file", e))?;
    let installed = write_and_run(program, &dir, bytes, version, said);
    let _ = fs::remove_dir_all(&dir);
    installed
}

fn write_and_run(
    program: &[&OsStr],
    dir: &Path,
    bytes: &[u8],
    version: &str,
    said: Said,
) -> Result<(), Failure> {
    let file = dir.join(format!(
        "{}_{}_x86_64.pkg.tar.zst",
        app_brand::DISPLAY_NAME.replace(' ', "-"),
        super::list::clean(version)
    ));
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&file)
        .map_err(|e| failed("file", e))?;
    out.write_all(bytes)
        .and_then(|()| out.sync_all())
        .map_err(|e| failed("file", e))?;
    drop(out);
    // read back right before it installs: the file checked is the one
    // pacman reads
    if fs::read(&file).map_err(|e| failed("file", e))? != bytes {
        return Err(failed("update", "the package changed after it was checked"));
    }
    let Some((first, rest)) = program.split_first() else {
        return Err(failed("unknown", "no program to install with"));
    };
    let child = Command::new(first)
        .args(rest)
        .args([OsStr::new("-U"), OsStr::new("--noconfirm")])
        .arg(&file)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(failed(
                "polkitMissing",
                format!("{} is missing: {e}", first.to_string_lossy()),
            ));
        }
        Err(e) => return Err(failed("pacman", e)),
    };
    let (out, err) = (child.stdout.take(), child.stderr.take());
    let (stdout, stderr) = std::thread::scope(|scope| {
        let errors = scope.spawn(|| read_lines(err, said));
        (read_lines(out, said), errors.join().unwrap_or_default())
    });
    let status = child.wait().map_err(|e| failed("pacman", e))?;
    if status.success() {
        return Ok(());
    }
    let elevated = program.len() > 1;
    match status.code() {
        Some(CANCELLED) if elevated => Err(failed(
            "passwordCancelled",
            "the password window was closed",
        )),
        Some(NOT_AUTHORIZED) if elevated => {
            let line = last_lines(&stderr);
            // no agent to show the window, or no polkit running to ask
            if stderr.contains("authentication agent") || stderr.contains("authority") {
                Err(failed("polkitMissing", line))
            } else {
                Err(failed("notAllowed", line))
            }
        }
        _ => Err(failed("pacman", last_lines(&format!("{stdout}\n{stderr}")))),
    }
}

/// Everything `from` says until it closes, each line told as it comes.
fn read_lines(from: Option<impl Read>, said: Said) -> String {
    let mut all = String::new();
    let lines = from.map(|from| BufReader::new(from).split(b'\n'));
    for line in lines.into_iter().flatten().map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line);
        said(line.trim_end());
        all.push_str(&line);
        all.push('\n');
    }
    all
}

/// What a failed run said last: pacman's `error:` lines, the last two,
/// else its last two lines.
pub(super) fn last_lines(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let errors: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| l.starts_with("error:"))
        .collect();
    let picked = if errors.is_empty() { &lines } else { &errors };
    picked[picked.len().saturating_sub(2)..].join(" ")
}
