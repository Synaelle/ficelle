// SPDX-License-Identifier: AGPL-3.0-or-later

//! The shortcut that opens the quick note from any app. Windows and X11 hold
//! it for the app; under Wayland the desktop does, through its portal, and
//! may ask the person first. Off unless it was turned on.

use gpui_kit::base::async_util::{Sender, unbounded};
use gpui_kit::{App, Global, Task};

use crate::{app_windows, keys};

/// What holds the shortcut.
struct Shortcut {
    /// Told each time it is pressed.
    pressed: Sender<()>,
    keys: Option<platform::Keys>,
    /// The desktop is being asked. Other keys chosen meanwhile end that.
    asking: Task<()>,
}

impl Global for Shortcut {}

/// Holds the shortcut that was chosen, as the app starts.
pub fn init(cx: &mut App) {
    let (pressed, heard) = unbounded();
    cx.set_global(Shortcut {
        pressed,
        keys: None,
        asking: Task::ready(()),
    });
    cx.spawn(async move |cx| {
        while heard.recv().await.is_ok() {
            cx.update(app_windows::quick_window);
        }
    })
    .detach();
    keys::hold_quick_note(hold, cx);
}

/// Asks the system for `keys`, or gives them back with `None`. False when
/// another app has them. A desktop that has to be asked answers later.
fn hold(keys: Option<&str>, cx: &mut App) -> bool {
    let shortcut = cx.global_mut::<Shortcut>();
    // the system gives keys to one at a time
    shortcut.keys = None;
    shortcut.asking = Task::ready(());
    let Some(keys) = keys else {
        return true;
    };
    let pressed = shortcut.pressed.clone();
    match platform::hold(keys, pressed) {
        platform::Answer::Held(held) => shortcut.keys = Some(held),
        platform::Answer::Taken(why) => {
            log::warn!("the quick note's shortcut is not held: {why}");
            return false;
        }
        #[cfg(target_os = "linux")]
        platform::Answer::Later(answer) => {
            let asking = cx.spawn(async move |cx| match answer.await {
                Ok(held) => cx.update(|cx| cx.global_mut::<Shortcut>().keys = Some(held)),
                Err(why) => {
                    log::warn!("the desktop refused the quick note's shortcut: {why}");
                    cx.update(keys::quick_note_refused);
                }
            });
            cx.global_mut::<Shortcut>().asking = asking;
        }
    }
    true
}

/// The system's own way, on Windows and X11.
mod system {
    use global_hotkey::hotkey::HotKey;
    use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
    use gpui_kit::base::async_util::Sender;

    pub struct Keys {
        manager: GlobalHotKeyManager,
        keys: HotKey,
    }

    impl Drop for Keys {
        fn drop(&mut self) {
            if let Err(err) = self.manager.unregister(self.keys) {
                log::warn!("the quick note's shortcut is still held: {err}");
            }
        }
    }

    pub fn hold(
        keys: &str,
        pressed: Sender<()>,
    ) -> Result<Keys, Box<dyn std::error::Error + Send + Sync>> {
        let keys: HotKey = keys.replace("Mod", "Ctrl").parse()?;
        let manager = GlobalHotKeyManager::new()?;
        manager.register(keys)?;
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state() == HotKeyState::Pressed {
                let _ = pressed.try_send(());
            }
        }));
        Ok(Keys { manager, keys })
    }
}

#[cfg(windows)]
mod platform {
    use gpui_kit::base::async_util::Sender;

    pub use super::system::Keys;

    pub enum Answer {
        Held(Keys),
        Taken(String),
    }

    pub fn hold(keys: &str, pressed: Sender<()>) -> Answer {
        match super::system::hold(keys, pressed) {
            Ok(held) => Answer::Held(held),
            Err(why) => Answer::Taken(why.to_string()),
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::pin::Pin;

    use ashpd::AppID;
    use ashpd::desktop::global_shortcuts::{BindShortcutsOptions, GlobalShortcuts, NewShortcut};
    use ashpd::desktop::{CreateSessionOptions, Session};
    use futures_util::StreamExt as _;
    use gpui_kit::base::async_util::Sender;

    use super::system;
    use crate::text::t;

    #[expect(dead_code, reason = "held until it is dropped")]
    pub enum Keys {
        System(system::Keys),
        Desktop(Desktop),
    }

    type Later = Pin<Box<dyn Future<Output = ashpd::Result<Keys>>>>;

    pub enum Answer {
        Held(Keys),
        Taken(String),
        Later(Later),
    }

    /// The desktop's session, which has the shortcut as long as it is open.
    pub struct Desktop(Option<Session<GlobalShortcuts>>);

    impl Drop for Desktop {
        fn drop(&mut self) {
            if let Some(session) = self.0.take() {
                std::thread::spawn(move || {
                    let _ = async_io::block_on(session.close());
                });
            }
        }
    }

    pub fn hold(keys: &str, pressed: Sender<()>) -> Answer {
        if gpui_kit::guess_compositor() == "Wayland" {
            let keys = written(keys);
            return Answer::Later(Box::pin(ask(keys, pressed)));
        }
        match system::hold(keys, pressed) {
            Ok(held) => Answer::Held(Keys::System(held)),
            Err(why) => Answer::Taken(why.to_string()),
        }
    }

    /// `Mod+Alt+N` as the desktops write it, `CTRL+ALT+n`.
    fn written(keys: &str) -> String {
        let named = keys.split('+').map(|key| match key {
            "Mod" => "CTRL".to_owned(),
            "Alt" | "Shift" => key.to_uppercase(),
            key if key.len() == 1 => key.to_lowercase(),
            key => key.to_owned(),
        });
        named.collect::<Vec<_>>().join("+")
    }

    async fn ask(keys: String, pressed: Sender<()>) -> ashpd::Result<Keys> {
        // the desktop says which app asks. One that knows it already, or is
        // too old for that, goes on without
        if let Ok(id) = app_brand::IDENTIFIER.parse::<AppID>() {
            let _ = ashpd::register_host_app(id).await;
        }
        let shortcuts = GlobalShortcuts::new().await?;
        let session = shortcuts
            .create_session(CreateSessionOptions::default())
            .await?;
        let mut heard = Box::pin(shortcuts.receive_activated().await?);
        let own = NewShortcut::new("quick-note", t("settings.quickNote").as_str())
            .preferred_trigger(keys.as_str());
        let options = BindShortcutsOptions::default();
        let bound = shortcuts
            .bind_shortcuts(&session, &[own], None, options)
            .await?
            .response()?;
        if bound.shortcuts().is_empty() {
            return Err(ashpd::Error::NoResponse);
        }
        std::thread::spawn(move || {
            async_io::block_on(async move {
                // ends with the session
                while heard.next().await.is_some() {
                    if pressed.send(()).await.is_err() {
                        break;
                    }
                }
            });
        });
        Ok(Keys::Desktop(Desktop(Some(session))))
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn a_shortcut_is_written_as_the_desktops_read_it() {
            assert_eq!(super::written("Mod+Alt+N"), "CTRL+ALT+n");
            assert_eq!(super::written("Alt+Shift+F5"), "ALT+SHIFT+F5");
        }
    }
}
