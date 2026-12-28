// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the windows know of both syncs, as their threads tell it, and what
//! they ask of them.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use app_core::sync::files::Moving;
use gpui_kit::{App, AppContext, Entity, EventEmitter, Global, SharedString, Task};

use super::account::{self, Server};
use super::local::{DeviceState, Local, LocalDevice, LocalStatus};
use super::settings::{self, Known};
use super::sign_in::SignInError;
use super::{News, Standing, Sync, SyncStatus, files};
use crate::hub::{Hub, HubEvent, Stage, hub};
use crate::session::{Failure, Notes};
use crate::settings::{Prefs, prefs};
use crate::text::{fill, t};

/// The threads that sync. Cheap to clone, for whatever waits on them.
#[derive(Clone)]
pub struct Engines {
    pub server: Sync,
    pub local: Local,
}

impl Engines {
    /// Brings a file that is not here, from the server or a paired device.
    /// Waits for it.
    fn fetch(&self, sha256: &str) -> Result<(), Failure> {
        let linked = self.server.notes.quietly(|s| s.store.server_linked())?;
        if linked {
            files::fetch(&self.server, sha256)?;
        } else {
            self.local.fetch(sha256)?;
        }
        self.server.tell(News::FilesArrived);
        Ok(())
    }
}

/// A sign-in through the browser or with a code ended.
pub struct SignInEnded(pub Result<(), SignInError>);

pub struct Syncing {
    /// `None` until the notes are found.
    engines: Option<Engines>,
    pub server: SyncStatus,
    pub local: LocalStatus,
    /// The files on their way, the one moving first.
    pub moving: Vec<Moving>,
    pub(super) known: Known,
    /// The servers asked who they are of late, by the address typed.
    asked: HashMap<String, (Instant, Server)>,
}

impl EventEmitter<SignInEnded> for Syncing {}

struct Shared(Entity<Syncing>);

impl Global for Shared {}

/// What is known of the syncs. After [`init`].
pub fn syncing(cx: &App) -> Entity<Syncing> {
    cx.global::<Shared>().0.clone()
}

/// The same where the app may run without: a Markdown file open alone.
pub(super) fn try_syncing(cx: &App) -> Option<Entity<Syncing>> {
    cx.try_global::<Shared>().map(|shared| shared.0.clone())
}

pub fn engines(cx: &App) -> Option<Engines> {
    try_syncing(cx)?.read(cx).engines.clone()
}

/// Before any window, with the hub.
pub fn init(cx: &mut App) {
    let syncing = cx.new(|_| Syncing {
        engines: None,
        server: SyncStatus::off(),
        local: LocalStatus::default(),
        moving: Vec::new(),
        known: Known::new(),
        asked: HashMap::new(),
    });
    cx.set_global(Shared(syncing));
}

