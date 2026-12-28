// SPDX-License-Identifier: AGPL-3.0-or-later

//! Signing in through the server's own page in the system browser (OAuth
//! 2.0 for native apps, RFC 8252, with PKCE). The browser has what this app
//! lacks, passkeys and single sign-on above all, and the person signs in
//! where the server is, not in a form any app could draw.
//!
//! Two ways, one waiting at a time, in memory only:
//!
//! - The app opens `<server>/connect` with a PKCE challenge, a state, its
//!   device name, a one-time public key and a listener on this computer's
//!   loopback for this sign-in only. The page answers a code there, the app
//!   trades it with the verifier for its session.
//! - With a code, for another device's browser: the app asks the server for a
//!   code, the person types it on `<server>/link` and agrees, and the app
//!   asks every few seconds until the server hands over its session.
//!
//! An encrypted account's export key comes sealed to the one-time key, the
//! server cannot open it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use app_e2ee::Handoff;
use app_protocol::account::{AppLink, AppLinkRequest, AppLinkTokenRequest, AppToken};
use app_protocol::e2ee::AccountKind;
use app_protocol::error_code;

use super::http::{Api, HttpError, normalize};
use super::sign_in::{self, SignInError};
use super::{News, Sync};

/// The sign-in waiting for the browser.
#[derive(Clone, Default)]
pub(super) struct Pending(Arc<Mutex<Option<Waiting>>>);

struct Waiting {
    api: Api,
    handoff: Handoff,
}

impl Pending {
    fn slot(&self) -> MutexGuard<'_, Option<Waiting>> {
        // whole or not there, whatever panicked while it was held
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The waiting sign-in, taken if the answer carries its state. Another
    /// state leaves it waiting: anything on this computer can knock on the
    /// loopback.
    fn take(&self, state: &str) -> Option<Waiting> {
        let mut slot = self.slot();
        if slot.as_ref().is_some_and(|w| w.handoff.state == state) {
            slot.take()
        } else {
            None
        }
    }

    fn waits_for(&self, state: &str) -> bool {
        self.slot()
            .as_ref()
            .is_some_and(|w| w.handoff.state == state)
    }
}

/// What the browser's page shows once the app has the answer.
pub struct Page {
    pub done: String,
    pub failed: String,
}

/// A code to sign in with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    /// `ABCD-EFGH`.
    pub letters: String,
    /// Where it is typed, `<server>/link`.
    pub page: String,
    /// The same page with the code filled in.
    pub url: String,
}

fn address_of(server: &str) -> Result<String, SignInError> {
    normalize(server).map_err(|why| SignInError::new(why, "not a server address"))
}

fn expired() -> SignInError {
    SignInError::new("expired", "sign in again")
}

impl Sync {
    /// Asks the server for a code and waits in the background until it is
    /// approved on the server's page. The end comes as [`News::SignedIn`].
    pub fn begin_code(&self, server: &str) -> Result<Code, SignInError> {
        self.can_sign_in()?;
        let server = address_of(server)?;
        let handoff = Handoff::new();
        let api = Api::new(&server);
        let given: AppLink = api
            .post(
                "/auth/app/link",
                None,
                &AppLinkRequest {
                    challenge: handoff.challenge.clone(),
                    key: handoff.public_key(),
                    device: sign_in::device(),
                    offer: None,
                },
            )?
            .parse()?;
        let code = Code {
            page: format!("{server}/link"),
            // a browser may bring back the page it had when only the # part
            // differs: each sign-in's address is its own
            url: format!(
                "{server}/link?for={}#code={}",
                given.expires_at,
                escape(&given.code)
            ),
            letters: given.code.clone(),
        };
        let id = handoff.state.clone();
        // a newer sign-in takes the place of one still waiting
        *self.pending.slot() = Some(Waiting { api, handoff });
        let wait = Duration::from_secs(u64::from(given.interval.clamp(1, 30)));
        let this = self.clone();
        std::thread::spawn(move || this.ask_until_approved(&id, &given.code, wait));
        Ok(code)
    }

