// SPDX-License-Identifier: AGPL-3.0-or-later

//! Reading `latest.json`, downloading and checking a file.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use base64::{Engine, engine::general_purpose::STANDARD};
use minisign_verify::{PublicKey, Signature};
use serde::Deserialize;

use super::{Channel, failed, own};
use crate::session::Failure;

const MAX_LIST: u64 = 1024 * 1024;
const MAX_FILE: u64 = 300 * 1024 * 1024;

/// `latest.json`, the parts read here.
#[derive(Debug, Default, Deserialize)]
pub struct Latest {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    /// See [`super::Update::messages`]; lists made before have none.
    #[serde(default)]
    pub messages: Vec<String>,
    #[serde(default)]
    pub changelog: String,
    /// The release fixes a critical security problem (its `security`
    /// flag in the signed release list).
    #[serde(default)]
    pub critical: bool,
    /// The portable exe only reads the version.
    #[serde(default)]
    pub platforms: HashMap<String, Platform>,
    /// How many database schema steps the version knows, `None` in
    /// lists made before it was written.
    #[serde(default)]
    pub schema: Option<usize>,
    /// Where the version stands, see [`rank`]: given for a nightly,
    /// whose name holds no number, `None` in lists made before.
    #[serde(default)]
    pub build: Option<u64>,
}

/// One platform's file.
#[derive(Debug, Deserialize)]
pub struct Platform {
    /// Base64 of the minisign signature file, as tauri writes it.
    pub signature: String,
    pub url: String,
}

/// `major.minor.micro` and a beta's or release candidate's number, a
/// leading `v` allowed.
fn parts(version: &str) -> Option<(u64, u64, u64, u64)> {
    app_protocol::releases::version_parts(version.trim().trim_start_matches('v'))
}

/// Where a version stands among releases and nightlies: the build
/// number given (a nightly's, `nightly-2026-11-16` holds none), else the
/// one its release version makes, Android's version code. Nightlies sit
/// between two releases, so the next release is newer than each.
pub fn rank(version: &str, build: Option<u64>) -> Option<u64> {
    build.filter(|b| *b > 0).or_else(|| {
        parts(version).map(|(major, minor, micro, beta)| {
            (major * 1000 + minor) * 100_000 + micro * 100 + beta.min(99)
        })
    })
}

/// This build's place, see [`rank`]. `None` for a dev or preview build.
pub fn here() -> Option<u64> {
    rank(own::version(), own::build())
}

/// A nightly's day and its number that day, from its name:
/// `nightly-2026-11-16.2` is `("2026-11-16", 2)`, the day's first is 1.
fn nightly_day(version: &str) -> Option<(&str, u64)> {
    let rest = version.trim().strip_prefix("nightly-")?;
    let (day, n) = match rest.split_once('.') {
        Some((day, n)) => (day, n.parse().ok()?),
        None => (rest, 1),
    };
    (day.len() == 10).then_some((day, n))
}

/// Where the list's version stands, for an app built on `built` (its
/// commit's day) running `here`. The list's `build` is not signed, the
/// version is, by the file's signature: the build counts only for a
/// nightly dated no earlier than this app and after its own nightly, so
/// an old signed file listed with a high number is never offered.
pub fn listed_rank(latest: &Latest, built: &str, here: &str) -> Option<u64> {
    match nightly_day(&latest.version) {
        Some(day) if day.0 >= built && nightly_day(here).is_none_or(|h| day > h) => {
            rank(&latest.version, latest.build)
        }
        Some(_) => None,
        None => rank(&latest.version, None),
    }
}

fn listed(latest: &Latest) -> Option<u64> {
    listed_rank(latest, app_brand::BUILD_DATE, own::version())
}

/// The list's version is newer than `current`.
pub fn newer(latest: &Latest, current: Option<u64>) -> bool {
    matches!((listed(latest), current), (Some(l), Some(c)) if l > c)
}

/// The list's version is older than `current`.
pub fn older(latest: &Latest, current: Option<u64>) -> bool {
    matches!((listed(latest), current), (Some(l), Some(c)) if l < c)
}

/// A version that reads this build's database: the same schema steps.
/// An older app refuses a database a newer schema wrote.
pub fn same_schema(schema: Option<usize>) -> bool {
    schema == Some(app_core::db::schema_version())
}

/// The list's version is offered: newer, or, asked for, older with the
/// same schema. The same version never is.
pub fn offered(latest: &Latest, current: Option<u64>, allow_older: bool) -> bool {
    newer(latest, current) || (allow_older && older(latest, current) && same_schema(latest.schema))
}

/// `latest.json`'s key for this device: `windows-x86_64`,
/// `linux-x86_64`, and `linux-x86_64-pacman` for the Arch package.
pub fn platform_key() -> String {
    key_for(own::package() == own::Package::Pacman)
}

pub fn key_for(pacman: bool) -> String {
    let key = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    if pacman { format!("{key}-pacman") } else { key }
}

/// The version without a leading `v`, as file names and the ui use it.
pub fn clean(version: &str) -> &str {
    version.trim().trim_start_matches('v')
}

/// Downloads `url`, refused past `max` bytes.
fn get(url: &str, max: u64) -> Result<Vec<u8>, Failure> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(600)))
        // the name alone: an outside host has no need of the version
        .user_agent(app_brand::SLUG)
        .build()
        .into();
    let response = agent.get(url).call().map_err(|e| failed("offline", e))?;
    let mut bytes = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| failed("offline", e))?;
    if bytes.len() as u64 > max {
        return Err(failed("update", "the download is larger than it may be"));
    }
    Ok(bytes)
}

