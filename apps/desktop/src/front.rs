// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the main window and that of a single note open on: the notes, the
//! lock screen, or why the notes cannot be opened.

use app_core::id::NoteId;
use gpui_kit::component::WindowExt;
use gpui_kit::{
    AnyView, Context, Entity, FontWeight, Render, Role, Task, TestSupportExt as _, Window, div,
    prelude::*,
};

use crate::app_windows::{framed, versioned};
use crate::desk::Desk;
use crate::encrypting::{Done, Encrypting};
use crate::errors::shown;
use crate::hub::{Hub, HubEvent, Stage, hub, watched};
use crate::icons::{Icon, icon};
use crate::lock_screen::LockScreen;
use crate::look::{self, s, skin};
use crate::menus;
use crate::motion;
use crate::note_window::NoteWindow;
use crate::session::Failure;
use crate::settings_window::controls::error_code;
use crate::text::{fill, t};
use crate::trouble;
use crate::ui::button;
use crate::updates::{Updates, updates};
use crate::when;
use crate::workspace::Place;

enum Shown {
    Desk(Entity<Desk>),
    /// One note alone.
    Note(Entity<NoteWindow>),
    Problem(Failure),
    Locked(Entity<LockScreen>),
    /// Notes from an old version get a password first.
    Setup(Entity<Encrypting>),
}

/// What stops the app before any key is asked for. Each says what to do.
const PROBLEMS: [&str; 5] = [
    "openElsewhere",
    "readOnly",
    "vaultDamaged",
    "vaultMissing",
    "notesMissing",
];

pub struct Front {
    /// This is the window of one note.
    alone: bool,
    shown: Shown,
    /// Where the window was when the notes were locked.
    place: Option<Place>,
    /// What it showed until they were, which fades.
    leaving: Option<(usize, AnyView)>,
    /// The notes lock with no such thing.
    at_once: bool,
    fading: Task<()>,
}

