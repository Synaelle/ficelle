// SPDX-License-Identifier: AGPL-3.0-or-later

//! The Markdown and text files the app opens in windows of their own, on the
//! disk: which it opens, reading one, and writing it whole. A change another
//! app made is never written over unasked.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::session::Failure;

/// The extensions the app opens, and whether each is plain text.
const OPENS: [(&str, bool); 3] = [("md", false), ("markdown", false), ("txt", true)];

/// The mark some Windows apps start a file with.
const MARK: &str = "\u{feff}";

/// A file the app opens, by its extension; true when it is plain text.
fn plain_text(path: &Path) -> Option<bool> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    OPENS
        .iter()
        .find(|(known, _)| *known == extension)
        .map(|(_, plain)| *plain)
}

/// The files among a start's arguments, as full paths. Options and other
/// files are left out. One that cannot be read still gets its window, which
/// says why.
pub fn files_in<'a>(args: impl IntoIterator<Item = &'a String>, folder: &Path) -> Vec<PathBuf> {
    args.into_iter()
        .filter(|arg| !arg.starts_with('-') && plain_text(Path::new(arg)).is_some())
        .map(|arg| full_path(&folder.join(arg)))
        .collect()
}

/// A path in one form, so the same file opened twice is found open. Its real
/// path where the system gives one; on some network and shared drives it
/// gives none (Windows error 1005 on a virtual machine's host share), and the
/// path is taken as it is.
fn full_path(path: &Path) -> PathBuf {
    path.canonicalize()
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

/// What is kept out of the editor and written back around its text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Around {
    /// The file starts with a byte order mark.
    mark: bool,
    /// A Markdown file's front matter, which the editor would read as a
    /// heading. With its last line end.
    pub front: String,
    /// It has Windows line ends. One that has both comes out with these.
    crlf: bool,
}

/// The front matter a text starts with, its closing line and line end too.
fn front_of(text: &str) -> &str {
    let Some(inside) = text.strip_prefix("---\n") else {
        return "";
    };
    let mut at = "---\n".len();
    for line in inside.split_inclusive('\n') {
        at += line.len();
        if line.trim_end_matches(['\n', ' ', '\t']) == "---" {
            return &text[..at];
        }
    }
    ""
}

impl Around {
    /// Takes a file apart: what is around its text, and the text.
    fn split(source: &str, plain: bool) -> (Self, String) {
        let unmarked = source.strip_prefix(MARK).unwrap_or(source);
        let crlf = unmarked.contains("\r\n");
        let text = if crlf {
            unmarked.replace("\r\n", "\n")
        } else {
            unmarked.to_owned()
        };
        let front = if plain { "" } else { front_of(&text) }.to_owned();
        let body = text[front.len()..].to_owned();
        let around = Self {
            mark: unmarked.len() < source.len(),
            front,
            crlf,
        };
        (around, body)
    }

    /// The file as it is written.
    pub fn whole(&self, body: &str) -> String {
        let text = format!("{}{body}", self.front);
        let text = if self.crlf {
            text.replace('\n', "\r\n")
        } else {
            text
        };
        format!("{}{text}", if self.mark { MARK } else { "" })
    }
}

/// A file as it was read.
#[derive(Debug)]
pub struct Opened {
    /// A `.txt` file, shown and saved as plain text.
    pub plain: bool,
    pub around: Around,
    pub text: String,
    /// Made read-only by its owner, so never written.
    pub read_only: bool,
}

/// A file on the disk, as this app last knew it. Its window and the thread
/// that writes share it, one at a time.
pub struct Disk {
    path: PathBuf,
    /// When the file was last changed, to find a change made by another app.
    /// `None` where the system does not say.
    stamp: Option<SystemTime>,
    /// The last of the writes asked for that is done: an older one that comes
    /// late is not.
    done: u64,
}

