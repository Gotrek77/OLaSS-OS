// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The screen as two full-size XRGB8888 buffers: draw in the back one, flip, copy only the
//! damaged rectangles forward. kms.rs is the real screen; MemScreen is for tests and replay.
//! Rectangles and pixels may come from the network: out-of-range input is clipped or ignored,
//! never a panic (the release profile uses panic = "abort").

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

/// Number of whole rows of width `w` in a buffer of `len` elements; 0 when `w` is 0.
fn rows(len: usize, w: usize) -> usize {
    len.checked_div(w).unwrap_or(0)
}

/// Copy an RGBA rectangle (4 bytes per pixel, r.w*r.h) into an XRGB8888 buffer, clipped.
/// If `src` holds fewer rows than the rectangle, the rows it does hold are copied.
pub fn blit_rgba(dst: &mut [u32], dst_w: u32, src: &[u8], r: Rect) {
    let (dw, dh) = (dst_w as usize, rows(dst.len(), dst_w as usize));
    let (x, y, w, h) = (r.x as usize, r.y as usize, r.w as usize, r.h as usize);
    let cols = w.min(dw.saturating_sub(x));
    if cols == 0 { return; }
    let stride = w.saturating_mul(4);
    for row in 0..h.min(dh.saturating_sub(y)) {
        let start = row.saturating_mul(stride);
        let Some(s) = src.get(start..start.saturating_add(cols * 4)) else { break };
        let d_start = (y + row) * dw + x;
        let Some(d) = dst.get_mut(d_start..d_start + cols) else { break };
        for (px, c) in d.iter_mut().zip(s.as_chunks::<4>().0) {
            *px = u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]);
        }
    }
}

/// Fill the clipped rectangle with `xrgb`. A zero-width buffer is a no-op.
pub fn fill(dst: &mut [u32], dst_w: u32, r: Rect, xrgb: u32) {
    let (dw, dh) = (dst_w as usize, rows(dst.len(), dst_w as usize));
    let x0 = (r.x as usize).min(dw);
    let x1 = (r.x as usize).saturating_add(r.w as usize).min(dw);
    if x0 >= x1 { return; }
    let y1 = (r.y as usize).saturating_add(r.h as usize).min(dh);
    for row in (r.y as usize)..y1 {
        dst[row * dw + x0..row * dw + x1].fill(xrgb);
    }
}

/// Copy the clipped rectangle from `from` to `to`, both `w` pixels per row. Only rows and
/// columns present in both buffers are copied.
pub(crate) fn copy_rect(from: &[u32], to: &mut [u32], w: u32, r: Rect) {
    let dw = w as usize;
    let h = rows(from.len().min(to.len()), dw);
    let x0 = (r.x as usize).min(dw);
    let x1 = (r.x as usize).saturating_add(r.w as usize).min(dw);
    if x0 >= x1 { return; }
    let y1 = (r.y as usize).saturating_add(r.h as usize).min(h);
    for row in (r.y as usize)..y1 {
        let (a, b) = (row * dw + x0, row * dw + x1);
        to[a..b].copy_from_slice(&from[a..b]);
    }
}

pub struct MemScreen { w: u32, h: u32, bufs: [Vec<u32>; 2], front: usize }

