// SPDX-License-Identifier: AGPL-3.0-or-later

//! One connection with a paired device: hellos, device lists, then rounds
//! of versions and changes, and files, until one side closes.

use std::time::{Duration, Instant};

use app_core::blobs::sha256_hex;
use app_core::store::PeerDevice;
use app_protocol::local::{DATA_FORMAT, MIN_PROTOCOL, PROTOCOL};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use crate::channel::Channel;
use crate::node::{Live, Shared};
use crate::wire::{self, Device, Doc, Incoming, Msg};
use crate::{Error, Host, store};

/// Changes per message, about.
const BATCH: usize = 4 * 1024 * 1024;
/// Changes taken in at once, and documents loaded. The app waits for its notes meanwhile: a first
/// sync brings thousands, and lets it have them now and then. What comes of
/// an edit is far below this, and stays whole.
const TAKEN_DOCS: usize = 64;
const TAKEN_BYTES: usize = 512 * 1024;
const BREATH: Duration = Duration::from_millis(2);
/// A quiet connection says it is still there this often.
const PING_EVERY: Duration = Duration::from_secs(30);
/// Nothing at all for this long and the other side is gone.
const SILENT_FOR: Duration = Duration::from_secs(75);
/// Writes come in bursts (an import, a note and its tags): a round starts
/// this long after the first of them.
pub(crate) const SETTLE: Duration = Duration::from_millis(500);
/// A connection asked to show it still answers has this long to.
const PROBE_FOR: Duration = Duration::from_secs(5);

/// The other side's hello.
pub(crate) struct Hello {
    pub name: String,
    pub platform: String,
    pub version: String,
    pub min_protocol: u32,
    pub protocol: u32,
    pub format: u32,
    pub port: Option<u16>,
    /// The other's clock in its hello, `None` from an older device.
    pub time: Option<i64>,
    /// This device's clock before its hello went and after the other's
    /// came: the other's time, taken in between, falls in there.
    pub asked: (i64, i64),
}

/// Sends this device's hello and reads the other's.
pub(crate) fn hellos<H: Host>(shared: &Shared<H>, ch: &mut Channel) -> Result<Hello, Error> {
    let before = shared.host.now();
    let name =
        store(&*shared.host, |s, _| s.peer_name())?.unwrap_or_else(|| shared.host.default_name());
    ch.send(&wire::encode(&Msg::Hello {
        name,
        platform: shared.me.platform.clone(),
        version: shared.me.version.clone(),
        min_protocol: MIN_PROTOCOL,
        protocol: PROTOCOL,
        format: DATA_FORMAT,
        port: shared.port(),
        time: Some(shared.host.now()),
    }))?;
    let answer = ch.recv()?;
    let after = shared.host.now();
    match wire::decode(&answer)? {
        Incoming::Msg(Msg::Hello {
            name,
            platform,
            version,
            min_protocol,
            protocol,
            format,
            port,
            time,
        }) => Ok(Hello {
            name,
            platform,
            version,
            min_protocol,
            protocol,
            format,
            port,
            time,
            asked: (before, after),
        }),
        Incoming::Msg(Msg::Bye { reason }) if reason == "server" => Err(Error::Handshake(
            "the other device syncs with a server".into(),
        )),
        Incoming::Msg(Msg::Bye { reason }) if reason == FORGOTTEN => Err(Error::Forgotten),
        _ => Err(Error::Protocol("no hello")),
    }
}

/// The goodbye a device says to one it forgot, when that one calls.
pub(crate) const FORGOTTEN: &str = "forgotten";

/// Whether two devices can sync, from the other's hello: `None` when they
/// can, else who has to update.
pub(crate) fn mismatch(hello: &Hello) -> Option<Live> {
    let they_older = hello.protocol < MIN_PROTOCOL || hello.format < DATA_FORMAT;
    let me_older = PROTOCOL < hello.min_protocol || DATA_FORMAT < hello.format;
    if they_older {
        Some(Live::NeedsUpdate {
            version: hello.version.clone(),
        })
    } else if me_older {
        Some(Live::UpdateThis {
            version: hello.version.clone(),
        })
    } else {
        None
    }
}

/// How far this device's clock is off from the other's, when too far.
/// `None` too when the other did not say its time.
pub(crate) fn clock_off(hello: &Hello) -> Option<i64> {
    let (before, after) = hello.asked;
    hello
        .time
        .and_then(|theirs| app_protocol::clock_off(before, after, theirs, 0))
}

fn device_list(devices: &[PeerDevice]) -> Vec<Device> {
    devices
        .iter()
        .map(|d| Device {
            key: STANDARD.encode(&d.key),
            name: d.name.clone(),
            platform: d.platform.clone(),
            paired_at: d.paired_at,
            forgotten_at: d.forgotten_at,
            address: d.address.clone(),
        })
        .collect()
}

