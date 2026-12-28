// SPDX-License-Identifier: AGPL-3.0-or-later

//! Calls to the server's api: JSON in and out, the protocol header, errors
//! sorted into what the sync loop and the sign-in screens need to know.
//! Blocking on purpose: it runs on the threads of the sync, or one of its own.

use std::time::Duration;

use app_core::clock::Clock as _;
use app_protocol::{ApiError, PROTOCOL_HEADER, PROTOCOL_VERSION, ServerInfo};
use serde::Serialize;
use serde::de::DeserializeOwned;
use ureq::Agent;

/// Why a call failed.
#[derive(Debug, Clone)]
pub enum HttpError {
    /// No answer: no network, a name that does not resolve, a timeout.
    Offline(String),
    /// The server's certificate does not check out: someone may stand in
    /// between. Never a reason to try plain http.
    Certificate(String),
    /// The server answered with an error.
    Api {
        /// HTTP status.
        status: u16,
        /// Its body, or a stand-in when it was not one of ours.
        body: ApiError,
    },
}

impl HttpError {
    pub fn code(&self) -> &str {
        match self {
            Self::Offline(_) => "offline",
            Self::Certificate(_) => "certificate",
            Self::Api { body, .. } => &body.error,
        }
    }
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Offline(why) => write!(f, "cannot reach the server: {why}"),
            Self::Certificate(why) => {
                write!(f, "the server's certificate does not check out: {why}")
            }
            Self::Api { status, body } => write!(f, "{status} {}: {}", body.error, body.message),
        }
    }
}

/// The server's clock against this device's.
pub enum ServerClock {
    /// Within [`app_protocol::CLOCK_TOLERANCE_MS`].
    Agrees,
    /// Further apart, by this many ms: positive when this device is ahead.
    Off(i64),
    /// The answer had no `Date` that reads: nothing to compare.
    Unsaid,
}

/// One server.
#[derive(Clone)]
pub struct Api {
    base: String,
    agent: Agent,
    /// For files: no overall time limit, a large file takes what it takes,
    /// but a connection that stops moving still ends.
    files: Agent,
}

/// What a call answered: the body and its status, for the calls whose
/// success comes in two shapes (a session, or a second factor to give).
pub struct Answer {
    pub status: u16,
    pub body: serde_json::Value,
}

impl Answer {
    pub fn parse<T: DeserializeOwned>(self) -> Result<T, HttpError> {
        serde_json::from_value(self.body).map_err(|e| HttpError::Api {
            status: self.status,
            body: ApiError {
                error: "invalidAnswer".into(),
                message: e.to_string(),
                retry_after_seconds: None,
            },
        })
    }
}

/// A server address as typed: `notes.example.org`, with or without the
/// scheme, a trailing slash or the api path. Plain http only for this
/// machine and private networks, where a home server often has no
/// certificate.
pub fn normalize(address: &str) -> Result<String, &'static str> {
    let typed = address.trim();
    if typed.is_empty() {
        return Err("empty");
    }
    let mut text = if typed.contains("://") {
        typed.to_owned()
    } else {
        format!("https://{typed}")
    };
    while text.ends_with('/') && !text.ends_with("://") {
        text.pop();
    }
    if let Some(rest) = text.strip_suffix("/api/v1") {
        let rest = rest.len();
        text.truncate(rest);
    }
    let (scheme, rest) = text.split_once("://").ok_or("invalid")?;
    let host = host_of(rest);
    if host.is_empty() || rest.contains(char::is_whitespace) {
        return Err("invalid");
    }
    match scheme {
        "https" => Ok(text),
        "http" if is_private(&host) => Ok(text),
        "http" => Err("insecure"),
        _ => Err("invalid"),
    }
}

/// The host of an address after its `scheme://`, lowercase: what is
/// before the path, query or fragment, without a `user@` and the port, and
/// without the brackets of an IPv6 address.
fn host_of(rest: &str) -> String {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit('@').next().unwrap_or_default();
    match host_port.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => host_port.split(':').next().unwrap_or_default(),
    }
    .to_ascii_lowercase()
}

