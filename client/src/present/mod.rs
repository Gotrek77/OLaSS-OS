// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The screen as two full-size XRGB8888 buffers: draw in the back one, flip, copy only the
//! damaged rectangles forward. kms.rs is the real screen (drawing in a shadow frame, shadow.rs);
//! MemScreen is for tests and replay.
//! Rectangles and pixels may come from the network: out-of-range input is clipped or ignored,
//! never a panic (the release profile uses panic = "abort").

pub mod cursor;
pub mod kms;
mod shadow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect { pub x: u32, pub y: u32, pub w: u32, pub h: u32 }

pub trait Screen {
    fn size(&self) -> (u32, u32);
    /// Pixels per row of the buffers, >= size().0 (KMS dumb buffers may pad their rows).
    fn stride(&self) -> u32;
    /// The hidden buffer, XRGB8888, row-major, stride() pixels per row, size().1 rows. Only
    /// the first size().0 pixels of each row are visible.
    fn back(&mut self) -> &mut [u32];
    /// Show the back buffer; `damage` is what changed since the last flip. Afterwards back()
    /// holds what is shown (MemScreen copies `damage` forward, KmsScreen draws in a shadow
    /// frame). After an error the screen is in an unknown state and must not be used again.
    fn flip(&mut self, damage: &[Rect]) -> std::io::Result<()>;
    /// Largest shape the hardware cursor plane takes; `None` without one.
    fn cursor_size(&self) -> Option<(u32, u32)> { None }
    /// Shows `shape` on the hardware cursor plane, or takes the cursor away with `None`.
    fn set_cursor(&mut self, _shape: Option<&cursor::Shape>) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    /// Moves the top left corner of the hardware cursor; it may be off the screen.
    fn move_cursor(&mut self, _x: i32, _y: i32) -> std::io::Result<()> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

/// Number of whole rows of `stride` pixels in a buffer of `len` elements; 0 when `stride` is 0.
fn rows(len: usize, stride: usize) -> usize {
    len.checked_div(stride).unwrap_or(0)
}

/// Visible columns `x0..x1` of `r`, clipped to `width` (and to `stride`, so a row never spills
/// into the next one); None when nothing is visible.
fn cols(r: Rect, width: u32, stride: u32) -> Option<(usize, usize)> {
    let vw = width.min(stride) as usize;
    let x0 = (r.x as usize).min(vw);
    let x1 = (r.x as usize).saturating_add(r.w as usize).min(vw);
    (x0 < x1).then_some((x0, x1))
}

/// Copy an RGBA rectangle (4 bytes per pixel, r.w*r.h) into an XRGB8888 buffer of `stride`
/// pixels per row, clipped to the visible `dst_w` columns. If `src` holds fewer rows than the
/// rectangle, the rows it does hold are copied.
pub fn blit_rgba(dst: &mut [u32], dst_w: u32, stride: u32, src: &[u8], r: Rect) {
    let Some((x0, x1)) = cols(r, dst_w, stride) else { return };
    let (ds, dh) = (stride as usize, rows(dst.len(), stride as usize));
    let (y, h) = (r.y as usize, r.h as usize);
    let src_stride = (r.w as usize).saturating_mul(4);
    for row in 0..h.min(dh.saturating_sub(y)) {
        let start = row.saturating_mul(src_stride);
        let Some(s) = src.get(start..start.saturating_add((x1 - x0) * 4)) else { break };
        let d_start = (y + row) * ds + x0;
        let Some(d) = dst.get_mut(d_start..d_start + (x1 - x0)) else { break };
        for (px, c) in d.iter_mut().zip(s.as_chunks::<4>().0) {
            *px = u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2]);
        }
    }
}

/// Fill the clipped rectangle with `xrgb` in a buffer of `stride` pixels per row, visible
/// width `dst_w`. A zero-width or zero-stride buffer is a no-op.
pub fn fill(dst: &mut [u32], dst_w: u32, stride: u32, r: Rect, xrgb: u32) {
    let Some((x0, x1)) = cols(r, dst_w, stride) else { return };
    let (ds, dh) = (stride as usize, rows(dst.len(), stride as usize));
    let y1 = (r.y as usize).saturating_add(r.h as usize).min(dh);
    for row in (r.y as usize)..y1 {
        let Some(d) = dst.get_mut(row * ds + x0..row * ds + x1) else { break };
        d.fill(xrgb);
    }
}

