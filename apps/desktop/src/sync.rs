// SPDX-License-Identifier: AGPL-3.0-or-later

//! Sync with a server: a thread that runs sync rounds, beside those of the
//! live connection ([`live`]) and of the files ([`files`]). Sync between the
//! person's own devices is in [`local`].
//!
//! The thread wakes when something was written (every use of the notes kicks
//! it), every minute to pull what other devices sent, and after a failure
//! once its backoff wait is over. It holds the notes only for the short steps
//! of a round, never while waiting on the network. The windows hear of it
//! through a channel, see [`News`] and [`state`].

pub mod account;
pub mod browser;
pub mod files;
mod http;
mod live;
pub mod local;
mod progress;
pub mod settings;
pub mod sign_in;
pub mod state;

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLockReadGuard};
use std::time::{Duration, Instant};

use app_core::store::{Store, Tokens};
use app_core::sync::engine::{self, Access, Backoff, Remote, RemoteError, SyncError};
use app_core::sync::files::{FileError, FilePart, Moving};
use app_protocol::account::{RefreshRequest, Session};
use app_protocol::e2ee::AccountKind;
use app_protocol::files::{FilesInfo, FilesPolicy};
use app_protocol::sync::{PullAnswer, PushAnswer, PushRequest};
use async_channel::Sender;

use self::http::{Api, HttpError, ServerClock};
use self::local::LocalStatus;
use self::sign_in::SignInError;
use crate::session::Notes;

/// What the threads tell the windows.
pub enum News {
    /// Changes from elsewhere were taken in.
    Changed,
    /// Files came.
    FilesArrived,
    /// The files on their way to or from the server.
    Moving(Vec<Moving>),
    /// A pass of the files with the server ended.
    FilesPassed,
    Server(SyncStatus),
    Local(LocalStatus),
    /// A sign-in through the browser or with a code ended.
    SignedIn(Result<(), SignInError>),
}

/// Ask the server which documents to compact this often.
const COMPACT_EVERY: Duration = Duration::from_hours(6);
/// Pull at least this often while nothing else wakes the thread.
const PULL_EVERY: Duration = Duration::from_secs(60);
/// The same while the live socket is up: it tells of changes as they come, this
/// only catches one it missed.
const PULL_EVERY_LIVE: Duration = Duration::from_mins(5);
/// Writes come in bursts while typing: wait for this much quiet first, so
/// a note being written goes up every few seconds, not at every pause.
const SETTLE: Duration = Duration::from_secs(3);
/// While connected live: this account's other devices may have the note
/// open (no presence tells), they see an edit a few seconds after it is
/// typed (the editor saves after a second of quiet).
const SETTLE_LIVE: Duration = Duration::from_millis(1500);

/// Where sync with the server stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// No server is linked, or the notes are locked.
    Off,
    /// The server refused this device's sign-in: it has to sign in again.
    SignedOut,
    Syncing,
    Offline,
    Error,
    /// Changes made here wait to be sent.
    Pending,
    Synced,
}

impl Standing {
    /// Its text.
    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "sync.state.off",
            Self::SignedOut => "sync.state.signedOut",
            Self::Syncing => "sync.state.syncing",
            Self::Offline => "sync.state.offline",
            Self::Error => "sync.state.error",
            Self::Pending => "sync.state.pending",
            Self::Synced => "sync.state.synced",
        }
    }
}

/// Where sync stands, for the settings and the sign over the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncStatus {
    pub state: Standing,
    pub server: Option<String>,
    pub username: Option<String>,
    pub e2ee: bool,
    /// Local changes not yet on the server.
    pub pending: i64,
    pub last_sync_at: Option<i64>,
    pub error: Option<String>,
    /// The kind of the vault's own error that stopped the last round, for
    /// its code. `None` for the server's or the network's.
    pub error_kind: Option<&'static str>,
    /// Changes from the server that could not be read.
    pub rejected: i64,
    /// Connected live: other devices' changes arrive within a second.
    pub live: bool,
    /// The server's admin allows co-editing.
    pub coediting: bool,
    /// This device's clock is this many ms off the server's (positive:
    /// ahead), too far to sync.
    pub clock_off: Option<i64>,
}

