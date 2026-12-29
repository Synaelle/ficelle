// SPDX-License-Identifier: AGPL-3.0-or-later

//! The quick note: a title and some text in a small window over all others.
//! Ctrl+Enter saves it among the notes, and so do Escape and closing the
//! window, since nothing typed is thrown away. What cannot be saved because
//! the notes are locked comes back with the next one, and is saved as soon
//! as they open.

use app_core::store::NewNote;
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::{
    App, Context, Entity, FontWeight, Global, KeyDownEvent, Role, SharedString,
    TestSupportExt as _, Window, div, prelude::*,
};

use crate::app_windows::{self, framed};
use crate::errors::shown;
use crate::hub::{HubEvent, Stage, hub, watched};
use crate::look::{s, skin};
use crate::session::Failure;
use crate::text::{fill, t};
use crate::ui::{button, plain_field};

/// What was typed while the notes were locked.
#[derive(Default)]
struct Draft {
    title: String,
    body: String,
    /// A window has it.
    shown: bool,
}

impl Global for Draft {}

impl Draft {
    fn is_empty(&self) -> bool {
        self.title.trim().is_empty() && self.body.trim().is_empty()
    }
}

/// Saves what waits once the notes open.
pub fn watch(cx: &mut App) {
    cx.subscribe(&hub(cx), |hub, event, cx| {
        if *event != HubEvent::Stage || *hub.read(cx).stage() != Stage::Open {
            return;
        }
        let draft = cx.default_global::<Draft>();
        if draft.shown || draft.is_empty() {
            return;
        }
        let (title, body) = (draft.title.clone(), draft.body.clone());
        cx.defer(move |cx| {
            if keep(&title, &body, cx).is_ok() {
                cx.set_global(Draft::default());
            }
        });
    })
    .detach();
}

/// Makes the note, in no folder.
fn keep(title: &str, body: &str, cx: &mut App) -> Result<(), Failure> {
    let new = NewNote {
        title: title.trim().to_owned(),
        body: body.trim().to_owned(),
        ..NewNote::default()
    };
    let notes = hub(cx).read(cx).notes();
    let notes = notes.ok_or_else(|| Failure::new("locked", "the notes are not open"))?;
    notes.with(|s| s.store.create_note(&new))?;
    // the windows' lists show it
    cx.defer(|cx| hub(cx).update(cx, crate::hub::Hub::changed));
    Ok(())
}

pub struct QuickNote {
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    problem: Option<SharedString>,
}

impl QuickNote {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // the app may have only a file open until now
        if hub(cx).read(cx).idle() {
            app_windows::reads_notes(window, cx);
            hub(cx).update(cx, crate::hub::Hub::start);
        }
        let draft = cx.default_global::<Draft>();
        draft.shown = true;
        let (title, body) = (draft.title.clone(), draft.body.clone());
        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t("quick.titlePlaceholder"))
                .default_value(title)
        });
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t("quick.bodyPlaceholder"))
                .default_value(body)
        });
        cx.subscribe(&title, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        cx.subscribe(&body, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        cx.subscribe(&hub(cx), |this, _, _: &HubEvent, cx| this.look(cx))
            .detach();
        // the text takes the keys each time the shortcut brings it back
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.body.update(cx, |body, cx| body.focus(window, cx));
            }
        })
        .detach();
        let view = cx.entity().downgrade();
        app_windows::on_close(window, cx, move |_, cx| {
            view.update(cx, Self::closes).unwrap_or(true)
        });
        cx.on_app_quit(|this, cx| {
            let _ = this.closes(cx);
            async {}
        })
        .detach();
        cx.on_release(|_, cx| cx.default_global::<Draft>().shown = false)
            .detach();
        body.update(cx, |body, cx| body.focus(window, cx));
        let mut view = Self {
            title,
            body,
            problem: None,
        };
        view.look(cx);
        view
    }

    /// Says why nothing can be saved, before anything is typed.
    fn look(&mut self, cx: &mut Context<Self>) {
        self.problem = match hub(cx).read(cx).stage() {
            Stage::Open => None,
            Stage::Problem(failure) => Some(shown(failure, "QUICK").said()),
            Stage::Locked | Stage::NeedsPassword => Some(Self::locked()),
        };
        cx.notify();
    }

    fn locked() -> SharedString {
        fill("quick.locked", &[("app", app_brand::DISPLAY_NAME)])
    }

    fn typed(&self, cx: &App) -> (String, String) {
        let title = self.title.read(cx).value().to_string();
        (title, self.body.read(cx).value().to_string())
    }

    fn empty(&self, cx: &App) -> bool {
        let (title, body) = self.typed(cx);
        title.trim().is_empty() && body.trim().is_empty()
    }

    /// Whether the window may close: what was typed is saved, or waits for
    /// the notes to open.
    fn closes(&mut self, cx: &mut Context<Self>) -> bool {
        let (title, body) = self.typed(cx);
        let mut draft = Draft {
            title,
            body,
            shown: true,
        };
        if !draft.is_empty() {
            match keep(&draft.title, &draft.body, cx) {
                Ok(()) => draft = Draft::default(),
                Err(err) if err.kind == "locked" => self.problem = Some(Self::locked()),
                Err(err) => {
                    self.problem = Some(shown(&err, "QUICK").said());
                    cx.notify();
                    return false;
                }
            }
        }
        cx.set_global(draft);
        true
    }

    /// Ctrl+Enter and the button: the window goes once the note is saved.
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.empty(cx) {
            return;
        }
        if *hub(cx).read(cx).stage() == Stage::Open {
            window.defer(cx, |window, cx| {
                app_windows::close(window, cx);
            });
        } else {
            self.look(cx);
        }
    }
}

impl Render for QuickNote {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let keys = format!("{}+{}", t("keys.ctrl"), t("keys.enter"));
        let saves = button("save-quick", t("quick.save"))
            .primary()
            .disabled(self.empty(cx));
        let content = div()
            .id("quick-note")
            .test_support()
            .role(Role::Group)
            .aria_label(t("quick.title"))
            .size_full()
            .flex()
            .flex_col()
            .gap(s(8.))
            .p(s(12.))
            .text_size(s(14.))
            .child(watched())
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "escape" {
                    window.defer(cx, |window, cx| {
                        app_windows::close(window, cx);
                    });
                    cx.stop_propagation();
                } else if key.key == "enter" && key.modifiers.control {
                    this.save(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex_none()
                    .text_size(s(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(plain_field(&self.title, t("note.title")).text_size(s(18.))),
            )
            .child(
                // less the room the text keeps at its sides, to begin under the
                // title
                div().flex_1().min_h_0().mx(gpui_kit::px(-10.)).child(
                    Textarea::new(&self.body)
                        .appearance(false)
                        .bordered(false)
                        .aria_label(t("quick.title"))
                        .h(gpui_kit::relative(1.))
                        .font_family(look.note.font.clone())
                        .text_size(s(16.))
                        .px(gpui_kit::px(0.)),
                ),
            )
            .children(self.problem.clone().map(|problem| {
                div()
                    .id("quick-problem")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(problem.clone())
                    .text_color(look.warning)
                    .child(problem)
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .gap(s(8.))
                    .child(
                        div()
                            .text_size(s(12.))
                            .text_color(look.muted)
                            .child(fill("quick.hint", &[("keys", &keys)])),
                    )
                    .child(
                        saves.on_press(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            );
        framed(t("quick.title"), content, window, cx)
    }
}