/// Downloads `url` into `part`, going on from what an earlier try left
/// there when the server allows it, refused past `max` bytes. A slow
/// connection takes as long as it needs, one where nothing arrives for a
/// minute gives up. `progress` hears the bytes so far and the size.
pub fn fetch(
    url: &str,
    part: &Path,
    max: u64,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<(), Failure> {
    let offline = |e: &dyn std::fmt::Display| failed("offline", e);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .user_agent(app_brand::SLUG)
        .build()
        .into();
    let have = fs::metadata(part).map_or(0, |m| m.len());
    let mut request = agent.get(url);
    if have > 0 {
        request = request.header("Range", format!("bytes={have}-"));
    }
    let response = match request.call() {
        Ok(response) => response,
        // what was kept is no longer a start of the file: from the beginning
        Err(ureq::Error::StatusCode(416)) => {
            fs::remove_file(part).map_err(|e| failed("file", e))?;
            return fetch(url, part, max, progress);
        }
        Err(e) => return Err(offline(&e)),
    };
    // 206 goes on from `have`, anything else is the whole file again
    let start = if response.status() == 206 { have } else { 0 };
    let total = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .map(|length| length + start);
    if total.is_some_and(|t| t > max) {
        return Err(failed("update", "the download is larger than it may be"));
    }
    let mut out = OpenOptions::new()
        .create(true)
        .write(true)
        .append(start > 0)
        .truncate(start == 0)
        .open(part)
        .map_err(|e| failed("file", e))?;
    let mut reader = response.into_body().into_reader();
    let mut buffer = vec![0; 64 * 1024];
    let mut done = start;
    progress(done, total);
    loop {
        let read = reader.read(&mut buffer).map_err(|e| offline(&e))?;
        if read == 0 {
            break;
        }
        out.write_all(&buffer[..read])
            .map_err(|e| failed("file", e))?;
        done += read as u64;
        if done > max {
            drop(out);
            let _ = fs::remove_file(part);
            return Err(failed("update", "the download is larger than it may be"));
        }
        progress(done, total);
    }
    out.flush().map_err(|e| failed("file", e))?;
    if total.is_some_and(|t| t != done) {
        return Err(failed("offline", "the download stopped before its end"));
    }
    Ok(())
}

/// The channel's list, at this build's own address.
pub fn latest(channel: Channel) -> Result<Latest, Failure> {
    serde_json::from_slice(&get(&own::list(channel), MAX_LIST)?)
        .map_err(|e| failed("update", format!("latest.json: {e}")))
}

/// `bytes` were signed by the key, both in tauri's base64 form. Returns
/// the signature's trusted comment, signed with the file.
pub fn verify(bytes: &[u8], signature: &str, key: &str) -> Result<String, String> {
    let text = |b64: &str, what: &str| {
        STANDARD
            .decode(b64.trim())
            .ok()
            .and_then(|raw| String::from_utf8(raw).ok())
            .ok_or_else(|| format!("the {what} is not base64 text"))
    };
    let key =
        PublicKey::decode(&text(key, "update key")?).map_err(|e| format!("the update key: {e}"))?;
    let signature = Signature::decode(&text(signature, "signature")?)
        .map_err(|e| format!("the signature: {e}"))?;
    // tauri signs a hash of the file, which minisign calls legacy-free
    // prehashed; plain signatures are accepted too, as tauri's updater does
    key.verify(bytes, &signature, true)
        .map_err(|_| "the file does not match its signature".to_owned())?;
    Ok(signature.trusted_comment().to_owned())
}

/// Whether a signature's trusted comment names `version`: its
/// `version:` field (tauri's bundler writes one), else the version in
/// its `file:` name (`Ficelle_0.3.0_x64-setup.exe`,
/// `ficelle-0.3.0-android.apk`). An old file, signed for its own version,
/// cannot be passed off as a newer one.
pub fn signed_for(comment: &str, version: &str) -> bool {
    let version = clean(version);
    let field = |name: &str| {
        comment
            .split('\t')
            .find_map(|f| f.trim().strip_prefix(name))
            .map(str::trim)
    };
    if let Some(signed) = field("version:") {
        return clean(signed) == version;
    }
    field("file:").is_some_and(|name| names_version(name, version))
}

/// `name` holds `version` whole, between the name's separators: a beta's
/// own dash included (`ficelle-0.5.0-beta.1-android.apk`), and never the
/// stable `0.5.0` read out of that beta's name.
fn names_version(name: &str, version: &str) -> bool {
    name.match_indices(version).any(|(at, _)| {
        let before = name[..at].chars().next_back();
        let after = &name[at + version.len()..];
        // nor the day's first nightly read out of its fix's name, `.2`
        let fix = after
            .strip_prefix('.')
            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
        matches!(before, Some('_' | '-'))
            && !fix
            && (after.starts_with(['_', '.'])
                || (after.starts_with('-')
                    && !after.starts_with("-beta.")
                    && !after.starts_with("-rc.")))
    })
}

/// This device's file from the list, downloaded into `part` and
/// checked: signed by the update key, for the version the list
/// announces. A file that fails the check is not kept to go on from.
pub fn download(
    file: &Platform,
    version: &str,
    part: &Path,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Vec<u8>, Failure> {
    fetch(&file.url, part, MAX_FILE, progress)?;
    let bytes = fs::read(part).map_err(|e| failed("file", e))?;
    let checked = verify(&bytes, &file.signature, own::key())
        .map_err(|e| failed("update", e))
        .and_then(|comment| {
            if signed_for(&comment, version) {
                Ok(())
            } else {
                Err(failed("update", "the file is signed for another version"))
            }
        });
    if let Err(e) = checked {
        let _ = fs::remove_file(part);
        return Err(e);
    }
    Ok(bytes)
}
