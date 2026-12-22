// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! A frame in system RAM that every drawing goes to, written forward into two scanout buffers.
//! KMS dumb buffers are often VRAM mapped write-combined or uncached (nouveau, most discrete
//! GPUs): a CPU read from them costs orders of magnitude more than a write. With the shadow
//! the CPU only ever writes them. The cost is one more frame of RAM (4 MiB at 1280x800).

use super::{copy_rect, Rect};

/// Damage lists come from the network (EGFX rectangles): more rectangles than this are
/// remembered as the whole screen, so the stored list never grows without bound.
pub(crate) const MAX_DAMAGE_RECTS: usize = 64;

/// Scanout buffers the shadow is written into, used in turn.
const BUFFERS: usize = 2;

pub(crate) struct Shadow {
    pixels: Vec<u32>,
    w: u32,
    h: u32,
    stride: u32,
    /// The damage of the last frame written: the other buffer has not seen it yet.
    last: Vec<Rect>,
    /// Buffers never written in full (their content at open is unknown).
    unwritten: [bool; BUFFERS],
}

impl Shadow {
    pub(crate) fn new(w: u32, h: u32, stride: u32) -> Shadow {
        let n = stride as usize * h as usize;
        Shadow { pixels: vec![0; n], w, h, stride, last: Vec::new(), unwritten: [true; BUFFERS] }
    }

    /// The frame to draw into: XRGB8888, `stride` pixels per row, `h` rows.
    pub(crate) fn pixels(&mut self) -> &mut [u32] { &mut self.pixels }

    /// Before scanout buffer `which` is shown: writes into `target` what it lacks of the
    /// shadow, that is this frame's `damage` and the previous frame's (shown from the other
    /// buffer), or everything the first time. `target` is only written, never read.
    pub(crate) fn write_to(&mut self, which: usize, target: &mut [u32], damage: &[Rect]) {
        let full = Rect { x: 0, y: 0, w: self.w, h: self.h };
        // An index past the buffers (a caller bug) gets everything: never a panic.
        let first = self.unwritten.get_mut(which).is_none_or(std::mem::take);
        if first || damage.len() > MAX_DAMAGE_RECTS {
            copy_rect(&self.pixels, target, self.w, self.stride, full);
        } else {
            for &r in self.last.iter().chain(damage) {
                copy_rect(&self.pixels, target, self.w, self.stride, r);
            }
        }
        self.last.clear();
        if damage.len() > MAX_DAMAGE_RECTS {
            self.last.push(full);
        } else {
            self.last.extend_from_slice(damage);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: u32 = 4;
    const H: u32 = 2;
    const STRIDE: u32 = 5; // one padding pixel per row, as real drivers do
    const N: usize = (STRIDE * H) as usize;

    fn px(x: u32, y: u32) -> usize { (y * STRIDE + x) as usize }
    fn dot(x: u32, y: u32) -> Rect { Rect { x, y, w: 1, h: 1 } }
    fn visible(buf: &[u32]) -> Vec<u32> {
        buf.chunks(STRIDE as usize).flat_map(|row| row[..W as usize].to_vec()).collect()
    }
    /// A shadow whose two buffers have had their first full write, both all zeros.
    fn settled() -> (Shadow, [Vec<u32>; 2]) {
        let mut s = Shadow::new(W, H, STRIDE);
        let mut bufs = [vec![0; N], vec![0; N]];
        s.write_to(1, &mut bufs[1], &[]);
        s.write_to(0, &mut bufs[0], &[]);
        s.write_to(1, &mut bufs[1], &[]);
        (s, bufs)
    }

    #[test]
    fn the_shadow_is_stride_times_height_pixels_of_black() {
        let mut s = Shadow::new(W, H, STRIDE);
        assert_eq!(s.pixels(), vec![0; N]);
    }

    #[test]
    fn the_first_write_to_each_buffer_covers_the_whole_screen() {
        let mut s = Shadow::new(W, H, STRIDE);
        s.pixels().fill(7);
        let (mut a, mut b) = (vec![9; N], vec![9; N]);
        s.write_to(1, &mut b, &[]);
        assert_eq!(visible(&b), vec![7; (W * H) as usize], "buffer 1, no damage at all");
        s.write_to(0, &mut a, &[dot(0, 0)]);
        assert_eq!(visible(&a), vec![7; (W * H) as usize], "buffer 0, small damage");
    }

    #[test]
    fn the_second_buffer_gets_both_frames_changes() {
        let (mut s, mut bufs) = settled();
        // Frame 1 changes (0,0) and goes to buffer 0; frame 2 changes (3,1) and goes to buffer 1.
        s.pixels()[px(0, 0)] = 1;
        s.write_to(0, &mut bufs[0], &[dot(0, 0)]);
        s.pixels()[px(3, 1)] = 2;
        s.write_to(1, &mut bufs[1], &[dot(3, 1)]);
        assert_eq!(bufs[1][px(0, 0)], 1, "the previous frame's change");
        assert_eq!(bufs[1][px(3, 1)], 2, "this frame's change");
        assert_eq!(bufs[0][px(3, 1)], 0, "buffer 0 is not shown, nor written, yet");
    }

    #[test]
    fn only_the_damage_of_the_last_two_frames_is_written() {
        let (mut s, mut bufs) = settled();
        s.pixels().fill(5); // changes nobody reported: they must not be written
        s.write_to(0, &mut bufs[0], &[dot(1, 0)]);
        s.write_to(1, &mut bufs[1], &[dot(2, 1)]);
        let expect = |rects: &[Rect]| {
            let mut v = vec![0; N];
            for r in rects { v[px(r.x, r.y)] = 5; }
            v
        };
        assert_eq!(bufs[0], expect(&[dot(1, 0)]));
        assert_eq!(bufs[1], expect(&[dot(1, 0), dot(2, 1)]));
        s.write_to(0, &mut bufs[0], &[]);
        assert_eq!(bufs[0], expect(&[dot(1, 0), dot(2, 1)]), "frame 2 catches up, frame 1 is not kept");
    }

    #[test]
    fn too_many_rectangles_are_remembered_as_the_whole_screen() {
        let (mut s, mut bufs) = settled();
        s.pixels().fill(3);
        let many = vec![dot(0, 0); MAX_DAMAGE_RECTS + 1];
        s.write_to(0, &mut bufs[0], &many);
        assert!(s.last.len() <= MAX_DAMAGE_RECTS, "the stored list is bounded");
        s.write_to(1, &mut bufs[1], &[]);
        assert_eq!(visible(&bufs[1]), vec![3; (W * H) as usize], "the next buffer gets everything");
    }

    #[test]
    fn huge_or_odd_input_does_not_panic() {
        let (mut s, mut bufs) = settled();
        let huge = Rect { x: 1, y: 1, w: u32::MAX, h: u32::MAX };
        s.write_to(0, &mut bufs[0], &[huge]);
        s.write_to(1, &mut [], &[huge]);
        s.write_to(7, &mut bufs[1], &[huge]);
        let mut z = Shadow::new(0, 0, 0);
        z.write_to(0, &mut [], &[huge]);
    }
}
