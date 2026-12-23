// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The RDP session with gnome-remote-desktop, on IronRDP: TCP, TLS with the certificate pin,
//! CredSSP, then the EGFX graphics pipeline: H.264 (AVC420) decoded by VA-API or OpenH264 when
//! `Options::avc` asks for it, RemoteFX progressive otherwise. Decoded RGBA rectangles go to
//! the screen thread; a frame is acknowledged to the server once it is drawn and queued for its
//! flip, and the session waits for that flip before it handles the next PDU. The network has a
//! thread of its own (`net`), so the pointer does not wait for frames. A webcam, when there is
//! one, is offered to the host over RDPECAM (`camera`).

mod active;
pub mod camera;
mod connect;
pub mod egfx;
pub mod h264;
mod net;
pub mod vaapi;

use crate::config::Config;
use crate::logic::SessionEnd;
use crate::pin::{PinVerifier, client_config};
use crate::present::Rect;
use crate::present::cursor::{CursorUpdate, Shape};
use crate::record::Recorder;
use crate::syslog::log;
use ironrdp::connector::sspi::{self, credssp::NStatusCode};
use ironrdp::connector::{ConnectorError, ConnectorErrorKind};
use ironrdp::graphics::pointer::DecodedPointer;
use std::net::Ipv4Addr;
use std::sync::mpsc::SyncSender;
use std::time::{Duration, Instant};

/// What the session thread hands to the screen thread.
pub enum Frame {
    /// Tightly packed RGBA pixels (4 bytes each, `rect.w * rect.h` of them, row-major).
    Rgba { rect: Rect, data: Vec<u8> },
    /// The host changed its pointer (shape, position, hidden).
    Cursor(CursorUpdate),
    /// The rectangles sent so far form a frame: flip, then send `done`. The session waits for
    /// `done` before it handles the next PDU, which paces the server to the screen with at most
    /// one frame waiting for its flip.
    End { frame_id: u32, done: SyncSender<()> },
}

/// The pointer IronRDP decoded (RGBA, straight alpha: the `Accelerated` target, which the
/// session asks for with `pointer_software_rendering: false`) as a shape for the screen.
fn shape_of(pointer: &DecodedPointer) -> Option<Shape> {
    Shape::from_rgba(pointer.width, pointer.height, pointer.hotspot_x, pointer.hotspot_y, &pointer.bitmap_data)
}

/// Why a session failed, reduced to what decides the next state.
#[derive(Debug, PartialEq, Eq)]
enum SessionError {
    Io(std::io::ErrorKind),
    /// The host rejected the credentials.
    Logon,
    /// H.264 pictures keep failing to decode: the next session must not ask for AVC.
    Decoder,
    Other,
}

fn end_from(err: &SessionError, pin_mismatch: bool) -> SessionEnd {
    match err {
        _ if pin_mismatch => SessionEnd::CertMismatch,
        SessionError::Io(std::io::ErrorKind::ConnectionRefused) => SessionEnd::Refused,
        SessionError::Logon => SessionEnd::AuthFailed,
        SessionError::Io(_) | SessionError::Decoder | SessionError::Other => SessionEnd::Other,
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

/// The best H.264 decoder a session may use (spec §6): each step down is a fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Avc {
    /// No H.264: RemoteFX progressive only.
    Off,
    /// The system's OpenH264.
    Software,
    /// VA-API on the GPU if a driver decodes H.264, otherwise as `Software`.
    Hardware,
}

impl Avc {
    /// What to use after this decoder failed.
    pub fn lower(self) -> Avc {
        match self {
            Avc::Hardware => Avc::Software,
            Avc::Software | Avc::Off => Avc::Off,
        }
    }

    /// The name in the session summary of the system log.
    pub fn name(self) -> &'static str {
        match self {
            Avc::Hardware => "vaapi",
            Avc::Software => "openh264",
            Avc::Off => "none",
        }
    }
}