    /// Asks the server whether the code was approved, every `wait`, until it
    /// is, it expires, or the sign-in is cancelled or replaced. A device that
    /// loses the network for a moment keeps asking.
    fn ask_until_approved(&self, id: &str, code: &str, wait: Duration) {
        loop {
            std::thread::sleep(wait);
            let Some((api, verifier)) = self
                .pending
                .slot()
                .as_ref()
                .filter(|w| w.handoff.state == id)
                .map(|w| (w.api.clone(), w.handoff.verifier.to_string()))
            else {
                return;
            };
            let answer = api.post(
                "/auth/app/link/token",
                None,
                &AppLinkTokenRequest {
                    code: code.to_owned(),
                    verifier,
                },
            );
            let ended = match answer {
                Err(HttpError::Api { body, .. }) if body.error == error_code::LINK_PENDING => {
                    continue;
                }
                Err(HttpError::Offline(_)) => continue,
                Err(HttpError::Api { body, .. }) if body.error == error_code::LINK_INVALID => {
                    Err(expired())
                }
                Err(err) => Err(SignInError::from(err)),
                Ok(answer) => answer.parse::<AppToken>().map_err(SignInError::from),
            };
            let Some(waiting) = self.pending.take(id) else {
                return;
            };
            let ended = ended.and_then(|token| self.finish(&waiting, token));
            self.tell(News::SignedIn(ended));
            return;
        }
    }

    /// The address of the server's sign-in page, for the browser, with a
    /// listener on the loopback for its answer. The end comes as
    /// [`News::SignedIn`].
    pub fn begin_browser(&self, server: &str, page: Page) -> Result<String, SignInError> {
        self.can_sign_in()?;
        let server = address_of(server)?;
        let handoff = Handoff::new();
        let (redirect, listener) = loopback::bind()?;
        let device = sign_in::device();
        let url = format!(
            "{server}/connect#{}",
            [
                ("challenge", handoff.challenge.as_str()),
                ("state", &handoff.state),
                ("redirect", &redirect),
                ("device", &device.name),
                ("platform", &device.platform),
                ("key", &handoff.public_key()),
            ]
            .iter()
            .map(|(name, value)| format!("{name}={}", escape(value)))
            .collect::<Vec<_>>()
            .join("&")
        );
        let state = handoff.state.clone();
        // a newer sign-in takes the place of one still waiting
        *self.pending.slot() = Some(Waiting {
            api: Api::new(&server),
            handoff,
        });
        let this = self.clone();
        std::thread::spawn(move || loopback::listen(&this, &listener, &state, &redirect, &page));
        Ok(url)
    }

    /// Stops waiting for the browser or for a code.
    pub fn stop_waiting(&self) {
        self.pending.slot().take();
    }

    /// The session the server handed over, checked, and the notes linked.
    fn finish(&self, waiting: &Waiting, token: AppToken) -> Result<(), SignInError> {
        let server = waiting.api.base();
        // signed in to it as encrypted before: the server's word that it is
        // standard now is refused
        let seen = self.known_e2ee(server, &token.session.user.username)?;
        if seen && token.session.user.kind == AccountKind::Standard {
            return Err(sign_in::downgraded());
        }
        let export_key = token
            .sealed
            .as_deref()
            .map(|sealed| waiting.handoff.open(sealed))
            .transpose()
            .map_err(|e| SignInError::keys(&e))?;
        let signed = sign_in::finish(
            &waiting.api,
            token.session,
            export_key.as_deref().map(Vec::as_slice),
            None,
        )?;
        self.link(server, signed)
    }
}

