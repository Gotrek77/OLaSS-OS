// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! States and retry timing, ported from stick/files/sd-client-lib.sh (same numbers, same tests).

/// Backoff ceiling in seconds.
pub const BACKOFF_MAX: u64 = 15;
/// Wrong password or certificate: it will not fix itself, retry slowly but never give up
/// (a forged mDNS answer must not park the stick until reboot).
pub const RETRY_AUTH: u64 = 60;
/// Short retry for unreachable host, no network, host not found.
pub const RETRY_SHORT: u64 = 3;
/// A session longer than this was healthy: the backoff starts again from zero.
pub const HEALTHY_SESSION_SECS: u64 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    NoNet,
    Searching,
    Connecting,
    Disconnected,
    Unreachable,
    Auth,
    Cert,
    BadConf,
}

impl State {
    /// Suffix of the `client_*` message key in lang/*.lang.
    pub fn key(self) -> &'static str {
        match self {
            State::NoNet => "nonet",
            State::Searching => "searching",
            State::Connecting => "connecting",
            State::Disconnected => "disconnected",
            State::Unreachable => "unreachable",
            State::Auth => "auth",
            State::Cert => "cert",
            State::BadConf => "badconf",
        }
    }
}

/// How a connection attempt or session ended, as `session` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionEnd {
    Closed,
    AuthFailed,
    CertMismatch,
    Refused,
    Other,
}

pub fn classify(end: SessionEnd) -> State {
    match end {
        SessionEnd::AuthFailed => State::Auth,
        SessionEnd::CertMismatch => State::Cert,
        SessionEnd::Refused => State::Unreachable,
        SessionEnd::Closed | SessionEnd::Other => State::Disconnected,
    }
}

pub fn next_backoff(cur: u64) -> u64 {
    if cur == 0 {
        2
    } else {
        (cur * 2).min(BACKOFF_MAX)
    }
}

pub fn retry_delay(state: State, backoff: u64) -> u64 {
    match state {
        State::Auth | State::Cert => RETRY_AUTH,
        State::Unreachable => RETRY_SHORT,
        _ => backoff,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backoff_doubles_to_cap() {
        assert_eq!([0, 2, 4, 8, 15].map(next_backoff), [2, 4, 8, 15, 15]);
    }
    #[test]
    fn classify_ends() {
        assert_eq!(classify(SessionEnd::Closed), State::Disconnected);
        assert_eq!(classify(SessionEnd::AuthFailed), State::Auth);
        assert_eq!(classify(SessionEnd::CertMismatch), State::Cert);
        assert_eq!(classify(SessionEnd::Refused), State::Unreachable);
        assert_eq!(classify(SessionEnd::Other), State::Disconnected);
    }
    #[test]
    fn delays() {
        assert_eq!(retry_delay(State::Auth, 8), 60);
        assert_eq!(retry_delay(State::Cert, 2), 60);
        assert_eq!(retry_delay(State::Unreachable, 8), 3);
        assert_eq!(retry_delay(State::Disconnected, 8), 8);
    }
    #[test]
    fn keys_match_lang_files() {
        assert_eq!(State::NoNet.key(), "nonet");
        assert_eq!(State::BadConf.key(), "badconf");
    }
}
