// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The decoding thread of a session. The network thread hands it access units and never waits
//! for it: the pointer travels in the same connection as the video, so the connection must be
//! read whatever the decoder does. Late, the decoder still decodes everything (each picture
//! needs the one before) but shows only the newest. Too late, or after an error, it starts
//! again from a key frame, which here, unlike in RDP, can be asked for.

use super::picture::{Converter, place};
use crate::present::Rect;
use crate::session::{Avc, Frame};
use crate::syslog::log;
use ironrdp_egfx::decode::{H264Decoder, Yuv420Frame};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Access units waiting at most: half a second at 60 Hz.
const MAX_UNITS: usize = 30;
/// Bytes waiting at most.
const MAX_BYTES: usize = 16 * 1024 * 1024;
/// A decoder that is always late still shows a picture this often.
const SHOW_AT_LEAST_EVERY: Duration = Duration::from_millis(100);

/// One access unit, or the start of a new stream.
enum Item {
    Unit { annexb: Vec<u8>, is_key: bool },
    Reset,
}

#[derive(Default)]
struct Waiting {
    items: VecDeque<Item>,
    bytes: usize,
    closed: bool,
}

impl Waiting {
    fn clear(&mut self) {
        self.items.clear();
        self.bytes = 0;
    }
}

/// What waits for the decoder.
#[derive(Default)]
pub struct Queue {
    waiting: Mutex<Waiting>,
    changed: Condvar,
}

impl Queue {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().expect("video queue lock")
    }

    /// Adds an access unit. False if the decoder is too far behind: everything waiting has
    /// been dropped, this unit too, and the video can go on only from a key frame.
    #[must_use]
    pub fn push(&self, annexb: Vec<u8>, is_key: bool) -> bool {
        let mut waiting = self.lock();
        if is_key && !waiting.items.iter().any(|item| matches!(item, Item::Reset)) {
            waiting.clear(); // nothing before a key frame is needed any more
        }
        if waiting.items.len() >= MAX_UNITS || waiting.bytes + annexb.len() > MAX_BYTES {
            waiting.clear();
            waiting.items.push_back(Item::Reset);
            return false;
        }
        waiting.bytes += annexb.len();
        waiting.items.push_back(Item::Unit { annexb, is_key });
        self.changed.notify_one();
        true
    }

    /// A new stream starts with the next key frame.
    pub fn reset(&self) {
        let mut waiting = self.lock();
        waiting.clear();
        waiting.items.push_back(Item::Reset);
    }

    /// No more video: the decoding thread ends.
    pub fn close(&self) {
        self.lock().closed = true;
        self.changed.notify_one();
    }

    /// The next item, and whether others wait behind it; `None` once closed.
    fn pop(&self) -> Option<(Item, bool)> {
        let mut waiting = self.lock();
        loop {
            if waiting.closed {
                return None;
            }
            if let Some(item) = waiting.items.pop_front() {
                if let Item::Unit { annexb, .. } = &item {
                    waiting.bytes -= annexb.len();
                }
                return Some((item, !waiting.items.is_empty()));
            }
            waiting = self.changed.wait(waiting).expect("video queue lock");
        }
    }
}

/// Opens the best decoder not above the given one, and says which it is.
pub type Opener = fn(Avc) -> (Avc, Option<Box<dyn H264Decoder>>);

/// How the decoding of a session went, for the system log.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub shown: u64,
    /// Decoded but not shown: a newer picture was already waiting.
    pub skipped: u64,
    pub failed: u64,
    pub decoder: &'static str,
}

/// The decoding side of a session.
pub struct Video<'a> {
    pub queue: &'a Queue,
    pub frames: SyncSender<Frame>,
    pub panel: (u32, u32),
    pub open: Opener,
    /// Called when the video can go on only from a key frame.
    pub lost: &'a dyn Fn(),
}

impl Video<'_> {
    /// Decodes and shows until the queue is closed or the screen is gone.
    pub fn run(self) -> Stats {
        let mut stats = Stats::default();
        let (mut level, mut decoder) = (self.open)(Avc::Hardware);
        let mut screen = Shown { frames: self.frames, panel: self.panel, area: None, flipped: None, last: None, id: 0 };
        let (mut picture, mut converter, mut needs_key) = (Yuv420Frame::default(), Converter::default(), true);
        while let Some((item, late)) = self.queue.pop() {
            let Some(decode) = decoder.as_mut() else {
                log("olass-client: no H.264 decoder: the screen cannot show anything");
                break;
            };
            let Item::Unit { annexb, is_key } = item else {
                decode.reset();
                needs_key = true;
                continue;
            };
            if needs_key && !is_key {
                continue;
            }
            let decoded = decode.decode_yuv420_into(&annexb, &mut picture);
            needs_key = decoded.is_err();
            if let Err(e) = decoded {
                stats.failed += 1;
                if stats.failed == 1 || level == Avc::Hardware {
                    log(&format!("olass-client: H.264 decoding failed ({}): {e}", level.name()));
                }
                if level == Avc::Hardware {
                    (level, decoder) = (self.open)(Avc::Software);
                } else {
                    decode.reset();
                }
                (self.lost)();
                continue;
            }
            if late && screen.last.is_some_and(|last| last.elapsed() < SHOW_AT_LEAST_EVERY) {
                stats.skipped += 1;
                continue;
            }
            let Some(rgba) = converter.rgba(&picture) else { continue };
            if screen.show(rgba, (picture.width().into(), picture.height().into())).is_none() {
                break;
            }
            stats.shown += 1;
        }
        stats.decoder = level.name();
        stats
    }
}

