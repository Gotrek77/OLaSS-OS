// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The PDUs that already arrived, read ahead of the frames still to decode. Pointer updates and
//! round trip probes overtake the graphics. The pointer must not wait for the frames before it,
//! and gnome-remote-desktop sizes its window of unacknowledged frames by the round trip it
//! measures: a probe answered behind a backlog makes it send, and keep, a longer backlog.
//! Everything else keeps its order.

use super::connect::TlsStream;
use ironrdp::connector::MonotonicInstant;
use ironrdp::core::{ReadCursor, decode, decode_cursor};
use ironrdp::pdu::Action;
use ironrdp::pdu::fast_path::{FastPathHeader, FastPathUpdatePdu, Fragmentation, UpdateCode};
use ironrdp::pdu::mcs::decode_send_data_indication;
use ironrdp::pdu::rdp::autodetect::{AutoDetectReqPdu, AutoDetectRequest};
use ironrdp_blocking::Framed;
use std::collections::VecDeque;
use std::io::{self, ErrorKind, Read};

/// Bytes read ahead at most: beyond this the server waits on TCP, as it did before.
const MAX_READ_AHEAD: usize = 4 * 1024 * 1024;

/// Longest PDU looked at as a round trip probe (grd's is 25 bytes): graphics are not decoded twice.
const MAX_PROBE_LEN: usize = 64;

/// A stream whose reads can be told not to wait.
pub trait NonBlocking {
    fn set_nonblocking(&self, on: bool) -> io::Result<()>;
}

impl NonBlocking for TlsStream {
    fn set_nonblocking(&self, on: bool) -> io::Result<()> {
        self.sock.set_nonblocking(on)
    }
}

pub struct Pdu {
    pub action: Action,
    pub bytes: Vec<u8>,
    pub received_at: Option<MonotonicInstant>,
}

pub struct Inbox {
    /// The MCS channel the probes come on, when one was negotiated.
    message_channel: Option<u16>,
    urgent: VecDeque<Pdu>,
    waiting: VecDeque<Pdu>,
    /// What ended the reading ahead: reported once the PDUs before it are handled.
    failed: Option<io::Error>,
}

impl Inbox {
    pub fn new(message_channel: Option<u16>) -> Inbox {
        Inbox { message_channel, urgent: VecDeque::new(), waiting: VecDeque::new(), failed: None }
    }

    /// The next PDU to handle. Waits for one (as long as the read timeout of the stream) only
    /// when nothing has arrived.
    pub fn next<S: Read + NonBlocking>(&mut self, framed: &mut Framed<S>) -> io::Result<Pdu> {
        self.read_ahead(framed)?;
        if let Some(pdu) = self.urgent.pop_front().or_else(|| self.waiting.pop_front()) {
            return Ok(pdu);
        }
        match self.failed.take() {
            Some(e) => Err(e),
            None => read(framed),
        }
    }

    /// Puts the waiting PDUs back in front of what `framed` reads next, for a sequence that
    /// reads from it directly. No urgent PDU is left when `next` returned a waiting one.
    pub fn give_back<S>(&mut self, framed: &mut Framed<S>) {
        let buf = framed.get_inner_mut().1;
        let rest = buf.split();
        for pdu in self.waiting.drain(..) {
            buf.extend_from_slice(&pdu.bytes);
        }
        buf.extend_from_slice(&rest);
    }

