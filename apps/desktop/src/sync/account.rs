// SPDX-License-Identifier: AGPL-3.0-or-later

//! The account the notes sync with: checking a server, signing in to it and
//! leaving it. All of it waits for the network, so never on the window's
//! thread.

use std::sync::Arc;

use app_core::store::NewLink;
use app_protocol::e2ee::AccountKind;
use app_protocol::security::SecondFactor;
use app_protocol::{PROTOCOL_VERSION, ServerInfo};

use super::http::{Api, normalize};
use super::sign_in::{self, Outcome, Pending, SignInError, Signed};
use super::{Sync, tokens_of};

/// What a server's address leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// The address as it will be used.
    pub address: String,
    pub version: String,
    /// The versions of the protocol it speaks.
    pub min_protocol: u32,
    pub max_protocol: u32,
    /// It signs apps in through its own page, see [`super::browser`].
    pub sign_in_page: bool,
}

/// Which side needs an update for the two to talk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Older {
    App,
    Server,
}

/// The first two numbers of a version: the last moves on its own for fixes, a
/// beta counts as the version it leads to.
fn series(version: &str) -> Option<(u32, u32)> {
    let version = version.trim();
    let version = version.strip_prefix('v').unwrap_or(version);
    let (first, rest) = version.split_once('.')?;
    let end = rest.find(|c: char| !c.is_ascii_digit());
    let second = &rest[..end.unwrap_or(rest.len())];
    Some((first.parse().ok()?, second.parse().ok()?))
}

impl Server {
    /// Who has to be updated before the two can sync at all.
    pub fn apart(&self) -> Option<Older> {
        if PROTOCOL_VERSION < self.min_protocol {
            Some(Older::App)
        } else if PROTOCOL_VERSION > self.max_protocol {
            Some(Older::Server)
        } else {
            None
        }
    }

    /// Who is behind `app`, or it behind them, when both still sync.
    pub fn behind(&self, app: &str) -> Option<Older> {
        if self.apart().is_some() {
            return None;
        }
        let (own, theirs) = (series(app)?, series(&self.version)?);
        match theirs.cmp(&own) {
            std::cmp::Ordering::Less => Some(Older::Server),
            std::cmp::Ordering::Greater => Some(Older::App),
            std::cmp::Ordering::Equal => None,
        }
    }

    /// The versions of the protocol it speaks, `1` or `1–3`.
    pub fn protocols(&self) -> String {
        if self.min_protocol == self.max_protocol {
            self.min_protocol.to_string()
        } else {
            format!("{}–{}", self.min_protocol, self.max_protocol)
        }
    }
}

/// How a sign-in went.
pub enum SignedIn {
    /// The notes are linked to the account.
    Done,
    /// It asks for a second step, one of these.
    SecondFactor(Arc<Pending>, Vec<SecondFactor>),
}

fn address_of(typed: &str) -> Result<String, SignInError> {
    normalize(typed).map_err(|why| SignInError::new(why, "not a server address"))
}

/// Asks the server at `address` who it is.
pub fn check(address: &str) -> Result<Server, SignInError> {
    let first = address_of(address)?;
    // a home server typed without a scheme often has no certificate: after
    // https, plain http is tried for addresses that may use it, only when
    // nothing answered. A certificate that does not check out may be someone
    // in between, never a reason to go plain. The page asks before it signs
    // in to a plain http address
    let plain = (!address.contains("://"))
        .then(|| normalize(&format!("http://{}", address.trim())).ok())
        .flatten();
    match (ask(&first), plain) {
        (Err(err), Some(plain)) if err.code == "offline" => ask(&plain),
        (asked, _) => asked,
    }
}

fn ask(address: &str) -> Result<Server, SignInError> {
    let api = Api::new(address);
    let info: ServerInfo = api.info()?;
    Ok(Server {
        address: api.base().to_owned(),
        version: info.version,
        min_protocol: info.min_protocol,
        max_protocol: info.max_protocol,
        sign_in_page: info.sign_in_page,
    })
}

impl Sync {
    /// Links the notes to the account that was signed in to.
    pub(super) fn link(&self, server: &str, signed: Signed) -> Result<(), SignInError> {
        let session = signed.session;
        let link = NewLink {
            server: server.to_owned(),
            account_id: session.user.id.clone(),
            username: session.user.username.clone(),
            kind: session.user.kind,
            master_key: signed.master_key,
            device_id: session.device_id.clone(),
            tokens: tokens_of(&session),
        };
        self.notes
            .with(|s| {
                s.store.sync_set_link(&link)?;
                // from now on this server's word that it is standard is refused
                if link.kind == AccountKind::E2ee {
                    s.store.remember_e2ee(&link.server, &link.username)?;
                }
                Ok(())
            })
            .map_err(|e| SignInError::new("vault", &e.detail))?;
        self.reset();
        self.now();
        self.tell_status();
        Ok(())
    }