/// The pictures given to the screen thread, one waiting for its flip at most.
struct Shown {
    frames: SyncSender<Frame>,
    panel: (u32, u32),
    /// Where the last picture went.
    area: Option<Rect>,
    /// Hears when the last picture is on the screen.
    flipped: Option<Receiver<()>>,
    last: Option<Instant>,
    id: u32,
}

impl Shown {
    /// `None` when the screen thread is gone.
    fn show(&mut self, rgba: Vec<u8>, video: (u32, u32)) -> Option<()> {
        // Only now, not after the previous picture: decoding goes on while the screen flips.
        if let Some(flipped) = self.flipped.take() {
            flipped.recv().ok()?;
        }
        let area = place(video, self.panel);
        if self.area.replace(area) != Some(area) && (area.w < self.panel.0 || area.h < self.panel.1) {
            // Whatever was around the video (the status text, a larger video) goes.
            let rect = Rect { x: 0, y: 0, w: self.panel.0, h: self.panel.1 };
            self.frames.send(Frame::Rgba { rect, data: vec![0; (rect.w * rect.h * 4) as usize] }).ok()?;
        }
        self.frames.send(Frame::Rgba { rect: area, data: rgba }).ok()?;
        let (done, flipped) = sync_channel(1);
        self.id = self.id.wrapping_add(1);
        self.frames.send(Frame::End { frame_id: self.id, done }).ok()?;
        (self.flipped, self.last) = (Some(flipped), Some(Instant::now()));
        Some(())
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::od::picture::tests::solid;
    use ironrdp_egfx::decode::{DecodedFrame, DecoderError, DecoderResult};
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Decodes a unit that ends with `[luma, milliseconds to take, _]` into a 4x2 grey picture;
    /// luma 0 is an error, and so is everything on the hardware level.
    pub struct Fake(Avc);
    impl H264Decoder for Fake {
        fn decode(&mut self, _: &[u8]) -> DecoderResult<DecodedFrame> { unreachable!() }
        fn decode_yuv420_into(&mut self, data: &[u8], out: &mut Yuv420Frame) -> DecoderResult<()> {
            let &[.., luma, ms, _] = data else { panic!("a unit too short") };
            std::thread::sleep(Duration::from_millis(ms.into()));
            if luma == 0 || self.0 == Avc::Hardware { return Err(DecoderError::msg("broken")) }
            *out = solid(4, 2, [luma, 128, 128]);
            Ok(())
        }
        fn supports_yuv420(&self) -> bool { true }
    }
    pub fn software(_: Avc) -> (Avc, Option<Box<dyn H264Decoder>>) { (Avc::Software, Some(Box::new(Fake(Avc::Software)))) }
    fn hardware_first(avc: Avc) -> (Avc, Option<Box<dyn H264Decoder>>) { (avc, Some(Box::new(Fake(avc)))) }
    fn none(_: Avc) -> (Avc, Option<Box<dyn H264Decoder>>) { (Avc::Off, None) }

    /// Runs the thread over what `feed` queues; the red values shown, the stats, times lost.
    fn run(open: Opener, panel: (u32, u32), feed: impl FnOnce(&Queue) + Send) -> (Vec<(Rect, u8)>, Stats, u32) {
        let (queue, lost) = (Queue::default(), AtomicU32::new(0));
        let (frames, rx) = sync_channel(2);
        std::thread::scope(|s| {
            let video = s.spawn(|| Video { queue: &queue, frames, panel, open, lost: &|| { lost.fetch_add(1, Ordering::Relaxed); } }.run());
            s.spawn(|| { feed(&queue); drained(&queue); queue.close(); });
            let mut shown = Vec::new();
            for frame in rx {
                match frame {
                    Frame::Rgba { rect, data } => shown.push((rect, data[0])),
                    Frame::End { done, .. } => { let _ = done.send(()); }
                    Frame::Cursor(_) => unreachable!(),
                }
            }
            (shown, video.join().unwrap(), lost.load(Ordering::Relaxed))
        })
    }

    /// Waits until everything queued was taken, and the last unit decoded.
    fn drained(queue: &Queue) {
        while !queue.lock().items.is_empty() { std::thread::sleep(Duration::from_millis(1)) }
        std::thread::sleep(Duration::from_millis(60));
    }

    const FULL: Rect = Rect { x: 0, y: 0, w: 4, h: 2 };

    #[test] fn pictures_are_shown_in_order() {
        let (shown, stats, lost) = run(software, (4, 2), |q| {
            assert!(q.push(vec![16, 0, 0], true));
            drained(q);
            assert!(q.push(vec![235, 0, 0], false));
        });
        assert_eq!(shown, [(FULL, 0), (FULL, 255)]);
        assert_eq!((stats, lost), (Stats { shown: 2, skipped: 0, failed: 0, decoder: "openh264" }, 0));
    }