impl SyncStatus {
    pub fn off() -> Self {
        Self {
            state: Standing::Off,
            server: None,
            username: None,
            e2ee: false,
            pending: 0,
            last_sync_at: None,
            error: None,
            error_kind: None,
            rejected: 0,
            live: false,
            coediting: true,
            clock_off: None,
        }
    }
}

/// How the last round ended, kept in memory.
#[derive(Debug, Clone, Default)]
enum Last {
    #[default]
    None,
    Ok,
    Offline(String),
    /// Why, and the kind of a vault error.
    Failed(String, Option<&'static str>),
    /// This device's clock disagrees with the server's, by this many ms.
    ClockOff(i64),
}

/// Why a round stopped.
#[derive(Debug)]
enum Stop {
    Sync(SyncError),
    /// This device's clock is this many ms off the server's: nothing was
    /// sent or taken in.
    Clock(i64),
}

impl From<SyncError> for Stop {
    fn from(err: SyncError) -> Self {
        Self::Sync(err)
    }
}

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sync(err) => err.fmt(f),
            Self::Clock(by) => write!(
                f,
                "this device's clock is {} min {} the server's",
                by.unsigned_abs() / 60_000,
                if *by > 0 { "ahead of" } else { "behind" }
            ),
        }
    }
}

#[derive(Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent flags of the sync threads, read under one lock"
)]
struct Shared {
    kicked: bool,
    /// Pull even when nothing waits to be sent.
    force: bool,
    running: bool,
    last: Last,
    /// No round before this, after a failure.
    not_before: Option<Instant>,
    /// The live socket is up.
    live: bool,
    /// The server's co-editing setting, as last heard.
    coediting: Option<bool>,
    /// When documents were last offered for compaction.
    compacted: Option<Instant>,
    /// The account's files policy and usage, as the last round heard.
    files: Option<FilesInfo>,
    /// A round of the notes ended: the files thread makes a pass.
    files_wanted: bool,
    /// When removed files were last cleaned up here.
    cleaned: Option<Instant>,
}

/// The handle to the threads that sync with a server.
#[derive(Clone)]
pub struct Sync {
    notes: Notes,
    tell: Sender<News>,
    shared: Arc<(Mutex<Shared>, Condvar)>,
    /// Held while tokens are refreshed: the sync and live threads must
    /// never both trade the same refresh token, the server would take the
    /// second use for a stolen token and sign the device out.
    refreshing: Arc<Mutex<()>>,
    /// The sign-in that waits for a browser.
    pending: browser::Pending,
    /// The last status told. Held while the next one is worked out: one
    /// that is out of date never comes last.
    told: Arc<Mutex<Option<SyncStatus>>>,
    /// Files on their way, for the windows.
    transfers: Arc<progress::Transfers>,
}

