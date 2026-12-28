// SPDX-License-Identifier: AGPL-3.0-or-later

//! A new recovery key, shown once. It lets go only once the person says that
//! it is saved.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::{
    ClipboardItem, Context, EventEmitter, FontWeight, Role, TestSupportExt as _, Window, div,
    prelude::*,
};

use crate::icons::Icon;
use crate::look::{s, skin};
use crate::picking;
use crate::session::Failure;
use crate::settings_window::controls::{Outcome, muted, outcome, tick};
use crate::text::{fill, t};
use crate::ui::button;

/// Other apps read the clipboard: the key leaves it after this.
const ON_CLIPBOARD: Duration = Duration::from_secs(60);

pub struct RecoveryKey {
    code: String,
    copied: bool,
    written: bool,
    /// The person says that it is saved.
    saved: bool,
    failed: Option<Outcome>,
}

/// It is saved, and need not show any more.
pub struct Saved;

impl EventEmitter<Saved> for RecoveryKey {}

impl RecoveryKey {
    pub fn new(code: String) -> Self {
        Self {
            code,
            copied: false,
            written: false,
            saved: false,
            failed: None,
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let code = self.code.clone();
        cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
        self.copied = true;
        cx.notify();
        // whatever became of this view
        cx.spawn(async move |_, cx| {
            cx.background_executor().timer(ON_CLIPBOARD).await;
            cx.update(|cx| {
                let now = cx.read_from_clipboard().and_then(|item| item.text());
                if now.as_deref() == Some(&*code) {
                    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
                }
            });
        })
        .detach();
    }

    /// Writes it in a file with what it is, wherever the person wants.
    fn write(&mut self, cx: &mut Context<Self>) {
        self.failed = None;
        let name = fill("recovery.fileName", &[("app", app_brand::DISPLAY_NAME)]);
        let text = format!("{name}\n\n{}\n\n{}\n", self.code, t("recovery.fileNote"));
        let picked = picking::new_file(&format!("{name}.txt"), cx);
        cx.spawn(async move |this, cx| {
            let write = |path: PathBuf| std::fs::write(path, text).map_err(Failure::from);
            let written = match picked.await {
                Ok(Some(path)) => write(path),
                Ok(None) => return,
                Err(failure) => Err(failure),
            };
            let _ = this.update(cx, |this, cx| {
                match written {
                    Ok(()) => this.written = true,
                    Err(failure) => this.failed = Outcome::failed(&failure, "RECOVERY"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for RecoveryKey {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let groups: Vec<_> = self.code.split('-').collect();
        // two even lines, easier to copy by hand than wherever the room ends
        let lines = groups.chunks(4).map(|line| div().child(line.join("-")));
        let kept = |done: bool, before: &str, after: &str| {
            if done { t(after) } else { t(before) }
        };
        let copy = kept(self.copied, "recovery.copy", "recovery.copied");
        let copy = button("copy-key", copy).on_press(cx.listener(|this, _, _, cx| this.copy(cx)));
        let copy = if self.copied {
            copy.icon(Icon::Check)
        } else {
            copy
        };
        let file = kept(self.written, "recovery.saveFile", "recovery.savedFile");
        let file = button("save-key", file).on_press(cx.listener(|this, _, _, cx| this.write(cx)));
        let file = if self.written {
            file.icon(Icon::Check)
        } else {
            file
        };
        let this = cx.weak_entity();
        div()
            .id("recovery-key")
            .test_support()
            .role(Role::Group)
            .aria_label(t("recovery.title"))
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(s(12.))
            .child(
                div()
                    .text_size(s(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t("recovery.title")),
            )
            .child(muted(t("recovery.help"), cx))
            .child(
                div()
                    .id("recovery-code")
                    .test_support()
                    .aria_label(self.code.clone())
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .p(s(12.))
                    .rounded(s(8.))
                    .border_1()
                    .border_dashed()
                    .border_color(look.edge)
                    .bg(look.bg)
                    // a code font keeps 0 and 1 apart from letters
                    .font_family(look.code_font.clone())
                    .text_size(s(16.))
                    .children(lines),
            )
            .child(div().flex().flex_wrap().gap(s(8.)).child(copy).child(file))
            .children(outcome("recovery-error", self.failed.as_ref(), cx))
            .child(div().text_color(look.warning).child(t("recovery.warning")))
            .child(tick(
                "key-saved",
                t("recovery.saved"),
                self.saved,
                cx,
                move |on, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.saved = on;
                        cx.notify();
                    });
                },
            ))
            .child(
                button("key-done", t("recovery.continue"))
                    .primary()
                    .disabled(!self.saved)
                    .on_press(cx.listener(|_, _, _, cx| cx.emit(Saved))),
            )
    }
}
