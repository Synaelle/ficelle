// SPDX-License-Identifier: AGPL-3.0-or-later

//! Bringing in the notes of another app. The app is picked, then its export,
//! which is read and shown before anything is written. The notes go in a
//! folder of their own, a batch at a time, and what did not come in as it was
//! is told at the end.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use app_core::clock::{Clock, SystemClock};
use app_core::store::PeerDevice;
use app_import::{
    Export, FirstNote, IMPORTERS, Importer, Preview, Warning, Written, count_warnings, importer_for,
};
use gpui_kit::component::WindowExt;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::progress::Progress;
use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, FontWeight, SharedString, Subscription, Window,
    div, prelude::*,
};

use crate::backup_dialog::{pairs, status};
use crate::backups::put_for_imports;
use crate::dialogs::{self, buttons};
use crate::errors::{Shown, shown};
use crate::hub::{Hub, hub};
use crate::icons::Icon;
use crate::look::{s, scaled, skin};
use crate::picking;
use crate::session::{Failure, Notes};
use crate::settings_window::controls::{Outcome, choice_rows, muted, outcome};
use crate::text::{count, fill, t};
use crate::ui::{boxed_field, button, search_field};
use crate::when::day;

const WIDTH: f32 = 520.;
/// The room its title, its buttons and an error take, and the window around.
const AROUND: f32 = 240.;

/// How often the window asks how far the work is.
const TICK: Duration = Duration::from_millis(100);
/// How often the lists behind follow what is written.
const FOLLOW: Duration = Duration::from_secs(1);
/// Left between two steps of an import: a window that waits for the notes
/// has its turn.
const TURN: Duration = Duration::from_millis(5);
/// A page nested deep is read by calls as deep.
const STACK: usize = 32 * 1024 * 1024;

/// The folders named before an import, and the lines told after it.
const FOLDERS_NAMED: usize = 12;
const LINES_TOLD: usize = 200;

impl app_import::Notes for Notes {
    type Error = Failure;

    fn with<T>(
        &self,
        step: impl FnOnce(
            &mut app_core::store::Store,
            &app_core::blobs::BlobStore,
        ) -> app_core::Result<T>,
    ) -> Result<T, Failure> {
        let done = Self::with(self, |s| step(&mut s.store, &s.blobs));
        std::thread::sleep(TURN);
        done
    }

    fn keep(
        &self,
        store: impl FnOnce() -> app_core::Result<(String, u64)>,
    ) -> app_core::Result<(String, u64)> {
        let mut put = put_for_imports();
        let stored = store()?;
        put.insert(stored.0.clone());
        Ok(stored)
    }
}

/// How far a thread is, and whether it is to stop.
#[derive(Default)]
struct Work {
    done: AtomicUsize,
    total: AtomicUsize,
    stop: AtomicBool,
}

impl Work {
    fn at(&self, done: usize, total: usize) {
        self.done.store(done, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
    }

    fn part(&self) -> (usize, usize) {
        let total = self.total.load(Ordering::Relaxed);
        (self.done.load(Ordering::Relaxed), total)
    }
}

/// Does `run` in a thread of its own. Its result comes through the channel,
/// which closes without one when the thread ends early.
fn in_thread<T: Send + 'static>(
    work: Arc<Work>,
    run: impl FnOnce(&Work) -> T + Send + 'static,
) -> Result<Receiver<T>, Failure> {
    let (send, receive) = channel();
    std::thread::Builder::new()
        .name("import".into())
        .stack_size(STACK)
        .spawn(move || {
            // nobody waits any more when the app closes
            let _ = send.send(run(&work));
        })?;
    Ok(receive)
}

/// How far the import is.
enum Step {
    Choose,
    Reading,
    Preview(Box<Preview>),
    Writing,
    Done(Written),
}

pub struct ImportDialog {
    notes: Notes,
    /// The export is this app's own, no other app is offered.
    own: bool,
    find: Entity<InputState>,
    /// The apps the search finds.
    listed: Vec<&'static Importer>,
    importer: &'static Importer,
    /// The export was of another app than the one picked.
    notice: Option<SharedString>,
    step: Step,
    work: Arc<Work>,
    /// The folder the notes go in.
    name: Entity<InputState>,
    error: Option<Shown>,
    /// What was left out is listed.
    unfolded: bool,
    /// Notes imported here are not known on the other devices.
    synced: bool,
    _events: Subscription,
}

