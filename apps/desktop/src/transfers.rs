// SPDX-License-Identifier: AGPL-3.0-or-later

//! Files on their way to or from a server, as the screens say them.

use app_core::sync::files::Moving;
use gpui_kit::{
    AnyElement, App, Context, Role, SharedString, TestSupportExt as _, div, prelude::*, relative,
};

use crate::look::{s, skin};
use crate::sync::state::syncing;
use crate::text::{count, fill};
use crate::when::bytes_of;

/// Has `view` drawn again as files move.
pub fn follow<T: 'static>(cx: &mut Context<T>) {
    let mut shown = false;
    cx.observe(&syncing(cx), move |_, syncing, cx| {
        let moves = !syncing.read(cx).moving.is_empty();
        if moves || shown {
            cx.notify();
        }
        shown = moves;
    })
    .detach();
}

/// How far the file `sha` is, a bar and `12 of 340 MB`, while it moves.
pub fn of(sha: &str, cx: &App) -> Option<AnyElement> {
    let syncing = syncing(cx);
    let moving = syncing.read(cx).moving.iter();
    let file = moving.clone().find(|file| file.sha256 == sha)?;
    Some(bar(file, cx))
}

#[expect(clippy::cast_precision_loss, reason = "a bar of a few pixels")]
fn bar(file: &Moving, cx: &App) -> AnyElement {
    let look = skin(cx);
    let (done, total) = (file.done as f64, file.total.max(1) as f64);
    let said = bytes_of(file.done, file.total);
    let name = if file.sending {
        "files.sending"
    } else {
        "files.receiving"
    };
    div()
        .flex()
        .items_center()
        .gap(s(8.))
        .child(
            div()
                .id(SharedString::from(format!("moving-{}", file.sha256)))
                .test_support()
                .role(Role::ProgressIndicator)
                .aria_label(fill(name, &[("name", &file.name)]))
                .aria_min_numeric_value(0.)
                .aria_max_numeric_value(total)
                .aria_numeric_value(done)
                .flex_1()
                .min_w(s(48.))
                .h(s(4.))
                .rounded(s(2.))
                .overflow_hidden()
                .bg(look.border)
                .child(
                    div()
                        .h_full()
                        .w(relative(
                            (file.done as f32 / file.total.max(1) as f32).min(1.),
                        ))
                        .bg(look.accent),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_size(s(12.))
                .text_color(look.muted)
                .child(said),
        )
        .into_any_element()
}

/// A line for the files sent, then one for those received, each only while
/// some move.
pub fn lines(moving: &[Moving]) -> Vec<SharedString> {
    let line = |sending: bool, key: &str| {
        let files: Vec<_> = moving.iter().filter(|f| f.sending == sending).collect();
        if files.is_empty() {
            return None;
        }
        let done = files.iter().map(|file| file.done).sum();
        let total = files.iter().map(|file| file.total).sum();
        let progress = bytes_of(done, total);
        Some(count(key, files.len(), &[("progress", &progress)]))
    };
    [line(true, "sync.sending"), line(false, "sync.receiving")]
        .into_iter()
        .flatten()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_that_move_are_said_together() {
        let file = |sending: bool, done: u64, total: u64| Moving {
            sha256: format!("{sending}{done}"),
            name: "film.mp4".into(),
            sending,
            done: done * 1024 * 1024,
            total: total * 1024 * 1024,
        };
        assert!(lines(&[]).is_empty());
        let all = [
            file(true, 100, 300),
            file(true, 20, 150),
            file(false, 0, 12),
        ];
        assert_eq!(
            lines(&all),
            [
                "Sending 2 files, 120 of 450 MB",
                "Receiving 1 file, 0 of 12 MB"
            ]
        );
    }
}
