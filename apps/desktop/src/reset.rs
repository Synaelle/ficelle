// SPDX-License-Identifier: AGPL-3.0-or-later

//! Starting over: everything on this device is deleted, and the app is as on
//! its first day. The button waits a few seconds before it can be pressed, so
//! that the choice is read and not clicked through.

use std::time::Duration;

use app_core::commands::vault::forget_kept;
use app_core::vault::Vault;
use gpui_kit::component::WindowExt;
use gpui_kit::{App, AppContext, AsyncApp, Context, FontWeight, Task, Window, div, prelude::*};

use crate::backup_dialog::working;
use crate::backups::{self, backups};
use crate::dialogs::{self, buttons};
use crate::hub::{Hub, hub};
use crate::icons::Icon;
use crate::look::s;
use crate::session::{Failure, Notes};
use crate::settings::{self, Prefs};
use crate::settings_window::controls::muted;
use crate::text::{fill, t};
use crate::ui::button;
use crate::unlocking::{is_trial, keys};
use crate::updates;
use crate::workspace::clean_opened;

const WIDTH: f32 = 440.;

/// How often a backup under way is looked at: it ends first.
const TICK: Duration = Duration::from_millis(100);

struct Reset {
    /// Seconds before the button can be pressed.
    left: u32,
    busy: bool,
    _counting: Task<()>,
}

/// Asks whether to delete everything.
pub fn ask(window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| Reset {
        left: if is_trial() { 2 } else { 10 },
        busy: false,
        _counting: cx.spawn(async move |this, cx| {
            let mut left = 1;
            while left > 0 {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let counted = this.update(cx, |this: &mut Reset, cx| {
                    this.left = this.left.saturating_sub(1);
                    cx.notify();
                    this.left
                });
                left = counted.unwrap_or(0);
            }
        }),
    });
    let title = t("reset.title");
    dialogs::show(title, WIDTH, &view, |view| view.busy, window, cx);
}

impl Reset {
    fn reset(&mut self, cx: &mut Context<Self>) {
        let Some(notes) = hub(cx).read(cx).notes() else {
            return;
        };
        self.busy = true;
        cx.notify();
        // goes on by itself: the question closes with all that is shown
        cx.spawn(async move |_, cx| everything(notes, cx).await)
            .detach();
    }
}

/// Deletes the notes, the keys kept for them and every choice, then starts
/// as the first time. What fails is said once the window shows what is there.
async fn everything(notes: Notes, cx: &mut AsyncApp) {
    // it reads the files that go
    while cx.update(|cx| backups(cx).read(cx).running) {
        cx.background_executor().timer(TICK).await;
    }
    // a window closed now would leave half of them, which open no more
    let hold = cx.update(|cx| hub(cx).read(cx).hold());
    let gone = cx
        .background_executor()
        .spawn(async move { delete(&notes) })
        .await;
    drop(hold);
    cx.update(|cx| {
        if gone.is_ok() {
            settings::change(cx, |prefs| *prefs = Prefs::default());
            updates::follow_build(cx);
            clean_opened();
        }
        hub(cx).update(cx, Hub::start_over);
    });
    // the notes can be gone with a key still kept
    if let Err(failure) = gone.flatten() {
        let toast = backups::toast_of("reset.title", &failure, "RESET");
        cx.update(|cx| hub(cx).update(cx, |hub, cx| hub.say(toast, cx)));
    }
}

/// Closes the notes and deletes them. What comes of forgetting their keys is
/// apart: the notes go even when the key store refuses.
fn delete(notes: &Notes) -> Result<Result<(), Failure>, Failure> {
    let _alone = notes.alone();
    let session = notes.close();
    let kept = session.map_or(Ok(()), |session| {
        forget_kept(&session.vault, &keys()).map_err(Failure::from)
    });
    Vault::destroy(notes.dir())?;
    Ok(kept)
}

impl Render for Reset {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = if self.left > 0 {
            fill("reset.wait", &[("count", &self.left.to_string())])
        } else {
            t("reset.confirm")
        };
        div()
            .flex()
            .flex_col()
            .gap(s(12.))
            .child(t("reset.body"))
            .child(muted(t("reset.server"), cx))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t("reset.final")),
            )
            .children(self.busy.then(working))
            .child(buttons(vec![
                button("reset", name)
                    .icon(Icon::Trash)
                    .disabled(self.left > 0 || self.busy)
                    .on_press(cx.listener(|this, _, _, cx| this.reset(cx)))
                    .into_any_element(),
                button("cancel", t("common.cancel"))
                    .disabled(self.busy)
                    .on_press(|_, window, cx| window.close_dialog(cx))
                    .into_any_element(),
            ]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Start, open};

    #[test]
    fn deleted_notes_start_anew() {
        let dir = tempfile::tempdir().unwrap();
        let notes = open(dir.path()).unwrap();
        let new = app_core::store::NewNote {
            title: "Weekly plan".into(),
            ..Default::default()
        };
        let id = notes.with(|s| s.store.create_note(&new)).unwrap().id;
        delete(&notes).unwrap().unwrap();
        assert!(!notes.is_open() && !Vault::exists(notes.dir()));
        let first = Start::Open {
            first: true,
            undone: false,
        };
        assert_eq!(notes.start().unwrap(), first);
        assert!(notes.with(|s| s.store.note(id)).is_err());
    }
}