impl Sync {
    pub fn new(notes: Notes, tell: Sender<News>) -> Self {
        Self {
            notes,
            tell,
            shared: Arc::default(),
            refreshing: Arc::default(),
            pending: browser::Pending::default(),
            told: Arc::default(),
            transfers: Arc::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        // flags and times, each sound whatever panicked while it was held
        self.shared.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn tell(&self, news: News) {
        // no window is left to hear it as the app ends
        let _ = self.tell.try_send(news);
    }

    /// What the server allows this account and what it uses, as the last
    /// round heard. `None` without a server that keeps files.
    pub fn files_info(&self) -> Option<FilesInfo> {
        self.lock().files.clone()
    }

    /// The account's files policy as the last round heard, `None` without
    /// a server that keeps files.
    pub fn files_policy(&self) -> Option<FilesPolicy> {
        self.lock().files.as_ref().map(|info| info.policy.clone())
    }

    /// Asks for a round soon. Cheap, every use of the notes calls it.
    pub fn kick(&self) {
        self.lock().kicked = true;
        self.shared.1.notify_all();
    }

    /// Wakes the threads that wait for a change, without asking for a
    /// round: the notes were locked.
    pub fn nudge(&self) {
        self.shared.1.notify_all();
    }

    /// Waits for a use of the notes, a round asked for or a change of state,
    /// at most `longest`, instead of looking again on a timer.
    pub fn wait_for_change(&self, longest: Duration) {
        let shared = self.lock();
        let _ = self.shared.1.wait_timeout(shared, longest);
    }

    /// Asks for a round now, even right after a failure.
    pub fn now(&self) {
        let mut shared = self.lock();
        shared.kicked = true;
        shared.force = true;
        shared.not_before = None;
        self.shared.1.notify_all();
    }

    /// Starts the threads. Once, with the app: they are idle while the notes
    /// are locked or no server is linked.
    pub fn start(&self) {
        self.thread("sync", Self::run);
        self.thread("sync-live", live::run);
        self.thread("sync-files", files::run);
    }

    fn thread(&self, name: &str, run: fn(&Self)) {
        let this = self.clone();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || run(&this))
            .expect("the system starts a thread as the app does");
    }

    /// Asks the files thread for a pass, after a round of the notes.
    fn files_due(&self) {
        self.lock().files_wanted = true;
        self.shared.1.notify_all();
    }

    /// The live socket went up or down. Wakes the thread: going down, the next
    /// pull is nearer than the wait it started.
    fn set_live(&self, up: bool) {
        self.lock().live = up;
        self.shared.1.notify_all();
    }

    /// The server's co-editing setting, from the live socket.
    fn set_coediting(&self, on: bool) {
        self.lock().coediting = Some(on);
    }

    fn run(&self) {
        let mut backoff = Backoff::default();
        let mut last_pull = Instant::now();
        loop {
            // wait for a kick, the next pull, or the end of a backoff
            {
                let mut shared = self.lock();
                loop {
                    let now = Instant::now();
                    let waited = shared.not_before.is_none_or(|t| now >= t);
                    let every = pull_every(shared.live);
                    let pull_due = now.duration_since(last_pull) >= every;
                    if waited && (shared.kicked || pull_due) {
                        break;
                    }
                    let until = shared
                        .not_before
                        .filter(|t| *t > now)
                        .unwrap_or(last_pull + every);
                    let timeout = until
                        .saturating_duration_since(now)
                        .max(Duration::from_millis(50));
                    shared = self
                        .shared
                        .1
                        .wait_timeout(shared, timeout)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
                shared.kicked = false;
            }
            // let a burst of writes end, then decide whether there is work
            let settle = if self.lock().live {
                SETTLE_LIVE
            } else {
                SETTLE
            };
            std::thread::sleep(settle);
            let forced = {
                let mut shared = self.lock();
                shared.kicked = false;
                std::mem::take(&mut shared.force)
            };
            let every = pull_every(self.lock().live);
            let due = forced || Instant::now().duration_since(last_pull) >= every;
            let ready = self.notes.quietly(|s| {
                let link = s.store.sync_link()?;
                let pending = s.store.sync_counts()?.pending;
                Ok(link.filter(|l| l.tokens.is_some()).map(|_| pending))
            });
            let Ok(Some(pending)) = ready else {
                // locked, not linked or signed out: what changes that asks for
                // a round by itself
                last_pull = Instant::now();
                self.tell_status();
                continue;
            };
            if pending == 0 && !due {
                self.tell_status();
                continue;
            }
            self.lock().running = true;
            self.tell_status();
            let outcome = clock_check(self).and_then(|agrees| Ok((round(self)?, agrees)));
            last_pull = Instant::now();
            {
                let mut shared = self.lock();
                shared.running = false;
                match &outcome {
                    Ok(_) => {
                        backoff.succeeded();
                        shared.last = Last::Ok;
                        shared.not_before = None;
                    }
                    Err(err) => {
                        let wait = backoff.failed(random());
                        shared.not_before = Some(Instant::now() + wait);
                        shared.last = match err {
                            Stop::Sync(SyncError::Remote(RemoteError::Offline(why))) => {
                                Last::Offline(why.clone())
                            }
                            Stop::Clock(by) => Last::ClockOff(*by),
                            Stop::Sync(SyncError::Local(err)) => {
                                Last::Failed(err.to_string(), Some(err.kind()))
                            }
                            Stop::Sync(other) => Last::Failed(other.to_string(), None),
                        };
                    }
                }
            }
            let message = match &outcome {
                Ok(_) | Err(Stop::Sync(SyncError::Remote(RemoteError::Offline(_)))) => None,
                Err(err) => Some(err.to_string()),
            };
            let _ = self
                .notes
                .quietly(|s| s.store.sync_finished(message.as_deref()));
            if let Ok((round, agrees)) = &outcome {
                // the first round that found the clock right lets the trash
                // that waited for it expire
                let purged = *agrees && self.notes.clock_checked().is_ok_and(|n| n > 0);
                if round.taken.applied > 0 || purged {
                    self.tell(News::Changed);
                }
            }
            self.tell_status();
        }
    }

    pub fn status(&self) -> SyncStatus {
        let link = self.notes.quietly(|s| {
            let Some(link) = s.store.sync_link()? else {
                return Ok(None);
            };
            Ok(Some((
                link,
                s.store.sync_counts()?.pending,
                s.store.sync_rejected()?,
            )))
        });
        let Ok(Some((link, pending, rejected))) = link else {
            return SyncStatus::off();
        };
        let shared = self.lock();
        let state = if link.tokens.is_none() {
            Standing::SignedOut
        } else if shared.running
            || (matches!(shared.last, Last::None) && link.last_sync_at.is_none())
        {
            // just linked, the first round is on its way
            Standing::Syncing
        } else {
            match &shared.last {
                Last::Offline(_) => Standing::Offline,
                Last::Failed(..) | Last::ClockOff(_) => Standing::Error,
                _ if pending > 0 => Standing::Pending,
                _ => Standing::Synced,
            }
        };
        let error = match &shared.last {
            Last::Offline(why) | Last::Failed(why, _) => Some(why.clone()),
            Last::ClockOff(by) => Some(Stop::Clock(*by).to_string()),
            _ => link.last_error.clone(),
        };
        let error_kind = match shared.last {
            Last::Failed(_, kind) => kind,
            _ => None,
        };
        let clock_off = match shared.last {
            Last::ClockOff(by) => Some(by),
            _ => None,
        };
        SyncStatus {
            state,
            server: Some(link.server),
            username: Some(link.username),
            e2ee: link.kind == AccountKind::E2ee,
            pending,
            last_sync_at: link.last_sync_at,
            error,
            error_kind,
            rejected,
            live: shared.live,
            coediting: shared.coediting.unwrap_or(true),
            clock_off,
        }
    }

    /// The last round found this device's clock off the server's.
    fn clock_off(&self) -> bool {
        matches!(self.lock().last, Last::ClockOff(_))
    }

    /// Tells the windows where sync stands, when that changed.
    fn tell_status(&self) {
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        let status = self.status();
        if told.as_ref() != Some(&status) {
            *told = Some(status.clone());
            self.tell(News::Server(status));
        }
    }

    /// Forgets the last outcome, for a new link.
    fn reset(&self) {
        let mut shared = self.lock();
        shared.last = Last::None;
        shared.not_before = None;
        shared.coediting = None;
        // the rules of the server that is left
        shared.files = None;
    }
}

/// How long a pull waits while nothing else wakes the thread.
const fn pull_every(live: bool) -> Duration {
    if live { PULL_EVERY_LIVE } else { PULL_EVERY }
}

fn random() -> u64 {
    // only spreads retries apart, it needs no secrecy
    use std::hash::BuildHasher;
    std::hash::RandomState::new().hash_one(Instant::now())
}

/// The notes as the engine sees them: short turns with what is open.
struct Vault<'a>(&'a Sync);

impl Access for Vault<'_> {
    fn with<T>(&self, f: impl FnOnce(&mut Store) -> app_core::Result<T>) -> app_core::Result<T> {
        self.0
            .notes
            .quietly(|s| f(&mut s.store))
            .map_err(|_| app_core::Error::Invalid("the notes are locked".into()))
    }
}