/// Opens the dialog, for an export of this app when `own` says so.
pub fn open(own: bool, window: &mut Window, cx: &mut App) {
    let Some(notes) = hub(cx).read(cx).notes() else {
        return;
    };
    let synced = notes.quietly(|s| {
        Ok(s.store.server_linked()? || s.store.peer_devices()?.iter().any(PeerDevice::active))
    });
    let view = cx.new(|cx| {
        let find = cx.new(|cx| InputState::new(window, cx).placeholder(t("import.find")));
        let events = cx.subscribe(&find, |this: &mut ImportDialog, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.search(cx);
            }
        });
        let markdown = IMPORTERS.iter().find(|one| one.id == "markdown");
        ImportDialog {
            notes,
            own,
            find,
            listed: IMPORTERS.iter().collect(),
            importer: markdown.filter(|_| own).unwrap_or(&IMPORTERS[0]),
            notice: None,
            step: Step::Choose,
            work: Arc::default(),
            name: cx.new(|cx| InputState::new(window, cx)),
            error: None,
            unfolded: false,
            synced: synced == Ok(true),
            _events: events,
        }
    });
    let title = if own {
        fill("import.ficelleTitle", &[("app", app_brand::DISPLAY_NAME)])
    } else {
        t("import.title")
    };
    dialogs::show(title, WIDTH, &view, ImportDialog::busy, window, cx);
    if !own {
        let find = view.read(cx).find.clone();
        window.defer(cx, move |window, cx| {
            find.update(cx, |field, cx| field.focus(window, cx));
        });
    }
}

impl ImportDialog {
    fn busy(&self) -> bool {
        matches!(self.step, Step::Reading | Step::Writing)
    }

    /// Lists the apps called as is typed. The one picked is always listed.
    fn search(&mut self, cx: &mut Context<Self>) {
        let typed = self.find.read(cx).value().trim().to_lowercase();
        let called = |one: &&Importer| one.app.to_lowercase().contains(&typed);
        self.listed = IMPORTERS.iter().filter(called).collect();
        if !self.listed.contains(&self.importer)
            && let Some(first) = self.listed.first()
        {
            self.importer = first;
        }
        cx.notify();
    }

