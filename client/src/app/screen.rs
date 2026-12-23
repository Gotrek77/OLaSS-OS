// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The screen side of a session, on the main thread (spec §4): draw the decoded rectangles into
//! the back buffer, flip when the session says a frame ended, and say so: the session waits for
//! that before it reads the next PDU.

use super::notice::Notice;
use crate::present::cursor::{Cursor, CursorUpdate};
use crate::present::{Rect, Screen, blit_rgba};
use crate::session::Frame;
use std::io;
use std::sync::mpsc::{Receiver, RecvTimeoutError};

/// Capacity of the channel from the session: small, no unbounded queue between threads (spec §4).
pub const FRAME_QUEUE: usize = 2;

/// Draw `frames` until the session hangs up (Ok). A failed flip returns the error at once: the
/// screen must not be used again, and dropping the receiver and the pending `done` makes the
/// session, which waits on `done`, end as `Other`.
pub fn draw_frames(screen: &mut dyn Screen, frames: Receiver<Frame>, notice: &mut Notice) -> io::Result<()> {
    let (w, _) = screen.size();
    let stride = screen.stride();
    let mut damage: Vec<Rect> = Vec::new();
    let mut cursor = Cursor::default();
    notice.session_starts();
    loop {
        // The desktop may be still: the notice must come and go without a frame to wake us.
        let received = match notice.wait() {
            None => frames.recv().map_err(|_| RecvTimeoutError::Disconnected),
            Some(wait) => frames.recv_timeout(wait),
        };
        if let Some(area) = notice.update(screen.size()) {
            // In the middle of a frame its end flips, as for the pointer.
            let between_frames = damage.is_empty();
            damage.push(area);
            if between_frames {
                present(screen, &mut cursor, notice, &mut damage).map_err(|e| io::Error::new(e.kind(), format!("flip for the notice: {e}")))?;
            }
        }
        let frame = match received {
            Ok(frame) => frame,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match frame {
            Frame::Rgba { rect, data } => {
                blit_rgba(screen.back(), w, stride, &data, rect);
                damage.push(rect);
            }
            Frame::Cursor(update) => {
                // A software cursor that changed needs a flip of its own, unless a frame is
                // being drawn: its end flips anyway, and half a frame must not be shown.
                if cursor.apply(screen, update) && damage.is_empty() {
                    present(screen, &mut cursor, notice, &mut damage).map_err(|e| io::Error::new(e.kind(), format!("flip for the pointer: {e}")))?;
                }
            }
            Frame::End { frame_id, done } => {
                if !damage.is_empty() {
                    present(screen, &mut cursor, notice, &mut damage).map_err(|e| io::Error::new(e.kind(), format!("flip of frame {frame_id}: {e}")))?;
                    notice.frame_shown();
                }
                // An error means the session already ended; it hangs up the channel too.
                let _ = done.send(());
            }
        }
    }
    // The session is over: its pointer must not stay on the cursor plane or in the front
    // buffer, where the next session (a new `Cursor`) or the status screen would not know it.
    if cursor.apply(screen, CursorUpdate::Hide) {
        present(screen, &mut cursor, notice, &mut damage).map_err(|e| io::Error::new(e.kind(), format!("flip to remove the pointer: {e}")))?;
    }
    Ok(())
}

/// Flip with the notice and the software cursor over it, if there are any, on the buffer that
/// becomes visible.
fn present(screen: &mut dyn Screen, cursor: &mut Cursor, notice: &mut Notice, damage: &mut Vec<Rect>) -> io::Result<()> {
    notice.paint(screen, damage);
    cursor.paint(screen, damage);
    screen.flip(damage)?;
    damage.clear();
    cursor.unpaint(screen);
    notice.unpaint(screen);
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::present::MemScreen;
    use crate::app::notice::{Timing, tests::{Note, none}};
    use std::sync::mpsc::{sync_channel, SyncSender};
    use std::time::Duration;

    /// Without a notice, as in every test but its own.
    fn draw_frames(screen: &mut dyn Screen, frames: Receiver<Frame>) -> io::Result<()> {
        super::draw_frames(screen, frames, &mut none())
    }

    /// Flips always fail; counts the attempts.
    pub(in crate::app) struct BrokenScreen(pub MemScreen, pub u32);

    impl Screen for BrokenScreen {
        fn size(&self) -> (u32, u32) { self.0.size() }
        fn stride(&self) -> u32 { self.0.stride() }
        fn back(&mut self) -> &mut [u32] { self.0.back() }
        fn flip(&mut self, _: &[Rect]) -> io::Result<()> {
            self.1 += 1;
            Err(io::Error::other("seat disabled"))
        }
    }

    const PIXEL: Rect = Rect { x: 1, y: 0, w: 1, h: 1 };

    /// Send a paint (when `paint`) and an end of frame; returns the receiver of `done`.
    fn frame(tx: &SyncSender<Frame>, paint: bool) -> Receiver<()> {
        if paint {
            tx.send(Frame::Rgba { rect: PIXEL, data: vec![0x11, 0x22, 0x33, 0xff] }).unwrap();
        }
        let (done, flipped) = sync_channel(1);
        tx.send(Frame::End { frame_id: 7, done }).unwrap();
        flipped
    }

    #[test] fn a_frame_is_flipped_then_acknowledged() {
        let (tx, rx) = sync_channel(8);
        let flipped = frame(&tx, true);
        drop(tx);
        let mut s = MemScreen::new(2, 1);
        draw_frames(&mut s, rx).unwrap();
        assert_eq!(s.front(), [0, 0x112233]);
        assert_eq!(flipped.recv(), Ok(()));
    }

    #[test] fn an_empty_frame_is_acknowledged_without_a_flip() {
        let (tx, rx) = sync_channel(8);
        let flipped = frame(&tx, false);
        drop(tx);
        let mut s = BrokenScreen(MemScreen::new(2, 1), 0);
        draw_frames(&mut s, rx).unwrap();
        assert_eq!(s.1, 0, "no flip");
        assert_eq!(flipped.recv(), Ok(()));
    }

    #[test] fn a_failed_flip_ends_drawing_and_never_acknowledges() {
        let (tx, rx) = sync_channel(8);
        let flipped = frame(&tx, true);
        let mut s = BrokenScreen(MemScreen::new(2, 1), 0);
        let err = draw_frames(&mut s, rx).unwrap_err();
        assert!(err.to_string().contains("frame 7"), "{err}");
        assert!(flipped.recv().is_err(), "done dropped: the session stops waiting");
        assert!(tx.send(Frame::Rgba { rect: PIXEL, data: vec![] }).is_err(), "receiver dropped");
    }

    /// Keeps what was visible after each flip.
    struct Filmed(MemScreen, Vec<Vec<u32>>);
    impl Screen for Filmed {
        fn size(&self) -> (u32, u32) { self.0.size() }
        fn stride(&self) -> u32 { self.0.stride() }
        fn back(&mut self) -> &mut [u32] { self.0.back() }
        fn flip(&mut self, damage: &[Rect]) -> io::Result<()> {
            self.0.flip(damage)?;
            self.1.push(self.0.front().to_vec());
            Ok(())
        }
    }

    #[test] fn the_pointer_is_drawn_over_the_frames_and_removed_when_the_session_ends() {
        use crate::present::cursor::tests::white_square;
        let (tx, rx) = sync_channel(16);
        tx.send(Frame::Cursor(CursorUpdate::Shape(white_square()))).unwrap();
        tx.send(Frame::Cursor(CursorUpdate::Move { x: 0, y: 0 })).unwrap();
        let _first = frame(&tx, true);
        // A second frame repaints a pixel under the pointer: the pointer stays on top.
        tx.send(Frame::Rgba { rect: Rect { x: 0, y: 0, w: 1, h: 1 }, data: vec![0x44, 0x55, 0x66, 0xff] }).unwrap();
        let (done, _second) = sync_channel(1);
        tx.send(Frame::End { frame_id: 8, done }).unwrap();
        drop(tx);
        let mut s = Filmed(MemScreen::new(3, 2), Vec::new());
        draw_frames(&mut s, rx).unwrap();
        let with_pointer = vec![0xffffff, 0xffffff, 0, 0xffffff, 0xffffff, 0];
        let clean = vec![0x445566, 0x112233, 0, 0, 0, 0];
        // Pointer alone, first frame, second frame, then the flip that takes the pointer away.
        assert_eq!(s.1, [with_pointer.clone(), with_pointer.clone(), with_pointer, clean.clone()]);
        assert_eq!(s.0.back(), clean, "both buffers end without the pointer");
    }

    #[test] fn the_hardware_cursor_is_switched_off_when_the_session_ends() {
        use crate::present::cursor::tests::{PlaneScreen, white_square};
        let (tx, rx) = sync_channel(16);
        tx.send(Frame::Cursor(CursorUpdate::Shape(white_square()))).unwrap();
        tx.send(Frame::Cursor(CursorUpdate::Move { x: 1, y: 1 })).unwrap();
        drop(tx);
        let mut s = PlaneScreen::new(4, 4, 64);
        draw_frames(&mut s, rx).unwrap();
        assert_eq!(s.calls, ["set 2x2", "move 1,1", "off"]);
    }

    #[test] fn a_pointer_update_inside_a_frame_waits_for_its_end() {
        use crate::present::cursor::tests::white_square;
        let (tx, rx) = sync_channel(16);
        tx.send(Frame::Rgba { rect: PIXEL, data: vec![0x11, 0x22, 0x33, 0xff] }).unwrap();
        tx.send(Frame::Cursor(CursorUpdate::Shape(white_square()))).unwrap();
        tx.send(Frame::Cursor(CursorUpdate::Move { x: 0, y: 0 })).unwrap();
        drop(tx);
        let mut s = BrokenScreen(MemScreen::new(2, 1), 0);
        draw_frames(&mut s, rx).unwrap();
        assert_eq!(s.1, 0, "no flip of half a frame");
    }

    #[test] fn the_notice_comes_and_goes_over_a_still_desktop() {
        let note = Note::new("still", "Hi\n");
        let mut notice = note.notice(Timing { poll: Duration::from_millis(1), settle: Duration::from_millis(1), show: Duration::from_millis(20) });
        let (tx, rx) = sync_channel(8);
        let mut s = Filmed(MemScreen::new(120, 60), Vec::new());
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let _done = frame(&tx, true);
                // No more frames, but the session stays up until the notice must be gone.
                std::thread::sleep(Duration::from_millis(500));
            });
            super::draw_frames(&mut s, rx, &mut notice).unwrap();
        });
        let [desktop, with_notice, after] = &s.1[..] else { panic!("{} flips", s.1.len()) };
        assert_eq!(desktop[1], 0x112233);
        assert!(with_notice.contains(&crate::status::STATUS_BG));
        assert_eq!(after, desktop);
        assert_eq!(s.0.back(), &desktop[..], "both buffers end without the notice");
    }

    #[test] fn a_frame_under_the_notice_is_there_when_it_goes() {
        let note = Note::new("under", "Hi\n");
        let mut notice = note.notice(Timing { poll: Duration::ZERO, settle: Duration::ZERO, show: Duration::from_millis(100) });
        let (tx, rx) = sync_channel(8);
        let mut s = Filmed(MemScreen::new(120, 60), Vec::new());
        std::thread::scope(|scope| {
            scope.spawn(move || {
                let _ = frame(&tx, true).recv();
                std::thread::sleep(Duration::from_millis(30));
                // The whole screen, notice included, turns to another colour.
                let rect = Rect { x: 0, y: 0, w: 120, h: 60 };
                tx.send(Frame::Rgba { rect, data: [0x44, 0x55, 0x66, 0xff].repeat(120 * 60) }).unwrap();
                let _ = frame(&tx, false).recv();
                std::thread::sleep(Duration::from_millis(500));
            });
            super::draw_frames(&mut s, rx, &mut notice).unwrap();
        });
        let [_, _, under, after] = &s.1[..] else { panic!("{} flips", s.1.len()) };
        assert!(under[0] == 0x445566 && under.contains(&crate::status::STATUS_BG), "the notice stays on top");
        assert!(after.iter().all(|&p| p == 0x445566));
    }

    #[test] fn ends_when_the_session_hangs_up() {
        let (tx, rx) = sync_channel::<Frame>(8);
        drop(tx);
        draw_frames(&mut MemScreen::new(2, 1), rx).unwrap();
    }
}
