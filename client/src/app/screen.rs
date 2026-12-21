// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The screen side of a session, on the main thread (spec §4): draw the decoded rectangles into
//! the back buffer, flip when the session says a frame ended, and only then let it acknowledge
//! the frame to the server.

use crate::present::{Rect, Screen, blit_rgba};
use crate::session::Frame;
use std::io;
use std::sync::mpsc::Receiver;

/// Capacity of the channel from the session: small, no unbounded queue between threads (spec §4).
pub const FRAME_QUEUE: usize = 2;

/// Draw `frames` until the session hangs up (Ok). A failed flip returns the error at once: the
/// screen must not be used again, and dropping the receiver and the pending `done` makes the
/// session, which waits on `done`, end as `Other`.
pub fn draw_frames(screen: &mut dyn Screen, frames: Receiver<Frame>) -> io::Result<()> {
    let (w, _) = screen.size();
    let stride = screen.stride();
    let mut damage: Vec<Rect> = Vec::new();
    for frame in frames {
        match frame {
            Frame::Rgba { rect, data } => {
                blit_rgba(screen.back(), w, stride, &data, rect);
                damage.push(rect);
            }
            Frame::End { frame_id, done } => {
                if !damage.is_empty() {
                    screen.flip(&damage).map_err(|e| io::Error::new(e.kind(), format!("flip of frame {frame_id}: {e}")))?;
                    damage.clear();
                }
                // An error means the session already ended; it hangs up the channel too.
                let _ = done.send(());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::present::MemScreen;
    use std::sync::mpsc::{sync_channel, SyncSender};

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

    #[test] fn ends_when_the_session_hangs_up() {
        let (tx, rx) = sync_channel::<Frame>(8);
        drop(tx);
        draw_frames(&mut MemScreen::new(2, 1), rx).unwrap();
    }
}
