// SPDX-License-Identifier: AGPL-3.0-or-later

//! The windows of the app: the main one, a note in one of its own, a file,
//! and the quick note. A note is open in one place and a file in one window,
//! which comes forward when it is asked for again.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use app_core::id::NoteId;
use gpui_kit::component::TitleBar;
use gpui_kit::{
    Action, AnyElement, AnyWindowHandle, App, Bounds, Context, Decorations, EntityId, Global,
    IntoElement, Pixels, Render, SharedString, TitlebarOptions, WeakEntity, Window, WindowBounds,
    WindowId, WindowOptions, div, point, prelude::*, px, size,
};

use crate::file_window::FileWindow;
use crate::front::Front;
use crate::hub::{Stage, hub};
use crate::look::{s, skin};
use crate::opened_files::files_in;
use crate::quick_note::QuickNote;
use crate::session::Failure;
use crate::text::t;
use crate::workspace::{self, Workspace};
use crate::{hidden, system, trouble};

type Closes = Rc<dyn Fn(&mut Window, &mut App) -> bool>;
type Then = Box<dyn FnOnce(&mut Window, &mut App)>;

#[derive(Default)]
struct Open {
    main: Option<AnyWindowHandle>,
    front: Option<WeakEntity<Front>>,
    /// The main window is being made, and what is done once it is there.
    main_waits: Option<Vec<Then>>,
    quick: Option<AnyWindowHandle>,
    /// The windows of a single note.
    notes: Vec<AnyWindowHandle>,
    files: Vec<(PathBuf, AnyWindowHandle)>,
    /// The windows that are being made: a second one is not.
    making: HashSet<What>,
    /// The files whose window opened locked notes, to import it. With no
    /// other window on the notes they stay open as long as it does.
    reading: Vec<WindowId>,
    /// The windows on the notes, and the note each shows, by its workspace.
    shown: HashMap<EntityId, (AnyWindowHandle, Option<NoteId>)>,
    /// What each window does before it closes, and whether it may.
    closes: HashMap<WindowId, Closes>,
    /// How many windows were made, so that they do not cover each other.
    made: u8,
}

impl Global for Open {}

/// What a window that is being made is for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum What {
    Main,
    Quick,
    Note(NoteId),
    File(PathBuf),
}

/// A name with the version after it: a picture of the window says which
/// version it was.
pub fn versioned(name: &str) -> SharedString {
    format!("{name} {}", app_brand::VERSION).into()
}

/// A window of the app, in the middle of the screen.
pub fn options(title: SharedString, width: f32, height: f32, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(width), px(height)),
            cx,
        ))),
        window_min_size: Some(size(px(400.), px(480.))),
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            ..TitlebarOptions::default()
        }),
        app_id: Some(app_brand::IDENTIFIER.to_owned()),
        show: !hidden(),
        focus: !hidden(),
        ..WindowOptions::default()
    }
}

/// The same a little further down than the last one.
fn beside(title: SharedString, cx: &mut App) -> WindowOptions {
    let open = cx.default_global::<Open>();
    open.made = (open.made + 1) % 6;
    let down = px(f32::from(open.made) * 24.);
    let mut options = options(title, 860., 720., cx);
    if let Some(WindowBounds::Windowed(bounds)) = &mut options.window_bounds {
        bounds.origin += point(down, down);
    }
    options
}

/// Shows a window in front of the others, from the taskbar too.
pub fn bring(window: AnyWindowHandle, cx: &mut App) {
    // it may be the one that asks
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, _| {
            if !hidden() {
                window.activate_window();
            }
        });
    });
}

/// Opens a window, and does `then` once it is there. Nothing when it is being
/// opened already.
fn make<V: Render>(
    what: What,
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> gpui_kit::Entity<V> + 'static,
    then: impl FnOnce(AnyWindowHandle, &mut App) + 'static,
) {
    if !cx.default_global::<Open>().making.insert(what.clone()) {
        return;
    }
    let made = gpui_kit::open_window(options, cx, build);
    cx.spawn(async move |cx| {
        let made = made.await;
        cx.update(|cx| {
            let open = cx.default_global::<Open>();
            open.making.remove(&what);
            match made {
                Ok((window, _)) => then(window, cx),
                Err(err) => {
                    if what == What::Main {
                        open.main_waits = None;
                    }
                    let why = Failure::new("window", format!("{err:#}"));
                    trouble::caught(&why, cx);
                }
            }
        });
    })
    .detach();
}

