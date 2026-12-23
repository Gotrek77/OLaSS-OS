// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The network side of a session, on its own thread: it reads what arrives while the session
//! thread decodes. Pointer updates go straight to the screen, so the pointer does not wait for
//! a frame. Round trip probes are answered at once: gnome-remote-desktop sizes its window of
//! unacknowledged frames by the round trip it measures, and a probe answered behind a backlog
//! makes it send, and keep, a longer backlog. Everything else waits in order for the session.

use super::connect::Framed;
use super::egfx::{Stats, count};
use super::{Frame, shape_of};
use crate::present::cursor::CursorUpdate;
use crate::syslog::log;
use ironrdp::connector::MonotonicInstant;
use ironrdp::core::{ReadCursor, WriteBuf, decode, decode_cursor};
use ironrdp::graphics::image_processing::PixelFormat;
use ironrdp::pdu::Action;
use ironrdp::pdu::fast_path::{FastPathHeader, FastPathUpdatePdu, UpdateCode};
use ironrdp::pdu::mcs::{decode_send_data_indication, encode_send_data_request};
use ironrdp::pdu::rdp::autodetect::{AutoDetectReqPdu, AutoDetectRequest, AutoDetectResponse, AutoDetectRspPdu};
use ironrdp::session::fast_path::{Processor, ProcessorBuilder, UpdateKind};
use ironrdp::session::image::DecodedImage;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::collections::VecDeque;
use std::io::{self, ErrorKind, Write as _};
use std::net::{Shutdown, TcpStream};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// Bytes waiting for the session at most: beyond this the server waits on TCP, and so do the
/// pointer and the probes. gnome-remote-desktop has up to one second of frames under way (60 at
/// 60 Hz), 6 MB measured with a video of 100 KB per frame: the limit has to stay above that.
const MAX_WAITING: usize = 16 * 1024 * 1024;

/// Longest PDU looked at as a round trip probe (grd's is 25 bytes): graphics are not decoded twice.
const MAX_PROBE_LEN: usize = 64;

/// Bytes given to TLS at a time: one record, well below the limit of rustls' own buffer.
const WRITE_CHUNK: usize = 16 * 1024;

/// How soon a pointer update is offered again to a screen that was busy.
const POINTER_RETRY: Timespec = Timespec { tv_sec: 0, tv_nsec: 2_000_000 };

pub struct Pdu {
    pub action: Action,
    pub bytes: Vec<u8>,
    pub received_at: Option<MonotonicInstant>,
}

#[derive(Default)]
struct Waiting {
    pdus: VecDeque<Pdu>,
    bytes: usize,
    /// The reader stopped, and why until the session was told.
    ended: bool,
    reason: Option<io::Error>,
    /// The session is over: nobody takes PDUs any more.
    closed: bool,
}

/// The PDUs for the session thread, in order.
#[derive(Default)]
struct Queue {
    waiting: Mutex<Waiting>,
    changed: Condvar,
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().expect("PDU queue lock")
    }

    /// Waits while the queue is full. False when the session is over.
    fn push(&self, pdu: Pdu) -> bool {
        let mut waiting =
            self.changed.wait_while(self.lock(), |w| w.bytes >= MAX_WAITING && !w.closed).expect("PDU queue lock");
        if waiting.closed {
            return false;
        }
        waiting.bytes += pdu.bytes.len();
        waiting.pdus.push_back(pdu);
        self.changed.notify_all();
        true
    }

    /// The next PDU; `None` when none came within `wait`. The reason the reader stopped comes
    /// after the PDUs before it.
    fn pop(&self, wait: Option<Duration>) -> io::Result<Option<Pdu>> {
        let empty = |w: &mut Waiting| w.pdus.is_empty() && !w.ended;
        let mut waiting = match wait {
            None => self.changed.wait_while(self.lock(), empty).expect("PDU queue lock"),
            Some(wait) => self.changed.wait_timeout_while(self.lock(), wait, empty).expect("PDU queue lock").0,
        };
        if let Some(pdu) = waiting.pdus.pop_front() {
            waiting.bytes -= pdu.bytes.len();
            self.changed.notify_all();
            return Ok(Some(pdu));
        }
        if waiting.ended {
            return Err(waiting.reason.take().unwrap_or_else(|| ErrorKind::UnexpectedEof.into()));
        }
        Ok(None)
    }

    fn end(&self, reason: io::Error) {
        let mut waiting = self.lock();
        (waiting.ended, waiting.reason) = (true, Some(reason));
        self.changed.notify_all();
    }

    fn close(&self) {
        self.lock().closed = true;
        self.changed.notify_all();
    }
}

