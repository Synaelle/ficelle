// SPDX-License-Identifier: AGPL-3.0-or-later

//! A note in a window of its own: the note as in the main window, without
//! the folders and the list. It goes when its note does.

use gpui_kit::{
    App, Context, Entity, FocusHandle, SharedString, TestSupportExt as _, Window, div, prelude::*,
};

use crate::app_windows;
use crate::desk::error_bar;
use crate::hub::{Stage, hub};
use crate::keys;
use crate::look::skin;
use crate::menus;
use crate::note_view::NoteView;
use crate::session::Notes;
use crate::toasts::Toasts;
use crate::ui::Seen;
use crate::workspace::{Place, Workspace, name_of};

pub struct NoteWindow {
    workspace: Entity<Workspace>,
    note: Entity<NoteView>,
    toasts: Entity<Toasts>,
    focus: FocusHandle,
    /// What the window's title says.
    titled: SharedString,
    /// Closing was refused, since the note is not saved.
    warned: bool,
}

impl NoteWindow {
    pub fn new(notes: Notes, place: Place, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let own = window.window_handle();
        let workspace = cx.new(|cx| {
            app_windows::joined(own, cx);
            Workspace::of_one(notes, place, cx)
        });
        hub(cx).update(cx, |hub, cx| hub.join(&workspace, cx));
        cx.observe_in(&workspace, window, |this, _, window, cx| {
            this.follow(window, cx);
        })
        .detach();
        let view = cx.entity().downgrade();
        app_windows::on_close(window, cx, move |_, cx| {
            view.update(cx, |this, cx| {
                this.leave(cx);
                // what could not be saved is only here: the window stays once
                // and says why
                let stays = this.workspace.read(cx).unsaved && !this.warned;
                this.warned = stays;
                !stays
            })
            .unwrap_or(true)
        });
        cx.observe_window_activation(window, |_, window, cx| {
            if !window.is_window_active() {
                menus::close(window, cx);
            }
        })
        .detach();
        cx.on_app_quit(|this, cx| {
            this.leave(cx);
            async {}
        })
        .detach();
        let note = cx.new(|cx| {
            let mut note = NoteView::new(workspace.clone(), window, cx);
            note.alone = true;
            note
        });
        let focus = cx.focus_handle();
        note.update(cx, |note, cx| note.focus_text(window, cx));
        let mut view = Self {
            toasts: cx.new(|cx| Toasts::new(workspace.clone(), cx)),
            workspace,
            note,
            focus,
            titled: SharedString::default(),
            warned: false,
        };
        view.follow(window, cx);
        view
    }

    /// The title is the note's name. With no note the window goes: it went to
    /// the trash or away, or a link led to one another window has.
    fn follow(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.read(cx).current.is_some() {
            let name = self.title(cx);
            if name != self.titled {
                window.set_window_title(&name);
                self.titled = name;
            }
        } else if *hub(cx).read(cx).stage() == Stage::Open {
            // locked notes show none, and the window stays then
            window.defer(cx, |window, _| window.remove_window());
        }
        cx.notify();
    }

    /// What the note is called now.
    pub fn title(&self, cx: &App) -> SharedString {
        let open = self.workspace.read(cx).current.as_ref();
        open.map_or_else(SharedString::default, |note| {
            name_of(&note.title, &note.first_line)
        })
    }

    /// Saves what is typed and where the note is.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        self.note.update(cx, |note, cx| note.keep_place(cx));
        self.workspace.update(cx, Workspace::flush);
    }

    pub fn place(&self, cx: &App) -> Place {
        self.workspace.read(cx).place()
    }

    /// The keys of the main window that are about the open note. Those about
    /// the list are done there.
    fn acts(element: Seen, cx: &mut Context<Self>) -> Seen {
        element
            .key_context(keys::CONTEXT)
            .on_action(cx.listener(|this, _: &keys::FindInNote, window, cx| {
                this.note.update(cx, |note, cx| note.open_find(window, cx));
            }))
            .on_action(cx.listener(|this, _: &keys::Pin, _, cx| {
                this.workspace.update(cx, Workspace::pin_open);
            }))
            .on_action(cx.listener(|this, _: &keys::Trash, _, cx| {
                this.workspace.update(cx, Workspace::trash_open);
            }))
            .on_action(cx.listener(|this, _: &keys::Back, _, cx| {
                this.workspace.update(cx, Workspace::back);
            }))
            .on_action(cx.listener(|this, _: &keys::Save, _, cx| {
                this.workspace.update(cx, Workspace::save_now);
            }))
            .on_action(|_: &keys::NewNote, _, cx| {
                app_windows::in_main(Box::new(keys::NewNote), cx);
            })
            .on_action(|_: &keys::Search, _, cx| {
                app_windows::in_main(Box::new(keys::Search), cx);
            })
            .on_action(|_: &keys::Settings, _, cx| {
                app_windows::in_main(Box::new(keys::Settings), cx);
            })
    }
}

impl Render for NoteWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = skin(cx).clone();
        let room = app_windows::room(window, cx);
        self.note.update(cx, |note, _| note.width = room);
        let base = div()
            .id("note-window")
            .test_support()
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(look.surface)
            .text_color(look.text);
        Self::acts(base, cx)
            .child(self.note.clone())
            .child(self.toasts.clone())
            .children(error_bar(&self.workspace, cx))
            .children(menus::layer(window, cx))
    }
}
