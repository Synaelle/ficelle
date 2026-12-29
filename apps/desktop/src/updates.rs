// SPDX-License-Identifier: AGPL-3.0-or-later

//! The app updating itself. Only numbered release builds do: a dev or
//! preview build has no version to compare. The newest GitHub release carries
//! `latest.json`, one entry per platform with the file's address and its
//! minisign signature, made with the key in `brand.json` (`appUpdatesKey`).
//!
//! The app reads that list once the notes are open, every few hours, and
//! when it is used again after a while. A newer version gets a card. It is
//! downloaded only when the person asks, into a `.part` file a later try
//! goes on from, checked against the key, and then put in: the Windows
//! installer runs, the AppImage replaces itself, pacman installs the Arch
//! package through `pkexec`. What is typed in every window is saved before
//! the app leaves. The portable exe only offers the release's page. A
//! critical security fix is asked in the middle of the window, and never
//! installs without a yes.
//!
//! Two lists: Stable's, and Nightly's, which holds the newest of the
//! nightlies and the stable versions, for Linux. Versions are ordered by
//! build number (`list::rank`). An older version is only offered when asked
//! for: going back to Stable at once, which also needs the stable version to
//! read the same database.

mod asks;
mod card;
mod list;
mod own;
#[cfg(target_os = "linux")]
mod pacman;
mod source;
#[cfg(test)]
mod tests;
mod words;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use gpui_kit::{App, AppContext, Context, Entity, Global, SystemNotification, Task};
use serde::{Deserialize, Serialize};

pub use asks::Asks;
pub use card::Card;
use source::{Progress, Source, System};

#[cfg(target_os = "linux")]
pub use own::appimage;

use crate::errors::{Shown, shown};
use crate::hub::{Hub, HubEvent, Stage, hub};
use crate::session::{Failure, Notes};
use crate::settings::{self, prefs};
use crate::text::{fill, t};

/// Between two looks while the app stays open.
const EVERY: Duration = Duration::from_hours(6);
/// Used again this long after the last look, it looks at once.
const AWAY: Duration = Duration::from_hours(1);
/// How often a download and pacman say how far they are.
const TELL_EVERY: Duration = Duration::from_millis(200);
/// The app is gone by then, or it did not start again.
const LEAVES_WITHIN: Duration = Duration::from_secs(10);

/// Which list the app follows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    /// Tested versions, and small fixes in between. Beta, which nightlies
    /// replaced, reads as Stable.
    #[default]
    #[serde(alias = "beta")]
    Stable,
    /// A build of each night's changes too, on Linux.
    Nightly,
}

/// A version of the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    /// One line in English, for releases without messages.
    notes: String,
    /// What the release is about, from a fixed set the app translates:
    /// `fixes`, or `platform:Linux` with what fills it in.
    messages: Vec<String>,
    /// The release's list of changes, in English.
    changelog: String,
    /// Not downloaded, this page has it: the portable exe.
    page: Option<String>,
    /// It fixes a critical security problem.
    critical: bool,
    /// Older than this version: only found when asked for.
    older: bool,
    /// It reads the notes of this version.
    same_schema: bool,
}

/// pacman at work.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    version: String,
    /// What it said so far.
    lines: Vec<String>,
}

/// What is asked on the way to another channel or over many versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Nightly changes something deep: a backup first?
    Join,
    /// Going back installs an older version.
    Warn,
    /// The stable version cannot read these notes yet.
    Schema,
    /// Going back: a backup first?
    Backup,
    /// Two versions or more at once: a backup first?
    BigJump,
    /// The stable version is downloaded.
    Going,
    Failed,
}

pub struct Updates {
    from: Arc<dyn Source>,
    package: own::Package,
    /// Nightlies are built for this system.
    channels: bool,
    started: bool,
    /// The newer version found, downloaded or not.
    ready: Option<Update>,
    /// Its file, downloaded and checked.
    file: Option<Arc<[u8]>>,
    /// It is in place, and runs once the app starts again.
    installed: bool,
    installing: bool,
    run: Option<Run>,
    /// How far the download is, while it runs.
    progress: Option<Progress>,
    /// The card was closed: it comes back on the next start.
    dismissed: bool,
    checking: bool,
    /// The last check found nothing newer.
    up_to_date: bool,
    /// Why the last check, download or install failed.
    error: Option<Shown>,
    /// A critical fix that waits for an answer.
    critical: Option<Update>,
    step: Option<Step>,
    /// The stable version to go back to.
    target: Option<Update>,
    looked_at: Option<SystemTime>,
    looking: Task<()>,
    telling: Task<()>,
}

