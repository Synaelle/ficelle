// SPDX-License-Identifier: AGPL-3.0-or-later

//! The page Data and backups of the settings: backups made by themselves in
//! a folder, a backup file made by hand, restoring, moving notes in and out,
//! starting over.

use std::time::Duration;

use app_core::blobs::BlobStore;
use app_core::export::{self, ExportReport, export_markdown_zip};
use app_core::repo::Schedule;
use app_core::store::{RestoreReport, Store};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    AnyElement, AnyView, AnyWindowHandle, App, AppContext, Context, Entity, SharedString,
    Subscription, Task, Window, div, prelude::*,
};

use super::controls::{
    self, Number, Outcome, choice_menu, field, group, hidden, inside, muted, number, outcome,
    password, press_row, row, switch,
};
use super::{Held, hold};
use crate::backup_dialog::{self, working};
use crate::backups::{self, Config, Made, View, backups};
use crate::dialogs::{ask, ask_hidden};
use crate::hub::{Hub, hub};
use crate::look::s;
use crate::session::{Failure, Notes};
use crate::settings::prefs;
use crate::text::{count, fill, t};
use crate::ui::{boxed_field, button};
use crate::{import_dialog, picking, reset, when};

const SCHEDULES: [Schedule; 4] = [
    Schedule::Hourly,
    Schedule::Daily,
    Schedule::Weekly,
    Schedule::Off,
];

/// The most backups that can be kept.
const KEPT: u32 = app_core::auto_backup::MAX_KEEP;

/// How long after the last digit a number is taken.
const TYPED: Duration = Duration::from_millis(600);

/// The groups of the page that do something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Backups,
    Restore,
    Import,
    Export,
}

struct Page {
    /// Choosing the folder to turn backups on in.
    setup: bool,
    folder: Entity<InputState>,
    password: Entity<InputState>,
    /// The backups in the folder, while they are listed.
    files: Option<Vec<Made>>,
    /// The one of them that was put back last: how that went is said under
    /// it, the end of a long list can be out of sight.
    tried: Option<String>,
    keep: Entity<Number>,
    /// How many files to keep, typed and not stored yet.
    typed: Option<u32>,
    typing: Task<()>,
    /// Backups are on, as the page saw last.
    on: bool,
    encrypted: bool,
    busy: bool,
    window: AnyWindowHandle,
    /// What was done last, whose outcome goes under its rows.
    part: Part,
    outcome: Option<Outcome>,
    _events: Vec<Subscription>,
}

pub fn page(window: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| Page::new(window, cx)).into()
}

/// The names of its rows, for the search.
pub fn words(_: &App) -> Vec<SharedString> {
    let own = fill(
        "settings.importFicelle",
        &[("app", app_brand::DISPLAY_NAME)],
    );
    let keys = [
        "backups.title",
        "backups.auto",
        "backups.place",
        "backups.when",
        "backups.kept",
        "backup.makeTitle",
        "backup.restoreTitle",
        "settings.importTitle",
        "list.import",
        "settings.exportTitle",
        "settings.exportZip",
        "reset.title",
    ];
    keys.into_iter().map(t).chain([own]).collect()
}

impl export::Notes for Notes {
    fn read<T>(&self, read: impl FnOnce(&Store) -> app_core::Result<T>) -> app_core::Result<T> {
        match self.session().as_ref() {
            Some(session) => read(&session.store),
            None => Err(app_core::Error::Invalid("the notes are locked".into())),
        }
    }
}