impl Front {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::made(false, None, window, cx)
    }

    /// The window of `note` alone.
    pub fn of_note(note: NoteId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let place = Place {
            scope: None,
            note: Some(note),
        };
        Self::made(true, Some(place), window, cx)
    }

    fn made(
        alone: bool,
        place: Option<Place>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hub = hub(cx);
        cx.subscribe_in(&hub, window, |this, _, event, window, cx| {
            if *event == HubEvent::Stage {
                this.follow(window, cx);
            }
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                // the time may have run out while the computer slept: nothing
                // of the notes is seen then
                this.at_once = crate::hub::hub(cx).update(cx, Hub::lock_when_due);
                // and the clock of the system may be another
                when::ask_system(cx);
                updates(cx).update(cx, Updates::back);
                crate::sync::state::came_back(cx);
                // and so may what it says of motion
                look::ask_motion(cx);
            }
        })
        .detach();
        // the desk has more to ask, and takes its place
        window.on_window_should_close(cx, |_, cx| !crate::hub::hub(cx).read(cx).held());
        let mut front = Self {
            alone,
            shown: Shown::Problem(Failure::new("locked", "")),
            place,
            leaving: None,
            at_once: false,
            fading: Task::ready(()),
        };
        front.follow(window, cx);
        front
    }

    /// Shows the notes, or why they do not show.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hub = hub(cx);
        let (stage, notes) = (hub.read(cx).stage().clone(), hub.read(cx).notes());
        let place = match &self.shown {
            Shown::Desk(desk) => Some(desk.read(cx).place(cx)),
            Shown::Note(note) => Some(note.read(cx).place(cx)),
            _ => None,
        };
        if place.is_some() {
            if stage == Stage::Open {
                return;
            }
            self.place = place;
            // nothing of the notes stays over the lock screen
            menus::close(window, cx);
            window.close_all_dialogs(cx);
            self.fade(cx);
        }
        self.shown = match (stage, notes) {
            (Stage::Open, Some(notes)) => match self.place.take() {
                Some(place) if self.alone => {
                    Shown::Note(cx.new(|cx| NoteWindow::new(notes, place, window, cx)))
                }
                place => Shown::Desk(cx.new(|cx| Desk::new(notes, place, window, cx))),
            },
            (Stage::Problem(failure), _) if PROBLEMS.contains(&failure.kind) => {
                Shown::Problem(failure)
            }
            (Stage::Problem(failure), None) => Shown::Problem(failure),
            (Stage::Problem(failure), _) => {
                Shown::Locked(cx.new(|cx| LockScreen::new(Some(failure), window, cx)))
            }
            (Stage::NeedsPassword, _) => {
                let setup = cx.new(|cx| Encrypting::first_password(window, cx));
                let own = hub.clone();
                cx.subscribe(&setup, move |_, _, _: &Done, cx| {
                    own.update(cx, Hub::opened);
                })
                .detach();
                Shown::Setup(setup)
            }
            _ => Shown::Locked(cx.new(|cx| LockScreen::new(None, window, cx))),
        };
        cx.notify();
    }

    /// The notes locked: what the window showed fades over what it shows now.
    fn fade(&mut self, cx: &mut Context<Self>) {
        let was = match &self.shown {
            Shown::Desk(desk) => AnyView::from(desk.clone()),
            Shown::Note(note) => AnyView::from(note.clone()),
            _ => return,
        };
        if std::mem::take(&mut self.at_once) || !skin(cx).lively {
            return;
        }
        self.leaving = Some((motion::turn(), was));
        self.fading = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(motion::LOCKS).await;
            let _ = this.update(cx, |this, cx| {
                this.leaving = None;
                cx.notify();
            });
        });
    }

    /// Opens a note here: at once, or as soon as the notes are open.
    pub fn open_note(&mut self, id: NoteId, cx: &mut Context<Self>) {
        if let Shown::Desk(desk) = &self.shown {
            return desk.update(cx, |desk, cx| desk.open_note(id, cx));
        }
        self.place = Some(Place {
            scope: self.place.and_then(|place| place.scope),
            note: Some(id),
        });
    }

    fn problem(failure: &Failure, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = skin(cx).clone();
        let app = [("app", app_brand::DISPLAY_NAME)];
        let error = shown(failure, "START");
        // the damages that have a way out say it, and name the folder
        let said = match failure.kind {
            "openElsewhere" => fill("unlock.elsewhereHelp", &app),
            "readOnly" => fill("unlock.readOnlyHelp", &app),
            "vaultDamaged" => t("unlock.damagedHelp"),
            "vaultMissing" => t("unlock.vaultMissingHelp"),
            "notesMissing" => t("unlock.notesMissingHelp"),
            _ => error.reason.clone(),
        };
        let elsewhere = failure.kind == "openElsewhere";
        let title = if elsewhere {
            fill("unlock.elsewhereTitle", &app)
        } else {
            t("unlock.failedTitle")
        };
        let name = format!("{title}. {said}");
        let named = ["readOnly", "vaultDamaged", "vaultMissing", "notesMissing"];
        let folder = named
            .contains(&failure.kind)
            .then(|| failure.detail.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(look.bg)
            .text_color(look.text)
            .font_family(look.font.clone())
            .text_size(s(14.))
            .child(
                div()
                    .id("problem")
                    .test_support()
                    .role(Role::Alert)
                    .aria_label(name)
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(s(16.))
                    .max_w(s(480.))
                    .px(s(24.))
                    .child(
                        div()
                            .text_color(look.warning)
                            .child(icon(Icon::Warning, s(24.))),
                    )
                    .child(
                        div()
                            .text_size(s(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(said)
                    .children(folder.map(|folder| {
                        div()
                            .font_family(look.code_font.clone())
                            .text_size(s(13.))
                            .text_color(look.muted)
                            .child(folder)
                    }))
                    .children(
                        (!elsewhere)
                            .then(|| error_code("problem-code", &error, cx))
                            .flatten(),
                    )
                    .child(
                        button("again", t("unlock.retry"))
                            .primary()
                            .on_press(|_, _, cx| hub(cx).update(cx, Hub::start)),
                    ),
            )
    }
}

impl Render for Front {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = match &self.shown {
            Shown::Desk(desk) => desk.clone().into_any_element(),
            Shown::Note(note) => note.clone().into_any_element(),
            Shown::Problem(failure) => Self::problem(&failure.clone(), cx).into_any_element(),
            Shown::Locked(screen) => screen.clone().into_any_element(),
            Shown::Setup(setup) => setup.clone().into_any_element(),
        };
        let title = match &self.shown {
            Shown::Note(note) => note.read(cx).title(cx),
            _ => versioned(app_brand::DISPLAY_NAME),
        };
        let leaving = self.leaving.clone().map(|(turn, was)| {
            let over = div()
                .absolute()
                .inset_0()
                .child(was)
                // nothing in it can be pressed any more
                .child(div().absolute().inset_0().occlude());
            motion::locks(over, ("locks", turn))
        });
        // the notes have it among their messages
        let trouble = (!matches!(self.shown, Shown::Desk(_) | Shown::Note(_)))
            .then(|| trouble::notice(cx))
            .flatten()
            .map(|notice| {
                let corner = div().absolute().right(s(16.)).bottom(s(16.));
                corner.w(s(340.)).text_size(s(14.)).child(notice)
            });
        div()
            .id("front")
            .size_full()
            // whoever is here keeps the notes open
            .child(watched())
            .child(framed(
                title,
                div()
                    .relative()
                    .size_full()
                    .child(shown)
                    .children(trouble)
                    .children(leaving),
                window,
                cx,
            ))
    }
}
