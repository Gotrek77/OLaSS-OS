// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The screen as two full-size XRGB8888 buffers: draw in the back one, flip, copy only the
//! damaged rectangles forward. kms.rs is the real screen; MemScreen is for tests and replay.

pub mod kms;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect { pub x: u32, pub y: u32, pub w: u32, pub h: u32 }

pub trait Screen {
    fn size(&self) -> (u32, u32);
    /// The hidden buffer, XRGB8888, row-major, width = size().0.
    fn back(&mut self) -> &mut [u32];
    /// Show the back buffer, then copy `damage` into the new back buffer.
    fn flip(&mut self, damage: &[Rect]) -> std::io::Result<()>;
}

/// Copy an RGBA rectangle (4 bytes per pixel, r.w*r.h) into an XRGB8888 buffer, clipped.
pub fn blit_rgba(dst: &mut [u32], dst_w: u32, src: &[u8], r: Rect) {
    if r.x >= dst_w { return; }
    let dst_h = dst.len() as u32 / dst_w;
    for row in 0..r.h.min(dst_h.saturating_sub(r.y)) {
        let cols = r.w.min(dst_w.saturating_sub(r.x));
        let s = &src[(row * r.w * 4) as usize..][..(cols * 4) as usize];
        let d = &mut dst[((r.y + row) * dst_w + r.x) as usize..][..cols as usize];
        for (px, c) in d.iter_mut().zip(s.as_chunks::<4>().0) {
            *px = u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]);
        }
    }
}

pub fn fill(dst: &mut [u32], dst_w: u32, r: Rect, xrgb: u32) {
    let dst_h = dst.len() as u32 / dst_w;
    for row in r.y..(r.y + r.h).min(dst_h) {
        let end = (r.x + r.w).min(dst_w);
        if r.x < end { dst[(row * dst_w + r.x) as usize..(row * dst_w + end) as usize].fill(xrgb); }
    }
}

pub(crate) fn copy_rect(from: &[u32], to: &mut [u32], w: u32, r: Rect) {
    let h = from.len() as u32 / w;
    for row in r.y..(r.y + r.h).min(h) {
        let a = (row * w + r.x.min(w)) as usize;
        let b = (row * w + (r.x + r.w).min(w)) as usize;
        to[a..b].copy_from_slice(&from[a..b]);
    }
}

pub struct MemScreen { w: u32, h: u32, bufs: [Vec<u32>; 2], front: usize }

impl MemScreen {
    pub fn new(w: u32, h: u32) -> MemScreen {
        let n = (w * h) as usize;
        MemScreen { w, h, bufs: [vec![0; n], vec![0; n]], front: 0 }
    }
    pub fn front(&self) -> &[u32] { &self.bufs[self.front] }
}

impl Screen for MemScreen {
    fn size(&self) -> (u32, u32) { (self.w, self.h) }
    fn back(&mut self) -> &mut [u32] { &mut self.bufs[1 - self.front] }
    fn flip(&mut self, damage: &[Rect]) -> std::io::Result<()> {
        self.front = 1 - self.front;
        let [a, b] = &mut self.bufs;
        let (front, back) = if self.front == 0 { (&*a, b) } else { (&*b, a) };
        for &r in damage { copy_rect(front, back, self.w, r); }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn blit_converts_rgba_to_xrgb() {
        let mut d = vec![0u32; 4 * 2];
        blit_rgba(&mut d, 4, &[0x11, 0x22, 0x33, 0xff], Rect { x: 1, y: 1, w: 1, h: 1 });
        assert_eq!(d[4 + 1], 0x00112233);
        assert_eq!(d.iter().filter(|&&p| p != 0).count(), 1);
    }
    #[test] fn blit_clips_outside_screen() {
        let mut d = vec![0u32; 2 * 2];
        blit_rgba(&mut d, 2, &[0xff; 4 * 4], Rect { x: 1, y: 1, w: 2, h: 2 });
        assert_eq!(d, vec![0, 0, 0, 0x00ffffff]);
    }
    #[test] fn blit_ignores_rect_starting_past_right_edge() {
        let mut d = vec![0u32; 2 * 2];
        blit_rgba(&mut d, 2, &[0xff; 4], Rect { x: 5, y: 0, w: 1, h: 1 });
        assert_eq!(d, vec![0, 0, 0, 0]);
    }
    #[test] fn fill_clips_to_screen() {
        let mut d = vec![0u32; 2 * 2];
        fill(&mut d, 2, Rect { x: 1, y: 1, w: 5, h: 5 }, 0x123456);
        assert_eq!(d, vec![0, 0, 0, 0x123456]);
    }
    #[test] fn flip_keeps_buffers_in_step() {
        let mut s = MemScreen::new(2, 1);
        fill(s.back(), 2, Rect { x: 0, y: 0, w: 1, h: 1 }, 0x242424);
        s.flip(&[Rect { x: 0, y: 0, w: 1, h: 1 }]).unwrap();
        assert_eq!(s.front()[0], 0x242424);
        assert_eq!(s.back()[0], 0x242424, "damage copied to the new back buffer");
    }
}