fn learned(devices: Vec<Device>) -> Vec<PeerDevice> {
    devices
        .into_iter()
        .filter_map(|d| {
            Some(PeerDevice {
                key: STANDARD.decode(d.key).ok().filter(|k| k.len() == 32)?,
                name: d.name,
                platform: d.platform,
                version: String::new(),
                address: d.address,
                paired_at: d.paired_at,
                last_sync_at: None,
                forgotten_at: d.forgotten_at,
            })
        })
        .collect()
}

struct Session<'a, H: Host> {
    shared: &'a Shared<H>,
    ch: Channel,
    key: [u8; 32],
    id: u64,
    last_heard: Instant,
    last_said: Instant,
    /// Since when an answer is awaited, see [`PROBE_FOR`].
    probing: Option<Instant>,
}

impl<H: Host> Session<'_, H> {
    fn say(&mut self, msg: &Msg) -> Result<(), Error> {
        self.ch.send(&wire::encode(msg))?;
        self.last_said = Instant::now();
        Ok(())
    }

    fn versions(&mut self, answer: bool) -> Result<(), Error> {
        let docs = store(&*self.shared.host, |s, _| s.peer_versions())?;
        let docs = docs.into_iter().map(|(id, b)| Doc::new(id, &b)).collect();
        self.say(&Msg::Versions { docs, answer })
    }

    fn changes_for(&mut self, theirs: &[(String, Vec<u8>)]) -> Result<(), Error> {
        let changes = store(&*self.shared.host, |s, _| s.peer_changes(theirs))?;
        let mut batch = Vec::new();
        let mut size = 0;
        for (id, bytes) in changes {
            size += bytes.len();
            batch.push(Doc::new(id, &bytes));
            if size >= BATCH {
                self.say(&Msg::Changes {
                    docs: std::mem::take(&mut batch),
                    last: false,
                })?;
                size = 0;
            }
        }
        self.say(&Msg::Changes {
            docs: batch,
            last: true,
        })
    }

    /// Takes changes in, a part at a time. How many documents changed.
    fn take(&self, mut changes: &[(String, Vec<u8>)]) -> Result<u32, Error> {
        let mut taken = 0;
        while !changes.is_empty() {
            let mut size = 0;
            let fits = changes.iter().take(TAKEN_DOCS).take_while(|(_, bytes)| {
                let room = size < TAKEN_BYTES;
                size += bytes.len();
                room
            });
            let (part, rest) = changes.split_at(fits.count());
            taken += store(&*self.shared.host, |s, _| s.peer_take(part))?;
            changes = rest;
            if !changes.is_empty() {
                std::thread::sleep(BREATH);
            }
        }
        Ok(taken)
    }

    /// Files the notes here use and this device lacks, small enough.
    fn wanted(&self) -> Result<Vec<String>, Error> {
        let limit = self.shared.host.fetch_up_to();
        store(&*self.shared.host, |s, blobs| {
            let mut wanted = Vec::new();
            for file in s.files_in_use()? {
                let small = file
                    .size
                    .is_none_or(|n| u64::try_from(n).unwrap_or(u64::MAX) <= limit);
                if small && !blobs.has(&file.sha256)? {
                    wanted.push(file.sha256);
                }
            }
            wanted.dedup();
            Ok(wanted)
        })
    }

    fn handle(&mut self, incoming: Incoming) -> Result<bool, Error> {
        match incoming {
            Incoming::Msg(Msg::Versions { docs, answer }) => {
                let theirs = wire::decode_docs(docs)?;
                self.changes_for(&theirs)?;
                if answer {
                    self.versions(false)?;
                }
            }
            Incoming::Msg(Msg::Changes { docs, last }) => {
                let changes = wire::decode_docs(docs)?;
                let taken = self.take(&changes)?;
                if taken > 0 {
                    self.shared.host.changed();
                    self.shared.pass_on(&self.key);
                }
                if last {
                    let wanted = self.wanted()?;
                    if !wanted.is_empty() {
                        self.say(&Msg::Want { files: wanted })?;
                    }
                    let key = self.key;
                    store(&*self.shared.host, |s, _| s.peer_synced(&key))?;
                    self.shared.set_live(&self.key, Live::Synced);
                }
            }
            Incoming::Msg(Msg::Want { files }) => {
                for sha256 in files {
                    let bytes = store(&*self.shared.host, |_, blobs| blobs.get(&sha256))?;
                    match bytes {
                        Some(bytes) => {
                            self.ch.send(&wire::encode_file(&sha256, &bytes))?;
                            self.last_said = Instant::now();
                        }
                        None => self.say(&Msg::Missing { sha256 })?,
                    }
                }
            }
            Incoming::File { sha256, bytes } => {
                // kept only when the bytes are the file asked for
                if sha256_hex(&bytes) == sha256 {
                    store(&*self.shared.host, |_, blobs| blobs.put(&bytes))?;
                    self.shared.host.files_arrived();
                }
                self.shared.answered(&self.key, self.id, &sha256);
            }
            Incoming::Msg(Msg::Missing { sha256 }) => {
                self.shared.answered(&self.key, self.id, &sha256);
            }
            Incoming::Msg(Msg::Pong | Msg::Hello { .. }) => {}
            Incoming::Msg(Msg::Devices { devices }) => self.learn(devices)?,
            Incoming::Msg(Msg::Ping) => self.say(&Msg::Pong)?,
            Incoming::Msg(Msg::Bye { reason }) if reason == FORGOTTEN => {
                return Err(Error::Forgotten);
            }
            Incoming::Msg(Msg::Bye { .. }) => return Ok(false),
        }
        Ok(true)
    }

    fn learn(&mut self, devices: Vec<Device>) -> Result<(), Error> {
        let own = self.shared.public();
        let list = learned(devices);
        if store(&*self.shared.host, |s, _| s.peer_learn(&list, &own))? {
            self.shared.devices_changed();
            self.shared.host.status_changed();
        }
        Ok(())
    }

    fn devices(&mut self) -> Result<(), Error> {
        let devices = store(&*self.shared.host, |s, _| s.peer_devices())?;
        self.say(&Msg::Devices {
            devices: device_list(&devices),
        })
    }

    /// Rounds until one side closes or this session is told to stop.
    fn run(&mut self, starts: bool) -> Result<(), Error> {
        self.devices()?;
        while store(&*self.shared.host, |s, _| s.peer_load(TAKEN_DOCS))? {
            std::thread::sleep(BREATH);
        }
        if starts {
            self.shared.set_live(&self.key, Live::Syncing);
            self.versions(true)?;
        }
        loop {
            if !self.shared.session_wanted(&self.key, self.id) {
                // forgotten here: the other device is told, not left waiting
                let reason = if self.shared.forgot(&self.key) {
                    FORGOTTEN
                } else {
                    "stopped"
                };
                let _ = self.say(&Msg::Bye {
                    reason: reason.into(),
                });
                return Ok(());
            }
            if self.shared.take_kick(&self.key, self.id) {
                self.shared.set_live(&self.key, Live::Syncing);
                self.versions(true)?;
            }
            if self.shared.take_tell(&self.key, self.id) {
                self.devices()?;
            }
            let wants = self.shared.take_wants(&self.key, self.id);
            if !wants.is_empty() {
                self.say(&Msg::Want { files: wants })?;
            }
            // one heard from a moment ago is there, as when both devices
            // dial each other at the same time
            if self.shared.take_probe(&self.key, self.id)
                && self.probing.is_none()
                && self.last_heard.elapsed() > PROBE_FOR
            {
                self.say(&Msg::Ping)?;
                self.probing = Some(Instant::now());
            }
            if self.last_said.elapsed() > PING_EVERY {
                self.say(&Msg::Ping)?;
            }
            match self.ch.poll()? {
                Some(message) => {
                    self.last_heard = Instant::now();
                    self.probing = None;
                    if !self.handle(wire::decode(&message)?)? {
                        return Ok(());
                    }
                }
                None if self.last_heard.elapsed() > SILENT_FOR
                    || self.probing.is_some_and(|at| at.elapsed() > PROBE_FOR) =>
                {
                    return Err(Error::Timeout);
                }
                None => {}
            }
        }
    }
}

