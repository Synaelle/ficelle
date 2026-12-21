// SPDX-License-Identifier: AGPL-3.0-or-later

//! The signed list of releases servers check for update notices. Each entry
//! is signed on its own with the owner's Ed25519 key, over a message that
//! starts with `releases-{FORMAT}`.

use serde::{Deserialize, Serialize};

/// Format of `releases.json` this build reads.
pub const FORMAT: u32 = 1;

/// `releases.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseList {
    /// [`FORMAT`]. Absent in a list written by hand, set when it is signed.
    #[serde(default)]
    pub format: u32,
    /// Releases, any order.
    pub releases: Vec<Release>,
}

/// One release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    /// `major.minor.micro`.
    pub version: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    /// It fixes a security problem: servers flag it.
    #[serde(default)]
    pub security: bool,
    /// One line on what changed.
    #[serde(default)]
    pub notes: String,
    /// Where to read more.
    #[serde(default)]
    pub url: String,
    /// Hex Ed25519 signature of [`signed_message`].
    #[serde(default)]
    pub signature: String,
}

fn json(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_default()
}

/// What the signature covers, every field but itself.
pub fn signed_message(release: &Release) -> Vec<u8> {
    [
        format!("releases-{FORMAT}"),
        json(&release.version),
        json(&release.date),
        release.security.to_string(),
        json(&release.notes),
        json(&release.url),
    ]
    .join("\n")
    .into_bytes()
}

/// A version as numbers that order the way releases come out:
/// `major.minor.micro`, and a beta's or release candidate's number last, a
/// stable release above them all (`0.4.0-beta.2` < `0.4.0`). A candidate's is
/// 20 times its own, `1.0.0-rc.2` is 40: the nightlies made after it come
/// between it and the next (tools/version.mjs). `None` for anything else: a
/// dev or preview build compares with nothing.
pub fn version_parts(version: &str) -> Option<(u64, u64, u64, u64)> {
    let version = version.trim();
    let (base, early) = if let Some((base, n)) = version.split_once("-beta.") {
        (base, Some(number(n)?))
    } else if let Some((base, n)) = version.split_once("-rc.") {
        let n = number(n).filter(|n| (1..=4).contains(n))?;
        (base, Some(n * 20))
    } else {
        (version, None)
    };
    let mut parts = base.split('.').map(number);
    let found = (parts.next()??, parts.next()??, parts.next()??);
    parts
        .next()
        .is_none()
        .then_some((found.0, found.1, found.2, early.unwrap_or(u64::MAX)))
}

/// A run of digits as a number, nothing else.
fn number(part: &str) -> Option<u64> {
    (!part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
        .then(|| part.parse().ok())
        .flatten()
}

/// The version comes before its release: a beta, `0.4.0-beta.2`, or a
/// release candidate, `1.0.0-rc.1`.
pub fn is_beta(version: &str) -> bool {
    version_parts(version).is_some_and(|parts| parts.3 != u64::MAX)
}

/// `GET /api/v1/admin/updates`: the update check as the admin sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts the admin page shows, not a state"
)]
pub struct UpdatesView {
    /// The admin's switch.
    pub enabled: bool,
    /// The server can check: `[updates] check` and a key.
    pub available: bool,
    /// This server's version.
    pub current: String,
    /// The newest signed release, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest: Option<Release>,
    /// A release newer than this one exists.
    pub newer: bool,
    /// One of the releases newer than this one fixes a security problem.
    pub security: bool,
    /// Last check, unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<i64>,
    /// Why the last check failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `PUT /api/v1/admin/updates`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatesRequest {
    /// Check once a day.
    pub enabled: bool,
}

/// Bytes from their lowercase or uppercase hex, the keys and signatures of
/// the release list.
#[must_use]
pub fn hex_bytes<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != N * 2 {
        return None;
    }
    let mut out = [0; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers_and_builds_not_at_all() {
        assert_eq!(version_parts("0.1.0"), Some((0, 1, 0, u64::MAX)));
        assert!(version_parts("0.10.0") > version_parts("0.9.9"));
        // betas come before their release and after the one before
        assert!(version_parts("0.4.0-beta.1") < version_parts("0.4.0-beta.2"));
        assert!(version_parts("0.4.0-beta.10") > version_parts("0.4.0-beta.9"));
        assert!(version_parts("0.4.0-beta.9") < version_parts("0.4.0"));
        assert!(version_parts("0.4.0-beta.1") > version_parts("0.3.9"));
        // release candidates come before their release too
        assert!(version_parts("1.0.0-rc.1") < version_parts("1.0.0-rc.2"));
        assert!(version_parts("1.0.0-rc.4") < version_parts("1.0.0"));
        assert!(version_parts("1.0.0-rc.1") > version_parts("0.8.8"));
        assert!(is_beta("1.0.0-rc.1"));
        assert!(is_beta("0.4.0-beta.1") && !is_beta("0.4.0") && !is_beta("dev"));
        for odd in [
            "dev-064ce22d6-dirty",
            "preview-abc",
            "1.2",
            "1.2.3.4",
            "1.x.3",
            "",
            "1..3",
            "0.4.0-beta",
            "0.4.0-beta.",
            "0.4.0-rc",
            "0.4.0-rc.0",
            "0.4.0-rc.5",
            "0.4.0-beta.x",
        ] {
            assert_eq!(version_parts(odd), None, "{odd}");
        }
    }

    #[test]
    fn hex_must_be_whole_and_valid() {
        assert_eq!(hex_bytes::<2>("0aff"), Some([10, 255]));
        assert_eq!(hex_bytes::<2>("0af"), None);
        assert_eq!(hex_bytes::<2>("0agf"), None);
    }

    #[test]
    fn the_signed_message_names_its_format_and_covers_the_flags() {
        let release = Release {
            version: "0.1.0".into(),
            date: "2026-11-01".into(),
            security: false,
            notes: String::new(),
            url: String::new(),
            signature: String::new(),
        };
        assert!(signed_message(&release).starts_with(b"releases-1\n"));
        let mut flagged = release.clone();
        flagged.security = true;
        assert_ne!(signed_message(&release), signed_message(&flagged));
    }
}