impl MemScreen {
    pub fn new(w: u32, h: u32) -> MemScreen {
        let n = w as usize * h as usize;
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
    const HUGE: Rect = Rect { x: 1, y: 1, w: u32::MAX, h: u32::MAX };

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
    #[test] fn blit_copies_only_the_rows_the_source_holds() {
        let mut d = vec![0u32; 2 * 2];
        blit_rgba(&mut d, 2, &[0x11; 8], Rect { x: 0, y: 0, w: 2, h: 2 });
        assert_eq!(d, vec![0x111111, 0x111111, 0, 0]);
    }
    #[test] fn blit_with_empty_source_changes_nothing() {
        let mut d = vec![0u32; 2 * 2];
        blit_rgba(&mut d, 2, &[], Rect { x: 0, y: 0, w: 2, h: 2 });
        assert_eq!(d, vec![0; 4]);
    }
    #[test] fn blit_huge_rect_is_clipped_without_overflow() {
        let mut d = vec![0u32; 2 * 2];
        blit_rgba(&mut d, 2, &[0xff; 2 * 2 * 4], HUGE);
        assert_eq!(d, vec![0, 0, 0, 0x00ffffff]);
    }
    #[test] fn blit_zero_width_screen_is_a_no_op() {
        blit_rgba(&mut [], 0, &[0xff; 4], Rect { x: 0, y: 0, w: 1, h: 1 });
    }
    #[test] fn fill_clips_to_screen() {
        let mut d = vec![0u32; 2 * 2];
        fill(&mut d, 2, Rect { x: 1, y: 1, w: 5, h: 5 }, 0x123456);
        assert_eq!(d, vec![0, 0, 0, 0x123456]);
    }
    #[test] fn fill_huge_rect_is_clipped_without_overflow() {
        let mut d = vec![0u32; 2 * 2];
        fill(&mut d, 2, HUGE, 0x123456);
        assert_eq!(d, vec![0, 0, 0, 0x123456]);
    }
    #[test] fn fill_zero_width_screen_is_a_no_op() {
        fill(&mut [], 0, Rect { x: 0, y: 0, w: 1, h: 1 }, 0x123456);
    }
    #[test] fn copy_rect_clips_past_right_edge() {
        let from = [1, 2, 3, 4];
        let mut to = [0; 4];
        copy_rect(&from, &mut to, 2, Rect { x: 1, y: 0, w: 5, h: 1 });
        assert_eq!(to, [0, 2, 0, 0]);
    }
    #[test] fn copy_rect_clips_past_bottom_edge() {
        let from = [1, 2, 3, 4];
        let mut to = [0; 4];
        copy_rect(&from, &mut to, 2, Rect { x: 0, y: 1, w: 2, h: 9 });
        assert_eq!(to, [0, 0, 3, 4]);
    }
    #[test] fn copy_rect_ignores_rect_starting_past_right_edge() {
        let from = [1, 2, 3, 4];
        let mut to = [0; 4];
        copy_rect(&from, &mut to, 2, Rect { x: 5, y: 0, w: 1, h: 2 });
        assert_eq!(to, [0; 4]);
    }
    #[test] fn copy_rect_huge_rect_is_clipped_without_overflow() {
        let from = [1, 2, 3, 4];
        let mut to = [0; 4];
        copy_rect(&from, &mut to, 2, HUGE);
        assert_eq!(to, [0, 0, 0, 4]);
    }
    #[test] fn copy_rect_tolerates_short_destination() {
        let from = [1, 2, 3, 4];
        let mut to = [0; 2];
        copy_rect(&from, &mut to, 2, Rect { x: 0, y: 0, w: 2, h: 2 });
        assert_eq!(to, [1, 2]);
    }
    #[test] fn copy_rect_zero_width_is_a_no_op() {
        copy_rect(&[], &mut [], 0, Rect { x: 0, y: 0, w: 1, h: 1 });
    }
    #[test] fn zero_width_memscreen_flip_does_not_panic() {
        let mut s = MemScreen::new(0, 5);
        s.flip(&[HUGE]).unwrap();
        assert!(s.front().is_empty());
    }
    #[test] fn flip_keeps_buffers_in_step() {
        let mut s = MemScreen::new(2, 1);
        fill(s.back(), 2, Rect { x: 0, y: 0, w: 1, h: 1 }, 0x242424);
        s.flip(&[Rect { x: 0, y: 0, w: 1, h: 1 }]).unwrap();
        assert_eq!(s.front()[0], 0x242424);
        assert_eq!(s.back()[0], 0x242424, "damage copied to the new back buffer");
    }
}