/// Runs a session on a channel whose hellos were said. Tells the node when
/// it ends.
pub(crate) fn run<H: Host>(shared: &Shared<H>, ch: Channel, id: u64, starts: bool) {
    let key = ch.remote_key;
    let mut session = Session {
        shared,
        ch,
        key,
        id,
        last_heard: Instant::now(),
        last_said: Instant::now(),
        probing: None,
    };
    let outcome = session.run(starts);
    session.ch.close();
    shared.ended(&key, id, outcome.err());
}

/// After the hellos: refuses a device on another version or whose clock
/// disagrees with this one's, else notes what it said. `Err` with the
/// state to show when the two cannot sync.
/// The address it answers on is kept, to dial it there when discovery
/// does not find it (multicast blocked): the one this device dialled, or,
/// when the other dialled in, its address with the port its hello gave.
pub(crate) fn check_hello<H: Host>(
    shared: &Shared<H>,
    ch: &mut Channel,
    hello: &Hello,
    dialled: Option<std::net::SocketAddr>,
) -> Result<(), Live> {
    let key = ch.remote_key;
    let address = dialled
        .or_else(|| {
            let port = hello.port?;
            ch.peer_address()
                .map(|a| std::net::SocketAddr::new(a.ip(), port))
        })
        .map(|a| a.to_string());
    let _ = store(&*shared.host, |s, _| {
        s.peer_seen(
            &key,
            &hello.name,
            &hello.platform,
            &hello.version,
            address.as_deref(),
            false,
        )
    });
    if let Some(live) = mismatch(hello) {
        let _ = ch.send(&wire::encode(&Msg::Bye {
            reason: "version".into(),
        }));
        return Err(live);
    }
    // a device whose clock is wrong would expire trash early, or never, and
    // pass the deletions on: neither side can tell whose clock it is
    if let Some(by) = clock_off(hello) {
        let _ = ch.send(&wire::encode(&Msg::Bye {
            reason: "clock".into(),
        }));
        return Err(Live::ClockOff { by });
    }
    if hello.time.is_some() {
        shared.host.clock_agreed();
    }
    Ok(())
}
