// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The active stage: read PDUs, let IronRDP decode and composite them into the session image,
//! hand the damaged rectangles to the screen, and write IronRDP's replies (the EGFX frame
//! acknowledgements among them) only after the screen flipped the frame.

use super::connect::Framed;
use super::{Frame, SessionError, connector_error, egfx, io_error};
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

/// Frame id for a flip that no EGFX frame asked for (bitmap updates outside the pipeline).
const NO_FRAME: u32 = u32::MAX;

struct Session<'a> {
    stage: ActiveStage,
    image: DecodedImage,
    factory: ConnectionActivationFactory,
    completed: &'a egfx::Completed,
    frames: &'a SyncSender<Frame>,
}

/// Ok when the server ended the session (Closed); Err for everything else.
pub fn run(
    result: ConnectionResult,
    framed: &mut Framed,
    completed: &egfx::Completed,
    frames: &SyncSender<Frame>,
) -> Result<(), SessionError> {
    // ponytail: no read timeout while active, an idle desktop sends nothing; a host that
    // vanishes without a FIN or RST parks the thread until TCP gives up.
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
    let image = DecodedImage::new(PixelFormat::RgbA32, size.width, size.height);
    let mut session = Session { stage, image, factory: result.activation_factory, completed, frames };
    loop {
        let (action, payload) = match framed.read_pdu() {
            Ok(pdu) => pdu,
            Err(e) if is_disconnect(e.kind()) => return Ok(()),
            Err(e) => return Err(io_error("read", &e)),
        };
        let outputs = session
            .stage
            .process(&mut session.image, action, &payload, framed.last_read_at())
            .map_err(|e| other("process", &e))?;
        session.present()?;
        if session.reply(framed, outputs)? {
            return Ok(());
        }
    }
}

fn is_disconnect(kind: ErrorKind) -> bool {
    matches!(kind, ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted)
}

fn other(context: &str, e: &dyn std::fmt::Display) -> SessionError {
    eprintln!("olass-client: session: {context}: {e}");
    SessionError::Other
}

fn screen_gone() -> SessionError {
    eprintln!("olass-client: session: the screen thread is gone");
    SessionError::Other
}

impl Session<'_> {
    /// Send the damaged rectangles; when a frame ended (or anything was painted), wait until
    /// the screen flipped it.
    fn present(&mut self) -> Result<(), SessionError> {
        let regions = self.stage.take_damage_regions();
        let stride = self.image.stride();
        for region in &regions {
            let rect = egfx::rect_of(region);
            let Some(data) = egfx::copy_rect(self.image.data(), stride, rect) else { continue };
            self.frames.send(Frame::Rgba { rect, data }).map_err(|_| screen_gone())?;
        }
        let frame_id = match self.completed.take() {
            Some(id) => id,
            None if !regions.is_empty() => NO_FRAME,
            None => return Ok(()),
        };
        let (done, flipped) = sync_channel(1);
        self.frames.send(Frame::End { frame_id, done }).map_err(|_| screen_gone())?;
        flipped.recv().map_err(|_| screen_gone())
    }

    /// Act on IronRDP's outputs in order. Returns true when the server ended the session.
    fn reply(&mut self, framed: &mut Framed, outputs: Vec<ActiveStageOutput>) -> Result<bool, SessionError> {
        for out in outputs {
            match out {
                ActiveStageOutput::ResponseFrame(frame) => {
                    framed.write_all(&frame).map_err(|e| io_error("write", &e))?;
                }
                ActiveStageOutput::Terminate(reason) => {
                    eprintln!("olass-client: session: server ended the session: {reason}");
                    return Ok(true);
                }
                ActiveStageOutput::DeactivateAll => self.reactivate(framed)?,
                // The pointer arrives in M2; nothing else needs an answer from this client.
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
                    self.image = DecodedImage::new(PixelFormat::RgbA32, desktop_size.width, desktop_size.height);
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