/// The server of the linked account.
fn wire(sync: &Sync) -> Result<Wire<'_>, SyncError> {
    let link = Vault(sync)
        .with(|s| s.sync_link())?
        .ok_or_else(|| app_core::Error::Invalid("not linked".into()))?;
    let tokens = link.tokens.ok_or(RemoteError::SignedOut)?;
    Ok(Wire {
        api: Api::new(&link.server),
        tokens,
        sync,
        encrypted: is_encrypted(sync)?,
        copying: None,
    })
}

fn is_encrypted(sync: &Sync) -> Result<bool, RemoteError> {
    sync.notes
        .quietly(|s| Ok(s.vault.is_encrypted()))
        .map_err(|_| RemoteError::Offline("the notes are locked".into()))
}

/// Compares this device's clock with the server's before a round: a clock
/// set wrong would expire trash early, or never, and the server would pass
/// the deletions on. Whether the server's clock agreed, false when its
/// answer did not say the time.
fn clock_check(sync: &Sync) -> Result<bool, Stop> {
    match wire(sync)?
        .api
        .clock()
        .map_err(|e| SyncError::from(remote_error(e)))?
    {
        ServerClock::Agrees => Ok(true),
        ServerClock::Unsaid => Ok(false),
        ServerClock::Off(by) => Err(Stop::Clock(by)),
    }
}