    fn choose(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        self.notice = None;
        cx.notify();
        let picked = if folder {
            picking::folder(t("import.chooseFolder"), cx)
        } else {
            picking::file(t("import.chooseFile"), cx)
        };
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            let _ = this.update_in(cx, |this, window, cx| match picked {
                Ok(Some(path)) => this.read(path, window, cx),
                Ok(None) => {}
                Err(failure) => {
                    this.error = Some(shown(&failure, "IMPORT"));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Reads an export, writing nothing.
    fn read(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.step = Step::Reading;
        self.work = Arc::default();
        let (notes, picked) = (self.notes.clone(), self.importer);
        let read = in_thread(self.work.clone(), move |work| {
            let export = Export::open(&path)?;
            let importer = importer_for(&export, picked)
                .ok_or_else(|| Failure::new("notAnExport", "no importer reads this"))?;
            let line = t("import.tagsLine");
            Preview::read(export, importer, &line, &notes, &mut |done, total| {
                work.at(done, total);
            })
        });
        self.follow(read, window, cx, |this, read, window, cx| match read {
            Ok(preview) => this.took(preview, window, cx),
            Err(failure) => {
                this.step = Step::Choose;
                this.error = Some(unread(&failure));
            }
        });
    }

    fn took(&mut self, preview: Preview, window: &mut Window, cx: &mut Context<Self>) {
        let picked = self.importer;
        if preview.importer != picked {
            let names = [("picked", picked.app), ("found", preview.importer.app)];
            self.notice = Some(fill("import.otherFormat", &names));
        }
        self.importer = preview.importer;
        let app = if self.own {
            app_brand::DISPLAY_NAME
        } else {
            preview.importer.app
        };
        let today = day(SystemClock.now());
        let name = fill("import.folderName", &[("app", app), ("date", &today)]);
        self.name
            .update(cx, |field, cx| field.set_value(name, window, cx));
        self.step = Step::Preview(Box::new(preview));
    }

    /// Writes what the preview shows.
    fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.step, Step::Preview(_)) {
            return;
        }
        let Step::Preview(mut preview) = std::mem::replace(&mut self.step, Step::Writing) else {
            return;
        };
        self.error = None;
        self.work = Arc::default();
        self.work.at(0, preview.counts.notes);
        let typed = self.name.read(cx).value().trim().to_owned();
        let name = if typed.is_empty() {
            self.importer.app.to_owned()
        } else {
            typed
        };
        let notes = self.notes.clone();
        let written = in_thread(self.work.clone(), move |work| {
            let _copying = notes.copying();
            let done = preview.write(
                &name,
                None,
                &notes,
                &mut |done, total| work.at(done, total),
                &work.stop,
            );
            done.map_err(|failure| (failure, preview))
        });
        self.follow(written, window, cx, |this, written, _, cx| {
            hub(cx).update(cx, Hub::changed);
            match written {
                Ok(written) => this.step = Step::Done(written),
                Err((failure, preview)) => {
                    this.error = Some(shown(&failure, "IMPORT"));
                    this.step = Step::Preview(preview);
                }
            }
        });
    }

    /// Shows how far a thread is, until `then` takes what came of it.
    fn follow<T: 'static>(
        &mut self,
        result: Result<Receiver<T>, Failure>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.notify();
        let ended = |this: &mut Self, failure: &Failure, cx: &mut Context<Self>| {
            this.step = Step::Choose;
            this.error = Some(shown(failure, "IMPORT"));
            cx.notify();
        };
        let result = match result {
            Ok(result) => result,
            Err(failure) => return ended(self, &failure, cx),
        };
        cx.spawn_in(window, async move |this, cx| {
            let mut then = Some(then);
            let mut followed = (Instant::now(), 0);
            loop {
                cx.background_executor().timer(TICK).await;
                let result = result.try_recv();
                let go_on = this.update_in(cx, |this, window, cx| {
                    // whoever waits for it is here: the notes stay open
                    hub(cx).update(cx, |hub, _| hub.touched());
                    cx.notify();
                    match result {
                        Ok(result) => {
                            if let Some(then) = then.take() {
                                then(this, result, window, cx);
                            }
                            return false;
                        }
                        Err(TryRecvError::Disconnected) => {
                            let failure = Failure::new("unknown", "the import stopped");
                            ended(this, &failure, cx);
                            return false;
                        }
                        Err(TryRecvError::Empty) => {}
                    }
                    let (done, _) = this.work.part();
                    let (since, before) = followed;
                    let grew = matches!(this.step, Step::Writing) && done > before;
                    if grew && since.elapsed() >= FOLLOW {
                        hub(cx).update(cx, Hub::changed);
                        followed = (Instant::now(), done);
                    }
                    true
                });
                if !go_on.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// Back to the choice of an app, the export let go of.
    fn back(&mut self, cx: &mut Context<Self>) {
        self.step = Step::Choose;
        self.notice = None;
        self.error = None;
        cx.notify();
    }
}

/// Why an export was not read. All but a refusal that is known is an export
/// that is not whole.
fn unread(failure: &Failure) -> Shown {
    let why = shown(failure, "IMPORT");
    if ["invalid", "corrupt", "file", "unknown"].contains(&failure.kind) {
        Shown {
            reason: t("import.damaged"),
            ..why
        }
    } else {
        why
    }
}

// --- what it shows

/// How many of each kind did not come in as they were.
fn kinds(warnings: &[Warning], cx: &App) -> impl IntoElement + use<> {
    let rows = count_warnings(warnings).into_iter().map(|(kind, count)| {
        let name = t(&format!("import.kind.{}", kind.key()));
        (name, count.to_string().into())
    });
    pairs(rows.collect(), cx)
}

/// One thing that did not come in as it was, and why.
fn told(warning: &Warning, cx: &App) -> impl IntoElement + use<> {
    let why = match warning.why {
        Some(why @ ("tooLarge" | "typeRefused" | "tooManyFiles")) => t(&format!("errors.{why}")),
        _ => t(&format!("import.kind.{}", warning.kind.key())),
    };
    let named = warning.note.clone().into_iter();
    let named = named.chain(Some(warning.detail.clone()).filter(|own| !own.is_empty()));
    div()
        .flex()
        .flex_col()
        .child(named.collect::<Vec<_>>().join(", "))
        .child(muted(why, cx))
}

fn first_note(note: &FirstNote, cx: &App) -> impl IntoElement + use<> {
    let title = if note.title.is_empty() {
        t("note.untitled")
    } else {
        note.title.clone().into()
    };
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .child(title),
        )
        .when(!note.start.is_empty(), |this| {
            this.child(muted(note.start.clone(), cx).truncate())
        })
}

impl ImportDialog {
    fn choosing(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if self.own {
            return vec![t("import.ficelleHow").into_any_element()];
        }
        let look = skin(cx).clone();
        let find = search_field(
            "clear-find",
            &self.find,
            t("import.find"),
            t("list.clearSearch"),
            window,
            cx,
        );
        if self.listed.is_empty() {
            return vec![
                find.into_any_element(),
                muted(t("import.noneFound"), cx).into_any_element(),
            ];
        }
        let names = self.listed.iter().map(|one| (one.app.into(), None));
        let picked = self.listed.iter().position(|one| *one == self.importer);
        let view = cx.entity();
        let rows = choice_rows("import-from", names.collect(), picked, cx, {
            move |at, _, cx| {
                view.update(cx, |view, cx| {
                    if let Some(one) = view.listed.get(at) {
                        view.importer = one;
                    }
                    cx.notify();
                });
            }
        });
        let list = div()
            .id("import-apps")
            .max_h(s(220.))
            .overflow_y_scroll()
            .rounded(s(8.))
            .border_1()
            .border_color(look.border)
            .child(rows);
        let how = t(&format!("import.how.{}", self.importer.id));
        vec![
            find.into_any_element(),
            list.into_any_element(),
            muted(how, cx).into_any_element(),
        ]
    }

    fn progress(&self, name: &'static str, said: SharedString) -> Vec<AnyElement> {
        let (done, total) = self.work.part();
        #[expect(clippy::cast_precision_loss, reason = "a part of a bar")]
        let part = done as f32 / total.max(1) as f32 * 100.;
        vec![
            status(said).into_any_element(),
            Progress::new(name)
                .value(part)
                .loading(total == 0)
                .h(s(4.))
                .into_any_element(),
        ]
    }

    fn previewed(&self, preview: &Preview, cx: &App) -> Vec<AnyElement> {
        let counts = preview.counts;
        let mut rows = vec![(t("import.notes"), counts.notes)];
        // most apps have none, and a 0 there only puzzles
        if counts.folders > 0 {
            rows.push((t("import.folders"), counts.folders));
        }
        rows.push((t("import.files"), counts.files));
        if counts.tags > 0 {
            rows.push((t("import.tagsAsText"), counts.tags));
        }
        let rows = rows.into_iter();
        let mut rows: Vec<_> = rows
            .map(|(name, count)| (name, count.to_string().into()))
            .collect();
        if let Some((oldest, newest)) = preview.dates {
            let dates = format!("{} – {}", day(oldest), day(newest));
            rows.push((t("import.dates"), dates.into()));
        }
        let mut shown: Vec<AnyElement> = Vec::new();
        shown.extend(
            self.notice
                .clone()
                .map(|notice| muted(notice, cx).into_any_element()),
        );
        shown.push(pairs(rows, cx).into_any_element());
        if counts.skipped > 0 {
            let here = count("import.skipped", counts.skipped, &[]);
            shown.push(muted(here, cx).into_any_element());
        }
        if self.synced && counts.notes > 0 {
            shown.push(muted(t("import.skippedHere"), cx).into_any_element());
        }
        if !preview.folders.is_empty() {
            let mut names = preview.folders[..preview.folders.len().min(FOLDERS_NAMED)].join(", ");
            if preview.folders.len() > FOLDERS_NAMED {
                names.push('…');
            }
            shown.push(muted(names, cx).into_any_element());
        }
        let first = preview.first.iter().map(|note| first_note(note, cx));
        shown.extend(first.map(IntoElement::into_any_element));
        if !preview.warnings.is_empty() {
            let left = div()
                .flex()
                .flex_col()
                .gap(s(4.))
                .child(t("import.warnings"))
                .child(kinds(&preview.warnings, cx));
            shown.push(left.into_any_element());
        }
        if counts.notes > 0 {
            let name = div()
                .flex()
                .flex_col()
                .gap(s(4.))
                .child(t("import.into"))
                .child(boxed_field(&self.name, t("import.into"), cx));
            shown.push(name.into_any_element());
        } else if counts.skipped > 0 {
            shown.push(t("import.nothing").into_any_element());
        } else {
            shown.push(t("import.empty").into_any_element());
        }
        shown
    }

    fn done(&self, written: &Written, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let folder = self.name.read(cx).value();
        let said = if written.stopped {
            count("import.stopped", written.notes, &[])
        } else {
            count("import.done", written.notes, &[("folder", &folder)])
        };
        let mut shown = vec![status(said).into_any_element()];
        if written.skipped > 0 {
            let here = count("import.alreadyHere", written.skipped, &[]);
            shown.push(muted(here, cx).into_any_element());
        }
        if written.warnings.is_empty() {
            if !written.stopped {
                shown.push(muted(t("import.reportNone"), cx).into_any_element());
            }
            return shown;
        }
        shown.push(kinds(&written.warnings, cx).into_any_element());
        let arrow = if self.unfolded { Icon::Up } else { Icon::Down };
        let show = button("show-which", t("import.showWhich"))
            .icon(arrow)
            .on_press(cx.listener(|this, _, _, cx| {
                this.unfolded = !this.unfolded;
                cx.notify();
            }));
        shown.push(div().flex().child(show).into_any_element());
        if self.unfolded {
            let lines = written.warnings.iter().take(LINES_TOLD);
            let lines = lines.map(|warning| told(warning, cx));
            let list = div()
                .id("import-report")
                .max_h(s(200.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(s(8.))
                .children(lines.collect::<Vec<_>>());
            shown.push(list.into_any_element());
        }
        shown
    }

    fn actions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let close = || {
            button("close", t("common.close"))
                .on_press(|_, window, cx| window.close_dialog(cx))
                .into_any_element()
        };
        match &self.step {
            Step::Choose if self.own || !self.listed.is_empty() => {
                let mut shown = Vec::new();
                if self.importer.folder {
                    shown.push(
                        button("choose-folder", t("import.chooseFolder"))
                            .icon(Icon::Folder)
                            .on_press(
                                cx.listener(|this, _, window, cx| this.choose(true, window, cx)),
                            )
                            .into_any_element(),
                    );
                }
                if self.importer.file {
                    shown.push(
                        button("choose-file", t("import.chooseFile"))
                            .icon(Icon::Markdown)
                            .on_press(
                                cx.listener(|this, _, window, cx| this.choose(false, window, cx)),
                            )
                            .into_any_element(),
                    );
                }
                shown.push(close());
                shown
            }
            Step::Reading => Vec::new(),
            Step::Preview(preview) => {
                let back = button("back", t("common.back"))
                    .on_press(cx.listener(|this, _, _, cx| this.back(cx)))
                    .into_any_element();
                if preview.counts.notes == 0 {
                    return vec![close(), back];
                }
                let start = count("import.start", preview.counts.notes, &[]);
                let start = button("start-import", start)
                    .primary()
                    .on_press(cx.listener(|this, _, window, cx| this.write(window, cx)));
                vec![start.into_any_element(), back]
            }
            Step::Writing => {
                let stop = button("stop-import", t("import.stop"))
                    .disabled(self.work.stop.load(Ordering::Relaxed))
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.work.stop.store(true, Ordering::Relaxed);
                        cx.notify();
                    }));
                vec![stop.into_any_element()]
            }
            _ => vec![close()],
        }
    }
}

impl Render for ImportDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = match &self.step {
            Step::Choose => self.choosing(window, cx),
            Step::Reading => self.progress("reading", t("import.reading")),
            Step::Preview(preview) => self.previewed(preview, cx),
            Step::Writing => {
                let (done, total) = self.work.part();
                let (done, total) = (done.to_string(), total.to_string());
                let said = fill("import.writing", &[("done", &done), ("total", &total)]);
                self.progress("writing", said)
            }
            Step::Done(written) => self.done(written, cx),
        };
        let error = self.error.clone().map(Outcome::Failed);
        let actions = self.actions(cx);
        // what does not fit is scrolled to, the buttons always show
        let room = window.viewport_size().height - scaled(AROUND, cx);
        let shown = div()
            .id("import-shown")
            .max_h(room)
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(s(12.))
            .children(shown);
        div()
            .flex()
            .flex_col()
            .gap(s(12.))
            .child(shown)
            .children(outcome("dialog-error", error.as_ref(), cx))
            .when(!actions.is_empty(), |this| this.child(buttons(actions)))
    }
}