struct Shared(Entity<Updates>);

impl Global for Shared {}

fn failed(kind: &'static str, err: impl std::fmt::Display) -> Failure {
    Failure::new(kind, err.to_string())
}

/// The updates, for every window.
pub fn updates(cx: &App) -> Entity<Updates> {
    cx.global::<Shared>().0.clone()
}

/// Whether this build has updates: a numbered release or a nightly, with a
/// key to check them.
pub fn here() -> bool {
    !own::key().is_empty() && list::here().is_some()
}

/// Nightly versions can be chosen here.
pub fn has_channels() -> bool {
    cfg!(target_os = "linux") && here()
}

/// Whether the system can tell of a new version: the portable exe is not
/// known to it, so it would not show who says it.
pub fn can_notify() -> bool {
    own::package() != own::Package::Portable
}

/// Whether the Arch package brought this program.
#[cfg(target_os = "linux")]
pub fn by_pacman() -> bool {
    own::package() == own::Package::Pacman
}

/// Whether a nightly runs.
fn is_nightly(version: &str) -> bool {
    version.starts_with("nightly-")
}

/// Whether what an unlocked value holds is still sound: numbers and lines,
/// whatever stopped while it was held.
fn held<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Makes the updates, after the hub. They look for a version once the notes
/// open.
pub fn init(cx: &mut App) {
    // known before an update can replace the file
    let _ = own::program();
    let updates = cx.new(|_| Updates::new(Arc::new(System), own::package(), has_channels()));
    follow_build(cx);
    cx.set_global(Shared(updates.clone()));
    if !here() {
        return;
    }
    cx.subscribe(&hub(cx), move |hub, event, cx| {
        if *event == HubEvent::Stage && *hub.read(cx).stage() == Stage::Open {
            updates.update(cx, Updates::start);
        }
    })
    .detach();
}

/// Until a channel is chosen, a nightly follows Nightly.
pub fn follow_build(cx: &mut App) {
    if is_nightly(own::version()) && !prefs(cx).channel_asked {
        settings::change(cx, |prefs| prefs.channel = Channel::Nightly);
    }
}

/// Saves what is typed in every window and the settings, or says why a note
/// could not be: it is only here, so the app must stay.
fn save_all(cx: &mut App) -> Result<(), Shown> {
    settings::write_now(cx);
    hub(cx).update(cx, Hub::save_all)
}

impl Updates {
    fn new(from: Arc<dyn Source>, package: own::Package, channels: bool) -> Self {
        Self {
            from,
            package,
            channels,
            started: false,
            ready: None,
            file: None,
            installed: false,
            installing: false,
            run: None,
            progress: None,
            dismissed: false,
            checking: false,
            up_to_date: false,
            error: None,
            critical: None,
            step: None,
            target: None,
            looked_at: None,
            looking: Task::ready(()),
            telling: Task::ready(()),
        }
    }

    /// The system's package manager brings the updates.
    pub fn elsewhere(&self) -> bool {
        self.package == own::Package::System
    }

    /// The list this device follows.
    fn channel(&self, cx: &App) -> Channel {
        if self.channels {
            prefs(cx).channel
        } else {
            Channel::Stable
        }
    }

    // --- looking