/// Copy the clipped rectangle from `from` to `to`, both `stride` pixels per row with `w`
/// visible. Only rows and columns present in both buffers are copied.
pub(crate) fn copy_rect(from: &[u32], to: &mut [u32], w: u32, stride: u32, r: Rect) {
    let Some((x0, x1)) = cols(r, w, stride) else { return };
    let ds = stride as usize;
    let h = rows(from.len().min(to.len()), ds);
    let y1 = (r.y as usize).saturating_add(r.h as usize).min(h);
    for row in (r.y as usize)..y1 {
        let (a, b) = (row * ds + x0, row * ds + x1);
        let (Some(s), Some(d)) = (from.get(a..b), to.get_mut(a..b)) else { break };
        d.copy_from_slice(s);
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
    fn stride(&self) -> u32 { self.w }
    fn back(&mut self) -> &mut [u32] { &mut self.bufs[1 - self.front] }
    fn flip(&mut self, damage: &[Rect]) -> std::io::Result<()> {
        self.front = 1 - self.front;
        let [a, b] = &mut self.bufs;
        let (front, back) = if self.front == 0 { (&*a, b) } else { (&*b, a) };
        for &r in damage { copy_rect(front, back, self.w, self.w, r); }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HUGE: Rect = Rect { x: 1, y: 1, w: u32::MAX, h: u32::MAX };

    #[test] fn blit_converts_rgba_to_xrgb() {
        let mut d = vec![0u32; 4 * 2];
        blit_rgba(&mut d, 4, 4, &[0x11, 0x22, 0x33, 0xff], Rect { x: 1, y: 1, w: 1, h: 1 });
        assert_eq!(d[4 + 1], 0x00112233);
        assert_eq!(d.iter().filter(|&&p| p != 0).count(), 1);
    }
    #[test] fn blit_clips_outside_screen() {
        let mut d = vec![0u32; 2 * 2];
        blit_rgba(&mut d, 2, 2, &[0xff; 4 * 4], Rect { x: 1, y: 1, w: 2, h: 2 });
        assert_eq!(d, vec![0, 0, 0, 0x00ffffff]);
    }
    #[test] fn blit_ignores_rect_starting_past_right_edge() {
        let mut d = vec![0u32; 2 * 2];
        blit_rgba(&mut d, 2, 2, &[0xff; 4], Rect { x: 5, y: 0, w: 1, h: 1 });
        assert_eq!(d, vec![0, 0, 0, 0]);
    }
    #[test] fn blit_copies_only_the_rows_the_source_holds() {
        let mut d = vec![0u32; 2 * 2];
        blit_rgba(&mut d, 2, 2, &[0x11; 8], Rect { x: 0, y: 0, w: 2, h: 2 });
        assert_eq!(d, vec![0x111111, 0x111111, 0, 0]);
    }
    #[test] fn blit_with_empty_source_changes_nothing() {
        let mut d = vec![0u32; 2 * 2];
        blit_rgba(&mut d, 2, 2, &[], Rect { x: 0, y: 0, w: 2, h: 2 });
        assert_eq!(d, vec![0; 4]);
    }
    #[test] fn blit_huge_rect_is_clipped_without_overflow() {
        let mut d = vec![0u32; 2 * 2];
        blit_rgba(&mut d, 2, 2, &[0xff; 2 * 2 * 4], HUGE);
        assert_eq!(d, vec![0, 0, 0, 0x00ffffff]);
    }
    #[test] fn blit_zero_width_screen_is_a_no_op() {
        blit_rgba(&mut [], 0, 0, &[0xff; 4], Rect { x: 0, y: 0, w: 1, h: 1 });
    }
    #[test] fn fill_clips_to_screen() {
        let mut d = vec![0u32; 2 * 2];
        fill(&mut d, 2, 2, Rect { x: 1, y: 1, w: 5, h: 5 }, 0x123456);
        assert_eq!(d, vec![0, 0, 0, 0x123456]);
    }
    #[test] fn fill_huge_rect_is_clipped_without_overflow() {
        let mut d = vec![0u32; 2 * 2];
        fill(&mut d, 2, 2, HUGE, 0x123456);
        assert_eq!(d, vec![0, 0, 0, 0x123456]);
    }
    #[test] fn fill_zero_width_screen_is_a_no_op() {
        fill(&mut [], 0, 0, Rect { x: 0, y: 0, w: 1, h: 1 }, 0x123456);
    }
    #[test] fn copy_rect_clips_past_right_edge() {
        let from = [1, 2, 3, 4];
        let mut to = [0; 4];
        copy_rect(&from, &mut to, 2, 2, Rect { x: 1, y: 0, w: 5, h: 1 });
        assert_eq!(to, [0, 2, 0, 0]);
    }
    #[test] fn copy_rect_clips_past_bottom_edge() {
        let from = [1, 2, 3, 4];
        let mut to = [0; 4];
        copy_rect(&from, &mut to, 2, 2, Rect { x: 0, y: 1, w: 2, h: 9 });
        assert_eq!(to, [0, 0, 3, 4]);
    }
    #[test] fn copy_rect_ignores_rect_starting_past_right_edge() {
        let from = [1, 2, 3, 4];
        let mut to = [0; 4];
        copy_rect(&from, &mut to, 2, 2, Rect { x: 5, y: 0, w: 1, h: 2 });
        assert_eq!(to, [0; 4]);
    }
    #[test] fn copy_rect_huge_rect_is_clipped_without_overflow() {
        let from = [1, 2, 3, 4];
        let mut to = [0; 4];
        copy_rect(&from, &mut to, 2, 2, HUGE);
        assert_eq!(to, [0, 0, 0, 4]);
    }
    #[test] fn copy_rect_tolerates_short_destination() {
        let from = [1, 2, 3, 4];
        let mut to = [0; 2];
        copy_rect(&from, &mut to, 2, 2, Rect { x: 0, y: 0, w: 2, h: 2 });
        assert_eq!(to, [1, 2]);
    }
    #[test] fn copy_rect_zero_width_is_a_no_op() {
        copy_rect(&[], &mut [], 0, 0, Rect { x: 0, y: 0, w: 1, h: 1 });
    }
    #[test] fn zero_width_memscreen_flip_does_not_panic() {
        let mut s = MemScreen::new(0, 5);
        s.flip(&[HUGE]).unwrap();
        assert!(s.front().is_empty());
    }
    #[test] fn flip_keeps_buffers_in_step() {
        let mut s = MemScreen::new(2, 1);
        fill(s.back(), 2, 2, Rect { x: 0, y: 0, w: 1, h: 1 }, 0x242424);
        s.flip(&[Rect { x: 0, y: 0, w: 1, h: 1 }]).unwrap();
        assert_eq!(s.front()[0], 0x242424);
        assert_eq!(s.back()[0], 0x242424, "damage copied to the new back buffer");
    }
    // Padded rows: width 3, stride 4. The 4th column of each row is padding and is never written.
    #[test] fn fill_with_stride_leaves_padding_alone() {
        let mut d = vec![0u32; 4 * 2];
        fill(&mut d, 3, 4, Rect { x: 0, y: 0, w: 9, h: 9 }, 7);
        assert_eq!(d, vec![7, 7, 7, 0, 7, 7, 7, 0]);
    }
    #[test] fn fill_with_stride_huge_rect_is_clipped() {
        let mut d = vec![0u32; 4 * 2];
        fill(&mut d, 3, 4, HUGE, 7);
        assert_eq!(d, vec![0, 0, 0, 0, 0, 7, 7, 0]);
    }
    #[test] fn blit_with_stride_indexes_rows_by_stride() {
        let mut d = vec![0u32; 4 * 2];
        blit_rgba(&mut d, 3, 4, &[0x11; 4 * 4 * 2], Rect { x: 0, y: 0, w: 4, h: 2 });
        assert_eq!(d, vec![0x111111, 0x111111, 0x111111, 0, 0x111111, 0x111111, 0x111111, 0]);
    }
    #[test] fn blit_with_stride_huge_rect_is_clipped() {
        let mut d = vec![0u32; 4 * 2];
        blit_rgba(&mut d, 3, 4, &[0xff; 64], HUGE);
        assert_eq!(d, vec![0, 0, 0, 0, 0, 0xffffff, 0xffffff, 0]);
    }
    #[test] fn copy_rect_with_stride_skips_padding() {
        let from = [1, 2, 3, 4, 5, 6, 7, 8];
        let mut to = [0; 8];
        copy_rect(&from, &mut to, 3, 4, Rect { x: 0, y: 0, w: 9, h: 9 });
        assert_eq!(to, [1, 2, 3, 0, 5, 6, 7, 0]);
        let mut to = [0; 8];
        copy_rect(&from, &mut to, 3, 4, HUGE);
        assert_eq!(to, [0, 0, 0, 0, 0, 6, 7, 0]);
    }
    #[test] fn zero_stride_is_a_no_op() {
        let mut d = vec![0u32; 4];
        fill(&mut d, 3, 0, HUGE, 7);
        blit_rgba(&mut d, 3, 0, &[0xff; 64], HUGE);
        copy_rect(&[1; 4], &mut d, 3, 0, HUGE);
        assert_eq!(d, vec![0; 4]);
    }
    #[test] fn stride_smaller_than_width_never_spills_into_next_row() {
        let mut d = vec![0u32; 2 * 2];
        fill(&mut d, 3, 2, Rect { x: 0, y: 0, w: 3, h: 1 }, 7);
        assert_eq!(d, vec![7, 7, 0, 0]);
    }
}