fn round(sync: &Sync) -> Result<engine::Round, SyncError> {
    let mut wire = wire(sync)?;
    let done = engine::run(&Vault(sync), &mut wire)?;
    // now and then, documents the server holds many changes of go as one
    // whole document, the server empties the changes it replaces
    let due = {
        let mut shared = sync.lock();
        let due = shared
            .compacted
            .is_none_or(|t| t.elapsed() >= COMPACT_EVERY);
        if due {
            shared.compacted = Some(Instant::now());
        }
        due
    };
    if due && engine::compact(&Vault(sync), &mut wire, engine::COMPACT_AFTER)? > 0 {
        engine::run(&Vault(sync), &mut wire)?;
    }
    // files go on their own thread: a large one never holds up the notes
    sync.files_due();
    Ok(done)
}

/// The server, with the tokens refreshed when they run out.
struct Wire<'a> {
    api: Api,
    tokens: Tokens,
    sync: &'a Sync,
    /// Whether the notes were as this was made, see [`Wire::unchanged`].
    encrypted: bool,
    /// Kept while a file comes in: the notes are not encrypted meanwhile.
    copying: Option<RwLockReadGuard<'a, ()>>,
}

impl Wire<'_> {
    /// Fails once the notes locked or were encrypted since this was made: the
    /// shelf a pass has then reads and writes files the way they were.
    fn unchanged(&self) -> Result<(), FileError> {
        if is_encrypted(self.sync)? == self.encrypted {
            Ok(())
        } else {
            Err(RemoteError::Offline("the notes were encrypted meanwhile".into()).into())
        }
    }
}