impl Page {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let own = backups(cx);
        own.update(cx, |own, cx| own.refresh(cx).detach());
        let kept = |view: Option<&View>| {
            let config = view.and_then(|view| view.config.as_ref());
            config.map_or(app_core::auto_backup::DEFAULT_KEEP, |own| own.keep)
        };
        let keep = kept(own.read(cx).view.as_ref());
        let page = cx.entity().downgrade();
        let keep = number(
            t("backups.kept"),
            keep,
            1,
            KEPT,
            window,
            cx,
            move |keep, cx| {
                let _ = page.update(cx, |page: &mut Self, cx| page.keep_soon(keep, cx));
            },
        );
        let password = hidden(window, cx);
        let folder = cx.new(|cx| InputState::new(window, cx));
        let events = vec![
            cx.observe_in(&own, window, move |page: &mut Self, own, window, cx| {
                let view = own.read(cx).view.as_ref();
                let on = view.is_some_and(|view| view.config.is_some());
                // later on the page is the one that changes it
                if on && !page.on {
                    let now = kept(view);
                    page.keep.update(cx, |keep, cx| keep.set(now, window, cx));
                }
                page.on = on;
                cx.notify();
            }),
            cx.on_release(|page: &mut Self, cx| {
                if let (Some(keep), Some(notes)) = (page.typed, hub(cx).read(cx).notes()) {
                    let _ = backups::set(&notes, None, Some(keep));
                }
            }),
            cx.subscribe(&folder, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&password, |page: &mut Self, _, event, cx| match event {
                InputEvent::PressEnter { .. } if page.can_turn_on(cx) => page.turn_on(cx),
                _ => cx.notify(),
            }),
        ];
        let notes = hub(cx).read(cx).notes();
        let encrypted = notes.and_then(|own| own.quietly(|s| Ok(s.vault.is_encrypted())).ok());
        Self {
            setup: false,
            folder,
            password,
            files: None,
            tried: None,
            keep,
            typed: None,
            typing: Task::ready(()),
            on: false,
            encrypted: encrypted == Some(true),
            busy: false,
            window: window.window_handle(),
            part: Part::Backups,
            outcome: None,
            _events: events,
        }
    }

    /// Does `work` away from the window, then `then` with what came of it. A
    /// failure is said under the page.
    fn act<T: Send + 'static>(
        &mut self,
        part: Part,
        cx: &mut Context<Self>,
        work: impl FnOnce(&Notes) -> Result<T, Failure> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let Some(notes) = hub(cx).read(cx).notes() else {
            return;
        };
        self.part = part;
        self.outcome = None;
        self.work(true, cx);
        let worked = cx.background_executor().spawn(async move { work(&notes) });
        cx.spawn(async move |this, cx| {
            let worked = worked.await;
            if part == Part::Restore {
                // some of it may be here after a failure too
                cx.update(|cx| hub(cx).update(cx, Hub::changed));
            }
            let _ = this.update(cx, |this, cx| {
                this.work(false, cx);
                match worked {
                    Ok(done) => then(this, done, cx),
                    Err(failure) => this.fail(&failure),
                }
                backups(cx).update(cx, |own, cx| own.refresh(cx).detach());
                cx.notify();
            });
        })
        .detach();
    }

    /// Something is being done, or no more. The page stays for what comes of
    /// a restore and of an export.
    fn work(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
        if matches!(self.part, Part::Restore | Part::Export) {
            let window = self.window;
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    hold(busy.then_some(Held::Works), window, cx);
                });
            });
        }
    }

    fn fail(&mut self, failure: &Failure) {
        self.outcome = Some(Outcome::Failed(backups::said(failure)));
    }

    /// What goes on in a group or came of it, under its rows.
    fn came(&self, part: Part, cx: &App) -> Vec<AnyElement> {
        if self.part != part {
            return Vec::new();
        }
        let works = self.busy.then(|| working().into_any_element());
        let came = outcome("data-outcome", self.outcome.as_ref(), cx);
        works.into_iter().chain(came).collect()
    }

    // --- backups made by themselves

    fn open_setup(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.setup = open;
        self.part = Part::Backups;
        self.outcome = None;
        self.password
            .update(cx, |field, cx| field.set_value("", window, cx));
        cx.notify();
    }

    fn choose_folder(window: &mut Window, cx: &mut Context<Self>) {
        let picked = picking::folder(t("backups.chooseFolder"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let picked = picked.await;
            let _ = this.update_in(cx, |this, window, cx| match picked {
                Ok(Some(path)) => {
                    let path = path.to_string_lossy().into_owned();
                    this.folder
                        .update(cx, |field, cx| field.set_value(path, window, cx));
                }
                Ok(None) => {}
                Err(failure) => {
                    this.part = Part::Backups;
                    this.fail(&failure);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn can_turn_on(&self, cx: &App) -> bool {
        let given = |field: &Entity<InputState>| !field.read(cx).value().trim().is_empty();
        !self.busy && given(&self.folder) && (!self.encrypted || given(&self.password))
    }

    fn turn_on(&mut self, cx: &mut Context<Self>) {
        let folder = self.folder.read(cx).value().trim().to_owned();
        let password = self.password.read(cx).value().to_string();
        self.act(
            Part::Backups,
            cx,
            move |notes| backups::turn_on(notes, &folder, &password),
            |this, (), cx| {
                this.setup = false;
                this.files = None;
                // the first one at once, so that it is seen to work
                this.run(t("backups.connected"), cx);
            },
        );
    }

    /// Backs up now, and says `done` when it went through.
    fn run(&mut self, done: SharedString, cx: &mut Context<Self>) {
        self.busy = true;
        self.part = Part::Backups;
        self.outcome = None;
        let page = cx.entity().downgrade();
        backups(cx).update(cx, |own, cx| {
            own.run(cx, move |ran, cx| {
                let _ = page.update(cx, |page, cx| {
                    page.busy = false;
                    match ran {
                        Ok(()) => page.outcome = Some(Outcome::done(done)),
                        // the row says why
                        Err(_) => page.outcome = None,
                    }
                    if page.files.is_some() {
                        page.list(Part::Backups, cx);
                    }
                    cx.notify();
                });
            });
        });
    }

    fn stop(window: &mut Window, cx: &mut Context<Self>) {
        let page = cx.entity();
        let question = t("backups.stopConfirm");
        ask(
            question,
            t("backups.stop"),
            true,
            window,
            cx,
            move |_, cx| {
                page.update(cx, |page, cx| {
                    page.act(Part::Backups, cx, backups::turn_off, |page, (), _| {
                        page.files = None;
                    });
                });
            },
        );
    }

    fn schedule(&mut self, schedule: Schedule, cx: &mut Context<Self>) {
        let set = move |notes: &Notes| backups::set(notes, Some(schedule), None);
        self.act(Part::Backups, cx, set, |_, (), _| {});
    }

    /// Stores how many files to keep once the number is typed whole: a run
    /// at the 1 of a 15 would delete the others.
    fn keep_soon(&mut self, keep: u32, cx: &mut Context<Self>) {
        self.typed = Some(keep);
        self.typing = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TYPED).await;
            let _ = this.update(cx, |this, cx| {
                this.typed = None;
                let set = move |notes: &Notes| backups::set(notes, None, Some(keep));
                this.act(Part::Backups, cx, set, |_, (), _| {});
            });
        });
    }

    // --- restoring

    /// Lists the files, for something done in `part`, whose outcome stays.
    fn list(&mut self, part: Part, cx: &mut Context<Self>) {
        let said = self.outcome.take();
        self.act(part, cx, backups::list, |this, files, _| {
            this.files = Some(files);
            this.outcome = said;
        });
    }

    fn ask_restore(made: &Made, window: &mut Window, cx: &mut Context<Self>) {
        let question = fill("backups.restoreConfirm", &[("when", &called(made, cx))]);
        let (page, name) = (cx.entity(), made.name.clone());
        let yes = t("backups.restore");
        ask(question, yes, false, window, cx, move |window, cx| {
            page.update(cx, |page, cx| page.restore(name.clone(), window, cx));
        });
    }

    fn restore(&mut self, name: String, window: &Window, cx: &mut Context<Self>) {
        let (window, own) = (window.window_handle(), name.clone());
        self.tried = Some(name.clone());
        self.act(
            Part::Restore,
            cx,
            move |notes| match backups::restore(notes, &own, None) {
                // made with an earlier password of the notes
                Err(failure) if failure.kind == "wrongPassword" => Ok(None),
                done => done.map(Some),
            },
            move |this, report, cx| match report {
                Some(report) => this.restored(&report),
                None => Self::ask_password(name, window, cx),
            },
        );
    }

    /// Asks for the password a file was made with, which is not today's.
    fn ask_password(name: String, window: AnyWindowHandle, cx: &mut Context<Self>) {
        let page = cx.entity();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let asked = t("backup.needsPassword");
                ask_hidden(asked, window, cx, move |password, _, cx| {
                    let (name, password) = (name.clone(), password.to_owned());
                    page.update(cx, |page, cx| {
                        page.act(
                            Part::Restore,
                            cx,
                            move |notes| backups::restore(notes, &name, Some(&password)),
                            |this, report, _| this.restored(&report),
                        );
                    });
                });
            });
        });
    }

    fn restored(&mut self, report: &RestoreReport) {
        let mut said = count("backup.restored", report.notes, &[]).to_string();
        for (key, own) in [
            ("backup.skipped", report.skipped),
            ("backup.filesMissingRestore", report.files_missing),
        ] {
            if own > 0 {
                said = format!("{said} {}", count(key, own, &[]));
            }
        }
        self.outcome = Some(Outcome::done(said));
    }

    // --- in and out

    fn import_markdown(cx: &mut Context<Self>) {
        let picked = picking::files(t("list.import"), cx);
        cx.spawn(async move |this, cx| {
            let picked = picked.await;
            let _ = this.update(cx, |this, cx| match picked {
                Ok(Some(files)) => hub(cx).update(cx, |hub, cx| hub.import(&files, cx)),
                Ok(None) => {}
                Err(failure) => {
                    this.part = Part::Import;
                    this.fail(&failure);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        self.part = Part::Export;
        self.outcome = None;
        self.work(true, cx);
        let picked = picking::new_file("notes.zip", cx);
        cx.spawn(async move |this, cx| {
            let picked = picked.await;
            let _ = this.update(cx, |this, cx| match picked {
                Ok(Some(path)) => this.act(
                    Part::Export,
                    cx,
                    // what fails is of the export, not of a backup
                    move |notes| Ok(zip(notes, &path)),
                    |this, done, _| {
                        this.outcome = match done {
                            Ok(report) => Some(Outcome::done(exported(&report))),
                            Err(failure) => Outcome::failed(&failure, "EXPORT"),
                        };
                    },
                ),
                Ok(None) => this.work(false, cx),
                Err(failure) => {
                    this.outcome = Outcome::failed(&failure, "EXPORT");
                    this.work(false, cx);
                }
            });
        })
        .detach();
    }
}

/// Writes every note in a zip, the notes held a moment for each.
fn zip(notes: &Notes, path: &std::path::Path) -> Result<ExportReport, Failure> {
    let _copying = notes.copying();
    let blobs: BlobStore = notes.quietly(|s| Ok(s.blobs.clone()))?;
    Ok(export_markdown_zip(notes, path, &blobs)?)
}

fn exported(report: &ExportReport) -> SharedString {
    let said = count("settings.exported", report.notes, &[]);
    let missing = report.missing_attachments.len();
    if missing == 0 {
        return said;
    }
    format!("{said} {}", count("backup.filesMissing", missing, &[])).into()
}

/// A backup by its date, or by its name when it was put there by hand.
fn called(made: &Made, cx: &App) -> SharedString {
    made.at().map_or_else(
        || made.name.clone().into(),
        |at| when::stamp(at, prefs(cx).clock),
    )
}

/// How the backups are.
fn health(view: &View, running: bool) -> controls::Row {
    let status = &view.status;
    if running {
        return row(t("backups.running"));
    }
    if let Some(why) = backups::last_failure(status) {
        return row(t("backups.failedTitle")).warning(why.said());
    }
    let Some(at) = status.last_success_at else {
        return row(t("backups.never"));
    };
    let state = row(fill("backups.backedUp", &[("when", &when::ago(at))]));
    if !status.damaged.is_empty() {
        return state.warning(backups::damaged(&status.damaged).said());
    }
    let size = when::bytes(status.stored_bytes);
    let files = usize::try_from(status.files).unwrap_or(usize::MAX);
    state.help(count("backups.size", files, &[("size", &size)]))
}

impl Page {
    fn on_rows(&self, view: &View, config: &Config, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let running = backups(cx).read(cx).running;
        let now = button("back-up-now", t("backups.now"))
            .disabled(self.busy || running)
            .on_press(cx.listener(|this, _, _, cx| this.run(t("backups.done"), cx)));
        let state = health(view, running).control(now);
        let place = backups::place_of(&config.folder);
        let schedules = SCHEDULES.map(|own| {
            t(match own {
                Schedule::Hourly => "backups.schedule_hourly",
                Schedule::Daily => "backups.schedule_daily",
                Schedule::Weekly => "backups.schedule_weekly",
                Schedule::Off => "backups.schedule_off",
            })
        });
        let picked = SCHEDULES.iter().position(|own| *own == config.schedule);
        let page = cx.entity();
        let schedule = choice_menu(
            "backup-schedule",
            t("backups.when"),
            schedules.into(),
            picked.unwrap_or(1),
            210.,
            cx,
            move |at, _, cx| page.update(cx, |page, cx| page.schedule(SCHEDULES[at], cx)),
        );
        vec![
            state.into_any_element(),
            row(t("backups.place"))
                .help(place.to_string_lossy().into_owned().into())
                .into_any_element(),
            row(t("backups.when")).control(schedule).into_any_element(),
            row(t("backups.kept"))
                .control(self.keep.clone())
                .into_any_element(),
        ]
    }

    fn setup(&self, cx: &mut Context<Self>) -> AnyElement {
        let choose = button("choose-folder", t("backups.chooseFolder"))
            .on_press(cx.listener(|_, _, window, cx| Self::choose_folder(window, cx)));
        let folder = div()
            .flex()
            .gap(s(8.))
            .child(div().flex_1().min_w_0().child(boxed_field(
                &self.folder,
                t("backups.folder"),
                cx,
            )))
            .child(choose);
        inside()
            .child(field(t("backups.folder"), folder).w_full())
            .when(self.encrypted, |this| {
                let name = t("backups.notesPassword");
                let own = password("show-password", &self.password, name.clone(), true, cx);
                this.child(field(name, own))
            })
            .child(
                div()
                    .flex()
                    .gap(s(8.))
                    .child(
                        button("turn-on", t("backups.turnOn"))
                            .primary()
                            .disabled(!self.can_turn_on(cx))
                            .on_press(cx.listener(|this, _, _, cx| this.turn_on(cx))),
                    )
                    .child(button("cancel-setup", t("common.cancel")).on_press(
                        cx.listener(|this, _, window, cx| this.open_setup(false, window, cx)),
                    )),
            )
            .into_any_element()
    }

    /// The backups in the folder, each to be put back.
    fn listed(&self, files: &[Made], cx: &mut Context<Self>) -> Vec<AnyElement> {
        if files.is_empty() {
            return vec![
                inside()
                    .child(muted(t("backups.none"), cx))
                    .into_any_element(),
            ];
        }
        let mut rows = Vec::new();
        for (at, made) in files.iter().enumerate() {
            let own = made.clone();
            let restore = button(("restore", at), t("backups.restore"))
                .disabled(self.busy)
                .on_press(cx.listener(move |_, _, window, cx| {
                    Self::ask_restore(&own, window, cx);
                }));
            rows.push(
                row(called(made, cx))
                    .help(when::bytes(made.size))
                    .control(restore)
                    .into_any_element(),
            );
            let came = self.came(Part::Restore, cx);
            if self.tried.as_ref() == Some(&made.name) && !came.is_empty() {
                rows.push(inside().children(came).into_any_element());
            }
        }
        rows
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = backups(cx).read(cx).view.clone().unwrap_or_default();
        let on = view.config.is_some();
        let page = cx.entity();
        let auto = switch(
            "auto-backups",
            t("backups.auto"),
            on,
            move |_, window, cx| {
                page.update(cx, |page, cx| {
                    if on {
                        Self::stop(window, cx);
                    } else {
                        page.open_setup(!page.setup, window, cx);
                    }
                });
            },
        )
        .disabled(self.busy);
        let mut own = group()
            .title(t("backups.title"))
            .child(row(t("backups.auto")).control(auto));
        if let Some(config) = &view.config {
            own = own.children(self.on_rows(&view, config, cx));
        } else if self.setup {
            own = own.child(self.setup(cx));
        }
        let own = own.child(
            press_row("make-backup", t("backup.makeTitle"))
                .on_press(|_, window, cx| backup_dialog::make(window, cx)),
        );
        let mut back = group().title(t("backups.restoreTitle"));
        if on {
            back = back.child(
                press_row("restore-from", t("backups.restoreFrom"))
                    .folds(self.files.is_some())
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.outcome = None;
                        if this.files.take().is_none() {
                            this.list(Part::Restore, cx);
                        }
                        cx.notify();
                    })),
            );
            if let Some(files) = &self.files {
                back = back.children(self.listed(files, cx));
            }
        }
        let back = back.child(
            press_row("restore-file", t("backups.restoreFile"))
                .on_press(|_, window, cx| backup_dialog::restore(window, cx)),
        );
        let ficelle = fill(
            "settings.importFicelle",
            &[("app", app_brand::DISPLAY_NAME)],
        );
        let bring_in = group()
            .title(t("settings.importTitle"))
            .child(
                press_row("import-markdown", t("list.import"))
                    .on_press(cx.listener(|_, _, _, cx| Self::import_markdown(cx))),
            )
            .child(
                press_row("import-ficelle", ficelle)
                    .on_press(|_, window, cx| import_dialog::open(true, window, cx)),
            )
            .child(
                press_row("import-other", t("settings.import"))
                    .on_press(|_, window, cx| import_dialog::open(false, window, cx)),
            );
        let take_out = group().title(t("settings.exportTitle")).child(
            press_row("export-zip", t("settings.exportZip"))
                .disabled(self.busy)
                .on_press(cx.listener(|this, _, _, cx| this.export(cx))),
        );
        let take_out = if self.encrypted {
            take_out.note(t("settings.exportPlain"))
        } else {
            take_out
        };
        let start = button("reset-everything", t("reset.start"))
            .on_press(|_, window, cx| reset::ask(window, cx));
        let with = |part, rows: controls::Group| {
            div()
                .flex()
                .flex_col()
                .gap(s(8.))
                .child(rows)
                .when(part != Part::Restore || self.files.is_none(), |this| {
                    this.children(self.came(part, cx))
                })
        };
        controls::page("data")
            .child(with(Part::Backups, own))
            .child(with(Part::Restore, back))
            .child(with(Part::Import, bring_in))
            .child(with(Part::Export, take_out))
            .child(group().child(row(t("reset.title")).control(start)))
    }
}
