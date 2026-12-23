// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The pointer of an OpenDisplay sender (PROTOCOL.md §6.2, §7): a position between 0 and 1
//! over the video, and a PNG sprite whose size is given relative to the display, so its pixels
//! may have to be resized. All of it comes from the network.

use super::picture::place;
use crate::present::cursor::{CursorUpdate, MAX_SHAPE_SIDE, Shape};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use opendisplay_proto::control::CursorImg;

const BYTES_PER_PIXEL: usize = 4;
/// Largest side of a sprite as sent: twice the largest shape, for senders with 2x sprites.
const MAX_PNG_SIDE: u32 = MAX_SHAPE_SIDE * 2;

/// Turns the sender's pointer messages into updates for the screen.
pub struct Pointer {
    panel: (u32, u32),
    video: (u32, u32),
    /// The host sends "visible" with every position, but a hidden pointer comes back only
    /// with a shape (`CursorUpdate`): the last one is kept for that.
    shape: Option<Shape>,
    hidden: bool,
}

impl Pointer {
    /// Until the video says its size, it is taken to fill the panel.
    pub fn new(panel: (u32, u32)) -> Pointer {
        Pointer { panel, video: panel, shape: None, hidden: false }
    }

    pub fn video_size(&mut self, video: (u32, u32)) {
        self.video = video;
    }

    /// A position (or none, when only the visibility changes).
    pub fn moved(&mut self, x: Option<f64>, y: Option<f64>, visible: bool) -> Vec<CursorUpdate> {
        if !visible {
            return if std::mem::replace(&mut self.hidden, true) { vec![] } else { vec![CursorUpdate::Hide] };
        }
        let mut updates = Vec::new();
        if let (Some(x), Some(y)) = (x, y) {
            let area = place(self.video, self.panel);
            updates.push(CursorUpdate::Move { x: pixel(x, area.x, area.w), y: pixel(y, area.y, area.h) });
        }
        if std::mem::take(&mut self.hidden) {
            updates.extend(self.shape.clone().map(CursorUpdate::Shape));
        }
        updates
    }

    /// A new sprite; `None` if it cannot be used (the pointer then keeps the one it has).
    pub fn image(&mut self, image: &CursorImg) -> Option<CursorUpdate> {
        let shape = shape_of(image, self.video)?;
        self.shape = Some(shape.clone());
        // A shape makes a hidden pointer visible: while hidden, only remember it.
        (!self.hidden).then_some(CursorUpdate::Shape(shape))
    }
}

/// The pixel of the panel for a position `at` (0..1) along a side of the video.
fn pixel(at: f64, start: u32, length: u32) -> u16 {
    // `as` saturates, and turns NaN into 0.
    let inside = ((at * f64::from(length)) as u32).min(length.saturating_sub(1));
    (start + inside).min(u32::from(u16::MAX)) as u16
}

fn shape_of(image: &CursorImg, video: (u32, u32)) -> Option<Shape> {
    let side = |share: f64, of: u32| {
        let pixels = (share * f64::from(of)).round();
        (pixels >= 1.0 && pixels <= f64::from(MAX_SHAPE_SIDE)).then_some(pixels as u16)
    };
    let (w, h) = (side(image.nw, video.0)?, side(image.nh, video.1)?);
    let (png_w, png_h, rgba) = decode_png(&STANDARD.decode(&image.png).ok()?)?;
    let rgba = resize(&rgba, (png_w, png_h), (usize::from(w), usize::from(h)));
    let hot = |share: f64, of: u16| (share * f64::from(of)).round().clamp(0.0, f64::from(of - 1)) as u16;
    Shape::from_rgba(w, h, hot(image.ax, w), hot(image.ay, h), &rgba)
}

/// Width, height and RGBA pixels of a PNG no larger than a pointer can be.
fn decode_png(bytes: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let (w, h) = reader.info().size();
    if w == 0 || h == 0 || w > MAX_PNG_SIDE || h > MAX_PNG_SIDE {
        return None;
    }
    let mut data = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut data).ok()?;
    data.truncate(info.buffer_size());
    let rgba = match info.color_type {
        png::ColorType::Rgba => data,
        png::ColorType::GrayscaleAlpha => data.as_chunks::<2>().0.iter().flat_map(|&[g, a]| [g, g, g, a]).collect(),
        _ => return None, // the ALPHA transformation leaves no other type
    };
    Some((w as usize, h as usize, rgba))
}

