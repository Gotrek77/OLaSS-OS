// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The active stage: read PDUs, let IronRDP decode and composite them into the session image,
//! hand the damaged rectangles to the screen, and write IronRDP's replies (the EGFX frame
//! acknowledgements among them) once the frame is drawn and queued for its flip; the flip is
//! waited for before the next PDU is handled. Between PDUs, `Inbox` reads what has arrived and
//! lets the pointer and the round trip probes overtake the graphics. While a webcam streams,
//! reads wait at most `CAMERA_POLL` and the camera's samples are sent in between (M3 D1).

use super::camera::Link;
use super::connect::Framed;
use super::inbox::{Inbox, Pdu};
use super::{Frame, SessionError, connector_error, egfx, io_error};
use crate::present::Rect;
use crate::present::cursor::{CursorUpdate, Shape};
use crate::syslog::log;
use ironrdp::connector::connection_activation::{
    ConnectionActivationFactory, ConnectionActivationSequence, ConnectionActivationState,
};
use ironrdp::connector::{ConnectionResult, Sequence as _};
use ironrdp::core::WriteBuf;
use ironrdp::graphics::image_processing::PixelFormat;
use ironrdp::graphics::pointer::DecodedPointer;
use ironrdp::session::image::DecodedImage;
use ironrdp::session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput};
use ironrdp_rdpecam::EnumerationClient;
use std::io::ErrorKind;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

/// Largest desktop side accepted from the server: the image is allocated from its numbers.
const MAX_DESKTOP_SIDE: u16 = 8192;

/// Frame id for a flip that no EGFX frame asked for (bitmap updates outside the pipeline).
const NO_FRAME: u32 = u32::MAX;

/// Longest a read waits while a webcam streams; then its samples are sent. A frame every
/// 33 ms at 30 fps: a sample waits at most this long for the session thread.
const CAMERA_POLL: Duration = Duration::from_millis(10);

struct Session<'a> {
    stage: ActiveStage,
    image: DecodedImage,
    factory: ConnectionActivationFactory,
    inbox: Inbox,
    completed: &'a egfx::Completed,
    pipeline: &'a egfx::Pipeline,
    frames: &'a SyncSender<Frame>,
    /// A reset cleared the image and nothing was painted since: see `after_reset`.
    pending_reset: bool,
    /// The flip of the frame just sent to the screen: its acknowledgement goes out while the
    /// screen waits for vblank, and it is waited for before the next PDU is handled.
    pending_flip: Option<Receiver<()>>,
    camera: Option<&'a Link>,
    /// Reads wait at most `CAMERA_POLL` (a camera streams).
    polling: bool,
}