fn remote_error(err: HttpError) -> RemoteError {
    match err {
        // a certificate that does not check out: nothing is sent, the sync waits
        HttpError::Offline(why) | HttpError::Certificate(why) => RemoteError::Offline(why),
        HttpError::Api { status: 401, .. } => RemoteError::SignedOut,
        // the server is there but struggling, or asks to slow down: try
        // again later like when it cannot be reached
        HttpError::Api { status, body } if status >= 500 || status == 429 => {
            RemoteError::Offline(format!("{status} {}", body.error))
        }
        other @ HttpError::Api { .. } => RemoteError::Refused(other.to_string()),
    }
}

fn tokens_of(session: &Session) -> Tokens {
    Tokens {
        access: session.access_token.clone(),
        access_expires_at: session.access_expires_at,
        refresh: session.refresh_token.clone(),
        refresh_expires_at: session.refresh_expires_at,
    }
}

/// New tokens in place of `worn`, the access token that stopped working
/// or is about to. One refresh at a time: when another thread already
/// refreshed, its tokens are taken from the vault instead.
fn refresh(sync: &Sync, api: &Api, worn: &str) -> Result<Tokens, RemoteError> {
    let _one_at_a_time = sync
        .refreshing
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let stored = sync
        .notes
        .quietly(|s| s.store.sync_link())
        .map_err(|_| RemoteError::Offline("the notes are locked".into()))?
        .and_then(|link| link.tokens)
        .ok_or(RemoteError::SignedOut)?;
    if stored.access != worn {
        return Ok(stored);
    }
    let answer = api.post(
        "/auth/refresh",
        None,
        &RefreshRequest {
            refresh_token: stored.refresh.clone(),
        },
    );
    match answer.map_err(remote_error).and_then(|a| {
        a.parse::<Session>()
            .map_err(|e| RemoteError::Refused(e.to_string()))
    }) {
        Ok(session) => {
            let tokens = tokens_of(&session);
            // the server has already retired the old token: unsaved, the
            // next round would be signed out with no reason given
            sync.notes
                .quietly(|s| s.store.sync_set_tokens(Some(&tokens)))
                .map_err(|e| {
                    RemoteError::Refused(format!("the new sign-in was not saved: {}", e.detail))
                })?;
            Ok(tokens)
        }
        Err(RemoteError::SignedOut | RemoteError::Refused(_)) => {
            // tokens left behind are refused again and cleared next round
            let _ = sync.notes.quietly(|s| s.store.sync_set_tokens(None));
            Err(RemoteError::SignedOut)
        }
        Err(other) => Err(other),
    }
}

/// The tokens stored now. They are refreshed when the server refuses them,
/// never by comparing their expiry with this device's clock: a device whose
/// clock is wrong would refresh on every call, or never.
fn current_tokens(sync: &Sync) -> Result<Tokens, RemoteError> {
    sync.notes
        .quietly(|s| s.store.sync_link())
        .map_err(|_| RemoteError::Offline("the notes are locked".into()))?
        .and_then(|link| link.tokens)
        .ok_or(RemoteError::SignedOut)
}

impl Wire<'_> {
    fn refresh(&mut self) -> Result<(), RemoteError> {
        self.tokens = refresh(self.sync, &self.api, &self.tokens.access)?;
        Ok(())
    }

    /// As [`Self::call`], keeping the server's answer for the file calls,
    /// whose refusals carry a code to act on.
    fn file_call(
        &mut self,
        send: impl Fn(&Api, &str) -> Result<http::Answer, HttpError>,
    ) -> Result<http::Answer, HttpError> {
        match send(&self.api, &self.tokens.access) {
            Err(HttpError::Api { status: 401, .. }) => {
                if let Err(e) = self.refresh() {
                    return Err(HttpError::Offline(e.to_string()));
                }
                send(&self.api, &self.tokens.access)
            }
            other => other,
        }
    }

    fn call(
        &mut self,
        send: impl Fn(&Api, &str) -> Result<http::Answer, HttpError>,
    ) -> Result<http::Answer, RemoteError> {
        match send(&self.api, &self.tokens.access).map_err(remote_error) {
            Err(RemoteError::SignedOut) => {
                self.refresh()?;
                send(&self.api, &self.tokens.access).map_err(remote_error)
            }
            other => other,
        }
    }
}