/// Resizes by averaging the source pixels each target pixel covers, weighted by alpha so that
/// transparent pixels do not darken the edges.
fn resize(rgba: &[u8], from: (usize, usize), to: (usize, usize)) -> Vec<u8> {
    if from == to {
        return rgba.to_vec();
    }
    let span = |i: usize, from: usize, to: usize| {
        let start = i * from / to;
        start..((i + 1) * from).div_ceil(to).clamp(start + 1, from)
    };
    let mut out = Vec::with_capacity(to.0 * to.1 * BYTES_PER_PIXEL);
    for y in 0..to.1 {
        for x in 0..to.0 {
            let (mut sum, mut alpha, mut count) = ([0u32; 3], 0u32, 0u32);
            for sy in span(y, from.1, to.1) {
                for sx in span(x, from.0, to.0) {
                    let at = (sy * from.0 + sx) * BYTES_PER_PIXEL;
                    let [r, g, b, a] = [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]].map(u32::from);
                    sum = [sum[0] + r * a, sum[1] + g * a, sum[2] + b * a];
                    (alpha, count) = (alpha + a, count + 1);
                }
            }
            out.extend(sum.map(|c| (c / alpha.max(1)) as u8));
            out.push((alpha / count) as u8);
        }
    }
    out
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn png_of(w: u32, h: u32, colour: png::ColorType, data: &[u8]) -> String {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(colour);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(data).unwrap();
        STANDARD.encode(out)
    }

    /// A white sprite of `side` pixels shown at `shown` pixels on a 100x100 display.
    pub fn sprite(side: u32, shown: f64) -> CursorImg {
        let png = png_of(side, side, png::ColorType::Rgba, &vec![255; (side * side * 4) as usize]);
        CursorImg { nw: shown / 100.0, nh: shown / 100.0, ax: 0.5, ay: 0.0, png }
    }

    fn shape(update: Option<CursorUpdate>) -> Shape {
        let Some(CursorUpdate::Shape(shape)) = update else { panic!("no shape: {update:?}") };
        shape
    }

    #[test] fn a_position_is_scaled_to_the_video_and_kept_inside_it() {
        let mut p = Pointer::new((1280, 800));
        p.video_size((1280, 720));
        let at = |p: &mut Pointer, x, y| p.moved(Some(x), Some(y), true);
        assert_eq!(at(&mut p, 0.0, 0.0), [CursorUpdate::Move { x: 0, y: 40 }]);
        assert_eq!(at(&mut p, 0.5, 0.5), [CursorUpdate::Move { x: 640, y: 400 }]);
        assert_eq!(at(&mut p, 1.0, 1.0), [CursorUpdate::Move { x: 1279, y: 759 }]);
        assert_eq!(at(&mut p, -5.0, f64::NAN), [CursorUpdate::Move { x: 0, y: 40 }], "nonsense from the network");
    }

    #[test] fn a_hidden_pointer_comes_back_with_its_shape() {
        let mut p = Pointer::new((100, 100));
        let first = shape(p.image(&sprite(8, 8.0)));
        assert_eq!(p.moved(None, None, false), [CursorUpdate::Hide]);
        assert!(p.moved(None, None, false).is_empty(), "already hidden");
        assert_eq!(p.moved(Some(0.1), Some(0.1), true), [CursorUpdate::Move { x: 10, y: 10 }, CursorUpdate::Shape(first)]);
        assert_eq!(p.moved(Some(0.1), Some(0.1), true).len(), 1);
    }

    #[test] fn a_sprite_that_arrives_while_hidden_does_not_show_the_pointer() {
        let mut p = Pointer::new((100, 100));
        p.moved(None, None, false);
        assert_eq!(p.image(&sprite(8, 8.0)), None);
        assert_eq!(p.moved(Some(0.0), Some(0.0), true).len(), 2, "position and the new shape");
    }

    #[test] fn a_sprite_is_shown_at_the_size_the_sender_says() {
        let mut p = Pointer::new((100, 100));
        for png_side in [8, 16, 12, 4] {
            let s = shape(p.image(&sprite(png_side, 8.0)));
            assert_eq!((s.w, s.h, s.hot), (8, 8, (4, 0)), "from {png_side}");
            assert!(s.argb.iter().all(|&px| px == 0xffff_ffff));
        }
    }

    #[test] fn resizing_does_not_darken_transparent_edges() {
        // White opaque next to black transparent: half transparent white.
        assert_eq!(resize(&[255, 255, 255, 255, 0, 0, 0, 0], (2, 1), (1, 1)), [255, 255, 255, 127]);
    }

    #[test] fn sprites_in_other_png_types_are_accepted() {
        let mut p = Pointer::new((100, 100));
        for (colour, data) in [(png::ColorType::Rgb, vec![255; 12]), (png::ColorType::Grayscale, vec![255; 4]), (png::ColorType::GrayscaleAlpha, vec![255; 8])] {
            let image = CursorImg { nw: 0.02, nh: 0.02, ax: 0.0, ay: 0.0, png: png_of(2, 2, colour, &data) };
            assert_eq!(shape(p.image(&image)).argb, [0xffff_ffff; 4], "{colour:?}");
        }
    }

    #[test] fn unusable_sprites_are_refused() {
        let good = sprite(8, 8.0);
        let mut p = Pointer::new((100, 100));
        for bad in [
            CursorImg { png: "not base64!".into(), ..good.clone() },
            CursorImg { png: STANDARD.encode(b"not a png"), ..good.clone() },
            CursorImg { png: good.png[..good.png.len() / 2 / 4 * 4].into(), ..good.clone() },
            CursorImg { nw: 0.0, ..good.clone() },
            CursorImg { nw: f64::NAN, ..good.clone() },
            CursorImg { nh: 1e9, ..good.clone() },
            CursorImg { nw: -1.0, ..good.clone() },
            sprite(MAX_PNG_SIDE + 1, 8.0),
        ] {
            assert_eq!(p.image(&bad), None);
        }
    }
}