/// Opens the app's own window or brings it forward, then does `then` with it.
pub fn main_window(cx: &mut App, then: impl FnOnce(&mut Window, &mut App) + 'static) {
    if let Some(main) = cx.default_global::<Open>().main {
        bring(main, cx);
        return cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| then(window, cx));
        });
    }
    let open = cx.default_global::<Open>();
    if let Some(waits) = &mut open.main_waits {
        return waits.push(Box::new(then));
    }
    open.main_waits = Some(vec![Box::new(then)]);
    if hub(cx).read(cx).idle() {
        hub(cx).update(cx, crate::hub::Hub::start);
        workspace::clean_opened();
    }
    let options = options(versioned(app_brand::DISPLAY_NAME), 1100., 720., cx);
    make(
        What::Main,
        options,
        cx,
        |window, cx| {
            cx.default_global::<Open>().main = Some(window.window_handle());
            let front = cx.new(|cx| Front::new(window, cx));
            cx.default_global::<Open>().front = Some(front.downgrade());
            front
        },
        |main, cx| {
            let waits = cx.default_global::<Open>().main_waits.take();
            for then in waits.into_iter().flatten() {
                let _ = main.update(cx, |_, window, cx| then(window, cx));
            }
        },
    );
}

/// Shows a note in the main window, or in its own when it has one.
pub fn show_note(id: NoteId, cx: &mut App) {
    main_window(cx, move |_, cx| {
        let front = cx.default_global::<Open>().front.clone();
        if let Some(front) = front.and_then(|front| front.upgrade()) {
            front.update(cx, |front, cx| front.open_note(id, cx));
        }
    });
}

/// Has the main window do something that only it can: it has the list.
pub fn in_main(action: Box<dyn Action>, cx: &mut App) {
    main_window(cx, move |window, cx| {
        // once it is drawn, or nothing in it hears
        window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
    });
}

/// Opens a note in a window of its own, or brings forward the one that has
/// it.
pub fn note_window(id: NoteId, name: SharedString, cx: &mut App) {
    if elsewhere(id, None, cx) {
        return;
    }
    let options = beside(name, cx);
    make(
        What::Note(id),
        options,
        cx,
        move |window, cx| {
            let own = window.window_handle();
            cx.default_global::<Open>().notes.push(own);
            cx.new(|cx| Front::of_note(id, window, cx))
        },
        |_, _| {},
    );
}

/// Opens a window for each file, or brings forward the one it has.
pub fn file_windows(files: Vec<PathBuf>, cx: &mut App) {
    for path in files {
        let open = &cx.default_global::<Open>().files;
        if let Some((_, window)) = open.iter().find(|(own, _)| *own == path) {
            let window = *window;
            bring(window, cx);
            continue;
        }
        let name = path.file_name().unwrap_or(path.as_os_str());
        let name = name.to_string_lossy().into_owned();
        let options = beside(name.into(), cx);
        make(
            What::File(path.clone()),
            options,
            cx,
            move |window, cx| {
                let own = (path.clone(), window.window_handle());
                cx.default_global::<Open>().files.push(own);
                cx.new(|cx| FileWindow::new(path, window, cx))
            },
            |_, _| {},
        );
    }
}

/// Opens the quick note, or brings it back.
pub fn quick_window(cx: &mut App) {
    let title = versioned(&t("quick.title"));
    if let Some(quick) = cx.default_global::<Open>().quick {
        bring(quick, cx);
        return system::over_all(quick, title, cx);
    }
    let mut options = options(title.clone(), 460., 320., cx);
    options.window_min_size = Some(size(px(320.), px(220.)));
    make(
        What::Quick,
        options,
        cx,
        |window, cx| {
            cx.default_global::<Open>().quick = Some(window.window_handle());
            cx.new(|cx| QuickNote::new(window, cx))
        },
        move |quick, cx| system::over_all(quick, title, cx),
    );
}

/// A start of the app, this one or a later one that was handed over: it names
/// files, or means the app itself.
pub fn started(args: &[String], folder: &Path, cx: &mut App) {
    let files = files_in(args.iter().skip(1), folder);
    if files.is_empty() {
        main_window(cx, |_, _| {});
    } else {
        file_windows(files, cx);
    }
}

// --- which window has a note

/// A window shows the notes, through the workspace that is being made.
pub fn joined(window: AnyWindowHandle, cx: &mut Context<Workspace>) {
    let own = cx.entity_id();
    cx.default_global::<Open>()
        .shown
        .insert(own, (window, None));
    // the notes locked, or the window closed
    cx.on_release(move |_, cx| {
        cx.default_global::<Open>().shown.remove(&own);
    })
    .detach();
}

/// The workspace `own` shows `note` now.
pub fn shows(own: EntityId, note: Option<NoteId>, cx: &mut App) {
    if let Some(shown) = cx.default_global::<Open>().shown.get_mut(&own) {
        shown.1 = note;
    }
}

