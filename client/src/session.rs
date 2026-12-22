// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The RDP session with gnome-remote-desktop, on IronRDP: TCP, TLS with the certificate pin,
//! CredSSP, then the EGFX graphics pipeline without H.264. Decoded RGBA rectangles go to the
//! screen thread; a frame is acknowledged to the server only after the screen flipped it.

mod active;
mod connect;
pub mod egfx;
#[allow(dead_code)] // ponytail: wired into the pipeline in the next task, which removes this line
pub mod h264;

use crate::config::Config;
use crate::logic::SessionEnd;
use crate::pin::{PinVerifier, client_config};
use crate::present::Rect;
use crate::record::Recorder;
use crate::syslog::log;
use ironrdp::connector::sspi::{self, credssp::NStatusCode};
use ironrdp::connector::{ConnectorError, ConnectorErrorKind};
use std::net::Ipv4Addr;
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

/// What the session thread hands to the screen thread.
pub enum Frame {
    /// Tightly packed RGBA pixels (4 bytes each, `rect.w * rect.h` of them, row-major).
    Rgba { rect: Rect, data: Vec<u8> },
    /// The rectangles sent so far form a frame: flip, then send `done`. The server gets the
    /// frame acknowledgement only after `done`, which is what paces it to the screen.
    End { frame_id: u32, done: SyncSender<()> },
}

/// Why a session failed, reduced to what decides the next state.
#[derive(Debug, PartialEq, Eq)]
enum SessionError {
    Io(std::io::ErrorKind),
    /// The host rejected the credentials.
    Logon,
    Other,
}

fn end_from(err: &SessionError, pin_mismatch: bool) -> SessionEnd {
    match err {
        _ if pin_mismatch => SessionEnd::CertMismatch,
        SessionError::Io(std::io::ErrorKind::ConnectionRefused) => SessionEnd::Refused,
        SessionError::Logon => SessionEnd::AuthFailed,
        SessionError::Io(_) | SessionError::Other => SessionEnd::Other,
    }
}

fn is_logon_failure(e: &sspi::Error) -> bool {
    e.nstatus == Some(NStatusCode::LOGON_FAILURE) || e.error_type == sspi::ErrorKind::LogonDenied
}

fn classify_connector(e: &ConnectorError) -> SessionError {
    match e.kind() {
        ConnectorErrorKind::AccessDenied => SessionError::Logon,
        ConnectorErrorKind::Credssp(e) if is_logon_failure(e) => SessionError::Logon,
        _ => SessionError::Other,
    }
}

/// Diagnostics to the system log. Neither IronRDP, sspi nor rustls put the password in their errors,
/// and nothing here formats the `Config` or the connector configuration.
fn connector_error(context: &str, e: &ConnectorError) -> SessionError {
    log(&format!("olass-client: session: {context}: {e}"));
    classify_connector(e)
}

fn io_error(context: &str, e: &std::io::Error) -> SessionError {
    log(&format!("olass-client: session: {context}: {e}"));
    SessionError::Io(e.kind())
}

/// Connect to `addr` and run the session until it ends. Returns how it ended and how long the
/// active phase lasted (zero if it never started), which decides whether the backoff resets.
/// With a `recorder`, every raw EGFX payload is appended to it (nothing earlier: no credentials).
pub fn run(
    cfg: &Config,
    addr: Ipv4Addr,
    size: (u32, u32),
    frames: SyncSender<Frame>,
    recorder: Option<Recorder>,
) -> (SessionEnd, Duration) {
    // One verifier and one TLS config per attempt: mismatched() never resets, and a fresh
    // config has no session cache, so no resumed handshake skips the pin check.
    let pin = PinVerifier::new(cfg.cert_sha256);
    let tls = client_config(pin.clone());
    let completed = egfx::Completed::default();
    let pipeline = egfx::Pipeline::new(completed.clone());
    let (outcome, active) = match connect::connect(cfg, addr, size, tls, pipeline.clone(), recorder) {
        Err(e) => (Err(e), Duration::ZERO),
        Ok((result, mut framed)) => {
            let started = Instant::now();
            let outcome = active::run(result, &mut framed, &completed, &pipeline, &frames);
            (outcome, started.elapsed())
        }
    };
    let end = match outcome {
        Ok(()) => SessionEnd::Closed,
        Err(e) => end_from(&e, pin.mismatched()),
    };
    (end, active)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_errors() {
        assert_eq!(end_from(&SessionError::Other, true), SessionEnd::CertMismatch);
        assert_eq!(end_from(&SessionError::Io(std::io::ErrorKind::ConnectionRefused), false), SessionEnd::Refused);
        assert_eq!(end_from(&SessionError::Logon, false), SessionEnd::AuthFailed);
        assert_eq!(end_from(&SessionError::Other, false), SessionEnd::Other);
    }

    #[test]
    fn pin_mismatch_wins_over_every_other_error() {
        assert_eq!(end_from(&SessionError::Logon, true), SessionEnd::CertMismatch);
        assert_eq!(end_from(&SessionError::Io(std::io::ErrorKind::ConnectionRefused), true), SessionEnd::CertMismatch);
    }

    #[test]
    fn other_io_errors_are_other() {
        assert_eq!(end_from(&SessionError::Io(std::io::ErrorKind::TimedOut), false), SessionEnd::Other);
    }

    fn credssp(e: sspi::Error) -> ConnectorError {
        ConnectorError::new("CredSSP", ConnectorErrorKind::Credssp(e))
    }

    #[test]
    fn logon_failure_status_from_the_host_is_logon() {
        let e = sspi::Error::new_with_nstatus(sspi::ErrorKind::InternalError, "x", NStatusCode::LOGON_FAILURE);
        assert_eq!(classify_connector(&credssp(e)), SessionError::Logon);
    }

    #[test]
    fn logon_denied_and_access_denied_are_logon() {
        let e = sspi::Error::new(sspi::ErrorKind::LogonDenied, "x");
        assert_eq!(classify_connector(&credssp(e)), SessionError::Logon);
        let e = ConnectorError::new("connect", ConnectorErrorKind::AccessDenied);
        assert_eq!(classify_connector(&e), SessionError::Logon);
    }

    #[test]
    fn other_credssp_and_connector_errors_are_other() {
        let e = sspi::Error::new_with_nstatus(sspi::ErrorKind::InternalError, "x", NStatusCode::IO_TIMEOUT);
        assert_eq!(classify_connector(&credssp(e)), SessionError::Other);
        let e = sspi::Error::new(sspi::ErrorKind::InvalidToken, "x");
        assert_eq!(classify_connector(&credssp(e)), SessionError::Other);
        let e = ConnectorError::new("connect", ConnectorErrorKind::General);
        assert_eq!(classify_connector(&e), SessionError::Other);
    }
}