/// Unreserved characters as they are, everything else as `%XX`.
fn escape(value: &str) -> String {
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

mod loopback {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::{Duration, Instant};

    use app_protocol::account::{AppToken, AppTokenRequest};

    use super::{News, Page, SignInError, Sync, expired};

    /// How long the page has to answer: time to find a password or a key.
    const WAIT: Duration = Duration::from_mins(10);

    /// Takes requests on the loopback until the page's answer for `state`
    /// comes, the wait ends, or a newer sign-in takes its place.
    pub fn listen(sync: &Sync, listener: &TcpListener, state: &str, redirect: &str, page: &Page) {
        let until = Instant::now() + WAIT;
        if listener.set_nonblocking(true).is_err() {
            return;
        }
        while Instant::now() < until && sync.pending.waits_for(state) {
            match listener.accept() {
                Ok((stream, _)) => {
                    if let Some(ended) = serve(sync, stream, state, redirect, page) {
                        sync.tell(News::SignedIn(ended));
                        return;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(_) => break,
            }
        }
        if sync.pending.take(state).is_some() {
            sync.tell(News::SignedIn(Err(expired())));
        }
    }

    /// A listener on a free port of this computer's loopback, and the
    /// address the page answers to.
    pub fn bind() -> Result<(String, TcpListener), SignInError> {
        let failed = |e: std::io::Error| SignInError::new("browser", &e.to_string());
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(failed)?;
        let port = listener.local_addr().map_err(failed)?.port();
        Ok((format!("http://127.0.0.1:{port}/callback"), listener))
    }

    /// One request: the answer for this sign-in ends it, anything else is
    /// turned away.
    fn serve(
        sync: &Sync,
        mut stream: TcpStream,
        state: &str,
        redirect: &str,
        page: &Page,
    ) -> Option<Result<(), SignInError>> {
        let line = request_line(&stream)?;
        let query = line
            .strip_prefix("GET /callback?")
            .and_then(|rest| rest.split_once(' '))
            .map(|(query, _)| query)
            .filter(|query| {
                query
                    .split('&')
                    .any(|p| p.strip_prefix("state=") == Some(state))
            });
        let Some(query) = query else {
            let _ = stream.write_all(
                b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            );
            return None;
        };
        let ended = trade(sync, query, state, redirect);
        let text = if ended.is_ok() {
            &page.done
        } else {
            &page.failed
        };
        let body = format!(
            "<!doctype html><meta charset=utf-8><meta name=viewport content=\"width=device-width\"><title>{app}</title><style>body{{font:16px system-ui,sans-serif;display:grid;place-items:center;min-height:90vh;margin:0 16px}}@media(prefers-color-scheme:dark){{body{{background:#1b1b1b;color:#eee}}}}</style><p>{text}</p>",
            app = html(app_brand::DISPLAY_NAME),
            text = html(text),
        );
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\ncache-control: no-store\r\nreferrer-policy: no-referrer\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        Some(ended)
    }

    /// Trades the page's answer for the session and links the notes.
    fn trade(sync: &Sync, query: &str, state: &str, redirect: &str) -> Result<(), SignInError> {
        let found = |name: &str| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
                .unwrap_or_default()
        };
        let waiting = sync.pending.take(state).ok_or_else(expired)?;
        if !found("error").is_empty() {
            return Err(SignInError::new(
                "cancelled",
                "the sign-in was cancelled on the server's page",
            ));
        }
        let token: AppToken = waiting
            .api
            .post(
                "/auth/app/token",
                None,
                &AppTokenRequest {
                    code: found("code").to_owned(),
                    verifier: waiting.handoff.verifier.to_string(),
                    redirect: redirect.to_owned(),
                },
            )?
            .parse()?;
        sync.finish(&waiting, token)
    }

    /// The request line only, at most 4 KB, the rest is not needed.
    fn request_line(stream: &TcpStream) -> Option<String> {
        stream.set_nonblocking(false).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        let mut line = String::new();
        BufReader::new(stream.take(4096))
            .read_line(&mut line)
            .ok()?;
        Some(line)
    }

    fn html(text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
}