    fn signed_in(&self, server: &str, outcome: Outcome) -> Result<SignedIn, SignInError> {
        match outcome {
            Outcome::Done(signed) => self.link(server, signed).map(|()| SignedIn::Done),
            Outcome::SecondFactor(waiting, methods) => {
                // a passkey needs the browser, and servers send no codes by
                // mail any more
                let methods: Vec<_> = methods
                    .into_iter()
                    .filter(|m| !matches!(m, SecondFactor::Passkey | SecondFactor::Email))
                    .collect();
                if methods.is_empty() {
                    return Err(SignInError::new(
                        "passkeyOnly",
                        "this account only has a passkey as second factor",
                    ));
                }
                Ok(SignedIn::SecondFactor(Arc::new(waiting), methods))
            }
        }
    }

    /// The notes are open and do not sync with paired devices.
    pub(super) fn can_sign_in(&self) -> Result<(), SignInError> {
        match self.notes.quietly(|s| s.store.devices_paired()) {
            // one way to sync at a time: the devices are forgotten first
            Ok(true) => Err(SignInError::new(
                "devicesPaired",
                app_core::store::DEVICES_PAIRED,
            )),
            Ok(false) => Ok(()),
            Err(err) if err.kind == "locked" => {
                Err(SignInError::new("locked", "unlock the notes first"))
            }
            Err(err) => Err(SignInError::new("vault", &err.detail)),
        }
    }

    /// Signs in with a username and a password, for a server with no page of
    /// its own for it.
    pub fn sign_in(
        &self,
        address: &str,
        username: &str,
        password: &str,
    ) -> Result<SignedIn, SignInError> {
        self.can_sign_in()?;
        let address = address_of(address)?;
        let known_e2ee = self.known_e2ee(&address, username)?;
        let api = Api::new(&address);
        let outcome = sign_in::sign_in(&api, username, password, known_e2ee)?;
        self.signed_in(&address, outcome)
    }

    /// Whether these notes signed in to the account as encrypted before. The
    /// password is not sent when that cannot be read.
    pub(super) fn known_e2ee(&self, server: &str, username: &str) -> Result<bool, SignInError> {
        self.notes
            .quietly(|s| s.store.e2ee_seen(server, username))
            .map_err(|e| SignInError::new("vault", &e.detail))
    }

    /// Ends a sign-in with its second step.
    pub fn second_factor(
        &self,
        waiting: &Pending,
        method: SecondFactor,
        code: &str,
    ) -> Result<(), SignInError> {
        let signed = sign_in::second_factor(waiting, method, code)?;
        self.link(waiting.api.base(), signed)
    }

    /// Stops syncing. The server forgets this device, the notes forget the
    /// account and its key and stay here.
    pub fn disconnect(&self) -> Result<(), SignInError> {
        let vault = |e: crate::session::Failure| SignInError::new("vault", &e.detail);
        let link = self.notes.quietly(|s| s.store.sync_link()).map_err(vault)?;
        if let Some(link) = link
            && let Some(tokens) = link.tokens
        {
            // best effort: offline, the device stays listed until it expires
            let api = Api::new(&link.server);
            let _ = api.post("/auth/logout", Some(&tokens.access), &serde_json::json!({}));
        }
        self.notes.with(|s| s.store.sync_unlink()).map_err(vault)?;
        self.reset();
        self.tell_status();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(version: &str, min: u32, max: u32) -> Server {
        Server {
            address: "http://localhost:8080".into(),
            version: version.into(),
            min_protocol: min,
            max_protocol: max,
            sign_in_page: true,
        }
    }

    #[test]
    fn only_the_first_two_numbers_of_a_version_count() {
        let own = PROTOCOL_VERSION;
        let behind = |theirs: &str| server(theirs, own, own).behind("0.9.0");
        assert_eq!(behind("0.9.4"), None);
        assert_eq!(behind("0.9.0-beta.2"), None);
        assert_eq!(behind("0.8.8"), Some(Older::Server));
        assert_eq!(behind("v0.10.0"), Some(Older::App));
        assert_eq!(behind("1.0"), Some(Older::App));
        assert_eq!(behind("dev-2f1c"), None);
    }

    #[test]
    fn a_protocol_the_two_do_not_share_says_who_updates() {
        let own = PROTOCOL_VERSION;
        assert_eq!(server("1.0.0", own, own + 2).apart(), None);
        assert_eq!(server("1.0.0", own + 1, own + 2).apart(), Some(Older::App));
        assert_eq!(server("1.0.0", 0, own - 1).apart(), Some(Older::Server));
        assert_eq!(server("0.1.0", 0, own - 1).behind("0.9.0"), None);
        assert_eq!(server("1.0.0", 1, 1).protocols(), "1");
        assert_eq!(server("1.0.0", 1, 3).protocols(), "1–3");
    }
}