fn stamp(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

impl Disk {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            stamp: None,
            done: 0,
        }
    }

    /// Whether another app changed the file since it was read or written.
    pub fn changed(&self) -> bool {
        let now = stamp(&self.path);
        now.is_some() && now != self.stamp
    }

    pub fn read(&mut self) -> Result<Opened, Failure> {
        let stamp = stamp(&self.path);
        let source = std::fs::read_to_string(&self.path).map_err(|err| {
            // one in another encoding is not refused like a missing one
            if err.kind() == std::io::ErrorKind::InvalidData {
                Failure::new("notText", err.to_string())
            } else {
                Failure::from(err)
            }
        })?;
        let plain = plain_text(&self.path).unwrap_or(false);
        let (around, text) = Around::split(&source, plain);
        let meta = std::fs::metadata(&self.path);
        self.stamp = stamp;
        Ok(Opened {
            plain,
            around,
            text,
            read_only: meta.is_ok_and(|meta| meta.permissions().readonly()),
        })
    }

    /// Writes the file. It is refused when it is gone, read-only, or changed
    /// by another app since; with `over`, only when it is read-only. `turn`
    /// grows with each write asked for.
    pub fn write(&mut self, text: &str, over: bool, turn: u64) -> Result<(), Failure> {
        if turn <= self.done {
            return Ok(());
        }
        let meta = std::fs::metadata(&self.path);
        if !over && self.stamp.is_some() && meta.is_err() {
            return Err(Failure::new("fileGone", "the file was moved or deleted"));
        }
        if meta.is_ok_and(|meta| meta.permissions().readonly()) {
            return Err(Failure::new("readOnly", "the file is read-only"));
        }
        if !over && self.stamp.is_some() && self.changed() {
            return Err(Failure::new(
                "changedOnDisk",
                "the file was changed by another app",
            ));
        }
        write_whole(&self.path, text)?;
        self.stamp = stamp(&self.path);
        self.done = turn;
        Ok(())
    }
}

/// Writes a file through a copy beside it, renamed over it once complete:
/// a crash or a full disk leaves the old file, never half of the new one.
/// A file with other names (hard links) or in a folder that takes no new
/// file is written in place, which keeps it one file.
fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    if linked(path) {
        return write_in_place(path, text);
    }
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("no file name"))?;
    let mut temporary = name.to_owned();
    temporary.push(".saving");
    let temporary = path.with_file_name(temporary);
    let written = (|| {
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        if let Ok(meta) = std::fs::metadata(path) {
            std::fs::set_permissions(&temporary, meta.permissions())?;
        }
        std::fs::rename(&temporary, path)
    })();
    match written {
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied && path.exists() => {
            let _ = std::fs::remove_file(&temporary);
            write_in_place(path, text)
        }
        Err(err) => {
            let _ = std::fs::remove_file(&temporary);
            Err(err)
        }
        Ok(()) => Ok(()),
    }
}

fn write_in_place(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

#[cfg(unix)]
fn linked(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).is_ok_and(|meta| meta.nlink() > 1)
}

