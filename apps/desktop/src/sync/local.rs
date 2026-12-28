// SPDX-License-Identifier: AGPL-3.0-or-later

//! Sync with this person's other devices on the same network (`app-peer`),
//! wired to the open notes. A watcher thread starts and stops the node as the
//! notes open and lock. The node itself follows what is written here.
//!
//! Notes use a server or paired devices, never both: pairing is refused while
//! a server is linked, and signing in while a device is paired.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use app_core::blobs::BlobStore;
use app_core::store::{PeerDevice, Store};
use app_peer::{Host, Live, Me, Node, PairingStatus};

use super::{News, Sync};
use crate::session::Failure;

/// How often the watcher looks while local sync runs (a device paired, or
/// a pairing open): a code's seconds left, devices coming and going.
const WATCH_EVERY: Duration = Duration::from_millis(500);
/// Not running, it waits for a change (a use of the notes, or that they open
/// or lock) and looks at the latest this often.
const WATCH_IDLE: Duration = Duration::from_secs(30);

/// The node's view of the app.
struct LocalHost {
    /// What wakes the watcher, and tells the windows.
    sync: Sync,
    /// The node this is the host of, once it is made.
    local: Arc<OnceLock<Local>>,
}

impl Host for LocalHost {
    fn with<T>(
        &self,
        f: impl FnOnce(&mut Store, &BlobStore) -> app_core::Result<T>,
    ) -> Option<app_core::Result<T>> {
        let mut session = self.sync.notes.session();
        let session = session.as_mut()?;
        Some(f(&mut session.store, &session.blobs))
    }

    fn changed(&self) {
        self.sync.tell(News::Changed);
    }

    fn files_arrived(&self) {
        self.sync.tell(News::FilesArrived);
    }

    fn status_changed(&self) {
        if let Some(local) = self.local.get() {
            local.tell_status();
        }
        // the watcher follows closely while the node runs: it may have just
        // started or stopped
        self.sync.nudge();
    }

    fn fetch_up_to(&self) -> u64 {
        super::files::AUTO_FETCH
    }

    fn default_name(&self) -> String {
        default_name()
    }

    fn clock_agreed(&self) {
        let purged = self.sync.notes.clock_checked();
        if purged.is_ok_and(|n| n > 0) {
            self.changed();
        }
    }
}

/// The computer's name, or what kind of device this is. Asked once.
fn default_name() -> String {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(read_default_name).clone()
}

fn read_default_name() -> String {
    let named = if cfg!(target_os = "linux") {
        std::fs::read_to_string("/proc/sys/kernel/hostname").ok()
    } else if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()
    } else {
        None
    };
    named
        .map(|n| n.trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            if cfg!(windows) {
                "Windows PC"
            } else {
                "Linux computer"
            }
            .to_owned()
        })
}

fn platform() -> &'static str {
    if cfg!(windows) { "windows" } else { "linux" }
}

/// The handle to the sync between devices. Cheap to clone.
#[derive(Clone)]
pub struct Local {
    node: Node<LocalHost>,
    sync: Sync,
    /// The last status told. Held while the next one is worked out: one
    /// that is out of date never comes last.
    told: Arc<Mutex<Option<LocalStatus>>>,
    /// Which showing or hiding of a code was asked for last, see
    /// [`Self::turn`]. Held while one is done.
    turns: Arc<(AtomicU64, Mutex<()>)>,
}

/// How the sync with a paired device stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceState {
    Syncing,
    Synced,
    /// Changes made here that it has not seen.
    Waiting,
    Away,
    NeedsUpdate,
    UpdateThis,
    ClockOff,
    Failed,
}

/// A paired device, for the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalDevice {
    /// Hex of its key.
    pub key: String,
    pub name: String,
    pub platform: String,
    pub version: String,
    pub last_sync_at: Option<i64>,
    pub state: DeviceState,
    /// The other version, or why it failed.
    pub detail: Option<String>,
    /// This device's clock minus the other's, in ms, when they differ.
    pub clock_off: Option<i64>,
    /// Seen but out of reach for a while: a firewall may be in the way.
    pub blocked: bool,
}

/// Where local sync stands.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocalStatus {
    /// The notes are open.
    pub open: bool,
    /// This device's name.
    pub name: String,
    /// A server is linked: local sync is off.
    pub server_linked: bool,
    pub running: bool,
    /// The port this device listens on, for a firewall rule.
    pub port: Option<u16>,
    pub discovery_error: Option<String>,
    pub pairing: Option<Pairing>,
    pub devices: Vec<LocalDevice>,
    /// Devices that forgot this one since it opened, by name.
    pub forgotten_by: Vec<String>,
}