/// Starts the threads, once the notes are found. They are idle until the
/// notes open.
pub fn start(notes: &Notes, hub: &Entity<Hub>, cx: &mut App) {
    // a test of the hub runs on a clock of its own, which threads beside it
    // would upset, and never listens on the network
    if cfg!(test) {
        return;
    }
    let Some(syncing) = try_syncing(cx).filter(|own| own.read(cx).engines.is_none()) else {
        return;
    };
    let (tell, told) = async_channel::unbounded();
    let server = Sync::new(notes.clone(), tell);
    let used = server.clone();
    notes.on_use(move || used.kick());
    let local = Local::start(&server);
    server.start();
    syncing.update(cx, |own, _| own.engines = Some(Engines { server, local }));
    cx.subscribe(hub, |hub, event, cx| {
        if *event == HubEvent::Stage {
            let open = *hub.read(cx).stage() == Stage::Open;
            if let Some(engines) = engines(cx) {
                if open {
                    engines.server.now();
                } else {
                    engines.server.nudge();
                }
            }
            if open {
                settings::take(cx);
            }
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        while let Ok(first) = told.recv().await {
            // a first sync says that notes changed many times a second:
            // what came since is shown at once
            let mut all = vec![first];
            while let Ok(more) = told.try_recv() {
                all.push(more);
            }
            cx.update(|cx| heard(all, cx));
        }
    })
    .detach();
}

fn heard(all: Vec<News>, cx: &mut App) {
    let own = syncing(cx);
    let (mut changed, mut files) = (false, false);
    own.update(cx, |own, cx| {
        for news in all {
            match news {
                News::Changed => changed = true,
                News::FilesArrived => files = true,
                News::Moving(moving) => own.moving = moving,
                News::Server(status) => own.server = status,
                News::Local(status) => own.local = status,
                News::SignedIn(ended) => cx.emit(SignInEnded(ended)),
            }
        }
        cx.notify();
    });
    follow(cx);
    if changed {
        // the order of the list may be another one
        settings::take(cx);
        hub(cx).update(cx, Hub::changed);
    }
    if files {
        hub(cx).update(cx, Hub::files_arrived);
    }
}

/// Edits of other devices show in the open note as they come: always with
/// paired devices, with a server when its admin and the person want it.
fn follow(cx: &mut App) {
    let Some(own) = try_syncing(cx) else {
        return;
    };
    let own = own.read(cx);
    let server = own.server.state != Standing::Off && own.server.coediting && prefs(cx).coediting;
    let follows = server || !own.local.devices.is_empty();
    hub(cx).update(cx, |hub, cx| hub.follow_edits(follows, cx));
}

/// The settings changed from `before`.
pub fn chosen(before: &Prefs, cx: &mut App) {
    settings::send(before, cx);
    follow(cx);
}

/// Someone is back at the window: that is when the changes of other devices
/// are wanted, rather than at the next minute.
pub fn came_back(cx: &App) {
    let Some(own) = try_syncing(cx) else {
        return;
    };
    let own = own.read(cx);
    if own.server.state != Standing::Off
        && let Some(engines) = &own.engines
    {
        engines.server.now();
    }
}

/// Syncs now, with whatever there is to sync with. False with nothing.
pub fn sync_now(cx: &App) -> bool {
    let Some(own) = try_syncing(cx) else {
        return false;
    };
    let own = own.read(cx);
    let Some(engines) = &own.engines else {
        return false;
    };
    let (linked, paired) = (
        own.server.state != Standing::Off,
        !own.local.devices.is_empty(),
    );
    if linked {
        engines.server.now();
    }
    if paired {
        engines.local.now();
    }
    linked || paired
}

/// Runs what waits for the network or another device, on a thread of its
/// own: it would keep others of the pool waiting. `None` when the thread did
/// not start or stopped short.
pub fn apart<T: Send + 'static>(
    run: impl FnOnce() -> T + Send + 'static,
) -> impl Future<Output = Option<T>> {
    let (tell, told) = async_channel::bounded(1);
    let started = std::thread::Builder::new()
        .name("sync-asked".into())
        .spawn(move || {
            let _ = tell.try_send(run());
        });
    if let Err(err) = started {
        eprintln!("no thread for the sync: {err}");
    }
    async move { told.recv().await.ok() }
}

/// How long what a server said of itself is good: pressing Continue again
/// does not ask it again.
const ASKED_FOR: Duration = Duration::from_mins(1);

/// Asks the server at `address` who it is.
pub fn ask_server(address: &str, cx: &App) -> Task<Result<Server, SignInError>> {
    let syncing = syncing(cx);
    let (address, key) = (address.to_owned(), address.trim().to_lowercase());
    let known = syncing.read(cx).asked.get(&key);
    if let Some((_, server)) = known.filter(|(at, _)| at.elapsed() < ASKED_FOR) {
        return Task::ready(Ok(server.clone()));
    }
    let answer = apart(move || account::check(&address));
    cx.spawn(async move |cx| {
        let stopped = || Err(SignInError::new("internal", "the check stopped short"));
        let server = answer.await.unwrap_or_else(stopped)?;
        syncing.update(cx, |own, _| {
            own.asked.insert(key, (Instant::now(), server.clone()));
        });
        Ok(server)
    })
}

/// Makes sure that a file a note uses is on this device, and brings it when
/// it is not.
pub fn bring(notes: &Notes, sha256: &str, cx: &App) -> Task<Result<(), Failure>> {
    let (notes, sha256, engines) = (notes.clone(), sha256.to_owned(), engines(cx));
    cx.spawn(async move |cx| {
        let (own, sha) = (notes, sha256.clone());
        let here = cx
            .background_executor()
            .spawn(async move { own.quietly(|s| s.blobs.has(&sha)) })
            .await?;
        if here {
            return Ok(());
        }
        let away = || Failure::new("notSynced", "the file is not on this device yet");
        let engines = engines.ok_or_else(away)?;
        let brought = apart(move || engines.fetch(&sha256)).await;
        brought.unwrap_or_else(|| Err(Failure::new("internal", "the fetch stopped short")))
    })
}