    /// Looks now, and every few hours after, once a run.
    fn start(&mut self, cx: &mut Context<Self>) {
        if self.started || self.elsewhere() {
            return;
        }
        self.started = true;
        self.look(cx).detach();
        self.looking = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(EVERY).await;
                let looked = this.update(cx, |this, cx| this.look(cx).detach());
                if looked.is_err() {
                    return;
                }
            }
        });
    }

    /// A window is used again.
    pub fn back(&mut self, cx: &mut Context<Self>) {
        // a clock set back counts as no time at all
        let since = self.looked_at.and_then(|at| at.elapsed().ok());
        if since.is_some_and(|since| since > AWAY) {
            self.look(cx).detach();
        }
    }

    fn latest(
        &self,
        channel: Channel,
        back: bool,
        cx: &App,
    ) -> Task<Result<Option<Update>, Failure>> {
        let from = self.from.clone();
        cx.background_executor()
            .spawn(async move { from.latest(channel, back) })
    }

    /// Reads the list, downloading nothing. A failure stays silent: the next
    /// look tries again.
    fn look(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.looked_at = Some(SystemTime::now());
        if !prefs(cx).update_checks {
            return Task::ready(());
        }
        let channel = self.channel(cx);
        let latest = self.latest(channel, false, cx);
        cx.spawn(async move |this, cx| {
            let Ok(update) = latest.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.channel(cx) == channel {
                    this.found(update, cx);
                }
            });
        })
    }

    /// Looks now, since the person asked.
    pub fn check(&mut self, cx: &mut Context<Self>) -> Task<()> {
        if self.elsewhere() || self.checking {
            return Task::ready(());
        }
        self.checking = true;
        self.up_to_date = false;
        self.error = None;
        cx.notify();
        let channel = self.channel(cx);
        let latest = self.latest(channel, false, cx);
        cx.spawn(async move |this, cx| {
            let latest = latest.await;
            let _ = this.update(cx, |this, cx| {
                this.checking = false;
                cx.notify();
                if this.channel(cx) != channel {
                    return;
                }
                match latest {
                    Ok(update) => this.found(update, cx),
                    Err(err) => this.error = Some(shown(&err, "UPDATE")),
                }
            });
        })
    }

    /// What the list offers. The same version keeps its file.
    fn found(&mut self, update: Option<Update>, cx: &mut Context<Self>) {
        cx.notify();
        // the one being put in is no longer to be changed
        if self.installing || self.progress.is_some() {
            return;
        }
        let version = |update: &Option<Update>| update.as_ref().map(|own| own.version.clone());
        if version(&update) != version(&self.ready) {
            self.file = None;
            self.installed = false;
        }
        self.up_to_date = update.is_none();
        self.ready.clone_from(&update);
        let Some(update) = update else {
            return;
        };
        if update.critical && prefs(cx).critical_refused.as_ref() != Some(&update.version) {
            self.critical = Some(update.clone());
        }
        self.notify(&update, cx);
    }

    /// Says it outside of the app, when that is wanted.
    fn notify(&self, update: &Update, cx: &mut Context<Self>) {
        let own = prefs(cx);
        let state = Telling {
            on: can_notify() && own.update_notifications,
            in_front: cx.active_window().is_some(),
            notified: own.update_notified.as_deref(),
            skipped: own.update_skipped.as_deref(),
        };
        if !worth_telling(update, &state) {
            return;
        }
        let version = update.version.clone();
        let body = if update.critical {
            t("appUpdate.criticalTitle")
        } else {
            fill("appUpdate.out", &[("version", &version)])
        };
        settings::change(cx, |prefs| prefs.update_notified = Some(version));
        cx.show_system_notification(SystemNotification {
            tag: "update".into(),
            title: app_brand::DISPLAY_NAME.into(),
            body,
            actions: Vec::new(),
        });
    }

    // --- the card

    /// The version found has its card: not closed for this start, not
    /// skipped, not asked in the middle of the window.
    fn offered(&self, cx: &App) -> bool {
        self.ready.as_ref().is_some_and(|ready| {
            !self.dismissed
                && self.critical.is_none()
                && prefs(cx).update_skipped.as_ref() != Some(&ready.version)
        })
    }

    /// The card waits for the next start.
    fn wait(&mut self, cx: &mut Context<Self>) {
        self.dismissed = true;
        cx.notify();
    }

    /// The card of this version comes back no more, the next version's does.
    /// Never for a critical fix, which can only wait. The settings still
    /// offer it.
    fn skip(&mut self, cx: &mut Context<Self>) {
        let Some(ready) = &self.ready else {
            return;
        };
        if ready.critical {
            return self.wait(cx);
        }
        let version = ready.version.clone();
        settings::change(cx, |prefs| prefs.update_skipped = Some(version));
        cx.notify();
    }

    // --- downloading and installing

    /// Says how far something is while it works, from what its thread left in
    /// `far`.
    fn tell<T: Clone + Send + 'static>(
        &mut self,
        far: &Arc<Mutex<T>>,
        cx: &mut Context<Self>,
        show: fn(&mut Self, T),
    ) {
        let far = far.clone();
        self.telling = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TELL_EVERY).await;
                let now = held(&far).clone();
                let told = this.update(cx, |this, cx| {
                    show(this, now);
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        });
    }

    /// Downloads the version found. One cut short goes on from where it
    /// stopped on the next try.
    fn download(&mut self, cx: &mut Context<Self>) -> Task<()> {
        if self.ready.is_none() || self.progress.is_some() {
            return Task::ready(());
        }
        self.error = None;
        self.progress = Some((0, None));
        cx.notify();
        let far = Arc::new(Mutex::new((0, None)));
        self.tell(&far, cx, |this, now| this.progress = Some(now));
        let (from, channel) = (self.from.clone(), self.channel(cx));
        let file = cx
            .background_executor()
            .spawn(async move { from.download(channel, false, &mut |now| *held(&far) = now) });
        cx.spawn(async move |this, cx| {
            let file = file.await;
            let _ = this.update(cx, |this, cx| {
                this.telling = Task::ready(());
                this.progress = None;
                cx.notify();
                if this.channel(cx) != channel {
                    return;
                }
                match file {
                    Ok(Some((update, file))) => {
                        this.ready = Some(update);
                        this.file = Some(file.into());
                    }
                    Ok(None) => (this.ready, this.file) = (None, None),
                    Err(err) => this.error = Some(shown(&err, "DOWNLOAD")),
                }
            });
        })
    }

    /// The button of the card and of the settings: downloads the version
    /// found, installs it on the next press, and starts it when it is only
    /// in place. Over two versions or more a backup is asked for first.
    pub fn press(&mut self, cx: &mut Context<Self>) {
        let jump = self
            .ready
            .as_ref()
            .is_some_and(|ready| words::is_big_jump(&ready.version, own::version()));
        if jump && !self.installed {
            self.show(Step::BigJump, cx);
        } else {
            self.install(cx).detach();
        }
    }

    fn install(&mut self, cx: &mut Context<Self>) -> Task<()> {
        let Some(ready) = self.ready.clone() else {
            return Task::ready(());
        };
        if self.installing {
            return Task::ready(());
        }
        if let Some(page) = &ready.page {
            cx.open_url(page);
            return Task::ready(());
        }
        let Some(file) = self.file.clone() else {
            return self.download(cx);
        };
        self.error = None;
        self.installing = true;
        cx.notify();
        if self.installed {
            self.leave(cx);
            return Task::ready(());
        }
        let done = self.put_in(file, ready.version, cx);
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(err) = done {
                    // nothing changed: the same file can be tried again
                    this.error = Some(shown(&err, "INSTALL"));
                    this.installing = false;
                    cx.notify();
                }
            });
        })
    }

    /// Puts a checked file in this program's place and leaves. Everything is
    /// saved first: the installer ends an app it finds running.
    fn put_in(
        &mut self,
        file: Arc<[u8]>,
        version: String,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), Failure>> {
        if !self.saved(cx) {
            return Task::ready(Ok(()));
        }
        let lines = Arc::new(Mutex::new(Vec::<String>::new()));
        if self.package == own::Package::Pacman {
            self.run = Some(Run {
                version: version.clone(),
                lines: Vec::new(),
            });
            self.tell(&lines, cx, |this, lines| {
                if let Some(run) = &mut this.run {
                    run.lines = lines;
                }
            });
        }
        // an import or a backup under way ends first
        let notes = hub(cx).read(cx).notes();
        let alone = cx.background_executor().spawn(async move {
            drop(notes.as_ref().map(Notes::alone));
        });
        let from = self.from.clone();
        cx.spawn(async move |this, cx| {
            alone.await;
            let hold = this.update(cx, |this, cx| {
                // typed or begun while it waited
                if hub(cx).read(cx).held() {
                    this.stays(cx);
                    return None;
                }
                // the window stays too: pacman stops half way without its app
                this.saved(cx).then(|| hub(cx).read(cx).hold())
            });
            let Ok(Some(hold)) = hold else {
                return Ok(());
            };
            let done = cx.background_executor().spawn(async move {
                from.install(&file, &version, &|line| held(&lines).push(line.to_owned()))
            });
            let done = done.await;
            drop(hold);
            let _ = this.update(cx, |this, cx| {
                this.telling = Task::ready(());
                if done.is_ok() {
                    this.installed = true;
                    this.leave(cx);
                } else {
                    this.run = None;
                }
                cx.notify();
            });
            done
        })
    }

    /// Whether everything is saved. What could not be is said, and nothing
    /// is put in.
    fn saved(&mut self, cx: &mut Context<Self>) -> bool {
        let Err(error) = save_all(cx) else {
            return true;
        };
        self.stays(cx);
        self.step = None;
        self.error = Some(error);
        false
    }

    /// Saves again, for what was typed meanwhile, and ends this version. The
    /// Windows installer starts the next one, else it starts from here once
    /// this process is gone.
    fn leave(&mut self, cx: &mut Context<Self>) {
        // a new recovery key shows, or the notes are being encrypted
        if hub(cx).read(cx).held() {
            return self.stays(cx);
        }
        if !self.saved(cx) {
            return;
        }
        let next = match self.package {
            own::Package::AppImage => own::appimage(),
            _ => own::program().map(std::path::Path::to_owned),
        };
        if self.package == own::Package::Installer {
            cx.quit();
        } else {
            if let Some(next) = next {
                cx.set_restart_path(next);
            }
            // or the next one hands over to this one, which is leaving
            crate::let_go(cx);
            cx.defer(App::restart);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LEAVES_WITHIN).await;
            let _ = this.update(cx, |this, cx| {
                this.stays(cx);
                let err = Failure::new("update", "the app did not start again");
                this.error = Some(shown(&err, "RESTART"));
                cx.notify();
            });
        })
        .detach();
    }

    /// The version is in place and the app is still here: the card offers to
    /// start it.
    fn stays(&mut self, cx: &mut Context<Self>) {
        self.installing = false;
        self.run = None;
        if self.step == Some(Step::Going) {
            self.step = None;
        }
        cx.notify();
    }

    // --- a critical fix

    /// "Update now": found and downloaded when it is not yet, then installed,
    /// as the person said yes.
    fn update_critical(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Ok(found) = this.update(cx, |this, cx| {
                if this.ready.is_none() {
                    this.check(cx)
                } else {
                    Task::ready(())
                }
            }) else {
                return;
            };
            found.await;
            let Ok(downloaded) = this.update(cx, |this, cx| {
                let page = this.ready.as_ref().is_some_and(|own| own.page.is_some());
                if page || this.file.is_some() {
                    Task::ready(())
                } else {
                    this.download(cx)
                }
            }) else {
                return;
            };
            downloaded.await;
            let _ = this.update(cx, |this, cx| {
                let page = this.ready.as_ref().is_some_and(|own| own.page.is_some());
                if page || this.file.is_some() {
                    this.install(cx).detach();
                }
            });
        })
        .detach();
    }

    /// "Don't update", confirmed: this version is not asked again.
    fn refuse_critical(&mut self, cx: &mut Context<Self>) {
        if let Some(critical) = self.critical.take() {
            settings::change(cx, |prefs| {
                prefs.critical_refused = Some(critical.version);
            });
            cx.notify();
        }
    }

    // --- the channels

    /// A nightly or a beta runs and Stable is chosen: nothing comes until a
    /// stable version is newer.
    fn waits_for_stable(&self, version: &str, cx: &App) -> bool {
        self.channel(cx) == Channel::Stable && (version.contains("-beta.") || is_nightly(version))
    }

    fn show(&mut self, step: Step, cx: &mut Context<Self>) {
        self.error = None;
        self.step = Some(step);
        cx.notify();
    }

    fn close_step(&mut self, cx: &mut Context<Self>) {
        self.step = None;
        cx.notify();
    }

    /// The person chose a channel. What the other list offered goes, and the
    /// new one is read, unless a version of it is on its way already.
    fn set_channel(&mut self, next: Channel, look: bool, cx: &mut Context<Self>) {
        let same = prefs(cx).channel == next;
        settings::change(cx, |prefs| {
            prefs.channel_asked = true;
            if !same {
                prefs.channel = next;
                // the welcome greets whoever joins, again if they had left
                if next == Channel::Nightly {
                    prefs.beta_welcomed = false;
                }
            }
        });
        if same {
            return;
        }
        (self.ready, self.file, self.critical) = (None, None, None);
        (self.installed, self.up_to_date) = (false, false);
        self.error = None;
        if look && self.started {
            self.look(cx).detach();
        }
        cx.notify();
    }

    /// The switch in the settings: joins Nightly or leaves it, asking what
    /// has to be asked first.
    pub fn choose(&mut self, next: Channel, cx: &mut Context<Self>) {
        self.choose_from(next, own::version(), cx).detach();
    }

    fn choose_from(
        &mut self,
        next: Channel,
        version: &'static str,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        if next == Channel::Nightly {
            if prefs(cx).channel == Channel::Nightly {
                self.set_channel(next, true, cx);
                return Task::ready(());
            }
            let latest = self.latest(Channel::Nightly, false, cx);
            return cx.spawn(async move |this, cx| {
                let gentle = latest
                    .await
                    .is_ok_and(|found| joins_gently(found.as_ref(), version));
                let _ = this.update(cx, |this, cx| {
                    if gentle {
                        this.join(cx);
                    } else {
                        this.show(Step::Join, cx);
                    }
                });
            });
        }
        let early = version.contains("-beta.") || is_nightly(version);
        if !early {
            self.set_channel(Channel::Stable, true, cx);
            return Task::ready(());
        }
        let latest = self.latest(Channel::Stable, true, cx);
        cx.spawn(async move |this, cx| {
            // a list that was not read waits, as without a way back
            let found = latest.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| match leaving(found.as_ref()) {
                Leaving::Wait => this.set_channel(Channel::Stable, true, cx),
                Leaving::Schema => this.show(Step::Schema, cx),
                Leaving::Back => {
                    this.target = found;
                    this.show(Step::Warn, cx);
                }
            });
        })
    }

    fn join(&mut self, cx: &mut Context<Self>) {
        self.step = None;
        self.set_channel(Channel::Nightly, false, cx);
        self.check(cx).detach();
    }

    /// The backup is made, or skipped: on to what it was asked for.
    fn proceed(&mut self, cx: &mut Context<Self>) {
        match self.step {
            Some(Step::Join) => self.join(cx),
            Some(Step::BigJump) => {
                self.step = None;
                self.install(cx).detach();
            }
            Some(Step::Backup) => self.go_back(cx).detach(),
            _ => {}
        }
    }

    /// Downloads the stable version, an older one, and installs it. The
    /// channel changes only once it is downloaded.
    fn go_back(&mut self, cx: &mut Context<Self>) -> Task<()> {
        self.show(Step::Going, cx);
        let from = self.from.clone();
        let file = cx
            .background_executor()
            .spawn(async move { from.download(Channel::Stable, true, &mut |_| {}) });
        cx.spawn(async move |this, cx| {
            let file = file.await.and_then(|file| {
                file.ok_or_else(|| Failure::new("update", "the stable version was not found"))
            });
            let done = this.update(cx, |this, cx| match file {
                Ok((update, file)) => {
                    let version = update.version.clone();
                    this.target = Some(update.clone());
                    // without a look, which would drop the older version
                    this.set_channel(Channel::Stable, false, cx);
                    let file: Arc<[u8]> = file.into();
                    // offered to be started when the app cannot leave
                    (this.ready, this.file) = (Some(update), Some(file.clone()));
                    this.installing = true;
                    this.put_in(file, version, cx)
                }
                Err(err) => Task::ready(Err(err)),
            });
            let Ok(done) = done else {
                return;
            };
            if let Err(err) = done.await {
                let _ = this.update(cx, |this, cx| {
                    this.installing = false;
                    (this.ready, this.file) = (None, None);
                    this.show(Step::Failed, cx);
                    this.error = Some(shown(&err, "STABLE"));
                });
            }
        })
    }
}