/// A code on show here, or how showing it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pairing {
    /// Six digits, empty once it failed or paired.
    pub code: String,
    pub seconds_left: u64,
    /// `ip:port` for the other device to type when it does not find this one.
    pub address: Option<String>,
    /// `tooManyTries` or `expired`.
    pub failed: Option<&'static str>,
    /// A device has reached this one and tried a code.
    pub reached: bool,
    /// The device that typed the code.
    pub paired: Option<Paired>,
}

/// A device just paired. By its key: two can have the same name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paired {
    pub key: String,
    pub name: String,
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|i| {
            text.get(i..i + 2)
                .and_then(|b| u8::from_str_radix(b, 16).ok())
        })
        .collect()
}

impl Local {
    /// Makes the node and starts its watcher. Once, with the app: it is idle
    /// while the notes are locked or no device is paired.
    pub fn start(sync: &Sync) -> Self {
        let me = Me {
            platform: platform().into(),
            version: app_brand::VERSION.into(),
        };
        let own = Arc::new(OnceLock::new());
        let host = Arc::new(LocalHost {
            sync: sync.clone(),
            local: own.clone(),
        });
        // a test can run as on a network that drops multicast, reaching
        // paired devices at the addresses kept
        let given = std::env::var("APP_NO_DISCOVERY").ok();
        let node = match given.filter(|_| crate::session::tested()).as_deref() {
            // off the network altogether
            Some("loopback") => Node::on_loopback(host, me),
            Some(_) => Node::without_discovery(host, me),
            None => Node::new(host, me),
        };
        let local = Self {
            node,
            sync: sync.clone(),
            told: Arc::default(),
            turns: Arc::default(),
        };
        let _ = own.set(local.clone());
        let this = local.clone();
        std::thread::Builder::new()
            .name("local-sync".into())
            .spawn(move || this.watch())
            .expect("the system starts a thread as the app does");
        local
    }

    /// Tells the windows where local sync stands, when that changed.
    fn tell_status(&self) {
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        let status = self.status();
        if told.as_ref() != Some(&status) {
            *told = Some(status.clone());
            self.sync.tell(News::Local(status));
        }
    }

    pub fn status(&self) -> LocalStatus {
        let live = self.node.status();
        let read = self.sync.notes.quietly(|s| {
            Ok((
                s.store.peer_name()?,
                s.store.server_linked()?,
                s.store.peer_devices()?,
                s.store.peer_last_change()?,
            ))
        });
        let Ok((name, server_linked, devices, last_change)) = read else {
            return LocalStatus {
                name: default_name(),
                ..LocalStatus::default()
            };
        };
        let devices = devices
            .into_iter()
            .filter(PeerDevice::active)
            .map(|d| {
                let key = hex(&d.key);
                let now = live.live.get(&key);
                let behind = last_change.is_some_and(|c| d.last_sync_at.is_none_or(|s| s < c));
                let (state, detail) = match now {
                    Some(Live::Syncing) => (DeviceState::Syncing, None),
                    Some(Live::Synced) => (DeviceState::Synced, None),
                    Some(Live::NeedsUpdate { version }) => {
                        (DeviceState::NeedsUpdate, Some(version.clone()))
                    }
                    Some(Live::UpdateThis { version }) => {
                        (DeviceState::UpdateThis, Some(version.clone()))
                    }
                    Some(Live::ClockOff { .. }) => (DeviceState::ClockOff, None),
                    Some(Live::Failed { error }) => (DeviceState::Failed, Some(error.clone())),
                    None if behind => (DeviceState::Waiting, None),
                    None => (DeviceState::Away, None),
                };
                LocalDevice {
                    blocked: live.blocked.contains(&key),
                    key,
                    name: d.name,
                    platform: d.platform,
                    version: d.version,
                    last_sync_at: d.last_sync_at,
                    state,
                    detail,
                    clock_off: match now {
                        Some(Live::ClockOff { by }) => Some(*by),
                        _ => None,
                    },
                }
            })
            .collect();
        LocalStatus {
            open: true,
            name: name.unwrap_or_else(default_name),
            server_linked,
            running: live.running,
            port: live.port,
            discovery_error: live.discovery_error,
            forgotten_by: live.forgotten_by,
            pairing: live.pairing.map(|p| self.pairing(p)),
            devices,
        }
    }

    fn pairing(&self, own: PairingStatus) -> Pairing {
        Pairing {
            code: own.code,
            seconds_left: own.seconds_left,
            address: own.address,
            failed: own.failed,
            reached: own.reached,
            paired: own.paired.map(|name| self.paired(name)),
        }
    }

