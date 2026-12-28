// SPDX-License-Identifier: AGPL-3.0-or-later

//! The desktop app for Windows and Linux. For now one window with one note,
//! a Markdown file given on the command line.

mod files;
mod find;
mod look;
mod note;

use gpui_kit::{Bounds, WindowBounds, WindowOptions, prelude::*, px, size};

fn main() {
    let path = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    gpui_kit::application().run(|cx| {
        look::add_fonts(cx);
        gpui_kit::init(cx);
        look::dress_controls(std::env::var_os("LIGHT").is_some(), cx);
        app_editor::bind_keys(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(900.), px(720.)),
                cx,
            ))),
            // a test run sets it: nothing shows on the screen
            show: std::env::var_os("HIDDEN").is_none(),
            focus: std::env::var_os("HIDDEN").is_none(),
            ..WindowOptions::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| note::NoteWindow::new(path, window, cx))
        })
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });
}
