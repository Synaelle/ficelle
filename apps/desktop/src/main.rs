// SPDX-License-Identifier: AGPL-3.0-or-later

//! The desktop app for Windows and Linux. It opens on the notes, or on the
//! files given on the command line. There is one process: a later start hands
//! it what it was given.

// no console window beside the app
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![allow(
    clippy::too_many_lines,
    clippy::unused_self,
    clippy::struct_excessive_bools,
    reason = "a tree of elements reads best whole, its parts are methods of its view, and a view has many switches"
)]

mod app_windows;
mod backup_dialog;
mod backups;
mod clipboard;
mod desk;
mod dialogs;
mod encrypting;
mod errors;
mod file_list;
mod file_window;
mod files;
mod find;
mod folder_window;
mod fonts;
mod front;
#[cfg(windows)]
mod hello;
mod hub;
mod icons;
mod import_dialog;
mod keys;
mod knot;
mod links;
#[cfg(target_os = "linux")]
mod linux_desktop;
mod lock_screen;
mod look;
mod menus;
mod motion;
mod move_to;
mod note_list;
mod note_view;
mod note_window;
mod old_settings;
mod opened_files;
mod picking;
mod pin_pad;
mod portable;
mod protecting;
mod quick_note;
mod recovery_key;
mod reset;
mod session;
mod settings;
mod settings_window;
mod shelf;
mod shortcut;
mod sidebar;
mod spelling;
mod start_again;
mod sync;
mod system;
mod text;
mod toasts;
mod transfers;
mod trouble;
mod ui;
mod unlocking;
mod updates;
mod when;
mod workspace;

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::time::Duration;

use app_one_process::{Claim, Held, Start, claim};
use gpui_kit::base::async_util::unbounded;
use gpui_kit::{App, Global};

use crate::settings::prefs;

/// Whether a script that tests the app asks for something.
fn asked(name: &str) -> bool {
    cfg!(any(debug_assertions, feature = "driver")) && std::env::var_os(name).is_some()
}

/// How long a Linux desktop may take to say whether it wants less motion.
const MOTION_KNOWN: Duration = Duration::from_secs(2);

/// Whether a test runs the app: nothing shows on the screen.
fn hidden() -> bool {
    asked("HIDDEN")
}

/// What this copy of the app is known by to its next starts: one for each
/// identity, and one for each folder of notes a test gives, so that a test
/// never reaches the app of the person.
fn known_as() -> String {
    session::given_dir().map_or_else(
        || app_brand::IDENTIFIER.to_owned(),
        |dir| {
            let mut hasher = DefaultHasher::new();
            dir.hash(&mut hasher);
            format!("{}.t{:x}", app_brand::IDENTIFIER, hasher.finish())
        },
    )
}

/// The name that makes this the one process of the app.
struct OneProcess(#[expect(dead_code, reason = "held until it is dropped")] Option<Held>);

impl Global for OneProcess {}

/// Lets go of the name: the next start is a process of its own again, as
/// after an update.
pub fn let_go(cx: &mut App) {
    cx.set_global(OneProcess(None));
}

fn main() {
    #[cfg(target_os = "linux")]
    linux_desktop::integrate();
    trouble::watch();
    let own = Start::own();
    let (tell, told) = unbounded();
    let held = match claim(&known_as(), &own, move |start| {
        // the app that hears it is ending
        let _ = tell.try_send(start);
    }) {
        Claim::Second => return,
        Claim::First(held) => Some(held),
        Claim::Unknown => None,
    };
    let app = gpui_kit::application().with_assets(icons::Icons);
    app.run(move |cx| {
        cx.set_global(OneProcess(held));
        let data = session::data_dir();
        let kept = data.as_ref().map(|data| data.join("settings.json"));
        if let (Some(kept), Some(data)) = (&kept, &data) {
            old_settings::bring(kept, data, &session::cache_dir());
        }
        cx.set_app_identity(app_brand::IDENTIFIER, app_brand::DISPLAY_NAME);
        settings::init(kept, cx);
        settings::on_choice(look::follow, cx);
        if asked("LIGHT") {
            settings::change(cx, |prefs| prefs.mode = settings::Mode::Light);
        }
        text::speak(prefs(cx).language.clone().as_deref());
        look::add_fonts(cx);
        gpui_kit::init(cx);
        look::apply(cx);
        app_editor::bind_keys(cx);
        keys::bind(cx);
        fonts::follow(cx);
        hub::init(data, cx);
        backups::init(cx);
        updates::init(cx);
        app_windows::watch(cx);
        quick_note::watch(cx);
        shortcut::init(cx);
        trouble::look_back(cx);
        system::save_on_logout(cx);
        app_windows::started(&own.args, &own.folder, cx);
        cx.spawn(async move |cx| {
            cx.background_executor().timer(MOTION_KNOWN).await;
            cx.update(look::ask_motion);
        })
        .detach();
        cx.spawn(async move |cx| {
            while let Ok(start) = told.recv().await {
                cx.update(|cx| app_windows::started(&start.args, &start.folder, cx));
            }
        })
        .detach();
    });
}