    fn read_ahead<S: Read + NonBlocking>(&mut self, framed: &mut Framed<S>) -> io::Result<()> {
        if self.failed.is_some() {
            return Ok(());
        }
        framed.get_inner().0.set_nonblocking(true)?;
        let mut held: usize = self.urgent.iter().chain(&self.waiting).map(|p| p.bytes.len()).sum();
        while held < MAX_READ_AHEAD {
            match read(framed) {
                Ok(pdu) => {
                    held += pdu.bytes.len();
                    let queue = if self.overtakes(&pdu) { &mut self.urgent } else { &mut self.waiting };
                    queue.push_back(pdu);
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => {
                    self.failed = Some(e);
                    break;
                }
            }
        }
        framed.get_inner().0.set_nonblocking(false)
    }

    fn overtakes(&self, pdu: &Pdu) -> bool {
        match pdu.action {
            // Not past another fast-path PDU: a cached pointer needs the shape sent before it.
            Action::FastPath => {
                is_pointer_only(&pdu.bytes) && !self.waiting.iter().any(|p| matches!(p.action, Action::FastPath))
            }
            Action::X224 => self.message_channel.is_some_and(|channel| is_probe(&pdu.bytes, channel)),
        }
    }
}

fn read<S: Read>(framed: &mut Framed<S>) -> io::Result<Pdu> {
    let (action, bytes) = framed.read_pdu()?;
    Ok(Pdu { action, bytes: bytes.to_vec(), received_at: framed.last_read_at() })
}

/// Only whole, uncompressed pointer updates. Compressed ones share the history of the bulk
/// decompressor with other PDUs, and fragments must stay together: those keep their place.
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
        let whole = matches!(update.fragmentation, Fragmentation::Single);
        if !pointer || !whole || update.compression_flags.is_some() {
            return false;
        }
    }
    true
}