    fn paired(&self, name: String) -> Paired {
        Paired {
            key: self.node.last_paired().unwrap_or_default(),
            name,
        }
    }

    /// Follows the notes as they open and lock.
    fn watch(&self) {
        let mut wanted = false;
        let mut ticks = 0u32;
        loop {
            let open = self.sync.notes.is_open();
            if open != wanted {
                wanted = open;
                self.node.set_wanted(wanted);
            }
            // the code's seconds left, a phone that went away, a device that
            // reconnects: the status is told again when it differs
            ticks = ticks.wrapping_add(1);
            let running = self.node.status().running;
            if ticks.is_multiple_of(2) || !running {
                self.tell_status();
            }
            if running {
                std::thread::sleep(WATCH_EVERY);
            } else {
                self.sync.wait_for_change(WATCH_IDLE);
            }
        }
    }

    // --- what the windows ask for. All of it takes a moment or waits for
    // another device: never on the window's thread

    /// Gives this device another name. The others hear it the next time they
    /// connect.
    pub fn rename(&self, name: &str) -> Result<(), Failure> {
        self.sync.notes.quietly(|s| s.store.set_peer_name(name))?;
        self.tell_status();
        Ok(())
    }

    /// Takes a turn for [`Self::show_code`] or [`Self::hide_code`]. They run
    /// on threads of their own, and one that a later turn overtook does
    /// nothing: a window closed and opened again keeps its new code.
    pub fn turn(&self) -> u64 {
        self.turns.0.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// Whether `turn` is still the last one, held while it is done.
    fn in_turn(&self, turn: u64) -> Option<MutexGuard<'_, ()>> {
        // it holds nothing that could be left half done
        let held = self.turns.1.lock().unwrap_or_else(PoisonError::into_inner);
        (self.turns.0.load(Ordering::SeqCst) == turn).then_some(held)
    }

    /// Makes a code for another device to type, in place of an earlier one.
    pub fn show_code(&self, turn: u64) -> Result<String, Failure> {
        let _held = self
            .in_turn(turn)
            .ok_or_else(|| Failure::new("cancelled", "the window was closed"))?;
        let shown = self.node.start_pairing().map_err(peer_error)?;
        self.tell_status();
        Ok(shown.code)
    }

    /// Takes the code away, or what became of it.
    pub fn hide_code(&self, turn: u64) {
        if let Some(_held) = self.in_turn(turn) {
            self.node.cancel_pairing();
            self.tell_status();
        }
    }

    /// Pairs with the device that shows `code`, found by itself or at
    /// `address`.
    pub fn pair(&self, code: &str, address: Option<&str>) -> Result<Paired, Failure> {
        let address = address.filter(|address| !address.trim().is_empty());
        let name = self
            .node
            .pair_with_code(code, address)
            .map_err(peer_error)?;
        self.tell_status();
        Ok(self.paired(name))
    }

    /// Forgets a device: it stops syncing with every device here. The notes
    /// stay.
    pub fn forget(&self, key: &str) -> Result<(), Failure> {
        let key = unhex(key).ok_or_else(|| Failure::new("invalid", "not a device key"))?;
        self.sync.notes.quietly(|s| s.store.peer_forget(&key))?;
        self.node.forget(&key);
        self.tell_status();
        Ok(())
    }

    /// A round with every device now, and another try for those out of reach.
    pub fn now(&self) {
        self.node.sync_now();
    }

    /// Waits for a file a note uses, asked of the devices that are connected.
    pub(super) fn fetch(&self, sha256: &str) -> Result<(), Failure> {
        let blobs = self.sync.notes.quietly(|s| Ok(s.blobs.clone()))?;
        if self.node.want(sha256) {
            // a device answers, or its connection ends: a large file takes
            // what it takes
            while self.node.awaits(sha256) {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        if blobs.has(sha256)? {
            return Ok(());
        }
        Err(Failure::new(
            "notSynced",
            "no paired device that has this file is connected",
        ))
    }
}

fn peer_error(err: app_peer::Error) -> Failure {
    use app_peer::Error as E;
    match err {
        E::WrongCode => Failure::new("wrongCode", err.to_string()),
        E::NotFound => Failure::new("notFound", err.to_string()),
        E::Locked => Failure::new("locked", err.to_string()),
        E::Store(app_core::Error::Invalid(why)) if why == app_core::store::SERVER_LINKED => {
            Failure::new("serverLinked", why)
        }
        E::Store(other) => other.into(),
        other => Failure::new("network", other.to_string()),
    }
}