#[cfg(not(unix))]
fn linked(_: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_markdown_and_text_only() {
        assert_eq!(plain_text(Path::new("a/notes.md")), Some(false));
        assert_eq!(plain_text(Path::new("README.MARKDOWN")), Some(false));
        assert_eq!(plain_text(Path::new("todo.txt")), Some(true));
        assert_eq!(plain_text(Path::new("photo.png")), None);
        assert_eq!(plain_text(Path::new("md")), None);
    }

    #[test]
    fn launch_files_are_the_markdown_and_text_ones() {
        let dir = std::env::temp_dir().join(format!("opened-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.md"), "# a").unwrap();
        std::fs::write(dir.join("b.png"), "").unwrap();
        let args = ["a.md", "b.png", "missing.md", "--flag.md"].map(String::from);
        let found = files_in(&args, &dir);
        let real = dir.canonicalize().unwrap();
        assert_eq!(found, vec![real.join("a.md"), dir.join("missing.md")]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_path_without_a_real_one_is_taken_as_given() {
        let gone = std::env::temp_dir().join(format!("opened-none-{}", std::process::id()));
        assert!(gone.canonicalize().is_err());
        assert_eq!(full_path(&gone.join("a.md")), gone.join("a.md"));
        let relative = full_path(Path::new("gone/a.md"));
        assert!(relative.is_absolute());
        assert!(relative.ends_with("gone/a.md"));
    }

    #[test]
    fn a_write_replaces_the_whole_file() {
        let dir = std::env::temp_dir().join(format!("opened-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("n.md");
        std::fs::write(&path, "old text that is longer").unwrap();
        write_whole(&path, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_hard_linked_file_stays_one_file() {
        let dir = std::env::temp_dir().join(format!("opened-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.md");
        std::fs::write(&path, "old").unwrap();
        std::fs::hard_link(&path, dir.join("b.md")).unwrap();
        write_whole(&path, "new").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("b.md")).unwrap(), "new");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn what_is_around_the_text_comes_back_as_it_was() {
        for source in [
            "text\n",
            "\u{feff}one\r\n\r\ntwo",
            "---\r\ntitle: a\r\n--- \r\n\r\n# Text\r\n",
            "---\na: b\n---",
            "---\nno end",
            "",
        ] {
            let (around, body) = Around::split(source, false);
            assert!(!body.contains('\r') && !body.starts_with('\u{feff}'));
            assert_eq!(around.whole(&body), source);
        }
        let (around, body) = Around::split("---\na: b\n---\ntext", false);
        assert_eq!(
            (around.front.as_str(), body.as_str()),
            ("---\na: b\n---\n", "text")
        );
        // plain text has none
        assert_eq!(Around::split("---\na\n---\n", true).1, "---\na\n---\n");
        // a file with both line ends comes out with Windows' alone
        let (around, body) = Around::split("a\r\nb\nc", false);
        assert_eq!(around.whole(&body), "a\r\nb\r\nc");
    }

    /// A time later than any the disk would tell apart.
    fn touched(path: &Path, text: &str) {
        std::fs::write(path, text).unwrap();
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(later).unwrap();
    }

    #[test]
    fn a_change_of_another_app_is_not_written_over_unasked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        std::fs::write(&path, "one").unwrap();
        let mut disk = Disk::new(path.clone());
        assert_eq!(disk.read().unwrap().text, "one");
        disk.write("two", false, 1).unwrap();
        assert!(!disk.changed());
        touched(&path, "theirs");
        assert!(disk.changed());
        assert_eq!(
            disk.write("three", false, 2).unwrap_err().kind,
            "changedOnDisk"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs");
        disk.write("three", true, 3).unwrap();
        // a write that was asked for before that one and comes late
        disk.write("old", false, 2).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "three");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(disk.write("four", false, 4).unwrap_err().kind, "fileGone");
        disk.write("four", true, 5).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "four");
    }

    #[test]
    fn a_read_only_file_is_read_and_never_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "one").unwrap();
        let mut now = std::fs::metadata(&path).unwrap().permissions();
        now.set_readonly(true);
        std::fs::set_permissions(&path, now.clone()).unwrap();
        let mut disk = Disk::new(path.clone());
        let read = disk.read().unwrap();
        assert!(read.read_only && read.plain);
        assert_eq!(disk.write("two", true, 1).unwrap_err().kind, "readOnly");
        // so that the folder can be deleted
        #[expect(clippy::permissions_set_readonly_false, reason = "a file of the test")]
        now.set_readonly(false);
        std::fs::set_permissions(&path, now).unwrap();
    }

    #[test]
    fn a_file_that_is_no_text_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        std::fs::write(&path, [0xff, 0xfe, 0x41]).unwrap();
        assert_eq!(Disk::new(path).read().unwrap_err().kind, "notText");
        let gone = Disk::new(dir.path().join("b.md")).read();
        assert_eq!(gone.unwrap_err().kind, "file");
    }
}
