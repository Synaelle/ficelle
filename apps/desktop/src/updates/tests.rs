// SPDX-License-Identifier: AGPL-3.0-or-later

use std::sync::{Arc, Mutex};

use gpui_kit::{Entity, TestAppContext};

use super::list::{
    Latest, clean, listed_rank, newer, offered, older, rank, same_schema, signed_for, verify,
};
use super::own::{self, Package, release_page, releases_in};
use super::source::{Progress, Source};
use super::words::{is_big_jump, is_fix};
use super::{
    Channel, Leaving, Step, Telling, Update, Updates, joins_gently, leaving, worth_telling,
};
use crate::session::Failure;
use crate::settings::{self, prefs};
use crate::text::fill;

#[test]
fn a_cut_download_goes_on_from_where_it_stopped() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    let file: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/app", listener.local_addr().unwrap());
    let served = file.clone();
    let host = std::thread::spawn(move || {
        let mut ranges = Vec::new();
        for (n, stream) in listener.incoming().take(2).enumerate() {
            let mut stream = stream.unwrap();
            let mut range = None;
            let reader = BufReader::new(stream.try_clone().unwrap());
            for line in reader.lines() {
                let line = line.unwrap();
                if line.is_empty() {
                    break;
                }
                if let Some(r) = line.to_lowercase().strip_prefix("range: bytes=") {
                    range = r.trim_end_matches('-').parse::<usize>().ok();
                }
            }
            ranges.push(range);
            if n == 0 {
                // the whole file announced, the connection cut at 400
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n").unwrap();
                stream.write_all(&served[..400]).unwrap();
            } else {
                let from = range.unwrap_or(0);
                write!(
                    stream,
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\n\r\n",
                    served.len() - from
                )
                .unwrap();
                stream.write_all(&served[from..]).unwrap();
            }
        }
        ranges
    });
    let dir = std::env::temp_dir().join(format!("update-resume-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let part = dir.join("app.part");
    let mut seen = Vec::new();
    let first = super::list::fetch(&url, &part, 10_000, &mut |done, total| {
        seen.push((done, total));
    });
    assert!(
        first.is_err(),
        "a cut download is not taken for a whole one"
    );
    assert_eq!(std::fs::metadata(&part).unwrap().len(), 400);
    super::list::fetch(&url, &part, 10_000, &mut |done, total| {
        seen.push((done, total));
    })
    .unwrap();
    assert_eq!(std::fs::read(&part).unwrap(), file);
    assert_eq!(seen.last(), Some(&(1000, Some(1000))));
    assert_eq!(host.join().unwrap(), [None, Some(400)]);
    std::fs::remove_dir_all(&dir).unwrap();
}

fn list(version: &str, schema: Option<usize>) -> Latest {
    Latest {
        version: version.to_owned(),
        schema,
        ..Latest::default()
    }
}

#[test]
fn reads_the_messages_and_changelog_and_does_without_them() {
    let with: Latest = serde_json::from_str(
        r#"{"version":"0.5.5","messages":["faster","platform:Linux"],"changelog":"- Long notes open faster.","platforms":{}}"#,
    )
    .unwrap();
    assert_eq!(with.messages, ["faster", "platform:Linux"]);
    assert_eq!(with.changelog, "- Long notes open faster.");
    let without: Latest =
        serde_json::from_str(r#"{"version":"0.5.4","notes":"Fixes.","platforms":{}}"#).unwrap();
    assert!(without.messages.is_empty() && without.changelog.is_empty());
}

#[test]
fn reads_the_schema() {
    let with: Latest =
        serde_json::from_str(r#"{"version":"0.4.1","schema":18,"platforms":{}}"#).unwrap();
    assert_eq!(with.schema, Some(18));
    let without: Latest = serde_json::from_str(r#"{"version":"0.3.2"}"#).unwrap();
    assert_eq!(without.schema, None);
}

#[test]
fn same_schema_needs_the_same_steps() {
    let here = app_core::db::schema_version();
    assert!(same_schema(Some(here)));
    assert!(!same_schema(Some(here - 1)));
    assert!(!same_schema(Some(here + 1)));
    // a list made before the field was written
    assert!(!same_schema(None));
}

#[test]
fn an_older_version_only_when_asked() {
    let here = Some(app_core::db::schema_version());
    let beta = rank("0.5.0-beta.2", None);
    assert!(older(&list("0.4.1", None), beta));
    assert!(!older(&list("0.5.0", None), beta));
    assert!(!older(&list("0.4.1", None), rank("0.4.1", None)));
    assert!(!older(&list("latest", None), rank("0.4.1", None)));
    // newer is always offered, asked or not
    assert!(offered(&list("0.5.0", None), beta, false));
    assert!(offered(&list("0.5.0", None), beta, true));
    // older only when asked, and only with the same schema
    assert!(!offered(&list("0.4.1", here), beta, false));
    assert!(offered(&list("0.4.1", here), beta, true));
    assert!(!offered(&list("0.4.1", Some(1)), beta, true));
    assert!(!offered(&list("0.4.1", None), beta, true));
    // the same version never
    assert!(!offered(&list("0.4.1", here), rank("0.4.1", None), true));
}

#[test]
fn the_channel_is_read_as_older_versions_wrote_it() {
    let read = |text: &str| serde_json::from_str::<Channel>(text).ok();
    assert_eq!(read(r#""stable""#), Some(Channel::Stable));
    assert_eq!(read(r#""nightly""#), Some(Channel::Nightly));
    // betas ended: someone who followed them follows Stable
    assert_eq!(read(r#""beta""#), Some(Channel::Stable));
    assert_eq!(read(r#""weekly""#), None);
    assert_eq!(Channel::default(), Channel::Stable);
}

#[test]
fn each_channel_has_its_list() {
    let (stable, nightly) = (own::list(Channel::Stable), own::list(Channel::Nightly));
    assert_eq!(stable, app_brand::APP_UPDATES_URL);
    assert_eq!(nightly, app_brand::APP_NIGHTLY_UPDATES_URL);
    assert_ne!(stable, nightly);
    // both lists live in the same repository, whose pages the app opens
    assert_eq!(releases_in(&stable), releases_in(&nightly));
}

#[test]
fn the_page_is_the_versions_release() {
    assert_eq!(
        releases_in("https://github.com/owner/repo/releases/latest/download/latest.json"),
        "https://github.com/owner/repo/releases"
    );
    assert_eq!(
        releases_in("https://github.com/owner/repo/releases/download/beta/latest.json"),
        "https://github.com/owner/repo/releases"
    );
    let releases = releases_in(app_brand::APP_UPDATES_URL);
    assert!(releases.starts_with("https://github.com/"), "{releases}");
    assert!(releases.ends_with("/releases"), "{releases}");
    assert_eq!(release_page("0.4.1"), format!("{releases}/tag/v0.4.1"));
    assert_eq!(
        release_page("v0.5.0-beta.2"),
        format!("{releases}/tag/v0.5.0-beta.2")
    );
}

#[test]
fn reads_tauris_list() {
    let latest: Latest = serde_json::from_str(
        r#"{"version":"v0.1.2","notes":"Fixes","pub_date":"2026-11-01T00:00:00Z",
        "platforms":{"windows-x86_64":{"signature":"s","url":"https://example.org/a.exe"},
        "android-aarch64":{"signature":"t","url":"https://example.org/a.apk"}}}"#,
    )
    .unwrap();
    assert_eq!(clean(&latest.version), "0.1.2");
    assert_eq!(latest.notes, "Fixes");
    assert_eq!(
        latest.platforms["android-aarch64"].url,
        "https://example.org/a.apk"
    );
    assert_eq!(latest.platforms["android-aarch64"].signature, "t");
    assert_eq!(latest.platforms["windows-x86_64"].signature, "s");
    #[cfg(all(windows, target_arch = "x86_64"))]
    assert_eq!(super::list::platform_key(), "windows-x86_64");
}

#[test]
fn newer_compares_numbers_only() {
    let newer = |a: &str, b: &str| newer(&list(a, None), rank(b, None));
    assert!(newer("0.1.1", "0.1.0"));
    assert!(newer("v0.2.0", "0.1.9"));
    assert!(newer("0.10.0", "0.9.0"));
    assert!(!newer("0.1.0", "0.1.0"));
    assert!(!newer("0.1.0", "0.1.1"));
    assert!(!newer("0.1.1", "preview-abc"));
    assert!(!newer("latest", "0.1.0"));
    // a beta reaches its release, and a release never goes back to a beta
    assert!(newer("0.4.0-beta.2", "0.4.0-beta.1"));
    assert!(newer("0.4.0", "0.4.0-beta.3"));
    assert!(newer("0.4.0-beta.1", "0.3.3"));
    assert!(!newer("0.4.0-beta.3", "0.4.0"));
    // a release candidate reaches the next one and the release
    assert!(newer("1.0.0-rc.1", "0.8.8"));
    assert!(newer("1.0.0-rc.2", "1.0.0-rc.1"));
    assert!(newer("1.0.0", "1.0.0-rc.4"));
    assert!(!newer("1.0.0-rc.1", "1.0.0"));
}

#[test]
fn nightlies_sit_between_two_releases() {
    // the build numbers tools/version.mjs gives: 0.6.0 is 600099
    assert_eq!(rank("0.6.0", None), Some(600_099));
    assert_eq!(rank("0.6.1", None), Some(600_199));
    assert_eq!(
        rank("nightly-2026-11-16", None),
        None,
        "a name alone says nothing"
    );
    let first = Some(600_100);
    let fix = Some(600_101);
    let nightly = |name: &str, build| Latest {
        build,
        ..list(name, None)
    };
    // the day's fix after the day's first, the next release after both
    // (named far ahead, so the app running the test is older)
    assert!(newer(&nightly("nightly-2999-11-16.2", fix), first));
    assert!(!newer(&nightly("nightly-2999-11-16", first), fix));
    assert!(newer(&list("0.6.1", None), fix));
    // the first nightly after a release candidate, 1.0.0-rc.1 is 100000020
    assert_eq!(rank("1.0.0-rc.1", None), Some(100_000_020));
    let after_rc = nightly("nightly-2999-11-16", Some(100_000_021));
    assert!(newer(&after_rc, rank("1.0.0-rc.1", None)));
    assert!(older(&after_rc, rank("1.0.0-rc.2", None)));
    // a nightly is newer than the release before it, older than the next
    assert!(newer(
        &nightly("nightly-2999-11-16", first),
        rank("0.6.0", None)
    ));
    assert!(older(&list("0.6.0", None), first));
}

#[test]
fn a_build_number_only_counts_for_a_newer_nightly() {
    let high = |name: &str| Latest {
        build: Some(99_999_999),
        ..list(name, None)
    };
    let ranked = |name: &str, built, here| listed_rank(&high(name), built, here);
    // an old release listed with a high number keeps its own
    assert_eq!(ranked("0.3.0", "2026-11-16", "0.6.2"), rank("0.3.0", None));
    // a nightly older than this app, or than its own nightly, is not ranked
    assert_eq!(ranked("nightly-2026-11-10", "2026-11-16", "0.6.2"), None);
    assert_eq!(
        ranked("nightly-2026-11-16", "2026-11-16", "nightly-2026-11-16.2"),
        None
    );
    assert_eq!(
        ranked("nightly-2026-11-16", "2026-11-16", "nightly-2026-11-16"),
        None
    );
    // the next nightly, and the day's fix, are
    assert_eq!(
        ranked("nightly-2026-11-17", "2026-11-16", "nightly-2026-11-16"),
        Some(99_999_999)
    );
    assert_eq!(
        ranked("nightly-2026-11-16.2", "2026-11-16", "nightly-2026-11-16"),
        Some(99_999_999)
    );
    assert_eq!(
        ranked("nightly-2026-11-16", "2026-11-16", "0.6.2"),
        Some(99_999_999)
    );
}

// signed with a throwaway key by `tauri signer sign`
const KEY: &str = include_str!("../../../client/src-tauri/tests/update-key.pub");
const SIGNATURE: &str = include_str!("../../../client/src-tauri/tests/update-file.sig");
const FILE: &[u8] = include_bytes!("../../../client/src-tauri/tests/update-file.bin");

#[test]
fn a_signed_file_passes() {
    verify(FILE, SIGNATURE, KEY).unwrap();
}

#[test]
fn the_signed_comment_names_the_version() {
    let bundler = "timestamp:1793355502\tfile:Ficelle_0.2.2_x64-setup.exe\tversion:0.2.2";
    assert!(signed_for(bundler, "0.2.2"));
    assert!(signed_for(bundler, "v0.2.2"));
    assert!(
        !signed_for(bundler, "99.0.0"),
        "an old file for a newer version"
    );
    let signer = "timestamp:1\tfile:ficelle-0.2.2-arm64.apk";
    assert!(signed_for(signer, "0.2.2"));
    assert!(!signed_for(signer, "0.2.3"));
    assert!(signed_for(
        "timestamp:1\tfile:ficelle-0.3.0-android.apk",
        "0.3.0"
    ));
    assert!(signed_for(
        "timestamp:1\tfile:Ficelle_0.2.2_amd64.AppImage",
        "0.2.2"
    ));
    assert!(!signed_for("timestamp:1\tfile:update-file.bin", "0.2.2"));
    // a beta's version has a dash of its own
    let beta = "timestamp:1\tfile:ficelle-0.5.0-beta.1-android.apk";
    assert!(signed_for(beta, "0.5.0-beta.1"));
    assert!(
        !signed_for(beta, "0.5.0"),
        "a beta's file passed off as the release"
    );
    assert!(!signed_for(beta, "0.5.0-beta.2"));
    let candidate = "timestamp:1\tfile:ficelle-1.0.0-rc.1-android.apk";
    assert!(signed_for(candidate, "1.0.0-rc.1"));
    assert!(!signed_for(candidate, "1.0.0"));
    assert!(signed_for(
        "timestamp:1\tfile:Ficelle_0.5.0-beta.1_x64-setup.exe",
        "0.5.0-beta.1"
    ));
    assert!(!signed_for("", "0.2.2"));
    // a nightly by its name, never the day's first read out of its fix
    let fix = "timestamp:1\tfile:ficelle-nightly-2026-11-16.2-android.apk";
    assert!(signed_for(fix, "nightly-2026-11-16.2"));
    assert!(
        !signed_for(fix, "nightly-2026-11-16"),
        "a fix passed off as the first"
    );
    assert!(signed_for(
        "timestamp:1\tfile:Ficelle_nightly-2026-11-16_amd64.AppImage",
        "nightly-2026-11-16"
    ));
    // the test file's own signature carries its comment back
    let comment = verify(FILE, SIGNATURE, KEY).unwrap();
    assert!(comment.contains("file:update-file.bin"), "{comment}");
}

#[test]
fn a_changed_file_fails() {
    let mut changed = FILE.to_vec();
    changed[0] ^= 1;
    assert!(verify(&changed, SIGNATURE, KEY).is_err());
}

/// The public release's own file, read and checked the way the app does.
#[cfg(windows)]
#[test]
#[ignore = "downloads the public release"]
fn the_public_release_checks_out() {
    let latest = super::list::latest(super::Channel::Stable).unwrap();
    let file = &latest.platforms[&super::list::platform_key()];
    let part = std::env::temp_dir().join(format!("update-check-{}.part", std::process::id()));
    let bytes = super::list::download(file, &latest.version, &part, &mut |_, _| {}).unwrap();
    let _ = std::fs::remove_file(&part);
    assert!(bytes.starts_with(b"MZ"), "a Windows program");
}

#[test]
fn the_arch_package_is_its_program_with_its_mark() {
    use super::own::installed_by_pacman;

    let root = std::env::temp_dir().join(format!("update-pacman-{}", std::process::id()));
    let exe = root.join("usr/bin").join(app_brand::SLUG);
    let mark = root
        .join("usr/lib")
        .join(app_brand::SLUG)
        .join("arch-package");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, "").unwrap();
    // the old AUR package, or a copy of the program, has no mark
    assert!(!installed_by_pacman(&exe, &root));
    std::fs::create_dir_all(mark.parent().unwrap()).unwrap();
    std::fs::write(&mark, "").unwrap();
    assert!(installed_by_pacman(&exe, &root));
    // an AppImage runs its program from where it is mounted
    let mounted = root
        .join("tmp/.mount_FicelleX/usr/bin")
        .join(app_brand::SLUG);
    assert!(!installed_by_pacman(&mounted, &root));
    assert!(!installed_by_pacman(
        &root.join("opt").join(app_brand::SLUG),
        &root
    ));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn the_arch_package_has_its_own_file_in_the_list() {
    use super::list::key_for;

    let latest: Latest = serde_json::from_str(
        r#"{"version":"0.9.0","platforms":{
        "linux-x86_64":{"signature":"a","url":"https://example.org/Ficelle_0.9.0_amd64.AppImage"},
        "linux-x86_64-pacman":{"signature":"p","url":"https://example.org/Ficelle_0.9.0_x86_64.pkg.tar.zst"}}}"#,
    )
    .unwrap();
    // the AppImage keeps its own key, which older apps read
    let signature = |key: &str| latest.platforms[key].signature.clone();
    assert_eq!(signature("linux-x86_64"), "a");
    assert_eq!(signature("linux-x86_64-pacman"), "p");
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        assert_eq!(key_for(false), "linux-x86_64");
        assert_eq!(key_for(true), "linux-x86_64-pacman");
    }
    assert!(key_for(true).ends_with("-pacman"));
    // a list from before the package has no file for it: nothing offered
    let before: Latest = serde_json::from_str(
        r#"{"version":"0.8.6","platforms":{"linux-x86_64":{"signature":"a","url":"u"}}}"#,
    )
    .unwrap();
    assert!(!before.platforms.contains_key(&key_for(true)));
    // the package's file names its version for the signature's check
    assert!(signed_for(
        "timestamp:1\tfile:Ficelle_0.9.0_x86_64.pkg.tar.zst",
        "0.9.0"
    ));
    assert!(!signed_for(
        "timestamp:1\tfile:Ficelle_0.9.0_x86_64.pkg.tar.zst",
        "0.9.1"
    ));
}

#[cfg(target_os = "linux")]
mod pacman {
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    use super::super::pacman::{install_with, last_lines};

    /// A zstd archive's start, all `install_with` looks at.
    const PACKAGE: &[u8] = &[0x28, 0xb5, 0x2f, 0xfd, 1, 2, 3];

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("update-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// What is left in `dir` after a try: nothing, the file is removed.
    fn left(dir: &Path) -> usize {
        std::fs::read_dir(dir).unwrap().count()
    }

    /// pkexec stood in for by a shell running `script`, with pacman's
    /// arguments after it.
    fn run(dir: &Path, script: &str) -> Result<(), (String, String)> {
        let program = ["sh", "-c", script, "pkexec", "/usr/bin/pacman"].map(OsStr::new);
        install_with(&program, dir, PACKAGE, "0.9.0", &|_| {})
            .map_err(|e| (e.kind.to_owned(), e.detail))
    }

    #[test]
    fn installs_the_file_it_was_given_then_removes_it() {
        let dir = temp("pacman-ok");
        // pacman gets -U, --noconfirm and the file, still there
        run(
            &dir,
            r#"[ "$1 $2 $3" = "/usr/bin/pacman -U --noconfirm" ] && [ -f "$4" ] && case "$4" in *_0.9.0_x86_64.pkg.tar.zst) ;; *) exit 9 ;; esac"#,
        )
        .unwrap();
        assert_eq!(left(&dir), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_file_is_only_this_users() {
        let dir = temp("pacman-mode");
        let modes = dir.join("modes");
        let script = format!(r#"stat -c %a "$(dirname "$4")" "$4" > {}"#, modes.display());
        run(&dir, &script).unwrap();
        assert_eq!(std::fs::read_to_string(&modes).unwrap(), "700\n600\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_closed_password_window_changes_nothing() {
        let dir = temp("pacman-cancel");
        assert_eq!(run(&dir, "exit 126").unwrap_err().0, "passwordCancelled");
        assert_eq!(left(&dir), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_polkit_is_said_as_such() {
        let dir = temp("pacman-polkit");
        let agent = "echo 'Error executing command as another user: No authentication agent found.' >&2; exit 127";
        assert_eq!(run(&dir, agent).unwrap_err().0, "polkitMissing");
        let stopped = "echo 'Error getting authority: Error initializing authority: Could not connect: No such file or directory' >&2; exit 127";
        assert_eq!(run(&dir, stopped).unwrap_err().0, "polkitMissing");
        let refused =
            "echo 'Error executing command as another user: Not authorized' >&2; exit 127";
        assert_eq!(run(&dir, refused).unwrap_err().0, "notAllowed");
        let missing = [
            OsStr::new("/nonexistent/pkexec"),
            OsStr::new("/usr/bin/pacman"),
        ];
        let (kind, _) = install_with(&missing, &dir, PACKAGE, "0.9.0", &|_| {})
            .map_err(|e| (e.kind, e.detail))
            .unwrap_err();
        assert_eq!(kind, "polkitMissing");
        assert_eq!(left(&dir), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_pacman_says_its_last_errors() {
        let dir = temp("pacman-fail");
        let script = "echo 'loading packages...'; echo 'error: failed to commit transaction (conflicting files)' >&2; \
            echo 'ficelle: /usr/bin/ficelle exists in filesystem' >&2; echo 'Errors occurred, no packages were upgraded.' >&2; exit 1";
        let (kind, message) = run(&dir, script).unwrap_err();
        assert_eq!(kind, "pacman");
        assert_eq!(
            message,
            "error: failed to commit transaction (conflicting files)"
        );
        assert_eq!(left(&dir), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn each_line_is_told_while_pacman_still_runs() {
        let dir = temp("pacman-lines");
        let seen = dir.join("seen");
        // the shell goes on only once its first line was told
        let script = format!(
            "echo 'loading packages...'; i=0; until [ -e {0} ]; do i=$((i+1)); [ $i -gt 50 ] && exit 9; sleep 0.1; done; \
             echo 'warning: a note' >&2",
            seen.display()
        );
        let program = ["sh", "-c", &script, "pkexec"].map(OsStr::new);
        let lines = std::sync::Mutex::new(Vec::new());
        install_with(&program, &dir, PACKAGE, "0.9.0", &|line| {
            std::fs::write(&seen, "").unwrap();
            lines.lock().unwrap().push(line.to_owned());
        })
        .unwrap();
        assert_eq!(
            lines.into_inner().unwrap(),
            ["loading packages...", "warning: a note"]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_a_package_is_handed_to_pacman() {
        let dir = temp("pacman-elf");
        let program = ["sh", "-c", "exit 0", "pkexec"].map(OsStr::new);
        let err = install_with(&program, &dir, b"\x7fELF", "0.9.0", &|_| {}).unwrap_err();
        assert_eq!(err.kind, "update");
        assert_eq!(left(&dir), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_last_lines_prefer_pacmans_errors() {
        assert_eq!(
            last_lines("a\nerror: one\nb\nerror: two\nerror: three\nc\n"),
            "error: two error: three"
        );
        assert_eq!(last_lines("a\n\nb\nc\n"), "b c");
        assert_eq!(last_lines(""), "");
    }

    /// The real thing, as root in an Arch container with a package of
    /// this app installed: the newer package in `UPDATE_PACKAGE`, its
    /// signature (tauri's .sig) beside it, signed by the key in
    /// `UPDATE_KEY` (tauri's .pub), for `UPDATE_VERSION`. Checked and
    /// installed the way the app does, pacman run straight as root.
    #[test]
    #[ignore = "installs a package with pacman, as root"]
    fn pacman_updates_the_installed_package() {
        use super::super::list::{signed_for, verify};

        let var = |name| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
        let file = PathBuf::from(var("UPDATE_PACKAGE"));
        let version = var("UPDATE_VERSION");
        let bytes = std::fs::read(&file).unwrap();
        let signature = std::fs::read_to_string(format!("{}.sig", file.display())).unwrap();
        let key = std::fs::read_to_string(var("UPDATE_KEY")).unwrap();
        let comment = verify(&bytes, &signature, &key).unwrap();
        assert!(signed_for(&comment, &version), "{comment}");
        super::super::pacman::install(&bytes, &version, &|line| println!("{line}")).unwrap();
        // the package is the release's, whatever build runs the test
        let query = std::process::Command::new("pacman")
            .args(["-Q", "ficelle"])
            .output()
            .unwrap();
        let installed = String::from_utf8_lossy(&query.stdout);
        assert_eq!(installed.trim(), format!("ficelle {version}-1"));
    }
}

#[test]
fn another_key_fails() {
    let other = app_brand::APP_UPDATES_KEY;
    assert!(verify(FILE, SIGNATURE, other).is_err());
    assert!(verify(FILE, SIGNATURE, "not base64").is_err());
    assert!(verify(FILE, "", KEY).is_err());
}

// --- how versions compare

#[test]
fn two_middle_numbers_or_another_first_number_is_a_big_jump() {
    assert!(is_big_jump("0.6.0", "0.4.0"));
    assert!(is_big_jump("0.7.0", "0.4.2"));
    assert!(is_big_jump("0.6.0-beta.1", "0.4.0"));
    assert!(is_big_jump("1.0.0", "0.9.0"));
    assert!(is_big_jump("1.0.0", "0.8.8"));
    // the next version or a fix is not
    assert!(!is_big_jump("0.5.0", "0.4.3"));
    assert!(!is_big_jump("0.5.0", "0.4.0-beta.2"));
    assert!(!is_big_jump("0.4.1", "0.4.0"));
    assert!(!is_big_jump("1.0.0", "1.0.0-rc.1"));
    assert!(!is_big_jump("0.6.0", "dev-abc"));
    assert!(!is_big_jump("nightly-2026-11-16", "0.4.0"));
}

#[test]
fn only_the_last_number_changing_is_a_fix() {
    assert!(is_fix("0.4.1", "0.4.0"));
    assert!(is_fix("v0.4.3", "0.4.1"));
    assert!(!is_fix("0.5.0", "0.4.2"));
    assert!(!is_fix("1.4.0", "0.4.0"));
    assert!(!is_fix("0.5.0-beta.1", "0.4.2"));
    assert!(!is_fix("0.4.0-beta.3", "0.4.0-beta.2"));
    // the release a beta led to is new to its tester too
    assert!(!is_fix("0.4.0", "0.4.0-beta.3"));
    assert!(!is_fix("1.0.0", "1.0.0-rc.1"));
    assert!(!is_fix("0.4.1", "dev-abc"));
}

fn version(version: &str) -> Update {
    Update {
        version: version.into(),
        same_schema: true,
        ..Update::default()
    }
}

#[test]
fn a_nightly_that_changes_little_needs_no_backup_first() {
    assert!(joins_gently(Some(&version("0.6.0-beta.3")), "0.5.5"));
    assert!(joins_gently(None, "0.5.5"));
    let other = Update {
        same_schema: false,
        ..version("0.6.0-beta.3")
    };
    assert!(!joins_gently(Some(&other), "0.5.5"));
    assert!(!joins_gently(Some(&version("0.6.0-beta.3")), "0.4.2"));
}

#[test]
fn leaving_nightly_goes_back_only_to_a_version_that_reads_the_notes() {
    let older = Update {
        older: true,
        ..version("0.4.1")
    };
    assert_eq!(leaving(Some(&older)), Leaving::Back);
    let other = Update {
        same_schema: false,
        ..older
    };
    assert_eq!(leaving(Some(&other)), Leaving::Schema);
    // Stable caught up, or its list was not read
    assert_eq!(leaving(Some(&version("0.4.1"))), Leaving::Wait);
    assert_eq!(leaving(None), Leaving::Wait);
}

#[test]
fn a_version_is_told_once_and_out_of_sight() {
    let telling = |notified, skipped| Telling {
        on: true,
        in_front: false,
        notified,
        skipped,
    };
    let update = version("0.5.0");
    assert!(worth_telling(&update, &telling(None, None)));
    assert!(worth_telling(&update, &telling(Some("0.4.0"), None)));
    assert!(!worth_telling(&update, &telling(Some("0.5.0"), None)));
    assert!(!worth_telling(&update, &telling(None, Some("0.5.0"))));
    let off = Telling {
        on: false,
        ..telling(None, None)
    };
    assert!(!worth_telling(&update, &off));
    let in_front = Telling {
        in_front: true,
        ..telling(None, None)
    };
    assert!(!worth_telling(&update, &in_front));
    // a skipped version is told all the same when it is critical
    let critical = Update {
        critical: true,
        ..update
    };
    assert!(worth_telling(&critical, &telling(None, Some("0.5.0"))));
}

// --- what is said

#[test]
fn a_release_says_what_it_is_about() {
    let about = |messages: &[&str]| {
        let messages = messages.iter().map(|own| (*own).to_owned()).collect();
        let update = Update {
            messages,
            ..Update::default()
        };
        update.about().to_string()
    };
    assert_eq!(
        about(&["faster", "platform:Linux"]),
        "Faster and lighter. Fixes for Linux."
    );
    // one of a newer release reads as a new version, once
    assert_eq!(
        about(&["tomorrow", "later", "fixes"]),
        "New version. Fixes and small improvements."
    );
    assert_eq!(about(&[]), "");
}

#[test]
fn a_download_says_how_far_it_is() {
    let far = super::words::far;
    assert_eq!(
        far((12_400_000, Some(24_200_000))),
        "Downloading, 12.4 of 24.2 MB"
    );
    assert_eq!(far((3_000_000, None)), "Downloading, 3 MB");
}

// --- the way of an update

/// Answers in the place of the network and the disk.
#[derive(Default)]
struct Asked {
    list: Mutex<Option<Result<Option<Update>, Failure>>>,
    install: Mutex<Option<Failure>>,
    /// What was asked, in order.
    calls: Mutex<Vec<String>>,
}

impl Asked {
    fn answer(&self) -> Result<Option<Update>, Failure> {
        self.list.lock().unwrap().clone().unwrap_or(Ok(None))
    }

    fn call(&self, call: impl Into<String>) {
        self.calls.lock().unwrap().push(call.into());
    }

    fn lists(&self, answer: Result<Option<Update>, Failure>) {
        *self.list.lock().unwrap() = Some(answer);
    }
}

impl Source for Arc<Asked> {
    fn latest(&self, channel: Channel, back: bool) -> Result<Option<Update>, Failure> {
        self.call(format!("look {channel:?} {back}"));
        self.answer()
    }

    fn download(
        &self,
        channel: Channel,
        back: bool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Option<(Update, Vec<u8>)>, Failure> {
        self.call(format!("download {channel:?} {back}"));
        progress((1, Some(2)));
        Ok(self.answer()?.map(|update| (update, vec![1, 2])))
    }

    fn install(
        &self,
        file: &[u8],
        version: &str,
        said: &(dyn Fn(&str) + Sync),
    ) -> Result<(), Failure> {
        assert_eq!(file, [1, 2]);
        self.call(format!("install {version}"));
        said("loading packages...");
        self.install.lock().unwrap().clone().map_or(Ok(()), Err)
    }
}

struct Here {
    updates: Entity<Updates>,
    asked: Arc<Asked>,
}

fn here(package: Package, cx: &mut TestAppContext) -> Here {
    let asked = Arc::new(Asked::default());
    let source = Arc::new(asked.clone());
    let updates = cx.update(|cx| {
        settings::init(None, cx);
        crate::hub::init(None, cx);
        gpui_kit::AppContext::new(cx, |_| Updates::new(source, package, true))
    });
    Here { updates, asked }
}

impl Here {
    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.calls.lock().unwrap())
    }

    fn finds(&self, update: Update, cx: &mut TestAppContext) {
        self.asked.lists(Ok(Some(update)));
        self.updates.update(cx, |own, cx| own.check(cx).detach());
        cx.run_until_parked();
    }

    fn press(&self, cx: &mut TestAppContext) {
        self.updates.update(cx, Updates::press);
        cx.run_until_parked();
    }

    fn offered(&self, cx: &mut TestAppContext) -> bool {
        self.updates.read_with(cx, Updates::offered)
    }

    fn error(&self, cx: &mut TestAppContext) -> String {
        self.updates.read_with(cx, |own, _| {
            let error = own.error.clone().unwrap();
            error.code.unwrap_or(error.reason).to_string()
        })
    }
}

#[gpui_kit::test]
fn a_version_is_downloaded_then_installed_and_the_app_leaves(cx: &mut TestAppContext) {
    let here = here(Package::Pacman, cx);
    here.finds(version("0.9.0"), cx);
    assert!(here.offered(cx));
    here.press(cx);
    assert_eq!(here.calls(), ["look Stable false", "download Stable false"]);
    here.updates.read_with(cx, |own, _| {
        assert!(own.file.is_some() && own.progress.is_none() && !own.installed);
    });
    let started = cx.update(|cx| {
        let started = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = started.clone();
        cx.on_app_restart(move |_| count.set(count.get() + 1))
            .detach();
        started
    });
    here.press(cx);
    assert_eq!(here.calls(), ["install 0.9.0"]);
    assert_eq!(started.get(), 1);
    here.updates
        .read_with(cx, |own, _| assert!(own.installed && own.installing));
    // it did not start again: the card offers it, and installs nothing twice
    cx.executor().advance_clock(super::LEAVES_WITHIN);
    cx.run_until_parked();
    assert_eq!(here.error(cx), "RESTART-UPDATE");
    here.updates
        .read_with(cx, |own, _| assert!(own.installed && !own.installing));
    here.press(cx);
    assert_eq!(here.calls(), Vec::<String>::new());
    assert_eq!(started.get(), 2);
}

#[gpui_kit::test]
fn a_refused_install_keeps_the_file_and_says_why(cx: &mut TestAppContext) {
    let here = here(Package::Pacman, cx);
    here.finds(version("0.9.0"), cx);
    here.press(cx);
    let refused = Failure::new("passwordCancelled", "the password window was closed");
    *here.asked.install.lock().unwrap() = Some(refused);
    here.press(cx);
    here.updates.read_with(cx, |own, _| {
        assert!(!own.installed && !own.installing && own.run.is_none() && own.file.is_some());
    });
    assert_eq!(here.error(cx), "Cancelled, nothing was installed.");
    let failed = Failure::new("pacman", "error: failed to init transaction");
    *here.asked.install.lock().unwrap() = Some(failed);
    here.press(cx);
    assert_eq!(here.error(cx), "INSTALL-PACMAN");
    // a newer version found starts over
    here.finds(version("0.9.1"), cx);
    here.updates
        .read_with(cx, |own, _| assert!(own.file.is_none()));
}

#[gpui_kit::test]
fn nothing_is_installed_while_a_note_is_not_saved(cx: &mut TestAppContext) {
    let here = here(Package::Installer, cx);
    let dir = tempfile::tempdir().unwrap();
    let notes = crate::session::open(dir.path()).unwrap();
    let workspace = cx.update(|cx| {
        let shown = gpui_kit::AppContext::new(cx, |cx| {
            crate::workspace::Workspace::new(notes.clone(), None, cx)
        });
        crate::hub::hub(cx).update(cx, |hub, cx| hub.join(&shown, cx));
        shown
    });
    here.finds(version("0.9.0"), cx);
    here.press(cx);
    here.calls();
    workspace.update(cx, |own, cx| {
        own.create("", cx);
        own.edit_title("Weekly plan", cx);
    });
    // the notes are gone, as with a disk that was taken out
    let session = notes.close();
    here.press(cx);
    assert_eq!(here.calls(), Vec::<String>::new());
    here.updates
        .read_with(cx, |own, _| assert!(!own.installing));
    *notes.session() = session;
    here.press(cx);
    assert_eq!(here.calls(), ["install 0.9.0"]);
}

#[gpui_kit::test]
fn nothing_is_installed_while_a_recovery_key_shows(cx: &mut TestAppContext) {
    let here = here(Package::Installer, cx);
    here.finds(version("0.9.0"), cx);
    here.press(cx);
    here.calls();
    let shows = cx.update(|cx| crate::hub::hub(cx).read(cx).hold());
    here.press(cx);
    assert_eq!(here.calls(), Vec::<String>::new());
    here.updates
        .read_with(cx, |own, _| assert!(!own.installing && !own.installed));
    drop(shows);
    here.press(cx);
    assert_eq!(here.calls(), ["install 0.9.0"]);
    assert!(!cx.update(|cx| crate::hub::hub(cx).read(cx).held()));
}

#[gpui_kit::test]
fn an_older_version_in_place_is_offered_to_start(cx: &mut TestAppContext) {
    let here = here(Package::AppImage, cx);
    cx.update(|cx| settings::change(cx, |prefs| prefs.channel = Channel::Nightly));
    here.asked.lists(Ok(Some(Update {
        older: true,
        same_schema: true,
        ..version("0.8.8")
    })));
    here.updates.update(cx, |own, cx| {
        own.show(Step::Backup, cx);
        own.proceed(cx);
    });
    cx.run_until_parked();
    cx.executor().advance_clock(super::LEAVES_WITHIN);
    cx.run_until_parked();
    assert_eq!(here.error(cx), "RESTART-UPDATE");
    here.updates.read_with(cx, |own, _| {
        assert!(own.installed && own.step.is_none() && own.ready.is_some());
    });
}

#[gpui_kit::test]
fn a_big_jump_asks_for_a_backup_first(cx: &mut TestAppContext) {
    let here = here(Package::Installer, cx);
    here.updates.update(cx, |own, cx| {
        own.ready = Some(version("0.9.0"));
        own.show(Step::BigJump, cx);
        own.proceed(cx);
    });
    cx.run_until_parked();
    assert_eq!(here.calls(), ["download Stable false"]);
    here.updates
        .read_with(cx, |own, _| assert_eq!(own.step, None));
}

#[gpui_kit::test]
fn a_card_is_put_off_or_skipped(cx: &mut TestAppContext) {
    let here = here(Package::Installer, cx);
    assert!(!here.offered(cx));
    here.finds(version("0.9.0"), cx);
    assert!(here.offered(cx));
    here.updates.update(cx, Updates::skip);
    assert!(!here.offered(cx));
    cx.update(|cx| assert_eq!(prefs(cx).update_skipped.as_deref(), Some("0.9.0")));
    // the next one has its card again
    here.finds(version("0.9.1"), cx);
    assert!(here.offered(cx));
    here.updates.update(cx, Updates::wait);
    assert!(!here.offered(cx));
}

#[gpui_kit::test]
fn a_critical_fix_is_asked_and_can_only_wait(cx: &mut TestAppContext) {
    let here = here(Package::Installer, cx);
    let critical = Update {
        critical: true,
        ..version("0.9.0")
    };
    here.finds(critical.clone(), cx);
    here.updates
        .read_with(cx, |own, _| assert!(own.critical.is_some()));
    assert!(!here.offered(cx), "it is asked in the middle");
    here.calls();
    here.updates.update(cx, Updates::update_critical);
    cx.run_until_parked();
    assert_eq!(here.calls(), ["download Stable false", "install 0.9.0"]);
    // refused, it is asked no more, and its card stays until it is closed
    here.updates.update(cx, |own, cx| {
        own.installing = false;
        own.refuse_critical(cx);
    });
    here.finds(critical, cx);
    here.updates
        .read_with(cx, |own, _| assert!(own.critical.is_none()));
    assert!(here.offered(cx));
    here.updates.update(cx, Updates::skip);
    cx.update(|cx| assert_eq!(prefs(cx).update_skipped, None));
    assert!(!here.offered(cx));
}

#[gpui_kit::test]
fn the_system_tells_of_a_version_once_when_that_is_on(cx: &mut TestAppContext) {
    let here = here(Package::Installer, cx);
    cx.update(|cx| cx.set_app_identity("com.example.notes", "Notes"));
    here.finds(version("0.9.0"), cx);
    assert!(cx.delivered_system_notifications().is_empty());
    cx.update(|cx| settings::change(cx, |prefs| prefs.update_notifications = true));
    here.finds(version("0.9.0"), cx);
    let told = cx.delivered_system_notifications();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].body, "Version 0.9.0 available");
    cx.update(|cx| assert_eq!(prefs(cx).update_notified.as_deref(), Some("0.9.0")));
    here.finds(version("0.9.0"), cx);
    assert_eq!(cx.shown_system_notifications().len(), 1);
}

#[gpui_kit::test]
fn it_looks_by_itself_unless_that_is_off(cx: &mut TestAppContext) {
    let here = here(Package::Installer, cx);
    here.asked.lists(Err(Failure::new("offline", "no answer")));
    here.updates.update(cx, Updates::start);
    cx.run_until_parked();
    assert_eq!(here.calls(), ["look Stable false"]);
    here.updates
        .read_with(cx, |own, _| assert!(own.error.is_none(), "it stays silent"));
    cx.executor().advance_clock(super::EVERY);
    cx.run_until_parked();
    assert_eq!(here.calls(), ["look Stable false"]);
    cx.update(|cx| settings::change(cx, |prefs| prefs.update_checks = false));
    cx.executor().advance_clock(super::EVERY);
    cx.run_until_parked();
    assert_eq!(here.calls(), Vec::<String>::new());
    // the button still does, and says why it failed
    here.updates.update(cx, |own, cx| own.check(cx).detach());
    cx.run_until_parked();
    assert_eq!(here.error(cx), "UPDATE-OFFLINE");
}

#[gpui_kit::test]
fn a_channel_brings_its_own_list(cx: &mut TestAppContext) {
    let here = here(Package::AppImage, cx);
    here.finds(version("0.9.0"), cx);
    here.calls();
    cx.update(|cx| settings::change(cx, |prefs| prefs.beta_welcomed = true));
    let choose = |to, from: &'static str, cx: &mut TestAppContext| {
        here.updates
            .update(cx, |own, cx| own.choose_from(to, from, cx).detach());
        cx.run_until_parked();
    };
    choose(Channel::Nightly, "0.8.8", cx);
    assert_eq!(here.calls(), ["look Nightly false", "look Nightly false"]);
    cx.update(|cx| {
        let own = prefs(cx);
        assert_eq!(own.channel, Channel::Nightly);
        assert!(own.channel_asked && !own.beta_welcomed, "it is welcomed");
    });
    // back to an older version, after the warning and the backup
    here.asked.lists(Ok(Some(Update {
        older: true,
        ..version("0.8.8")
    })));
    choose(Channel::Stable, "nightly-2026-12-01", cx);
    assert_eq!(here.calls(), ["look Stable true"]);
    here.updates.update(cx, |own, cx| {
        assert_eq!(own.step, Some(Step::Warn));
        own.show(Step::Backup, cx);
        own.proceed(cx);
    });
    cx.update(|cx| assert_eq!(prefs(cx).channel, Channel::Nightly, "not yet"));
    cx.run_until_parked();
    assert_eq!(here.calls(), ["download Stable true", "install 0.8.8"]);
    cx.update(|cx| assert_eq!(prefs(cx).channel, Channel::Stable));
}

#[gpui_kit::test]
fn going_back_that_fails_changes_nothing(cx: &mut TestAppContext) {
    let here = here(Package::AppImage, cx);
    cx.update(|cx| settings::change(cx, |prefs| prefs.channel = Channel::Nightly));
    here.asked.lists(Ok(None));
    here.updates.update(cx, |own, cx| {
        own.show(Step::Backup, cx);
        own.proceed(cx);
    });
    cx.run_until_parked();
    here.updates.read_with(cx, |own, cx| {
        assert_eq!(own.step, Some(Step::Failed));
        assert_eq!(prefs(cx).channel, Channel::Nightly);
    });
    assert_eq!(here.error(cx), "STABLE-UPDATE");
    // notes no older version reads: Stable waits, once it is chosen
    here.asked.lists(Ok(Some(Update {
        older: true,
        same_schema: false,
        ..version("0.8.8")
    })));
    here.updates.update(cx, |own, cx| {
        own.choose_from(Channel::Stable, "nightly-2026-12-01", cx)
            .detach();
    });
    cx.run_until_parked();
    here.updates
        .read_with(cx, |own, _| assert_eq!(own.step, Some(Step::Schema)));
}

#[gpui_kit::test]
fn a_nightly_on_stable_waits_for_it(cx: &mut TestAppContext) {
    let here = here(Package::AppImage, cx);
    here.updates.read_with(cx, |own, cx| {
        assert!(own.waits_for_stable("nightly-2026-11-16", cx));
        assert!(own.waits_for_stable("nightly-2026-11-16.2", cx));
        assert!(own.waits_for_stable("0.4.0-beta.2", cx));
        assert!(!own.waits_for_stable("0.6.0", cx));
        assert!(!own.waits_for_stable("1.0.0-rc.1", cx));
    });
}

#[gpui_kit::test]
fn the_button_says_what_it_does(cx: &mut TestAppContext) {
    let says = |here: &Here, cx: &mut TestAppContext| {
        here.updates
            .read_with(cx, |own, _| own.button().0.to_string())
    };
    let windows = here(Package::Installer, cx);
    windows.finds(version("0.9.0"), cx);
    assert_eq!(says(&windows, cx), "Download");
    windows.press(cx);
    assert_eq!(says(&windows, cx), "Restart");
    let arch = here(Package::Pacman, cx);
    arch.finds(version("0.9.0"), cx);
    arch.press(cx);
    assert_eq!(says(&arch, cx), "Install");
    let title = fill("appUpdate.out", &[("version", "0.9.0")]);
    assert_eq!(title, "Version 0.9.0 available");
}