fn is_private(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let named = |suffix: &str| host.rsplit_once('.').is_some_and(|(_, end)| end == suffix);
    if host == "localhost" || named("local") || named("localhost") {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        Ok(std::net::IpAddr::V6(ip)) => {
            ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local()
        }
        Err(_) => false,
    }
}

impl Api {
    pub fn new(base: &str) -> Self {
        let agent: Agent = Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(60)))
            .http_status_as_error(false)
            // a sync server has no reason to send its calls elsewhere, and a
            // redirect could take them from https to http
            .max_redirects(0)
            .user_agent(format!("{}/{}", app_brand::SLUG, app_brand::VERSION))
            .build()
            .into();
        let files: Agent = Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(None)
            .timeout_per_read(Some(Duration::from_secs(60)))
            .timeout_per_write(Some(Duration::from_secs(60)))
            .http_status_as_error(false)
            .max_redirects(0)
            .user_agent(format!("{}/{}", app_brand::SLUG, app_brand::VERSION))
            .build()
            .into();
        Self {
            base: base.trim_end_matches('/').to_owned(),
            agent,
            files,
        }
    }

    /// Sends raw bytes with extra headers: one part of a file.
    pub fn put_bytes(
        &self,
        path: &str,
        token: &str,
        headers: &[(&str, String)],
        bytes: &[u8],
    ) -> Result<Answer, HttpError> {
        let mut request = self
            .files
            .put(format!("{}/api/v1{path}", self.base))
            .header(PROTOCOL_HEADER, PROTOCOL_VERSION.to_string())
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/octet-stream");
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        read(request.send(bytes).map_err(offline)?)
    }

    /// A file's content as a stream, read as it arrives.
    pub fn get_stream(
        &self,
        path: &str,
        token: &str,
    ) -> Result<Box<dyn std::io::Read + Send>, HttpError> {
        let response = self
            .files
            .get(format!("{}/api/v1{path}", self.base))
            .header(PROTOCOL_HEADER, PROTOCOL_VERSION.to_string())
            .header("authorization", format!("Bearer {token}"))
            .call()
            .map_err(offline)?;
        if response.status().is_success() {
            let reader = response
                .into_body()
                .into_with_config()
                .limit(u64::MAX)
                .reader();
            return Ok(Box::new(reader));
        }
        read(response).map(|_| -> Box<dyn std::io::Read + Send> { Box::new(std::io::empty()) })
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    /// The server's name and protocol range, the one call without the
    /// protocol header.
    pub fn info(&self) -> Result<ServerInfo, HttpError> {
        let response = self
            .agent
            .get(format!("{}/api/v1/info", self.base))
            .call()
            .map_err(offline)?;
        read(response)?.parse()
    }

    /// This device's clock against the server's, from the `Date` every
    /// answer carries, whatever the server's version.
    pub fn clock(&self) -> Result<ServerClock, HttpError> {
        let clock = app_core::clock::SystemClock;
        let before = clock.now();
        let response = self
            .agent
            .get(format!("{}/api/v1/info", self.base))
            .call()
            .map_err(offline)?;
        let after = clock.now();
        Ok(match server_time(&response) {
            None => ServerClock::Unsaid,
            Some(theirs) => app_protocol::clock_off(before, after, theirs, 1000)
                .map_or(ServerClock::Agrees, ServerClock::Off),
        })
    }

    pub fn get(&self, path: &str, token: Option<&str>) -> Result<Answer, HttpError> {
        let mut request = self
            .agent
            .get(format!("{}/api/v1{path}", self.base))
            .header(PROTOCOL_HEADER, PROTOCOL_VERSION.to_string());
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        read(request.call().map_err(offline)?)
    }

    pub fn post(
        &self,
        path: &str,
        token: Option<&str>,
        body: &impl Serialize,
    ) -> Result<Answer, HttpError> {
        let mut request = self
            .agent
            .post(format!("{}/api/v1{path}", self.base))
            .header(PROTOCOL_HEADER, PROTOCOL_VERSION.to_string());
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        read(request.send_json(body).map_err(offline)?)
    }

    pub fn delete(&self, path: &str, token: Option<&str>) -> Result<Answer, HttpError> {
        let mut request = self
            .agent
            .delete(format!("{}/api/v1{path}", self.base))
            .header(PROTOCOL_HEADER, PROTOCOL_VERSION.to_string());
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        read(request.call().map_err(offline)?)
    }
}

