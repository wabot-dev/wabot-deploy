//! The browser an agent's request to connect was started in.
//!
//! A cookie, for two things. The request is answered only from the
//! browser that carries it, so a link to somebody else's request hands
//! nothing over. And a person who had to sign in first is brought back
//! to what they were asked, which the sign-in pages know nothing about.

use wabot::rest::axum::http::HeaderMap;

use crate::infra::accounts::{sessions, sha256_hex};

pub const COOKIE_NAME: &str = "__Host-wabot_connect";

/// As long as a request waits for its answer.
const SECONDS: i64 = 10 * 60;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connecting {
    /// The request this browser started last.
    pub request: String,
    secret: String,
}

impl Connecting {
    /// What the request is kept under: the secret's digest, so a database
    /// read gives nobody a cookie to present.
    pub fn binding(&self) -> String {
        sha256_hex(&self.secret)
    }
}

/// A secret for a browser about to start a request, and what the request
/// is bound to.
pub fn begin() -> (String, String) {
    let secret = wabot::prelude::password::generate(32);
    let binding = sha256_hex(&secret);
    (secret, binding)
}

pub fn set_cookie(request: &str, secret: &str) -> String {
    format!(
        "{COOKIE_NAME}={request}.{secret}; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age={SECONDS}"
    )
}

pub fn clear_cookie() -> String {
    format!("{COOKIE_NAME}=; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=0")
}

pub fn from_headers(headers: &HeaderMap) -> Option<Connecting> {
    let held = sessions::cookie(headers, COOKIE_NAME)?;
    let (request, secret) = held.split_once('.')?;
    (!request.is_empty() && !secret.is_empty()).then(|| Connecting {
        request: request.to_string(),
        secret: secret.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use wabot::rest::axum::http::header;

    fn carrying(cookie: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, cookie.parse().expect("a header"));
        headers
    }

    #[test]
    fn a_browser_carries_the_request_it_started_and_what_binds_it() {
        let (secret, binding) = begin();
        let cookie = set_cookie("req-1", &secret);
        let pair = cookie.split(';').next().expect("a pair");
        let held = from_headers(&carrying(pair)).expect("read back");
        assert_eq!(held.request, "req-1");
        assert_eq!(held.binding(), binding);
        assert_ne!(binding, secret, "what is kept is not what is presented");
    }

    #[test]
    fn a_cookie_that_is_not_one_binds_nothing() {
        for cookie in [
            "other=1",
            "__Host-wabot_connect=",
            "__Host-wabot_connect=no-dot",
            "__Host-wabot_connect=.secret",
            "__Host-wabot_connect=req.",
        ] {
            assert_eq!(from_headers(&carrying(cookie)), None, "{cookie}");
        }
    }

    #[test]
    fn the_cookie_is_the_hosts_alone_and_lapses_with_the_request() {
        let cookie = set_cookie("req-1", "s");
        for attribute in [
            "HttpOnly",
            "Secure",
            "SameSite=Lax",
            "Path=/",
            "Max-Age=600",
        ] {
            assert!(cookie.contains(attribute), "{attribute}: {cookie}");
        }
        assert!(clear_cookie().contains("Max-Age=0"));
    }
}