/// One line per presented frame for `run --timing` (spec §4.5): how long IronRDP took to decode
/// the PDUs of the frame, and how long compositing, copying and queueing it for the screen took
/// (its page flip is not included: it is waited for after the acknowledgement).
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
    camera: Option<&Link>,
    timing: bool,
) -> Result<(), SessionError> {
    let mut session = Session::new(result, framed, completed, pipeline, frames, camera)?;
    let mut decoding = Duration::ZERO;
    loop {
        session.serve_camera(framed)?;
        let pdu = match session.inbox.next(framed) {
            Ok(pdu) => pdu,
            // The camera's read timeout: what was read so far stays in rustls and in Framed
            // (Task 1 of M3 tests it), and the next read goes on from there.
            Err(e) if e.kind() == ErrorKind::WouldBlock => continue,
            Err(e) if is_disconnect(e.kind()) => return Ok(()),
            Err(e) => return Err(io_error("read", &e)),
        };
        if session.handle(framed, &pdu, timing, &mut decoding)? {
            return Ok(());
        }
        // Here, not before the next frame: a failed flip must end the session even when an idle
        // server sends nothing more.
        wait_flip(session.pending_flip.take())?;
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

/// The pointer IronRDP decoded (RGBA, straight alpha: the `Accelerated` target, which the
/// session asks for with `pointer_software_rendering: false`) as a shape for the screen.
fn shape_of(pointer: &DecodedPointer) -> Option<Shape> {
    Shape::from_rgba(pointer.width, pointer.height, pointer.hotspot_x, pointer.hotspot_y, &pointer.bitmap_data)
}

/// What a pointer output of IronRDP means for the screen. "System default pointer" hides
/// the pointer: this client has none of its own. `None` for a shape that is refused (and
/// for outputs that are not about the pointer).
fn cursor_update(out: &ActiveStageOutput) -> Option<CursorUpdate> {
    match out {
        ActiveStageOutput::PointerBitmap(pointer) => shape_of(pointer).map(CursorUpdate::Shape),
        ActiveStageOutput::PointerPosition { x, y } => Some(CursorUpdate::Move { x: *x, y: *y }),
        ActiveStageOutput::PointerHidden | ActiveStageOutput::PointerDefault => Some(CursorUpdate::Hide),
        _ => None,
    }
}

fn is_disconnect(kind: ErrorKind) -> bool {
    matches!(kind, ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted)
}

fn other(context: &str, e: &dyn std::fmt::Display) -> SessionError {
    log(&format!("olass-client: session: {context}: {e}"));
    SessionError::Other
}

/// Wait until the screen flipped the frame, if one is pending; Err when the screen dropped it.
fn wait_flip(flip: Option<Receiver<()>>) -> Result<(), SessionError> {
    match flip {
        Some(flipped) => flipped.recv().map_err(|_| screen_gone()),
        None => Ok(()),
    }
}

fn screen_gone() -> SessionError {
    log("olass-client: session: the screen thread is gone");
    SessionError::Other
}

impl<'a> Session<'a> {
    /// The active stage on `result`, with the socket set up for it.
    fn new(
        result: ConnectionResult,
        framed: &mut Framed,
        completed: &'a egfx::Completed,
        pipeline: &'a egfx::Pipeline,
        frames: &'a SyncSender<Frame>,
        camera: Option<&'a Link>,
    ) -> Result<Session<'a>, SessionError> {
        // No read timeout while active (but see `serve_camera`): an idle desktop sends nothing. A
        // vanished host is caught by the keepalive and TCP_USER_TIMEOUT set in connect::tcp (about
        // 11 s), as a TimedOut error: only WouldBlock is the camera's timeout.
        let sock = &framed.get_inner_mut().0.sock;
        sock.set_read_timeout(None).and_then(|()| sock.set_write_timeout(None)).map_err(|e| io_error("socket", &e))?;
        let size = result.desktop_size;
        let inbox = Inbox::new(result.message_channel_id);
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
        Ok(Session {
            stage, image, factory: result.activation_factory, inbox, completed, pipeline, frames, pending_reset: false, pending_flip: None,
            camera, polling: false,
        })
    }

    /// Decodes one PDU, presents what it completed (and times it for `run --timing`) and
    /// writes the replies, once the frame is drawn. Returns true when the server ended the session.
    fn handle(
        &mut self,
        framed: &mut Framed,
        pdu: &Pdu,
        timing: bool,
        decoding: &mut Duration,
    ) -> Result<bool, SessionError> {
        let received = Instant::now();
        let outputs = self.stage.process(&mut self.image, pdu.action, &pdu.bytes, pdu.received_at).map_err(|e| other("process", &e))?;
        let decoded = Instant::now();
        // A frame may span several PDUs: their decoding adds up until it is presented.
        *decoding += decoded - received;
        if let Some(frame_id) = self.present()? {
            if timing {
                // To stderr only: the system log costs a process per line.
                eprintln!("{}", timing_line(frame_id, *decoding, decoded.elapsed()));
            }
            *decoding = Duration::ZERO;
        }
        if self.pipeline.h264_broken() {
            log("olass-client: session: H.264 pictures keep failing to decode");
            return Err(SessionError::Decoder);
        }
        self.reply(framed, outputs)
    }

    /// Send the damaged rectangles (EGFX output from the pipeline, anything else from the
    /// stage); when a frame ended (or anything was painted), queue its flip in `pending_flip`
    /// and return its id: the server is acknowledged while the frame waits for vblank.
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
        self.pending_flip = Some(flipped);
        Ok(Some(frame_id))
    }

    /// Counts a pointer output and hands it to the screen.
    fn pointer(&self, out: &ActiveStageOutput) -> Result<(), SessionError> {
        let stats = self.pipeline.stats();
        egfx::count(match out {
            ActiveStageOutput::PointerBitmap(_) => &stats.pointer_bitmaps,
            ActiveStageOutput::PointerPosition { .. } => &stats.pointer_positions,
            _ => &stats.pointer_system,
        });
        match cursor_update(out) {
            Some(update) => self.frames.send(Frame::Cursor(update)).map_err(|_| screen_gone()),
            None => {
                log("olass-client: session: pointer shape with an unusable size ignored");
                Ok(())
            }
        }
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
                // The pointer goes to the screen thread, which owns the cursor plane (spec §9),
                // and is counted for the session summary. grd in extend mode paints the pointer
                // into the frames and sends only "hidden".
                pointer @ (ActiveStageOutput::PointerBitmap(_)
                | ActiveStageOutput::PointerPosition { .. }
                | ActiveStageOutput::PointerHidden
                | ActiveStageOutput::PointerDefault) => self.pointer(&pointer)?,
                _ => {}
            }
        }
        Ok(false)
    }

    /// Sends what the camera produced, tells the host when it is gone, and makes reads wait at
    /// most `CAMERA_POLL` while it streams.
    fn serve_camera(&mut self, framed: &mut Framed) -> Result<(), SessionError> {
        let Some(link) = self.camera else { return Ok(()) };
        let (streaming, lost) = link.activity.state();
        if lost {
            let removed = self.stage.get_dvc_mut::<EnumerationClient>().map(|mut e| e.processor_mut().remove_device(&link.channel));
            match removed {
                Some(Ok(messages)) => self.send_dvc(framed, messages)?,
                Some(Err(e)) => log(&format!("olass-client: camera: cannot tell the host it is gone: {e}")),
                None => {} // the host never opened the camera channels
            }
        }
        while let Some(messages) = link.take_sample() {
            // Samples queued before a Stop are dropped: the host asked for no more.
            if streaming {
                self.send_dvc(framed, messages)?;
            }
        }
        self.set_polling(framed, streaming)
    }

    /// Encodes DRDYNVC messages and writes them. A message that does not encode is dropped
    /// (the camera's trouble, not the session's); a failed write ends the session.
    fn send_dvc(&mut self, framed: &mut Framed, messages: Vec<ironrdp::svc::SvcMessage>) -> Result<(), SessionError> {
        match self.stage.encode_dvc_messages(messages) {
            Ok(frame) => framed.write_all(&frame).map_err(|e| io_error("write", &e)),
            Err(e) => {
                log(&format!("olass-client: camera: message dropped: {e}"));
                Ok(())
            }
        }
    }

    fn set_polling(&mut self, framed: &mut Framed, on: bool) -> Result<(), SessionError> {
        if on != self.polling {
            let sock = &framed.get_inner_mut().0.sock;
            sock.set_read_timeout(on.then_some(CAMERA_POLL)).map_err(|e| io_error("socket", &e))?;
            self.polling = on;
        }
        Ok(())
    }

    /// The Deactivation-Reactivation Sequence, as `crates/ironrdp-client/src/rdp.rs` runs it.
    /// Its reads block: the camera's timeout is set again once it is over.
    fn reactivate(&mut self, framed: &mut Framed) -> Result<(), SessionError> {
        self.set_polling(framed, false)?;
        self.inbox.give_back(framed);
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
    fn a_dropped_flip_ends_the_session() {
        let (done, flipped) = sync_channel::<()>(1);
        drop(done);
        assert!(matches!(wait_flip(Some(flipped)), Err(SessionError::Other)));
    }

    #[test]
    fn a_done_flip_or_none_pending_lets_the_session_go_on() {
        let (done, flipped) = sync_channel(1);
        done.send(()).expect("send");
        assert!(wait_flip(Some(flipped)).is_ok());
        assert!(wait_flip(None).is_ok());
    }

    #[test]
    fn timing_line_is_in_microseconds() {
        let line = timing_line(7, Duration::from_micros(1500), Duration::from_millis(16));
        assert_eq!(line, "olass-client: frame 7 decode_us=1500 present_us=16000");
    }

    /// One fast-path PDU with one update (MS-RDPBCGR 2.2.9.1.2): header, length, update.
    fn fast_path(code: u8, data: &[u8]) -> Vec<u8> {
        let length = u8::try_from(2 + 3 + data.len()).expect("short PDU");
        let mut pdu = vec![0, length, code];
        pdu.extend_from_slice(&u16::try_from(data.len()).expect("short update").to_le_bytes());
        pdu.extend_from_slice(data);
        pdu
    }

    const FASTPATH_PTR_NULL: u8 = 0x5;
    const FASTPATH_PTR_POSITION: u8 = 0x8;
    const FASTPATH_PTR_CACHED: u8 = 0xa;
    const FASTPATH_PTR_NEW: u8 = 0xb;

    /// TS_POINTERATTRIBUTE: a 2x1 pointer at 32 bits per pixel in cache slot 0, hot spot
    /// (1, 0): one opaque red pixel and one half transparent blue one.
    fn new_pointer() -> Vec<u8> {
        let mut data = Vec::new();
        for field in [32u16, 0, 1, 0, 2, 1, 2, 8] {
            // xorBpp, cacheIndex, hotSpot x and y, width, height, lengthAndMask, lengthXorMask
            data.extend_from_slice(&field.to_le_bytes());
        }
        data.extend_from_slice(&[0, 0, 255, 255, 255, 0, 0, 128]); // XOR mask: BGRA pixels
        data.extend_from_slice(&[0, 0]); // AND mask: one row of 1 bit per pixel, padded to 16 bits
        data
    }

    /// Synthetic pointer PDUs through IronRDP's own fast-path decoder (the one `ActiveStage`
    /// uses, with the same two pointer options as the session), then through `shape_of`.
    #[test]
    fn pointer_pdus_become_shapes_with_premultiplied_alpha() {
        use ironrdp::session::fast_path::{ProcessorBuilder, UpdateKind};
        let mut processor =
            ProcessorBuilder { io_channel_id: 1003, user_channel_id: 1004, share_id: 0, enable_server_pointer: true, pointer_software_rendering: false }
                .build();
        let mut image = new_image(8, 8).expect("image");
        let (mut out, mut bulk) = (WriteBuf::new(), None);
        let mut feed = |pdu: Vec<u8>| processor.process(&mut image, &pdu, &mut out, &mut bulk).expect("fast-path update");

        let updates = feed(fast_path(FASTPATH_PTR_NEW, &new_pointer()));
        let [UpdateKind::PointerBitmap(pointer)] = updates.as_slice() else { panic!("{updates:?}") };
        let shape = shape_of(pointer).expect("shape");
        assert_eq!((shape.w, shape.h, shape.hot), (2, 1, (1, 0)));
        assert_eq!(shape.argb, [0xffff_0000, 0x8000_0080], "ARGB, colours multiplied by alpha");

        let updates = feed(fast_path(FASTPATH_PTR_POSITION, &[5, 0, 7, 0]));
        assert!(matches!(updates.as_slice(), [UpdateKind::PointerPosition { x: 5, y: 7 }]), "{updates:?}");
        let updates = feed(fast_path(FASTPATH_PTR_NULL, &[]));
        assert!(matches!(updates.as_slice(), [UpdateKind::PointerHidden]), "{updates:?}");
        // The cached pointer comes back as "hidden" and then its bitmap: the shape shows it again.
        let updates = feed(fast_path(FASTPATH_PTR_CACHED, &[0, 0]));
        let [UpdateKind::PointerHidden, UpdateKind::PointerBitmap(cached)] = updates.as_slice() else { panic!("{updates:?}") };
        assert_eq!(shape_of(cached), Some(shape));
    }

    #[test]
    fn a_pointer_with_inconsistent_data_is_ignored() {
        let pointer = DecodedPointer { width: 2, height: 2, hotspot_x: 0, hotspot_y: 0, bitmap_data: vec![0; 15] };
        assert_eq!(shape_of(&pointer), None);
        assert_eq!(cursor_update(&ActiveStageOutput::PointerBitmap(std::sync::Arc::new(pointer))), None);
    }

    #[test]
    fn each_pointer_output_becomes_its_cursor_update() {
        let pointer = DecodedPointer { width: 1, height: 1, hotspot_x: 0, hotspot_y: 0, bitmap_data: vec![0, 0, 255, 255] };
        let shape = Shape { w: 1, h: 1, hot: (0, 0), argb: vec![0xff00_00ff] };
        assert_eq!(cursor_update(&ActiveStageOutput::PointerBitmap(std::sync::Arc::new(pointer))), Some(CursorUpdate::Shape(shape)));
        assert_eq!(cursor_update(&ActiveStageOutput::PointerPosition { x: 3, y: 4 }), Some(CursorUpdate::Move { x: 3, y: 4 }));
        assert_eq!(cursor_update(&ActiveStageOutput::PointerHidden), Some(CursorUpdate::Hide));
        assert_eq!(cursor_update(&ActiveStageOutput::PointerDefault), Some(CursorUpdate::Hide), "no pointer of our own");
        assert_eq!(cursor_update(&ActiveStageOutput::GraphicsUpdate(ironrdp::pdu::geometry::InclusiveRectangle { left: 0, top: 0, right: 0, bottom: 0 })), None);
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