/// The time in an answer's `Date` header, `None` without one that reads.
fn server_time<B>(response: &ureq::http::Response<B>) -> Option<i64> {
    let date = response.headers().get("date")?.to_str().ok()?;
    app_core::clock::from_http_date(date)
}

#[expect(clippy::needless_pass_by_value, reason = "used as map_err(offline)")]
fn offline(err: ureq::Error) -> HttpError {
    let text = err.to_string();
    let tls = matches!(err, ureq::Error::Tls(_) | ureq::Error::Rustls(_))
        || text.to_ascii_lowercase().contains("certificate");
    if tls {
        HttpError::Certificate(text)
    } else {
        HttpError::Offline(text)
    }
}

fn read(mut response: ureq::http::Response<ureq::Body>) -> Result<Answer, HttpError> {
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_string()
        .map_err(offline)?;
    let body: serde_json::Value = if text.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text))
    };
    if (200..300).contains(&status) {
        return Ok(Answer { status, body });
    }
    let body = serde_json::from_value::<ApiError>(body.clone()).unwrap_or_else(|_| ApiError {
        error: "httpError".into(),
        message: format!("{status}: not an answer of this server ({body})"),
        retry_after_seconds: None,
    });
    Err(HttpError::Api { status, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(date: Option<&str>) -> ureq::http::Response<()> {
        let mut builder = ureq::http::Response::builder();
        if let Some(date) = date {
            builder = builder.header("date", date);
        }
        builder.body(()).unwrap()
    }

    #[test]
    fn the_server_time_comes_from_the_date_header() {
        assert_eq!(
            server_time(&answer(Some("Fri, 23 Oct 2026 08:00:00 GMT"))),
            Some(1_792_742_400_000)
        );
        // no header, or one that does not read: no check
        assert_eq!(server_time(&answer(None)), None);
        assert_eq!(server_time(&answer(Some("soon"))), None);
    }

    #[test]
    fn addresses_are_read_like_people_type_them() {
        assert_eq!(
            normalize("notes.example.org").unwrap(),
            "https://notes.example.org"
        );
        assert_eq!(
            normalize(" https://notes.example.org/api/v1/ ").unwrap(),
            "https://notes.example.org"
        );
        assert_eq!(
            normalize("http://localhost:8080").unwrap(),
            "http://localhost:8080"
        );
        assert_eq!(
            normalize("http://192.168.1.20:8080").unwrap(),
            "http://192.168.1.20:8080"
        );
        assert_eq!(normalize("http://[::1]:8080").unwrap(), "http://[::1]:8080");
        // an instance under a path keeps it, with or without the api part
        assert_eq!(
            normalize("example.org/notes/").unwrap(),
            "https://example.org/notes"
        );
        assert_eq!(
            normalize("https://example.org/notes/api/v1").unwrap(),
            "https://example.org/notes"
        );
        assert_eq!(normalize("http://nas.local").unwrap(), "http://nas.local");
        assert_eq!(normalize("http://notes.example.org"), Err("insecure"));
        assert_eq!(normalize("http://8.8.8.8"), Err("insecure"));
        // the host ends before a query, whatever the query ends with
        assert_eq!(normalize("http://evil.example?.local"), Err("insecure"));
        assert_eq!(normalize("http://evil.example#.local"), Err("insecure"));
        assert_eq!(normalize("ftp://x"), Err("invalid"));
        assert_eq!(normalize("https://"), Err("invalid"));
        assert_eq!(normalize("   "), Err("empty"));
    }
}