/// What is wrong with sync, for the sign over the list: only what someone has
/// to look at.
pub fn trouble(own: &Syncing) -> Option<(Standing, SharedString)> {
    let state = own.server.state;
    if matches!(
        state,
        Standing::SignedOut | Standing::Offline | Standing::Error
    ) {
        return Some((state, t(state.key())));
    }
    let (key, device) = wrong_device(&own.local.devices)?;
    Some((Standing::Error, fill(key, &[("name", &device.name)])))
}

fn wrong_device(devices: &[LocalDevice]) -> Option<(&'static str, &LocalDevice)> {
    [
        (DeviceState::UpdateThis, "local.status.updateThis"),
        (DeviceState::NeedsUpdate, "local.status.needsUpdate"),
        (DeviceState::ClockOff, "local.status.clockOff"),
    ]
    .iter()
    .find_map(|(state, key)| {
        let device = devices.iter().find(|device| device.state == *state)?;
        Some((*key, device))
    })
}

/// The one line for the whole of it, as the row of the settings says it.
/// `None` with nothing to sync with.
pub fn summary(own: &Syncing) -> Option<SharedString> {
    if own.server.state != Standing::Off {
        return Some(t(own.server.state.key()));
    }
    let devices = &own.local.devices;
    if devices.is_empty() {
        return None;
    }
    let of = |state: DeviceState| devices.iter().find(|device| device.state == state);
    let said = |key: &str, device: &LocalDevice| fill(key, &[("name", &device.name)]);
    let line = if let Some((key, device)) = wrong_device(devices) {
        said(key, device)
    } else if let Some(device) = devices.iter().find(|device| device.blocked) {
        said("local.status.unreachable", device)
    } else if let Some(device) = of(DeviceState::Syncing) {
        said("local.status.syncing", device)
    } else if let Some(device) = of(DeviceState::Waiting) {
        said("local.status.waiting", device)
    } else {
        t("local.status.synced")
    };
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(name: &str, state: DeviceState, blocked: bool) -> LocalDevice {
        LocalDevice {
            key: name.into(),
            name: name.into(),
            platform: "linux".into(),
            version: "0.9.0".into(),
            last_sync_at: None,
            state,
            detail: None,
            clock_off: None,
            blocked,
        }
    }

    fn with(devices: Vec<LocalDevice>, state: Standing) -> Syncing {
        Syncing {
            engines: None,
            server: SyncStatus {
                state,
                ..SyncStatus::off()
            },
            local: LocalStatus {
                devices,
                ..LocalStatus::default()
            },
            moving: Vec::new(),
            known: Known::new(),
            asked: HashMap::new(),
        }
    }

    #[test]
    fn the_worst_of_the_devices_is_what_is_said() {
        assert_eq!(summary(&with(Vec::new(), Standing::Off)), None);
        let mut devices = vec![
            device("Laptop", DeviceState::Synced, false),
            device("Phone", DeviceState::Waiting, false),
        ];
        let own = with(devices.clone(), Standing::Off);
        assert_eq!(summary(&own).unwrap(), "Waiting for Phone");
        assert_eq!(trouble(&own), None);
        devices.push(device("Desk", DeviceState::Away, true));
        let own = with(devices.clone(), Standing::Off);
        assert_eq!(summary(&own).unwrap(), "Desk is unreachable");
        // a device that is only not there needs no one to look at it
        assert_eq!(trouble(&own), None);
        devices.push(device("Old", DeviceState::NeedsUpdate, false));
        let own = with(devices, Standing::Off);
        assert_eq!(summary(&own).unwrap(), "Old needs an update");
        assert_eq!(trouble(&own).unwrap().1, "Old needs an update");
    }

    #[test]
    fn a_server_says_what_is_wrong_and_nothing_else() {
        assert_eq!(trouble(&with(Vec::new(), Standing::Synced)), None);
        assert_eq!(trouble(&with(Vec::new(), Standing::Pending)), None);
        for state in [Standing::SignedOut, Standing::Offline, Standing::Error] {
            assert_eq!(trouble(&with(Vec::new(), state)).unwrap().0, state);
        }
    }
}