/// A Round Trip Time request. Bandwidth measurements are not: they count the bytes between
/// their start and their stop.
fn is_probe(bytes: &[u8], message_channel: u16) -> bool {
    bytes.len() <= MAX_PROBE_LEN
        && decode_send_data_indication(bytes).is_ok_and(|data| {
            data.channel_id == message_channel
                && decode::<AutoDetectReqPdu>(data.user_data)
                    .is_ok_and(|pdu| matches!(pdu.request, AutoDetectRequest::RttRequest { .. }))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironrdp::core::encode_vec;
    use ironrdp::pdu::mcs::{McsMessage, SendDataIndication};
    use ironrdp::pdu::x224::X224;
    use std::borrow::Cow;
    use std::cell::Cell;

    const MESSAGE_CHANNEL: u16 = 1005;
    const GRAPHICS_CHANNEL: u16 = 1006;
    const RTT_REQUEST: u16 = 0x0001;
    const BANDWIDTH_START: u16 = 0x0014;

    const POSITION: u8 = 0x8;
    const CACHED: u8 = 0xa;
    const BITMAP: u8 = 0x1;
    const FIRST_FRAGMENT: u8 = 0x2 << 4;
    const COMPRESSED: u8 = 0x2 << 6;

    /// Gives `data`, then what a socket with nothing to read gives: WouldBlock, or EOF at the `end`.
    struct Wire {
        data: VecDeque<u8>,
        end: bool,
        nonblocking: Cell<bool>,
    }

    impl Read for Wire {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.data.is_empty() && !self.end {
                assert!(self.nonblocking.get(), "a read that waits although PDUs were there");
                return Err(ErrorKind::WouldBlock.into());
            }
            self.data.read(buf)
        }
    }

    impl NonBlocking for Wire {
        fn set_nonblocking(&self, on: bool) -> io::Result<()> {
            self.nonblocking.set(on);
            Ok(())
        }
    }

    fn wire(pdus: &[&[u8]], end: bool) -> Framed<Wire> {
        Framed::new(Wire { data: pdus.concat().into(), end, nonblocking: Cell::new(false) })
    }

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

    fn on_channel(channel_id: u16, user_data: &[u8]) -> Vec<u8> {
        let message = SendDataIndication { initiator_id: 1002, channel_id, user_data: Cow::Borrowed(user_data) };
        encode_vec(&X224(McsMessage::SendDataIndication(message))).unwrap()
    }

    fn graphics(fill: u8) -> Vec<u8> {
        on_channel(GRAPHICS_CHANNEL, &[fill; 200])
    }

    fn auto_detect(request: AutoDetectRequest) -> Vec<u8> {
        on_channel(MESSAGE_CHANNEL, &encode_vec(&AutoDetectReqPdu::new(request)).unwrap())
    }

    fn probe() -> Vec<u8> {
        auto_detect(AutoDetectRequest::RttRequest { sequence_number: 1, request_type: RTT_REQUEST })
    }

    /// The order the PDUs of `pdus` are handled in, as indices.
    fn order(pdus: &[Vec<u8>]) -> Vec<usize> {
        let refs: Vec<&[u8]> = pdus.iter().map(Vec::as_slice).collect();
        let mut framed = wire(&refs, false);
        let mut inbox = Inbox::new(Some(MESSAGE_CHANNEL));
        let order = (0..pdus.len())
            .map(|_| {
                let pdu = inbox.next(&mut framed).unwrap();
                pdus.iter().position(|p| *p == pdu.bytes).unwrap()
            })
            .collect();
        assert!(!framed.get_inner().0.nonblocking.get(), "writes and waiting reads need a blocking stream");
        order
    }

    #[test]
    fn pointer_updates_and_probes_overtake_the_graphics_and_keep_their_order() {
        assert_eq!(order(&[graphics(1), position(1), graphics(2), probe(), position(2)]), [1, 3, 4, 0, 2]);
    }

    #[test]
    fn a_pointer_that_must_wait_holds_the_pointers_after_it() {
        for header in [CACHED | FIRST_FRAGMENT, CACHED | COMPRESSED] {
            let shape = fast_path(&[update(header, &[0, 0])]);
            assert_eq!(order(&[graphics(1), shape, position(1)]), [0, 1, 2], "{header:#x}");
        }
    }

    #[test]
    fn a_pointer_together_with_a_bitmap_keeps_its_place() {
        let mixed = fast_path(&[update(POSITION, &[1, 0, 0, 0]), update(BITMAP, &[1, 0, 0, 0])]);
        assert_eq!(order(&[graphics(1), mixed]), [0, 1]);
    }

    #[test]
    fn a_bandwidth_measurement_and_a_probe_on_another_channel_keep_their_place() {
        let start = auto_detect(AutoDetectRequest::BandwidthMeasureStart { sequence_number: 2, request_type: BANDWIDTH_START });
        let elsewhere = on_channel(
            GRAPHICS_CHANNEL,
            &encode_vec(&AutoDetectReqPdu::new(AutoDetectRequest::RttRequest { sequence_number: 1, request_type: RTT_REQUEST })).unwrap(),
        );
        assert_eq!(order(&[graphics(1), start, elsewhere]), [0, 1, 2]);
    }

    #[test]
    fn the_end_of_the_stream_comes_after_the_pdus_before_it() {
        let (first, second) = (graphics(1), graphics(2));
        let mut framed = wire(&[&first, &second], true);
        let mut inbox = Inbox::new(None);
        assert_eq!(inbox.next(&mut framed).unwrap().bytes, first);
        assert_eq!(inbox.next(&mut framed).unwrap().bytes, second);
        assert_eq!(inbox.next(&mut framed).err().unwrap().kind(), ErrorKind::UnexpectedEof);
    }

    #[test]
    fn reading_ahead_stops_at_its_limit() {
        let pdu = on_channel(GRAPHICS_CHANNEL, &[7; 16_000]);
        let count = 2 * MAX_READ_AHEAD / pdu.len();
        let mut framed = wire(&vec![pdu.as_slice(); count], false);
        let mut inbox = Inbox::new(None);
        for _ in 0..count {
            inbox.next(&mut framed).unwrap();
            let held: usize = inbox.waiting.iter().map(|p| p.bytes.len()).sum();
            assert!(held <= MAX_READ_AHEAD + pdu.len(), "{held}");
        }
    }

    #[test]
    fn what_was_read_ahead_can_be_given_back() {
        let pdus = [graphics(1), graphics(2), graphics(3)];
        let partial = &graphics(4)[..50];
        let mut framed = wire(&[&pdus[0], &pdus[1], &pdus[2], partial], false);
        let mut inbox = Inbox::new(None);
        inbox.next(&mut framed).unwrap();
        inbox.give_back(&mut framed);
        assert_eq!(framed.peek(), [&pdus[1], &pdus[2], partial].concat());
        assert!(inbox.waiting.is_empty());
    }
}
