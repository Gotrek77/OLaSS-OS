// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The active stage: read PDUs, let IronRDP decode and composite them into the session image,
//! hand the damaged rectangles to the screen, and write IronRDP's replies (the EGFX frame
//! acknowledgements among them) only after the screen flipped the frame.

use super::connect::Framed;
use super::{Frame, SessionError, connector_error, egfx, io_error};
use crate::present::Rect;
use crate::syslog::log;
use ironrdp::connector::connection_activation::{
    ConnectionActivationFactory, ConnectionActivationSequence, ConnectionActivationState,
};
use ironrdp::connector::{ConnectionResult, Sequence as _};
use ironrdp::core::WriteBuf;
use ironrdp::graphics::image_processing::PixelFormat;
use ironrdp::session::image::DecodedImage;
use ironrdp::session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput};
use std::io::ErrorKind;
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::{Duration, Instant};

/// Largest desktop side accepted from the server: the image is allocated from its numbers.
const MAX_DESKTOP_SIDE: u16 = 8192;

/// Frame id for a flip that no EGFX frame asked for (bitmap updates outside the pipeline).
const NO_FRAME: u32 = u32::MAX;

struct Session<'a> {
    stage: ActiveStage,
    image: DecodedImage,
    factory: ConnectionActivationFactory,
    completed: &'a egfx::Completed,
    pipeline: &'a egfx::Pipeline,
    frames: &'a SyncSender<Frame>,
    /// A reset cleared the image and nothing was painted since: see `after_reset`.
    pending_reset: bool,
}

/// One line per presented frame for `run --timing` (spec §4.5): how long IronRDP took to decode
/// the PDUs of the frame, and how long compositing, copying and the page flip took.
fn timing_line(frame_id: u32, decode: Duration, present: Duration) -> String {
    format!("olass-client: frame {frame_id} decode_us={} present_us={}", decode.as_micros(), present.as_micros())
}

/// Ok when the server ended the session (Closed); Err for everything else.
pub fn run(
    result: ConnectionResult,
    framed: &mut Framed,
    completed: &egfx::Completed,
    pipeline: &egfx::Pipeline,
    frames: &SyncSender<Frame>,
    timing: bool,
) -> Result<(), SessionError> {
    // No read timeout while active: an idle desktop sends nothing. A vanished host is caught by
    // the keepalive and TCP_USER_TIMEOUT set in connect::tcp (about 11 s).
    let sock = &framed.get_inner_mut().0.sock;
    sock.set_read_timeout(None).and_then(|()| sock.set_write_timeout(None)).map_err(|e| io_error("socket", &e))?;
    let size = result.desktop_size;
    let stage = ActiveStageBuilder {
        static_channels: result.static_channels,
        user_channel_id: result.user_channel_id,
        io_channel_id: result.io_channel_id,
        message_channel_id: result.message_channel_id,
        share_id: result.share_id,
        compression_type: result.compression_type,
        enable_server_pointer: result.enable_server_pointer,
        pointer_software_rendering: result.pointer_software_rendering,
    }
    .build();
    let image = new_image(size.width, size.height)?;
    let mut session = Session {
        stage, image, factory: result.activation_factory, completed, pipeline, frames, pending_reset: false,
    };
    let mut decoding = Duration::ZERO;
    loop {
        let (action, payload) = match framed.read_pdu() {
            Ok(pdu) => pdu,
            Err(e) if is_disconnect(e.kind()) => return Ok(()),
            Err(e) => return Err(io_error("read", &e)),
        };
        let received = Instant::now();
        let outputs = session
            .stage
            .process(&mut session.image, action, &payload, framed.last_read_at())
            .map_err(|e| other("process", &e))?;
        let decoded = Instant::now();
        // A frame may span several PDUs: their decoding adds up until it is presented.
        decoding += decoded - received;
        if let Some(frame_id) = session.present()? {
            if timing {
                // To stderr only: the system log costs a process per line.
                eprintln!("{}", timing_line(frame_id, decoding, decoded.elapsed()));
            }
            decoding = Duration::ZERO;
        }
        if session.pipeline.h264_broken() {
            log("olass-client: session: H.264 pictures keep failing to decode");
            return Err(SessionError::Decoder);
        }
        if session.reply(framed, outputs)? {
            return Ok(());
        }
    }
}