/// What the caller chooses for one session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Offer H.264 (AVC420) to the host, decoded at best with this.
    pub avc: Avc,
    /// Write the time each frame spent in decoding and in presenting to stderr (spec §4.5).
    pub timing: bool,
}

/// How a session went.
pub struct Outcome {
    pub end: SessionEnd,
    /// How long the active phase lasted (zero if it never started): decides whether the backoff resets.
    pub active: Duration,
    /// What the next session should ask for: the same as this one, or one step down when
    /// the decoder this session used has failed for good.
    pub avc: Avc,
}

/// Connect to `addr` and run the session until it ends. With a `recorder`, every raw EGFX payload is
/// appended to it (nothing earlier: no credentials).
pub fn run(
    cfg: &Config,
    addr: Ipv4Addr,
    size: (u32, u32),
    frames: SyncSender<Frame>,
    recorder: Option<Recorder>,
    options: Options,
) -> Outcome {
    // One verifier and one TLS config per attempt: mismatched() never resets, and a fresh
    // config has no session cache, so no resumed handshake skips the pin check.
    let pin = PinVerifier::new(cfg.cert_sha256);
    let tls = client_config(pin.clone());
    let completed = egfx::Completed::default();
    let pipeline = egfx::Pipeline::new(completed.clone(), options.avc);
    // Looked for at each session (M3 D4): offered only when there is one (D7).
    let (dvc, camera) = camera::register(egfx::channel(pipeline.clone(), recorder), crate::cam::discover());
    let (outcome, active) = match connect::connect(cfg, addr, size, tls, dvc) {
        Err(e) => (Err(e), Duration::ZERO),
        Ok((result, mut framed)) => {
            let started = Instant::now();
            let outcome = active::run(result, &mut framed, &completed, &pipeline, &frames, camera.as_ref(), options.timing);
            // Only for a session that became active: a failed attempt has nothing to report,
            // and test-vm.sh reads the last of these lines to tell H.264 from RemoteFX.
            log(&format!("olass-client: session: {} {}", pipeline.summary(), camera::summary(camera.as_ref())));
            (outcome, started.elapsed())
        }
    };
    let end = match &outcome {
        Ok(()) => SessionEnd::Closed,
        Err(e) => end_from(e, pin.mismatched()),
    };
    // From the decoder's own health, not from how the session ended: a broken decoder must
    // step the ladder down even when a present or reply error ended the session first.
    Outcome { end, active, avc: next_avc(options.avc, pipeline.decoder(), pipeline.h264_broken()) }
}

/// What the next session asks for: one step below the decoder this session had when it
/// broke, otherwise the same as this one.
fn next_avc(asked: Avc, had: Avc, is_broken: bool) -> Avc {
    if is_broken { had.lower() } else { asked }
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
        assert_eq!(end_from(&SessionError::Decoder, false), SessionEnd::Other);
    }

    #[test]
    fn pin_mismatch_wins_over_every_other_error() {
        assert_eq!(end_from(&SessionError::Logon, true), SessionEnd::CertMismatch);
        assert_eq!(end_from(&SessionError::Io(std::io::ErrorKind::ConnectionRefused), true), SessionEnd::CertMismatch);
    }

    #[test]
    fn a_broken_decoder_steps_down_from_the_one_the_session_had_however_it_ended() {
        // Asked for VA-API, got OpenH264 (no GPU), and it broke: the next session gets none.
        assert_eq!(next_avc(Avc::Hardware, Avc::Software, true), Avc::Off);
        assert_eq!(next_avc(Avc::Hardware, Avc::Hardware, true), Avc::Software);
        // A healthy decoder keeps what was asked: the GPU probe is redone next session.
        assert_eq!(next_avc(Avc::Hardware, Avc::Software, false), Avc::Hardware);
        assert_eq!(next_avc(Avc::Off, Avc::Off, false), Avc::Off);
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
