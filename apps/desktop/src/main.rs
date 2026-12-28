// SPDX-License-Identifier: AGPL-3.0-or-later

//! The desktop app for Windows and Linux. It opens on the notes, or on a
//! Markdown file given on the command line.

// no console window beside the app
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![allow(
    clippy::too_many_lines,
    clippy::unused_self,
    clippy::struct_excessive_bools,
    reason = "a tree of elements reads best whole, its parts are methods of its view, and a view has many switches"
)]

mod backup_dialog;
mod backups;
mod clipboard;
mod desk;
mod dialogs;
mod encrypting;
mod errors;
mod file_list;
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
mod note;
mod note_list;
mod note_view;
mod old_settings;
mod picking;
mod pin_pad;
mod portable;
mod protecting;
mod recovery_key;
mod reset;
mod session;
mod settings;
mod settings_window;
mod shelf;
mod sidebar;
mod spelling;
mod start_again;
mod sync;
mod text;
mod toasts;
mod transfers;
mod ui;
mod unlocking;
mod updates;
mod when;
mod workspace;

use std::path::PathBuf;

use gpui_kit::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};

use crate::settings::prefs;

/// Whether a script that tests the app asks for something.
fn asked(name: &str) -> bool {
    cfg!(any(debug_assertions, feature = "driver")) && std::env::var_os(name).is_some()
}

/// Whether nothing shows on the screen, for a test.
fn hidden() -> bool {
    asked("HIDDEN")
}

fn options(width: f32, height: f32, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(width), px(height)),
            cx,
        ))),
        window_min_size: Some(size(px(400.), px(480.))),
        titlebar: Some(TitlebarOptions {
            title: Some(app_brand::DISPLAY_NAME.into()),
            ..TitlebarOptions::default()
        }),
        app_id: Some(app_brand::IDENTIFIER.to_owned()),
        show: !hidden(),
        focus: !hidden(),
        ..WindowOptions::default()
    }
}

fn main() {
    let file = std::env::args_os().nth(1).map(PathBuf::from);
    #[cfg(target_os = "linux")]
    linux_desktop::integrate();
    let app = gpui_kit::application().with_assets(icons::Icons);
    app.run(|cx| {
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
        let opened = match file {
            Some(file) => {
                let options = options(900., 720., cx);
                gpui_kit::open_window(options, cx, |window, cx| {
                    cx.new(|cx| note::NoteWindow::new(file, window, cx))
                })
                .detach_and_log_err(cx);
                return quit_when_alone(cx);
            }
            None => data,
        };
        hub::init(opened, cx);
        backups::init(cx);
        updates::init(cx);
        hub::hub(cx).update(cx, hub::Hub::start);
        workspace::clean_opened();
        let options = options(1100., 720., cx);
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| front::Front::new(window, cx))
        })
        .detach_and_log_err(cx);
        quit_when_alone(cx);
    });
}

/// The app ends with its last window.
fn quit_when_alone(cx: &mut App) {
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
}