/// The session image, refusing server-chosen sizes that would make a huge allocation.
fn new_image(width: u16, height: u16) -> Result<DecodedImage, SessionError> {
    if !fits_desktop(width, height) {
        return Err(other("desktop size", &format_args!("{width}x{height} exceeds {MAX_DESKTOP_SIDE}x{MAX_DESKTOP_SIDE}")));
    }
    Ok(DecodedImage::new(PixelFormat::RgbA32, width, height))
}

fn fits_desktop(width: u16, height: u16) -> bool {
    width <= MAX_DESKTOP_SIDE && height <= MAX_DESKTOP_SIDE
}

/// The rectangles to show after a composite. A reset clears the image (grd sends one when the
/// session starts): shown alone it would flash black over the status screen until the first
/// frame. So it is held back, and the next paint covers the whole image instead.
fn after_reset(pending: &mut bool, reset: bool, rects: Vec<Rect>, full: Rect) -> Vec<Rect> {
    *pending |= reset;
    if !*pending || rects.is_empty() {
        return rects;
    }
    *pending = false;
    vec![full]
}

fn is_disconnect(kind: ErrorKind) -> bool {
    matches!(kind, ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted)
}

fn other(context: &str, e: &dyn std::fmt::Display) -> SessionError {
    log(&format!("olass-client: session: {context}: {e}"));
    SessionError::Other
}

fn screen_gone() -> SessionError {
    log("olass-client: session: the screen thread is gone");
    SessionError::Other
}

impl Session<'_> {
    /// Send the damaged rectangles (EGFX output from the pipeline, anything else from the
    /// stage); when a frame ended (or anything was painted), wait until the screen flipped it
    /// and return its id.
    fn present(&mut self) -> Result<Option<u32>, SessionError> {
        let done = self.pipeline.composite(&mut self.image).map_err(|e| other("composite", &e))?;
        let mut rects = done.regions;
        rects.extend(self.stage.take_damage_regions().iter().map(egfx::rect_of));
        let rects = after_reset(&mut self.pending_reset, done.reset, rects, egfx::full_rect(&self.image));
        let stride = self.image.stride();
        for &rect in &rects {
            let Some(data) = egfx::copy_rect(self.image.data(), stride, rect) else { continue };
            self.frames.send(Frame::Rgba { rect, data }).map_err(|_| screen_gone())?;
        }
        let frame_id = match self.completed.take() {
            Some(id) => id,
            None if !rects.is_empty() => NO_FRAME,
            None => return Ok(None),
        };
        let (done, flipped) = sync_channel(1);
        self.frames.send(Frame::End { frame_id, done }).map_err(|_| screen_gone())?;
        flipped.recv().map_err(|_| screen_gone())?;
        Ok(Some(frame_id))
    }

    /// Act on IronRDP's outputs in order. Returns true when the server ended the session.
    fn reply(&mut self, framed: &mut Framed, outputs: Vec<ActiveStageOutput>) -> Result<bool, SessionError> {
        for out in outputs {
            match out {
                ActiveStageOutput::ResponseFrame(frame) => {
                    framed.write_all(&frame).map_err(|e| io_error("write", &e))?;
                }
                ActiveStageOutput::Terminate(reason) => {
                    log(&format!("olass-client: session: server ended the session: {reason}"));
                    return Ok(true);
                }
                ActiveStageOutput::DeactivateAll => self.reactivate(framed)?,
                // grd in extend mode paints the pointer into the frames and sends only "hidden";
                // what arrives is counted for the session summary, nothing is drawn.
                ActiveStageOutput::PointerBitmap(_) => egfx::count(&self.pipeline.stats().pointer_bitmaps),
                ActiveStageOutput::PointerPosition { .. } => egfx::count(&self.pipeline.stats().pointer_positions),
                ActiveStageOutput::PointerHidden | ActiveStageOutput::PointerDefault => {
                    egfx::count(&self.pipeline.stats().pointer_system);
                }
                _ => {}
            }
        }
        Ok(false)
    }

    /// The Deactivation-Reactivation Sequence, as `crates/ironrdp-client/src/rdp.rs` runs it.
    fn reactivate(&mut self, framed: &mut Framed) -> Result<(), SessionError> {
        let mut seq = self.factory.create();
        let mut buf = WriteBuf::new();
        loop {
            step(framed, &mut seq, &mut buf)?;
            match seq.connection_activation_state() {
                ConnectionActivationState::Finalized {
                    desktop_size,
                    share_id,
                    enable_server_pointer,
                    pointer_software_rendering,
                    static_channel_chunk_size,
                    ..
                } => {
                    self.image = new_image(desktop_size.width, desktop_size.height)?;
                    let ok = self.stage.reactivate(
                        seq.io_channel_id(),
                        seq.user_channel_id(),
                        share_id,
                        enable_server_pointer,
                        pointer_software_rendering,
                        static_channel_chunk_size,
                    );
                    return if ok { Ok(()) } else { Err(other("reactivate", &"invalid static channel chunk size")) };
                }
                ConnectionActivationState::Redirected { .. } => {
                    return Err(other("reactivate", &"server redirection is not supported"));
                }
                _ => {}
            }
        }
    }
}