/// Whether another window than that of `own` has a note. It comes forward
/// then.
pub fn elsewhere(note: NoteId, own: Option<EntityId>, cx: &mut App) -> bool {
    let shown = &cx.default_global::<Open>().shown;
    let here = own
        .and_then(|own| shown.get(&own))
        .map(|(window, _)| *window);
    let has = shown
        .values()
        .find(|(window, shown)| Some(*window) != here && *shown == Some(note));
    let Some((window, _)) = has.copied() else {
        return false;
    };
    bring(window, cx);
    true
}

// --- closing

/// Has `closes` run before the window closes: false keeps it.
pub fn on_close(
    window: &Window,
    cx: &mut App,
    closes: impl Fn(&mut Window, &mut App) -> bool + 'static,
) {
    let closes: Closes = Rc::new(closes);
    let id = window.window_handle().window_id();
    cx.default_global::<Open>()
        .closes
        .insert(id, closes.clone());
    window.on_window_should_close(cx, move |window, cx| closes(window, cx));
}

/// Closes a window as its own button does. False when it stays.
pub fn close(window: &mut Window, cx: &mut App) -> bool {
    let id = window.window_handle().window_id();
    let asked = cx.default_global::<Open>().closes.get(&id).cloned();
    let goes = asked.is_none_or(|asked| asked(window, cx));
    if goes {
        window.remove_window();
    }
    goes
}

/// A file's window opens the notes, with no other one on them. They close
/// again with it.
pub fn reads_notes(window: &Window, cx: &mut App) {
    if on_notes(cx) {
        return;
    }
    let id = window.window_handle().window_id();
    let reading = &mut cx.default_global::<Open>().reading;
    if !reading.contains(&id) {
        reading.push(id);
    }
}

/// Whether a window shows the notes.
pub fn on_notes(cx: &mut App) -> bool {
    let open = cx.default_global::<Open>();
    open.main.is_some() || !open.notes.is_empty()
}

/// Watches the windows go. The windows of a note go with the main one, and
/// the notes lock once no window shows them.
pub fn watch(cx: &mut App) {
    cx.on_window_closed(|cx, id| {
        let open = cx.default_global::<Open>();
        let on_notes = open.main.is_some() || !open.notes.is_empty() || !open.reading.is_empty();
        let main = open.main.take_if(|own| own.window_id() == id).is_some();
        open.quick.take_if(|own| own.window_id() == id);
        open.notes.retain(|own| own.window_id() != id);
        open.files.retain(|(_, own)| own.window_id() != id);
        open.reading.retain(|own| *own != id);
        open.shown.retain(|_, (own, _)| own.window_id() != id);
        open.closes.remove(&id);
        if main {
            open.reading.clear();
            let notes = open.notes.clone();
            // each of them is heard here too, which it is not from within
            cx.defer(move |cx| {
                for note in notes {
                    // one that cannot be saved stays, and says why
                    let _ = note.update(cx, |_, window, cx| close(window, cx));
                }
            });
        }
        let open = cx.default_global::<Open>();
        let still = open.main.is_some() || !open.notes.is_empty() || !open.reading.is_empty();
        if on_notes && !still && *hub(cx).read(cx).stage() == Stage::Open {
            hub(cx).update(cx, crate::hub::Hub::lock);
            workspace::clean_opened();
        }
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
}

// --- the frame

/// A window's content, under a title bar of the app's own where the system
/// draws none, as GNOME does under Wayland.
pub fn framed(
    title: impl Into<SharedString>,
    content: impl IntoElement,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let bare = matches!(window.window_decorations(), Decorations::Client { .. });
    let look = skin(cx);
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(look.surface)
        .text_color(look.text)
        .font_family(look.font.clone())
        .when(bare, |this| {
            this.child(
                TitleBar::new()
                    .bg(look.bg)
                    .border_color(look.border)
                    .on_close_window(|_, window, cx| {
                        close(window, cx);
                    })
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(s(13.))
                            .child(title.into()),
                    ),
            )
        })
        .child(div().flex_1().min_h_0().child(content))
        .into_any_element()
}

/// How wide a window is, in the design's own pixels.
pub fn room(window: &Window, cx: &App) -> f32 {
    f32::from(inner(window)) / skin(cx).scale
}

/// The width that is left within the shadow of a window with no frame of the
/// system's.
fn inner(window: &Window) -> Pixels {
    let edges = gpui_kit::component::window_paddings(window);
    window.viewport_size().width - edges.left - edges.right
}

#[cfg(test)]
mod tests;
