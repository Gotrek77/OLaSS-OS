// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! From a decoded picture to pixels on the panel.
//!
//! OpenDisplay senders encode BT.709 with limited range. IronRDP's own conversion
//! (`Yuv420Frame::to_rgba`) is full range, for RDP: used here, black would come out grey.

use crate::present::Rect;
use ironrdp_egfx::decode::Yuv420Frame;
use yuv::{YuvPlanarImage, YuvRange, YuvStandardMatrix, yuv420_to_rgba};

/// Converts pictures to tightly packed RGBA. Keeps its planes, so that only the first picture
/// of a size allocates them.
#[derive(Default)]
pub struct Converter {
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
}

impl Converter {
    /// The RGBA pixels of `picture`; `None` for an empty picture or one with missing rows.
    pub fn rgba(&mut self, picture: &Yuv420Frame) -> Option<Vec<u8>> {
        let (w, h) = (usize::from(picture.width()), usize::from(picture.height()));
        if w == 0 || h == 0 {
            return None;
        }
        // The strides of the decoder are private to the picture: copy the rows out.
        gather(&mut self.y, h, |row| picture.luma_row(row))?;
        gather(&mut self.u, h.div_ceil(2), |row| picture.u_row(row))?;
        gather(&mut self.v, h.div_ceil(2), |row| picture.v_row(row))?;
        let chroma = u32::from(picture.width().div_ceil(2));
        let image = YuvPlanarImage {
            y_plane: &self.y,
            y_stride: u32::from(picture.width()),
            u_plane: &self.u,
            u_stride: chroma,
            v_plane: &self.v,
            v_stride: chroma,
            width: u32::from(picture.width()),
            height: u32::from(picture.height()),
        };
        let mut rgba = vec![0; w * h * 4];
        yuv420_to_rgba(&image, &mut rgba, u32::from(picture.width()) * 4, YuvRange::Limited, YuvStandardMatrix::Bt709).ok()?;
        Some(rgba)
    }
}

fn gather<'a>(plane: &mut Vec<u8>, rows: usize, row: impl Fn(usize) -> Option<&'a [u8]>) -> Option<()> {
    plane.clear();
    (0..rows).try_for_each(|n| row(n).map(|bytes| plane.extend_from_slice(bytes)))
}

/// Where a `video` of this size goes on a `panel`: in the middle, one pixel per pixel. The
/// sender sizes the video from the panel, so they differ at most by its rounding to even
/// numbers; nothing is ever scaled, and what does not fit is cut on the right and below.
pub fn place(video: (u32, u32), panel: (u32, u32)) -> Rect {
    let start = |video: u32, panel: u32| panel.saturating_sub(video) / 2;
    Rect { x: start(video.0, panel.0), y: start(video.1, panel.1), w: video.0, h: video.1 }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A picture of one colour.
    pub fn solid(w: u16, h: u16, [y, u, v]: [u8; 3]) -> Yuv420Frame {
        let (cw, ch) = (usize::from(w.div_ceil(2)), usize::from(h.div_ceil(2)));
        // One byte of padding per row: strides must be honoured.
        let luma = vec![y; (usize::from(w) + 1) * usize::from(h)];
        Yuv420Frame::new(w, h, luma, usize::from(w) + 1, vec![u; (cw + 1) * ch], vec![v; (cw + 1) * ch], cw + 1).unwrap()
    }

    fn near(pixel: &[u8], want: [u8; 3]) -> bool {
        pixel[..3].iter().zip(want).all(|(&a, b)| a.abs_diff(b) <= 3) && pixel[3] == 255
    }

    #[test] fn colours_are_limited_range_bt709() {
        let mut c = Converter::default();
        // The triplets od-sender's own tests give for its encoder input.
        for (yuv, rgb) in [([16, 128, 128], [0, 0, 0]), ([235, 128, 128], [255, 255, 255]), ([63, 102, 240], [255, 0, 0])] {
            let rgba = c.rgba(&solid(6, 4, yuv)).unwrap();
            assert_eq!(rgba.len(), 6 * 4 * 4);
            assert!(rgba.chunks(4).all(|p| near(p, rgb)), "{yuv:?} -> {:?}, not {rgb:?}", &rgba[..4]);
        }
    }

    #[test] fn odd_sizes_and_size_changes_convert() {
        let mut c = Converter::default();
        for (w, h) in [(7, 5), (1366, 768), (1, 1)] {
            assert_eq!(c.rgba(&solid(w, h, [16, 128, 128])).unwrap().len(), usize::from(w) * usize::from(h) * 4);
        }
        assert!(c.rgba(&Yuv420Frame::default()).is_none(), "an empty picture");
    }

    #[test] fn the_video_is_centred_and_never_scaled() {
        assert_eq!(place((1280, 800), (1280, 800)), Rect { x: 0, y: 0, w: 1280, h: 800 });
        assert_eq!(place((1366, 768), (1367, 769)), Rect { x: 0, y: 0, w: 1366, h: 768 });
        assert_eq!(place((1280, 720), (1280, 800)), Rect { x: 0, y: 40, w: 1280, h: 720 });
        assert_eq!(place((1920, 1080), (1280, 800)), Rect { x: 0, y: 0, w: 1920, h: 1080 });
    }
}
