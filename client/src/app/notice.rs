// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! A note over the desktop, shown once (what sd-notice does with FreeRDP). sd-toram writes one, in
//! the stick's language, when nothing reads the stick any more and it can be removed, and deletes
//! it when the stick is pulled out; sd-identity writes another when a pairing cannot be saved. Like the software pointer, it is painted on the
//! back buffer just before a flip and taken away right after, so the session never sees it.

use crate::present::{Rect, Screen};
use crate::status::StatusPainter;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const NOTE_PATH: &str = "/run/sd-toram/note";

pub struct Timing {
    /// How often to look for the note.
    pub poll: Duration,
    /// From the first frame of a session to the note: the windows are still moving in.
    pub settle: Duration,
    /// How long the note stays, as SHOW_S in sd-notice.
    pub show: Duration,
}

pub const TIMING: Timing =
    Timing { poll: Duration::from_secs(2), settle: Duration::from_secs(5), show: Duration::from_secs(4) };

enum Phase {
    /// No frame yet, or the note is not there: look for it again at `next`.
    Waiting { next: Option<Instant> },
    Showing { until: Instant, area: Rect, pixels: Vec<u32>, under: Vec<u32> },
}

pub struct Notice {
    path: PathBuf,
    painter: Rc<StatusPainter>,
    timing: Timing,
    phase: Phase,
    /// The last note shown, which is not shown again.
    said: String,
}

impl Notice {
    pub fn new(path: impl Into<PathBuf>, painter: Rc<StatusPainter>, timing: Timing) -> Notice {
        Notice { path: path.into(), painter, timing, phase: Phase::Waiting { next: None }, said: String::new() }
    }

    /// A new session: the wait starts again. A note cut short by the end of the last one was seen.
    pub fn session_starts(&mut self) {
        self.phase = Phase::Waiting { next: None };
    }

    /// A frame of the desktop is on the screen.
    pub fn frame_shown(&mut self) {
        if let Phase::Waiting { next: next @ None } = &mut self.phase {
            *next = Some(Instant::now() + self.timing.settle);
        }
    }

    /// How long until `update` has something to do; `None`: not before the next frame.
    pub fn wait(&self) -> Option<Duration> {
        let at = match self.phase {
            Phase::Waiting { next } => next?,
            Phase::Showing { until, .. } => until,
        };
        Some(at.saturating_duration_since(Instant::now()))
    }

    /// Shows or takes away the note when it is time. The area to flip, if that changed.
    pub fn update(&mut self, size: (u32, u32)) -> Option<Rect> {
        let now = Instant::now();
        match &mut self.phase {
            Phase::Waiting { next: Some(next) } if now >= *next => {
                let Some(text) = self.read().filter(|text| *text != self.said) else {
                    self.phase = Phase::Waiting { next: Some(now + self.timing.poll) };
                    return None;
                };
                let (area, pixels) = self.painter.panel(&text, size);
                self.said = text;
                self.phase = Phase::Showing { until: now + self.timing.show, area, pixels, under: Vec::new() };
                Some(area)
            }
            Phase::Showing { until, area, .. } if now >= *until => {
                let area = *area;
                self.phase = Phase::Waiting { next: Some(now + self.timing.poll) };
                Some(area)
            }
            _ => None,
        }
    }

    /// The note's text. Not there yet, or already gone with the stick: nothing to say.
    fn read(&self) -> Option<String> {
        let note = std::fs::read_to_string(&self.path).ok()?;
        note.lines().next().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned)
    }

    /// Before a flip: the note over the back buffer, keeping what it covers.
    pub fn paint(&mut self, screen: &mut dyn Screen, damage: &mut Vec<Rect>) {
        let Phase::Showing { area, pixels, under, .. } = &mut self.phase else { return };
        under.clear();
        swap_in(screen, *area, |row, i| {
            under.extend_from_slice(row);
            row.copy_from_slice(&pixels[i..i + row.len()]);
        });
        damage.push(*area);
    }

    /// After the flip: the desktop back in the back buffer.
    pub fn unpaint(&mut self, screen: &mut dyn Screen) {
        let Phase::Showing { area, under, .. } = &self.phase else { return };
        swap_in(screen, *area, |row, i| row.copy_from_slice(&under[i..i + row.len()]));
    }
}