/// The MCS channels a probe comes and is answered on.
#[derive(Clone, Copy)]
pub struct Channels {
    pub user: u16,
    /// `None` when the server negotiated no message channel: then it sends no probes.
    pub message: Option<u16>,
}

/// The connection, shared by the reader thread and the session thread.
pub struct Net<'a> {
    /// Held for one PDU, or one write, at a time.
    framed: Mutex<&'a mut Framed>,
    /// The same socket, to wait on without the lock.
    sock: TcpStream,
    channels: Channels,
    queue: Queue,
}

impl<'a> Net<'a> {
    pub fn new(framed: &'a mut Framed, channels: Channels) -> io::Result<Net<'a>> {
        let sock = framed.get_inner().0.sock.try_clone()?;
        // Of the socket itself, so for both handles. A vanished host is caught by the keepalive
        // and TCP_USER_TIMEOUT set in connect::tcp (about 11 s), which also end a `poll`.
        sock.set_nonblocking(true)?;
        Ok(Net { framed: Mutex::new(framed), sock, channels, queue: Queue::default() })
    }

    /// The next PDU for the session; `None` when none came within `wait`.
    pub fn next(&self, wait: Option<Duration>) -> io::Result<Option<Pdu>> {
        self.queue.pop(wait)
    }

    pub fn write_all(&self, bytes: &[u8]) -> io::Result<()> {
        let mut framed = self.framed.lock().expect("connection lock");
        let tls = &mut framed.get_inner_mut().0;
        for chunk in bytes.chunks(WRITE_CHUNK) {
            tls.conn.writer().write_all(chunk)?;
            while tls.conn.wants_write() {
                match tls.conn.write_tls(&mut tls.sock) {
                    Ok(0) => return Err(ErrorKind::WriteZero.into()),
                    Ok(_) => {}
                    Err(e) if e.kind() == ErrorKind::WouldBlock => self.wait(PollFlags::OUT, None)?,
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }

    /// Ends the reader thread. The session calls it when it is over.
    pub fn close(&self) {
        self.queue.close();
        // It fails when the connection is gone already: the reader has noticed by itself.
        let _ = self.sock.shutdown(Shutdown::Both);
    }

    /// The reader thread: runs until the connection or the session ends.
    pub fn read_all(&self, mut pointer: Pointer<'_>) {
        let reason = loop {
            if let Err(e) = self.read_ready(&mut pointer) {
                break e;
            }
            pointer.flush();
            if let Err(e) = self.wait(PollFlags::IN, pointer.is_pending().then_some(&POINTER_RETRY)) {
                break e;
            }
        };
        self.queue.end(reason);
    }

    /// Handles what has arrived. Until WouldBlock: only then nothing is left inside rustls,
    /// where `poll` would not see it.
    fn read_ready(&self, pointer: &mut Pointer<'_>) -> io::Result<()> {
        loop {
            let pdu = match self.read_pdu() {
                Ok(pdu) => pdu,
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            };
            if let Some(reply) = probe_reply(&pdu, self.channels)? {
                self.write_all(&reply)?;
            } else if matches!(pdu.action, Action::FastPath) && is_pointer_only(&pdu.bytes) {
                pointer.take(&pdu.bytes)?;
                pointer.flush();
            } else if !self.queue.push(pdu) {
                return Err(ErrorKind::ConnectionAborted.into());
            }
        }
    }

    fn read_pdu(&self) -> io::Result<Pdu> {
        let mut framed = self.framed.lock().expect("connection lock");
        let (action, bytes) = framed.read_pdu()?;
        Ok(Pdu { action, bytes: bytes.to_vec(), received_at: framed.last_read_at() })
    }

    /// Until the socket is ready, has failed (the next read or write says how) or the timeout.
    fn wait(&self, flags: PollFlags, timeout: Option<&Timespec>) -> io::Result<()> {
        match poll(&mut [PollFd::new(&self.sock, flags)], timeout) {
            Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}

/// Decodes the host's pointer and hands it to the screen. While the screen is busy only the
/// latest shape and the latest position are kept.
pub struct Pointer<'a> {
    decoder: Processor,
    /// The decoder wants one, but only paints on it with software rendering of the pointer.
    image: DecodedImage,
    shape: Option<CursorUpdate>,
    position: Option<CursorUpdate>,
    frames: &'a SyncSender<Frame>,
    stats: &'a Stats,
}

impl<'a> Pointer<'a> {
    pub fn new(frames: &'a SyncSender<Frame>, stats: &'a Stats) -> Pointer<'a> {
        // The channel and share ids are for frame markers, which are not pointer updates.
        let decoder = ProcessorBuilder {
            io_channel_id: 0,
            user_channel_id: 0,
            share_id: 0,
            enable_server_pointer: true,
            pointer_software_rendering: false,
        }
        .build();
        Pointer { decoder, image: DecodedImage::new(PixelFormat::RgbA32, 1, 1), shape: None, position: None, frames, stats }
    }

    fn take(&mut self, bytes: &[u8]) -> io::Result<()> {
        let updates =
            self.decoder.process(&mut self.image, bytes, &mut WriteBuf::new(), &mut None).map_err(io::Error::other)?;
        for update in updates {
            match update {
                UpdateKind::PointerPosition { x, y } => {
                    count(&self.stats.pointer_positions);
                    self.position = Some(CursorUpdate::Move { x, y });
                }
                UpdateKind::PointerBitmap(pointer) => {
                    count(&self.stats.pointer_bitmaps);
                    match shape_of(&pointer) {
                        Some(shape) => self.shape = Some(CursorUpdate::Shape(shape)),
                        None => log("olass-client: session: pointer shape with an unusable size ignored"),
                    }
                }
                // This client has no default pointer of its own.
                UpdateKind::PointerHidden | UpdateKind::PointerDefault => {
                    count(&self.stats.pointer_system);
                    self.shape = Some(CursorUpdate::Hide);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn is_pending(&self) -> bool {
        self.shape.is_some() || self.position.is_some()
    }

    fn flush(&mut self) {
        for slot in [&mut self.shape, &mut self.position] {
            let Some(update) = slot.take() else { continue };
            // A screen that is gone ends the session thread, which then ends this one.
            if let Err(TrySendError::Full(Frame::Cursor(update))) = self.frames.try_send(Frame::Cursor(update)) {
                *slot = Some(update);
                return;
            }
        }
    }
}

/// Only pointer updates. Not compressed ones: the client does not offer compression, so the
/// session refuses them like any other.
fn is_pointer_only(bytes: &[u8]) -> bool {
    let mut src = ReadCursor::new(bytes);
    if decode_cursor::<FastPathHeader>(&mut src).is_err() || src.is_empty() {
        return false;
    }
    while !src.is_empty() {
        let Ok(update) = decode_cursor::<FastPathUpdatePdu<'_>>(&mut src) else { return false };
        let pointer = matches!(
            update.update_code,
            UpdateCode::HiddenPointer
                | UpdateCode::DefaultPointer
                | UpdateCode::PositionPointer
                | UpdateCode::ColorPointer
                | UpdateCode::CachedPointer
                | UpdateCode::NewPointer
                | UpdateCode::LargePointer
        );
        if !pointer || update.compression_flags.is_some() {
            return false;
        }
    }
    true
}

/// The answer to a Round Trip Time request; `None` for any other PDU. Bandwidth measurements
/// are left to the session: they count the bytes between their start and their stop.
fn probe_reply(pdu: &Pdu, channels: Channels) -> io::Result<Option<Vec<u8>>> {
    let Some(message_channel) = channels.message else { return Ok(None) };
    if !matches!(pdu.action, Action::X224) || pdu.bytes.len() > MAX_PROBE_LEN {
        return Ok(None);
    }
    let Ok(data) = decode_send_data_indication(&pdu.bytes) else { return Ok(None) };
    if data.channel_id != message_channel {
        return Ok(None);
    }
    let Ok(AutoDetectReqPdu { request: AutoDetectRequest::RttRequest { sequence_number, .. }, .. }) =
        decode::<AutoDetectReqPdu>(data.user_data)
    else {
        return Ok(None);
    };
    let reply = AutoDetectRspPdu::new(AutoDetectResponse::RttResponse { sequence_number });
    let mut buf = WriteBuf::new();
    encode_send_data_request(channels.user, message_channel, &reply, &mut buf).map_err(io::Error::other)?;
    Ok(Some(buf.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pin::{PinVerifier, client_config};
    use crate::session::connect::{TlsStream, tests::server_config, tls_upgrade};
    use ironrdp::core::encode_vec;
    use ironrdp::pdu::mcs::{McsMessage, SendDataIndication, SendDataRequest};
    use ironrdp::pdu::x224::X224;
    use sha2::{Digest as _, Sha256};
    use std::borrow::Cow;
    use std::io::Read as _;
    use std::net::{Ipv4Addr, TcpListener};
    use std::sync::mpsc::{Receiver, sync_channel};

    const USER_CHANNEL: u16 = 1002;
    const MESSAGE_CHANNEL: u16 = 1005;
    const GRAPHICS_CHANNEL: u16 = 1006;
    const CHANNELS: Channels = Channels { user: USER_CHANNEL, message: Some(MESSAGE_CHANNEL) };
    const RTT_REQUEST: u16 = 0x0001;
    const BANDWIDTH_START: u16 = 0x0014;

    const HIDDEN: u8 = 0x5;
    const POSITION: u8 = 0x8;
    const NEW: u8 = 0xb;
    const BITMAP: u8 = 0x1;
    const FIRST: u8 = 0x2 << 4;
    const LAST: u8 = 0x1 << 4;
    const COMPRESSED: u8 = 0x2 << 6;

    const SOON: Option<Duration> = Some(Duration::from_secs(5));
    const NOW: Option<Duration> = Some(Duration::ZERO);

    fn update(header: u8, data: &[u8]) -> Vec<u8> {
        let mut out = vec![header];
        if header & COMPRESSED != 0 {
            out.push(0); // compressionFlags
        }
        out.extend_from_slice(&u16::try_from(data.len()).unwrap().to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    fn fast_path(updates: &[Vec<u8>]) -> Vec<u8> {
        let body = updates.concat();
        [vec![0, u8::try_from(body.len() + 2).unwrap()], body].concat()
    }

    fn position(x: u8) -> Vec<u8> {
        fast_path(&[update(POSITION, &[x, 0, 0, 0])])
    }

    /// TS_POINTERATTRIBUTE: one opaque pixel at 32 bits per pixel in cache slot 0.
    fn pixel_pointer() -> Vec<u8> {
        let fields = [32u16, 0, 0, 0, 1, 1, 2, 4]; // xorBpp, cacheIndex, hotSpot, size, mask lengths
        let mut data: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
        data.extend_from_slice(&[0, 0, 255, 255, 0, 0]); // XOR mask: BGRA; AND mask
        data
    }

    fn on_channel(channel_id: u16, user_data: &[u8]) -> Vec<u8> {
        let message = SendDataIndication { initiator_id: USER_CHANNEL, channel_id, user_data: Cow::Borrowed(user_data) };
        encode_vec(&X224(McsMessage::SendDataIndication(message))).unwrap()
    }

    fn graphics(fill: u8) -> Vec<u8> {
        on_channel(GRAPHICS_CHANNEL, &[fill; 200])
    }

    fn auto_detect(channel: u16, request: AutoDetectRequest) -> Vec<u8> {
        on_channel(channel, &encode_vec(&AutoDetectReqPdu::new(request)).unwrap())
    }

    fn probe(channel: u16) -> Vec<u8> {
        auto_detect(channel, AutoDetectRequest::RttRequest { sequence_number: 7, request_type: RTT_REQUEST })
    }

    /// What the server gets for `probe`.
    fn answer() -> Vec<u8> {
        let user_data = encode_vec(&AutoDetectRspPdu::new(AutoDetectResponse::RttResponse { sequence_number: 7 })).unwrap();
        let message =
            SendDataRequest { initiator_id: USER_CHANNEL, channel_id: MESSAGE_CHANNEL, user_data: Cow::Owned(user_data) };
        encode_vec(&X224(McsMessage::SendDataRequest(message))).unwrap()
    }

    fn x224(bytes: Vec<u8>) -> Pdu {
        Pdu { action: Action::X224, bytes, received_at: None }
    }

    #[test]
    fn only_a_probe_on_the_message_channel_is_answered() {
        assert_eq!(probe_reply(&x224(probe(MESSAGE_CHANNEL)), CHANNELS).unwrap(), Some(answer()));
        let start = AutoDetectRequest::BandwidthMeasureStart { sequence_number: 2, request_type: BANDWIDTH_START };
        for other in [probe(GRAPHICS_CHANNEL), auto_detect(MESSAGE_CHANNEL, start), graphics(1), vec![3, 0, 0, 5, 9]] {
            assert_eq!(probe_reply(&x224(other), CHANNELS).unwrap(), None);
        }
        assert_eq!(probe_reply(&x224(probe(MESSAGE_CHANNEL)), Channels { message: None, ..CHANNELS }).unwrap(), None);
    }

    #[test]
    fn only_uncompressed_pointer_updates_are_for_the_pointer() {
        assert!(is_pointer_only(&fast_path(&[update(HIDDEN, &[]), update(POSITION, &[1, 0, 0, 0])])));
        assert!(!is_pointer_only(&fast_path(&[update(POSITION, &[1, 0, 0, 0]), update(BITMAP, &[1, 0, 0, 0])])));
        assert!(!is_pointer_only(&fast_path(&[update(POSITION | COMPRESSED, &[1, 0, 0, 0])])));
        assert!(!is_pointer_only(&[0, 2]), "no update");
        assert!(!is_pointer_only(&[0, 9, POSITION, 4, 0]), "cut short");
    }

    fn cursor(frames: &Receiver<Frame>) -> Option<CursorUpdate> {
        match frames.try_recv() {
            Ok(Frame::Cursor(update)) => Some(update),
            Ok(_) => panic!("not a pointer"),
            Err(_) => None,
        }
    }

    #[test]
    fn a_busy_screen_gets_only_the_latest_shape_and_position() {
        let (tx, rx) = sync_channel(2);
        let stats = Stats::default();
        let mut pointer = Pointer::new(&tx, &stats);
        for _ in 0..2 {
            tx.send(Frame::Cursor(CursorUpdate::Hide)).unwrap(); // the screen has work already
        }
        for pdu in [position(1), fast_path(&[update(HIDDEN, &[])]), position(2), fast_path(&[update(NEW, &pixel_pointer())])] {
            pointer.take(&pdu).unwrap();
            pointer.flush();
        }
        assert!(pointer.is_pending());
        assert_eq!((cursor(&rx), cursor(&rx)), (Some(CursorUpdate::Hide), Some(CursorUpdate::Hide)));
        pointer.flush();
        assert!(!pointer.is_pending());
        assert!(matches!(cursor(&rx), Some(CursorUpdate::Shape(_))), "the shape first");
        assert_eq!(cursor(&rx), Some(CursorUpdate::Move { x: 2, y: 0 }));
        assert_eq!(cursor(&rx), None);
    }

    #[test]
    fn a_pointer_in_fragments_is_put_together() {
        let (tx, rx) = sync_channel(2);
        let stats = Stats::default();
        let mut pointer = Pointer::new(&tx, &stats);
        let data = pixel_pointer();
        for part in [update(NEW | FIRST, &data[..9]), update(NEW | LAST, &data[9..])] {
            let pdu = fast_path(&[part]);
            assert!(is_pointer_only(&pdu));
            pointer.take(&pdu).unwrap();
        }
        pointer.flush();
        assert!(matches!(cursor(&rx), Some(CursorUpdate::Shape(_))));
    }

    #[test]
    fn the_reason_the_reader_stopped_comes_after_the_pdus_before_it() {
        let queue = Queue::default();
        assert!(queue.pop(NOW).unwrap().is_none(), "nothing yet");
        assert!(queue.push(x224(vec![1])));
        queue.end(ErrorKind::TimedOut.into());
        assert_eq!(queue.pop(None).unwrap().unwrap().bytes, [1]);
        assert_eq!(queue.pop(None).err().unwrap().kind(), ErrorKind::TimedOut);
        assert_eq!(queue.pop(None).err().unwrap().kind(), ErrorKind::UnexpectedEof, "never waits again");
    }

    #[test]
    fn a_full_queue_makes_the_reader_wait_until_the_session_takes_or_ends() {
        let queue = Queue::default();
        assert!(queue.push(x224(vec![0; MAX_WAITING])));
        std::thread::scope(|scope| {
            let second = scope.spawn(|| queue.push(x224(vec![0; MAX_WAITING])));
            std::thread::sleep(Duration::from_millis(20));
            assert!(!second.is_finished());
            queue.pop(None).unwrap();
            assert!(second.join().unwrap());
            let third = scope.spawn(|| queue.push(x224(vec![3])));
            queue.close();
            assert!(!third.join().unwrap());
        });
    }

    type ServerStream = rustls::StreamOwned<rustls::ServerConnection, TcpStream>;

    /// A client connected over real TLS to `serve`, which runs on a thread of its own.
    fn connected<T: Send + 'static>(
        serve: impl FnOnce(ServerStream) -> T + Send + 'static,
    ) -> (TlsStream, std::thread::JoinHandle<T>) {
        let cert = rcgen::generate_simple_self_signed(vec!["host".into()]).unwrap();
        let verifier = PinVerifier::new(Sha256::digest(cert.cert.der()).into());
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let config = server_config(&cert);
        let server = std::thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            sock.set_read_timeout(SOON).unwrap();
            serve(ServerStream::new(rustls::ServerConnection::new(config).unwrap(), sock))
        });
        (tls_upgrade(client, Ipv4Addr::LOCALHOST, client_config(verifier)).unwrap().0, server)
    }

    /// The session takes nothing until the server has its answer and the screen the pointer.
    #[test]
    fn the_pointer_and_the_probe_do_not_wait_for_the_session() {
        let (stream, server) = connected(|mut tls| {
            tls.write_all(&[graphics(1), position(5), graphics(2), probe(MESSAGE_CHANNEL)].concat()).unwrap();
            let mut got = vec![0; answer().len()];
            tls.read_exact(&mut got).unwrap();
            got
        });
        let mut framed = ironrdp_blocking::Framed::new(stream);
        let net = Net::new(&mut framed, CHANNELS).unwrap();
        let (tx, rx) = sync_channel(2);
        let stats = Stats::default();
        std::thread::scope(|scope| {
            scope.spawn(|| net.read_all(Pointer::new(&tx, &stats)));
            assert_eq!(server.join().unwrap(), answer());
            assert_eq!(cursor(&rx), Some(CursorUpdate::Move { x: 5, y: 0 }));
            assert_eq!(net.next(SOON).unwrap().unwrap().bytes, graphics(1));
            assert_eq!(net.next(SOON).unwrap().unwrap().bytes, graphics(2));
            assert_eq!(net.next(None).err().unwrap().kind(), ErrorKind::UnexpectedEof, "the server hung up");
        });
    }

    /// More than the socket buffers hold, to a server that starts late: the write has to wait.
    #[test]
    fn a_long_write_arrives_whole_while_the_reader_waits_and_close_ends_the_reader() {
        const LEN: usize = 12 * 1024 * 1024;
        let (stream, server) = connected(|mut tls| {
            tls.conn.complete_io(&mut tls.sock).unwrap();
            std::thread::sleep(Duration::from_millis(100));
            let mut got = vec![0; LEN];
            tls.read_exact(&mut got).unwrap();
            (got, tls)
        });
        let sent: Vec<u8> = (0..LEN).map(|i| (i % 251) as u8).collect();
        let mut framed = ironrdp_blocking::Framed::new(stream);
        let net = Net::new(&mut framed, CHANNELS).unwrap();
        let (tx, _rx) = sync_channel(2);
        let stats = Stats::default();
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| net.read_all(Pointer::new(&tx, &stats)));
            net.write_all(&sent).unwrap();
            let (got, _open) = server.join().unwrap();
            assert!(got == sent);
            assert!(!reader.is_finished(), "the connection is still open");
            net.close();
            reader.join().unwrap();
        });
    }
}