/// What picking Stable on a nightly leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaving {
    /// Stable caught up, or its list was not read: the channel changes and
    /// the next stable version comes on its own.
    Wait,
    /// The stable version cannot read these notes, it has to wait.
    Schema,
    /// An older one can be installed over this one.
    Back,
}

fn leaving(found: Option<&Update>) -> Leaving {
    match found {
        Some(found) if !found.older => Leaving::Wait,
        Some(found) if !found.same_schema => Leaving::Schema,
        Some(_) => Leaving::Back,
        None => Leaving::Wait,
    }
}

/// Nightly needs no backup first: none is newer, or it reads the same notes
/// and is one version ahead at most.
fn joins_gently(nightly: Option<&Update>, version: &str) -> bool {
    nightly.is_none_or(|found| found.same_schema && !words::is_big_jump(&found.version, version))
}

/// What a notification depends on.
struct Telling<'a> {
    on: bool,
    /// A window of the app has the keys: its card says it already.
    in_front: bool,
    notified: Option<&'a str>,
    skipped: Option<&'a str>,
}

/// Once for each version, and never for one that was skipped. A critical fix
/// is told even then: the window that asks may be out of sight.
fn worth_telling(update: &Update, state: &Telling<'_>) -> bool {
    let version = Some(update.version.as_str());
    state.on
        && !state.in_front
        && state.notified != version
        && (update.critical || state.skipped != version)
}
