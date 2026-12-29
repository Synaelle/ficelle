// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the updates say: the card, its button, and how versions compare.

use gpui_kit::{App, SharedString};

use super::own::{self, Package};
use super::source::Progress;
use super::{Update, Updates};
use crate::errors::Shown;
use crate::text::{fill, french, t};

/// `major.minor`, and whether a beta or a release candidate comes before its
/// release. `None` for a nightly and a dev build.
fn parts(version: &str) -> Option<(u64, u64, bool)> {
    let parts = app_protocol::releases::version_parts(super::list::clean(version))?;
    Some((parts.0, parts.1, parts.3 != u64::MAX))
}

/// `next` only fixes `current`: the same `major.minor`, neither of them a
/// beta or a candidate.
pub fn is_fix(next: &str, current: &str) -> bool {
    matches!((parts(next), parts(current)), (Some(next), Some(current))
        if next == current && !next.2)
}

/// `next` skips versions: two middle numbers or more ahead, or another first
/// number. Much has changed in between, a backup is asked for first.
pub fn is_big_jump(next: &str, current: &str) -> bool {
    matches!((parts(next), parts(current)), (Some(next), Some(current))
        if next.0 != current.0 || next.1 >= current.1 + 2)
}

/// What a release can say about itself, in every language the app has.
const MESSAGES: [&str; 14] = [
    "fixes",
    "features",
    "major",
    "faster",
    "look",
    "dataFixes",
    "security",
    "updateAll",
    "sync",
    "phone",
    "platform",
    "accessibility",
    "languages",
    "beta",
];

/// A release's messages. Each is a key, or a key and what fills it in
/// (`platform:Linux`). One this version does not know, from a newer release,
/// reads as a new version, once.
fn messages(update: &Update) -> Vec<SharedString> {
    let mut lines: Vec<SharedString> = Vec::new();
    for message in &update.messages {
        let (key, value) = message.split_once(':').unwrap_or((message, ""));
        let key = if MESSAGES.contains(&key) {
            key
        } else {
            "generic"
        };
        let line = fill(&format!("appUpdate.message.{key}"), &[("platform", value)]);
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines
}

/// Megabytes of a million bytes, `12.4`, as the release page has them.
fn megabytes(bytes: u64) -> String {
    #[expect(clippy::cast_precision_loss, reason = "it is said with one decimal")]
    let said = format!("{:.1}", bytes as f64 / 1_000_000.);
    let said = said.trim_end_matches(".0");
    if french() {
        said.replace('.', ",")
    } else {
        said.to_owned()
    }
}

/// How far a download is, "Downloading, 12.4 of 24.2 MB".
pub fn far((done, total): Progress) -> SharedString {
    let unit = if french() { "Mo" } else { "MB" };
    let done = megabytes(done);
    match total {
        Some(total) => {
            let total = format!("{} {unit}", megabytes(total));
            fill(
                "appUpdate.downloading",
                &[("done", &done), ("total", &total)],
            )
        }
        None => fill(
            "appUpdate.downloadingSome",
            &[("done", &format!("{done} {unit}"))],
        ),
    }
}

impl Update {
    /// What the release is about, in one paragraph.
    pub(super) fn about(&self) -> SharedString {
        messages(self).join(" ").into()
    }

    /// Its list of changes, or the one line of a release before the
    /// messages.
    pub(super) fn changes(&self) -> &str {
        if self.changelog.is_empty() {
            &self.notes
        } else {
            &self.changelog
        }
    }
}

impl Updates {
    /// Under the version, on the card: a new one or a fix for this one, only
    /// out, downloaded, or in place.
    pub(super) fn stands(&self) -> SharedString {
        let Some(ready) = &self.ready else {
            return SharedString::default();
        };
        let fix = is_fix(&ready.version, own::version());
        t(match (self.installed, self.file.is_some(), fix) {
            (true, ..) => "appUpdate.cardInstalled",
            (_, true, true) => "appUpdate.cardFixReady",
            (_, true, false) => "appUpdate.cardNewReady",
            (_, false, true) => "appUpdate.cardFixOut",
            (_, false, false) => "appUpdate.cardNewOut",
        })
    }

    /// The button that goes on with the update: what it says, and whether it
    /// can be pressed.
    pub fn button(&self) -> (SharedString, bool) {
        let pacman = self.package == Package::Pacman;
        let says = if self.installed {
            if self.installing {
                "appUpdate.restarting"
            } else {
                "appUpdate.restartNow"
            }
        } else if self.file.is_none() {
            "appUpdate.download"
        } else {
            match (pacman, self.installing) {
                (true, true) => "appUpdate.installing",
                (true, false) => "appUpdate.install",
                (false, true) => "appUpdate.restarting",
                (false, false) => "appUpdate.restart",
            }
        };
        (t(says), !self.installing && self.progress.is_none())
    }

    /// The version found and how it stands, for the settings.
    pub fn says_found(&self) -> Option<SharedString> {
        let ready = self.ready.as_ref()?;
        let key = match (self.installed, self.file.is_some()) {
            (true, _) => "appUpdate.installed",
            (_, true) => "appUpdate.ready",
            _ => "appUpdate.out",
        };
        Some(fill(key, &[("version", &ready.version)]))
    }

    /// How far the download is, while it runs.
    pub fn says_far(&self) -> Option<SharedString> {
        self.progress.map(far)
    }

    /// Why nothing is offered: the last look found none, or this version is
    /// ahead of the list it follows.
    pub fn says_none(&self, cx: &App) -> Option<SharedString> {
        if self.up_to_date {
            return Some(t("appUpdate.upToDate"));
        }
        self.waits_for_stable(own::version(), cx)
            .then(|| t("appUpdate.nightlyWaiting"))
    }

    pub fn says_error(&self) -> Option<SharedString> {
        self.error.as_ref().map(Shown::said)
    }

    pub fn is_checking(&self) -> bool {
        self.checking
    }
}