/// Each row of `area` in the back buffer, with the index of its first pixel in the panel. The
/// panel is never larger than the screen it was made for.
fn swap_in(screen: &mut dyn Screen, area: Rect, mut each: impl FnMut(&mut [u32], usize)) {
    let stride = screen.stride() as usize;
    let (x, y, w) = (area.x as usize, area.y as usize, area.w as usize);
    let back = screen.back();
    for row in 0..area.h as usize {
        let start = (y + row) * stride + x;
        each(&mut back[start..start + w], row * w);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::present::MemScreen;
    use crate::status::tests::test_font;

    const SIZE: (u32, u32) = (320, 200);
    const NOW: Timing = Timing { poll: Duration::ZERO, settle: Duration::ZERO, show: Duration::ZERO };

    fn painter() -> Rc<StatusPainter> { Rc::new(StatusPainter::new(&test_font()).unwrap()) }

    /// A notice whose note never comes.
    pub(in crate::app) fn none() -> Notice { Notice::new("/nonexistent/note", painter(), TIMING) }

    /// A note of its own file, removed when dropped.
    pub(in crate::app) struct Note(pub PathBuf);
    impl Note {
        pub(in crate::app) fn new(name: &str, text: &str) -> Note {
            let path = std::env::temp_dir().join(format!("olass-note-{}-{name}", std::process::id()));
            std::fs::write(&path, text).unwrap();
            Note(path)
        }
        pub(in crate::app) fn notice(&self, timing: Timing) -> Notice { Notice::new(&self.0, painter(), timing) }
    }
    impl Drop for Note { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }

    #[test] fn nothing_happens_before_the_first_frame() {
        let note = Note::new("early", "Remove it\n");
        let mut n = note.notice(NOW);
        n.session_starts();
        assert_eq!((n.wait(), n.update(SIZE)), (None, None));
        n.frame_shown();
        assert!(n.wait().is_some() && n.update(SIZE).is_some());
    }

    #[test] fn shown_once_then_never_again() {
        let note = Note::new("once", "Remove it\n");
        let mut n = note.notice(NOW);
        n.frame_shown();
        let shown = n.update(SIZE).unwrap();
        assert_eq!(n.update(SIZE), Some(shown), "the same area again to take it away");
        assert_eq!(n.update(SIZE), None);
        n.session_starts();
        n.frame_shown();
        assert_eq!(n.update(SIZE), None);
    }

    #[test] fn another_note_is_shown_too() {
        let note = Note::new("other", "Remove it\n");
        let mut n = note.notice(NOW);
        n.frame_shown();
        assert!(n.update(SIZE).is_some() && n.update(SIZE).is_some());
        std::fs::write(&note.0, "Not saved\n").unwrap();
        assert!(n.update(SIZE).is_some());
    }

    #[test] fn a_missing_or_empty_note_is_looked_for_again() {
        let note = Note::new("late", "\n");
        let mut n = note.notice(NOW);
        n.frame_shown();
        assert_eq!(n.update(SIZE), None, "empty");
        std::fs::remove_file(&note.0).unwrap();
        assert_eq!(n.update(SIZE), None, "missing");
        std::fs::write(&note.0, "Remove it\n").unwrap();
        assert!(n.update(SIZE).is_some());
    }

    #[test] fn a_note_cut_short_by_the_end_of_the_session_does_not_come_back() {
        let note = Note::new("cut", "Remove it\n");
        let mut n = note.notice(Timing { show: Duration::from_secs(60), ..NOW });
        n.frame_shown();
        assert!(n.update(SIZE).is_some());
        n.session_starts();
        n.frame_shown();
        assert_eq!(n.update(SIZE), None);
    }

    #[test] fn painting_and_unpainting_leaves_the_back_buffer_as_it_was() {
        let note = Note::new("paint", "Remove it\n");
        for (w, h) in [SIZE, (40, 30), (1, 1), (0, 0)] {
            let mut n = note.notice(Timing { show: Duration::from_secs(60), ..NOW });
            let mut s = MemScreen::new(w, h);
            for (i, p) in s.back().iter_mut().enumerate() { *p = i as u32; }
            let before = s.back().to_vec();
            n.frame_shown();
            n.update((w, h)).unwrap();
            let mut damage = Vec::new();
            n.paint(&mut s, &mut damage);
            assert_eq!(damage.len(), 1);
            assert!(w == 0 || s.back() != before, "{w}x{h}: something painted");
            n.unpaint(&mut s);
            assert_eq!(s.back(), before, "{w}x{h}");
        }
    }
}