    #[test] fn a_smaller_video_gets_black_borders_once() {
        let (shown, _, _) = run(software, (8, 2), |q| {
            assert!(q.push(vec![235, 0, 0], true));
            drained(q);
            assert!(q.push(vec![235, 0, 0], false));
        });
        let middle = Rect { x: 2, ..FULL };
        assert_eq!(shown, [(Rect { w: 8, ..FULL }, 0), (middle, 255), (middle, 255)]);
    }

    #[test] fn a_late_decoder_shows_only_the_newest_picture() {
        let (shown, stats, lost) = run(software, (4, 2), |q| {
            assert!(q.push(vec![16, 20, 0], true));
            for _ in 0..9 { assert!(q.push(vec![100, 1, 0], false)) }
            assert!(q.push(vec![235, 1, 0], false));
        });
        assert_eq!(shown.last(), Some(&(FULL, 255)));
        assert_eq!((stats.shown + stats.skipped, lost), (11, 0));
        assert!(stats.skipped >= 8, "{stats:?}");
    }

    #[test] fn a_decoder_that_is_always_late_still_shows_pictures() {
        let (_, stats, _) = run(software, (4, 2), |q| {
            assert!(q.push(vec![16, 20, 0], true));
            for _ in 0..20 { assert!(q.push(vec![100, 20, 0], false)) }
        });
        assert!((3..=8).contains(&stats.shown), "{stats:?}");
    }

    #[test] fn a_full_queue_is_dropped_and_waits_for_a_key_frame() {
        let q = Queue::default();
        for n in 0..MAX_UNITS { assert!(q.push(vec![100, 0, 0], n == 0)) }
        assert!(!q.push(vec![100, 0, 0], false));
        assert!(matches!(&*q.lock(), Waiting { items, bytes: 0, .. } if items.len() == 1), "only the reset is left");
        assert!(q.push(vec![100, 0, 0], true));
        assert!(!q.push(vec![0; MAX_BYTES], false), "bytes are limited too");
    }

    #[test] fn a_key_frame_replaces_what_waits_but_not_a_reset() {
        let q = Queue::default();
        q.reset();
        assert!(q.push(vec![1, 0, 0], true) && q.push(vec![2, 0, 0], false) && q.push(vec![3, 0, 0], true));
        assert!(matches!(q.pop(), Some((Item::Reset, true))));
        assert!(q.push(vec![4, 0, 0], true));
        assert!(matches!(q.pop(), Some((Item::Unit { annexb, .. }, false)) if annexb[0] == 4));
    }

    #[test] fn after_an_error_only_a_key_frame_is_decoded() {
        let (shown, stats, lost) = run(software, (4, 2), |q| {
            for (unit, is_key) in [(16, true), (0, false), (100, false), (235, true)] {
                assert!(q.push(vec![unit, 0, 0], is_key));
                drained(q);
            }
        });
        assert_eq!(shown, [(FULL, 0), (FULL, 255)]);
        assert_eq!((stats.failed, lost), (1, 1));
    }

    #[test] fn a_failed_gpu_decoder_is_replaced_within_the_session() {
        let (shown, stats, lost) = run(hardware_first, (4, 2), |q| {
            assert!(q.push(vec![16, 0, 0], true));
            drained(q);
            assert!(q.push(vec![235, 0, 0], true));
        });
        assert_eq!(shown, [(FULL, 255)]);
        assert_eq!((stats, lost), (Stats { shown: 1, skipped: 0, failed: 1, decoder: "openh264" }, 1));
    }

    #[test] fn without_a_decoder_the_thread_ends() {
        let queue = Queue::default();
        let (frames, _rx) = sync_channel(2);
        assert!(queue.push(vec![16, 0, 0], true));
        assert_eq!(Video { queue: &queue, frames, panel: (4, 2), open: none, lost: &|| {} }.run().shown, 0);
    }
}