/// `ironrdp_blocking::single_sequence_step`, which only takes a `ClientConnector`, for the
/// activation sequence.
fn step(framed: &mut Framed, seq: &mut ConnectionActivationSequence, buf: &mut WriteBuf) -> Result<(), SessionError> {
    buf.clear();
    let written = match seq.next_pdu_hint() {
        Some(hint) => {
            let pdu = framed.read_by_hint(hint).map_err(|e| io_error("reactivation read", &e))?;
            seq.step(&pdu, framed.last_read_at(), buf)
        }
        None => seq.step_no_input(buf),
    }
    .map_err(|e| connector_error("reactivation", &e))?;
    if let Some(len) = written.size() {
        framed.write_all(&buf[..len]).map_err(|e| io_error("reactivation write", &e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Rect = Rect { x: 0, y: 0, w: 4, h: 3 };
    const R: Rect = Rect { x: 1, y: 1, w: 1, h: 1 };

    #[test]
    fn timing_line_is_in_microseconds() {
        let line = timing_line(7, Duration::from_micros(1500), Duration::from_millis(16));
        assert_eq!(line, "olass-client: frame 7 decode_us=1500 present_us=16000");
    }

    #[test]
    fn a_reset_alone_paints_nothing() {
        let mut pending = false;
        assert_eq!(after_reset(&mut pending, true, vec![], FULL), []);
        assert!(pending);
    }

    #[test]
    fn the_paint_after_a_reset_covers_the_whole_image_once() {
        let mut pending = true;
        assert_eq!(after_reset(&mut pending, false, vec![], FULL), [], "empty frame: still held");
        assert_eq!(after_reset(&mut pending, false, vec![R], FULL), [FULL]);
        assert!(!pending);
        assert_eq!(after_reset(&mut pending, false, vec![R], FULL), [R]);
    }

    #[test]
    fn a_reset_and_a_paint_together_cover_the_whole_image() {
        let mut pending = false;
        assert_eq!(after_reset(&mut pending, true, vec![R], FULL), [FULL]);
        assert!(!pending);
    }

    #[test]
    fn without_a_reset_rects_pass_through() {
        let mut pending = false;
        assert_eq!(after_reset(&mut pending, false, vec![R, R], FULL), [R, R]);
    }

    #[test]
    fn desktop_sizes_up_to_8192_are_accepted() {
        assert!(fits_desktop(1920, 1080));
        assert!(fits_desktop(MAX_DESKTOP_SIDE, MAX_DESKTOP_SIDE));
    }

    #[test]
    fn larger_desktop_sizes_are_refused_without_allocating() {
        assert!(!fits_desktop(MAX_DESKTOP_SIDE + 1, 1080));
        assert!(!fits_desktop(1920, u16::MAX));
        assert!(matches!(new_image(u16::MAX, u16::MAX), Err(SessionError::Other)));
    }
}
