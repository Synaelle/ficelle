// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the app asks of the system about its windows and its own end, and
//! GPUI does not: a window over all others, and saving before a logout.

use gpui_kit::{AnyWindowHandle, App, SharedString};

/// Keeps a window over those of other apps, and puts it in front. Under
/// Wayland no app can ask for that.
pub fn over_all(window: AnyWindowHandle, title: SharedString, cx: &mut App) {
    // once it is there for the system too
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, _| platform::over_all(window, &title));
    });
}

#[cfg(windows)]
mod platform {
    use gpui_kit::Window;
    use winsafe::{AttachThreadInput, HWND, HwndPlace, POINT, SIZE, co};

    /// Windows keeps the foreground for the app the person is in: a window
    /// opened from a shortcut pressed elsewhere would show without the keys.
    /// Sharing that app's input for a moment lets this one take it over.
    pub fn over_all(_: &Window, title: &str) {
        // ours, by its title and this process, without its raw handle
        let Ok(Some(ours)) = HWND::FindWindow(None, Some(title)) else {
            return;
        };
        let (our_thread, our_process) = ours.GetWindowThreadProcessId();
        if our_process != std::process::id() {
            return;
        }
        let still = co::SWP::NOMOVE | co::SWP::NOSIZE | co::SWP::NOACTIVATE;
        let top = HwndPlace::Place(co::HWND_PLACE::TOPMOST);
        let _ = ours.SetWindowPos(top, POINT::default(), SIZE::default(), still);
        if crate::hidden() {
            return;
        }
        let Some(front) = HWND::GetForegroundWindow() else {
            let _ = ours.SetForegroundWindow();
            return;
        };
        let (front_thread, _) = front.GetWindowThreadProcessId();
        let shared =
            front_thread != our_thread && AttachThreadInput(front_thread, our_thread, true).is_ok();
        let _ = ours.BringWindowToTop();
        let _ = ours.SetForegroundWindow();
        if shared {
            let _ = AttachThreadInput(front_thread, our_thread, false);
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use gpui_kit::Window;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};

    /// X11: the window manager is asked to keep it over the others.
    pub fn over_all(window: &Window, _: &str) {
        let id = match HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()) {
            Ok(RawWindowHandle::Xcb(own)) => own.window.get(),
            Ok(RawWindowHandle::Xlib(own)) => u32::try_from(own.window).unwrap_or_default(),
            _ => return,
        };
        if let Err(err) = ask(id) {
            log::warn!("the quick note does not stay over the other windows: {err}");
        }
    }

    fn ask(window: u32) -> Result<(), Box<dyn std::error::Error>> {
        /// Adds a state, as `_NET_WM_STATE` has it.
        const ADD: u32 = 1;
        /// The one who asks is an app.
        const FROM_APP: u32 = 1;
        let (server, screen) = x11rb::connect(None)?;
        let root = server.setup().roots[screen].root;
        let state = server.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
        let above = server.intern_atom(false, b"_NET_WM_STATE_ABOVE")?;
        let above = above.reply()?.atom;
        let data = [ADD, above, 0, FROM_APP, 0];
        let event = ClientMessageEvent::new(32, window, state, data);
        let to = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        server.send_event(false, root, to, event)?.check()?;
        Ok(())
    }
}

/// A logout or a shutdown ends the app with SIGTERM: what was typed last is
/// saved first, as when it is quit. Windows says so to its windows, and GPUI
/// hears it.
#[cfg(target_os = "linux")]
pub fn save_on_logout(cx: &App) {
    use async_signal::{Signal, Signals};
    use futures_util::StreamExt as _;

    let mut signals = match Signals::new([Signal::Term]) {
        Ok(signals) => signals,
        Err(err) => return log::warn!("a logout will not be heard: {err}"),
    };
    cx.spawn(async move |cx| {
        if signals.next().await.is_some() {
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

#[cfg(not(target_os = "linux"))]
pub fn save_on_logout(_: &App) {}