impl Remote for Wire<'_> {
    fn heavy(&mut self, min: i64) -> Result<app_protocol::sync::HeavyDocs, RemoteError> {
        let path = format!("/sync/heavy?min={min}");
        match self.call(|api, token| api.get(&path, Some(token))) {
            Ok(answer) => answer
                .parse()
                .map_err(|e| RemoteError::Refused(e.to_string())),
            // a server from before compaction: nothing to compact
            Err(RemoteError::Refused(_)) => Ok(app_protocol::sync::HeavyDocs { docs: Vec::new() }),
            Err(other) => Err(other),
        }
    }

    fn push(&mut self, request: &PushRequest) -> Result<PushAnswer, RemoteError> {
        self.call(|api, token| api.post("/sync/push", Some(token), request))?
            .parse()
            .map_err(|e| RemoteError::Refused(e.to_string()))
    }

    fn pull(&mut self, after: i64, limit: usize) -> Result<PullAnswer, RemoteError> {
        let path = format!("/sync/changes?after={after}&limit={limit}");
        self.call(|api, token| api.get(&path, Some(token)))?
            .parse()
            .map_err(|e| RemoteError::Refused(e.to_string()))
    }

    fn files_info(&mut self) -> Result<Option<FilesInfo>, RemoteError> {
        let info = match self.call(|api, token| api.get("/sync/files/policy", Some(token))) {
            Ok(answer) => Some(
                answer
                    .parse::<FilesInfo>()
                    .map_err(|e| RemoteError::Refused(e.to_string()))?,
            ),
            // a server from before files: they stay on the devices
            Err(RemoteError::Refused(_)) => None,
            Err(other) => return Err(other),
        };
        self.sync.lock().files.clone_from(&info);
        Ok(info)
    }

    fn file_state(&mut self, address: &str) -> Result<app_protocol::files::FileState, FileError> {
        let path = format!("/sync/files/{address}/state");
        files::answer(self.file_call(|api, token| api.get(&path, Some(token))))
    }

    fn put_file(
        &mut self,
        address: &str,
        part: FilePart<'_>,
    ) -> Result<app_protocol::files::FileState, FileError> {
        self.unchanged()?;
        let path = format!("/sync/files/{address}");
        let headers = files::part_headers(&part);
        files::answer(
            self.file_call(|api, token| api.put_bytes(&path, token, &headers, part.bytes)),
        )
    }

    fn get_file(&mut self, address: &str) -> Result<Box<dyn std::io::Read + Send>, FileError> {
        // what waits to encrypt the notes goes first, between two files
        self.copying = None;
        self.copying = Some(self.sync.notes.copying());
        self.unchanged()?;
        let path = format!("/sync/files/{address}");
        match self.api.get_stream(&path, &self.tokens.access) {
            Err(HttpError::Api { status: 401, .. }) => {
                self.refresh()?;
                self.api
                    .get_stream(&path, &self.tokens.access)
                    .map_err(files::file_error)
            }
            other => other.map_err(files::file_error),
        }
    }

    fn keep_file(&mut self, address: &str) -> Result<(), FileError> {
        let path = format!("/sync/files/{address}/keep");
        self.file_call(|api, token| api.post(&path, Some(token), &()))
            .map(drop)
            .map_err(files::file_error)
    }

    fn release_file(&mut self, address: &str, head: i64) -> Result<bool, FileError> {
        self.copying = None;
        let path = format!("/sync/files/{address}?head={head}");
        match self.file_call(|api, token| api.delete(&path, Some(token))) {
            Ok(_) => Ok(true),
            Err(HttpError::Api { status: 409, .. }) => Ok(false),
            Err(other) => Err(files::file_error(other)),
        }
    }
}
