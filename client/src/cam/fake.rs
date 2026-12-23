// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! A webcam that is not there, for the tests and the container; never in the package.

use super::encode::YUYV_BYTES;
use super::{Mode, Opener, Source};
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// A synthetic YUYV frame (never a real camera picture, D6): a luma ramp that moves with
/// `t`, chroma at mid grey.
pub fn pattern(width: usize, height: usize, t: usize) -> Vec<u8> {
    let mut frame = Vec::with_capacity(width * height * YUYV_BYTES);
    for row in 0..height {
        for x in (0..width).step_by(2) {
            let luma = |x: usize| ((x + row + 4 * t) % 200 + 28) as u8;
            frame.extend_from_slice(&[luma(x), 128, luma(x + 1), 128]);
        }
    }
    frame
}

/// Synthetic frames (never a real picture, D6); fails after `fail_after` frames when set.
struct Pattern {
    mode: Mode,
    pace: Duration,
    t: usize,
    frame: Vec<u8>,
    fail_after: Option<usize>,
}

impl Source for Pattern {
    fn next_frame(&mut self) -> io::Result<Option<&[u8]>> {
        std::thread::sleep(self.pace);
        if self.fail_after.is_some_and(|n| self.t >= n) {
            return Err(io::Error::new(io::ErrorKind::NotConnected, "unplugged"));
        }
        self.frame = pattern(self.mode.width as usize, self.mode.height as usize, self.t);
        self.t += 1;
        Ok(Some(&self.frame))
    }

    fn stride(&self) -> usize {
        self.mode.width as usize * 2
    }
}

/// An opener of synthetic cameras that counts how many are open at once.
pub fn opener(pace: Duration, fail_after: Option<usize>, open_now: Arc<AtomicUsize>, opened: Arc<AtomicUsize>) -> Opener {
    struct Counted(Pattern, Arc<AtomicUsize>);
    impl Source for Counted {
        fn next_frame(&mut self) -> io::Result<Option<&[u8]>> {
            self.0.next_frame()
        }
        fn stride(&self) -> usize {
            self.0.stride()
        }
    }
    impl Drop for Counted {
        fn drop(&mut self) {
            self.1.fetch_sub(1, Ordering::SeqCst);
        }
    }
    Box::new(move |mode| {
        assert_eq!(open_now.fetch_add(1, Ordering::SeqCst), 0, "the device is opened while still open");
        opened.fetch_add(1, Ordering::SeqCst);
        let pattern = Pattern { mode, pace, t: 0, frame: Vec::new(), fail_after };
        Ok(Box::new(Counted(pattern, Arc::clone(&open_now))) as Box<dyn Source>)
    })
}
