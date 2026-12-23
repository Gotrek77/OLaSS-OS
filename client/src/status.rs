// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The status screen (what foot + sd-status showed with FreeRDP): one big line of text under
//! the picture of the boot menu.

use crate::present::{Rect, Screen, fill};

/// Background colour; test-vm.sh reads it at pixel (10,10) to tell the status screen apart.
/// The edges of the picture have it too, so that no border shows around it.
pub const STATUS_BG: u32 = 0x1d0a24;
/// Rendered from client/art/status.svg.
const PICTURE: &[u8] = include_bytes!("../art/status.png");
/// Where the baseline is, as a fraction of the screen height: below the drawing.
const BASELINE: (i64, i64) = (81, 100);
/// The same for the line with the version.
const VERSION_BASELINE: (i64, i64) = (96, 100);
const TEXT: u32 = 0xffffff;
/// font-dejavu is already in the stick's world file.
pub const FONT_PATH: &str = "/usr/share/fonts/dejavu/DejaVuSans.ttf";
/// Text height as a fraction of the screen height.
const TEXT_HEIGHT_DIV: u32 = 20;
const VERSION_HEIGHT_DIV: u32 = 45;
/// Smallest text height in pixels, so tiny screens still get legible glyphs.
const MIN_TEXT_PX: u32 = 12;

pub struct StatusPainter { font: fontdue::Font, picture: Option<Picture>, version: String }

/// An opaque picture, three bytes per pixel.
struct Picture { w: u32, h: u32, rgb: Vec<u8> }

impl Picture {
    /// None if `bytes` is not an 8-bit RGB PNG: the status screen works without a picture.
    fn decode(bytes: &[u8]) -> Option<Picture> {
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().ok()?;
        let mut rgb = vec![0; reader.output_buffer_size()?];
        let info = reader.next_frame(&mut rgb).ok()?;
        let is_rgb = (info.color_type, info.bit_depth) == (png::ColorType::Rgb, png::BitDepth::Eight);
        is_rgb.then_some(Picture { w: info.width, h: info.height, rgb })
    }

    /// As large as fits in `buf` (`stride` pixels per row, `w`x`h` visible), whole and centred.
    fn draw(&self, buf: &mut [u32], (w, h): (u32, u32), stride: u32) {
        let scale = (f64::from(w) / f64::from(self.w)).min(f64::from(h) / f64::from(self.h));
        let size = |n: u32, max: u32| ((f64::from(n) * scale).round() as u32).min(max);
        let (dw, dh) = (size(self.w, w), size(self.h, h));
        let (left, top) = ((w - dw) / 2, (h - dh) / 2);
        let columns: Vec<_> = (0..dw).map(|x| between(x, dw, self.w)).collect();
        for y in 0..dh {
            let (y0, y1, fy) = between(y, dh, self.h);
            let start = ((top + y) * stride + left) as usize;
            let Some(row) = buf.get_mut(start..start + dw as usize) else { return };
            for (p, &(x0, x1, fx)) in row.iter_mut().zip(&columns) {
                let channel = |c: usize| {
                    let at = |x: usize, y: usize| u32::from(self.rgb[(y * self.w as usize + x) * 3 + c]);
                    let across = |y| at(x0, y) * (256 - fx) + at(x1, y) * fx;
                    (across(y0) * (256 - fy) + across(y1) * fy) >> 16
                };
                *p = channel(0) << 16 | channel(1) << 8 | channel(2);
            }
        }
    }
}

/// The two source pixels that pixel `i` of `n` falls between when `from` pixels become `n`, and
/// the weight of the second, in 256ths.
fn between(i: u32, n: u32, from: u32) -> (usize, usize, u32) {
    let last = u64::from(from) - 1;
    let at = ((u64::from(i) * 2 + 1) * u64::from(from) * 128 / u64::from(n)).saturating_sub(128);
    let first = (at / 256).min(last);
    (first as usize, (first + 1).min(last) as usize, (at % 256) as u32)
}

impl StatusPainter {
    pub fn new(font_bytes: &[u8]) -> Result<StatusPainter, String> {
        fontdue::Font::from_bytes(font_bytes, fontdue::FontSettings::default())
            .map(|font| StatusPainter {
                font,
                picture: Picture::decode(PICTURE),
                version: format!("OLaSS-OS {}", crate::release(crate::VERSION, crate::COMMIT)),
            })
            .map_err(str::to_owned)
    }

    /// Fill the screen with STATUS_BG and the picture, write `text` in white centred below the
    /// drawing, the version in small at the bottom, and flip the whole screen. Never panics, whatever the
    /// text or screen size: glyph pixels outside the visible area are clipped.
    pub fn draw(&self, screen: &mut dyn Screen, text: &str) -> std::io::Result<()> {
        let (w, h) = screen.size();
        let stride = screen.stride();
        let full = Rect { x: 0, y: 0, w, h };
        let line = self.line(text, (w, h));
        let origin = ((i64::from(w) - line.width).max(0) / 2, i64::from(h) * BASELINE.0 / BASELINE.1);
        let buf = screen.back();
        fill(buf, w, stride, full, STATUS_BG);
        if let Some(picture) = &self.picture { picture.draw(buf, (w, h), stride); }
        line.draw(buf, (w, h), stride, origin);
        let version = self.line_of(&self.version, (h / VERSION_HEIGHT_DIV).max(MIN_TEXT_PX) as f32);
        let origin = ((i64::from(w) - version.width).max(0) / 2, i64::from(h) * VERSION_BASELINE.0 / VERSION_BASELINE.1);
        version.draw(buf, (w, h), stride, origin);
        screen.flip(&[full])
    }

    /// `text` in white on a STATUS_BG box, centred on a screen of `size` and never larger: where
    /// it goes and its pixels, row by row without padding.
    pub fn panel(&self, text: &str, size: (u32, u32)) -> (Rect, Vec<u32>) {
        let line = self.line(text, size);
        let height = line.px as u32;
        let w = (line.width.max(0) as u32).saturating_add(2 * height).min(size.0);
        let h = (3 * height).min(size.1);
        let mut pixels = vec![STATUS_BG; w as usize * h as usize];
        // The baseline a little below the middle: most of a line's ink is above it.
        let origin = ((i64::from(w) - line.width).max(0) / 2, i64::from(h) * 3 / 5);
        line.draw(&mut pixels, (w, h), w, origin);
        (Rect { x: (size.0 - w) / 2, y: (size.1 - h) / 2, w, h }, pixels)
    }

    /// `text` in the size used on a screen of `size`, smaller if it would not fit in its width.
    fn line(&self, text: &str, (w, h): (u32, u32)) -> Line {
        let px = (h / TEXT_HEIGHT_DIV).max(MIN_TEXT_PX) as f32;
        let line = self.line_of(text, px);
        // A little less than the exact size: every advance is rounded.
        let fitting = px * w as f32 / line.width.max(1) as f32 * 0.95;
        if line.width <= i64::from(w) { line } else { self.line_of(text, fitting.max(MIN_TEXT_PX as f32)) }
    }

    fn line_of(&self, text: &str, px: f32) -> Line {
        let glyphs: Vec<_> = text.chars().map(|c| self.font.rasterize(c, px)).collect();
        let width = glyphs.iter().map(|(m, _)| m.advance_width.round() as i64).sum();
        Line { glyphs, width, px }
    }
}

/// One line of rasterized text.
struct Line { glyphs: Vec<(fontdue::Metrics, Vec<u8>)>, width: i64, px: f32 }

impl Line {
    /// Blend the text over `buf` (`stride` pixels per row, `w`x`h` visible) from `pen_x` on the
    /// baseline `base_y`; what falls outside is clipped.
    fn draw(&self, buf: &mut [u32], (w, h): (u32, u32), stride: u32, (mut pen_x, base_y): (i64, i64)) {
        for (m, bitmap) in &self.glyphs {
            let top = base_y - m.height as i64 - i64::from(m.ymin);
            for gy in 0..m.height {
                for gx in 0..m.width {
                    let a = u32::from(bitmap.get(gy * m.width + gx).copied().unwrap_or(0));
                    let x = pen_x + i64::from(m.xmin) + gx as i64;
                    let y = top + gy as i64;
                    if a == 0 || x < 0 || y < 0 || x >= i64::from(w) || y >= i64::from(h) { continue; }
                    // Rows are `stride` pixels apart, which may exceed the width.
                    let Some(p) = buf.get_mut(y as usize * stride as usize + x as usize) else { continue };
                    *p = blend(*p, TEXT, a);
                }
            }
            pen_x += m.advance_width.round() as i64;
        }
    }
}

/// Alpha-blend `fg` over `bg` (XRGB8888), coverage `a` in 0..=255.
fn blend(bg: u32, fg: u32, a: u32) -> u32 {
    let ch = |s: u32| (((fg >> s) & 0xff) * a + ((bg >> s) & 0xff) * (255 - a)) / 255;
    ch(16) << 16 | ch(8) << 8 | ch(0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::present::MemScreen;

    /// OLASS_TEST_FONT, then the stick's path, then the usual host paths; panics if none exists.
    pub(crate) fn test_font() -> Vec<u8> {
        let env = std::env::var("OLASS_TEST_FONT").ok();
        let candidates = env.iter().map(String::as_str).chain([
            FONT_PATH,
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ]);
        for p in candidates {
            if let Ok(b) = std::fs::read(p) { return b; }
        }
        panic!("no test font found: set OLASS_TEST_FONT to a TTF file (tried {FONT_PATH} and host DejaVu paths)");
    }

    #[test]
    fn a_long_line_is_made_smaller_to_fit() {
        let painter = StatusPainter::new(&test_font()).unwrap();
        let long = "OLaSS Standard PC (i440FX + PIIX, 1996) \u{2014} abbinalo dal computer";
        for size in [(1280, 800), (1024, 768), (1920, 1080)] {
            let line = painter.line(long, size);
            assert!(line.width <= i64::from(size.0), "{size:?}: {}", line.width);
            assert!(line.px > 20.0, "{size:?}: still legible, {}", line.px);
        }
        assert_eq!(painter.line("short", (1280, 800)).px, 40.0);
    }

    fn drawn(painter: &StatusPainter, (w, h): (u32, u32), text: &str) -> Vec<u32> {
        let mut s = MemScreen::new(w, h);
        painter.draw(&mut s, text).unwrap();
        s.front().to_vec()
    }

    #[test] fn the_picture_meets_the_background_without_a_border_on_any_screen() {
        let painter = StatusPainter::new(&test_font()).unwrap();
        for (w, h) in [(1280, 800), (1024, 768), (1366, 768), (1920, 1080), (1024, 600)] {
            let f = drawn(&painter, (w, h), "");
            let at = |x: u32, y: u32| f[(y * w + x) as usize];
            assert_eq!(at(10, 10), STATUS_BG, "test-vm.sh samples (10,10)");
            assert!((0..w).all(|x| at(x, 0) == STATUS_BG && at(x, h - 1) == STATUS_BG), "{w}x{h}");
            assert!((0..h).all(|y| at(0, y) == STATUS_BG && at(w - 1, y) == STATUS_BG), "{w}x{h}");
            assert!(f.iter().any(|&p| p != STATUS_BG), "{w}x{h}: the picture is there");
        }
    }

    #[test] fn text_is_white_and_below_the_drawing() {
        let painter = StatusPainter::new(&test_font()).unwrap();
        for (w, h) in [(1280, 800), (1024, 768), (1920, 1080), (1024, 600)] {
            let (empty, f) = (drawn(&painter, (w, h), ""), drawn(&painter, (w, h), "Searching for the host…"));
            let changed: Vec<usize> = (0..f.len()).filter(|&i| f[i] != empty[i]).collect();
            let rows = (changed[0] / w as usize, changed[changed.len() - 1] / w as usize);
            // The laptops end at 524 of 800; on a taller screen the picture is centred.
            assert!(rows.0 > h as usize * 7 / 10 && rows.1 < h as usize * 9 / 10, "{w}x{h}: rows {rows:?}");
            assert!(changed.iter().any(|&i| f[i] == TEXT), "fully covered pixels are pure white");
        }
    }

    #[test] fn the_version_is_small_and_at_the_bottom_whatever_the_message() {
        let painter = StatusPainter { picture: None, ..StatusPainter::new(&test_font()).unwrap() };
        for (w, h) in [(1280, 800), (1024, 768), (1920, 1080), (1024, 600)] {
            let f = drawn(&painter, (w, h), "");
            let inked: Vec<usize> = (0..f.len()).filter(|&i| f[i] != STATUS_BG).map(|i| i / w as usize).collect();
            let (first, last) = (inked[0], inked[inked.len() - 1]);
            assert!(first > h as usize * 9 / 10 && last < h as usize - 1, "{w}x{h}: rows {first}-{last}");
        }
    }

    #[test] fn a_bad_picture_leaves_the_plain_background() {
        assert!(Picture::decode(b"not a picture").is_none() && Picture::decode(&PICTURE[..2000]).is_none());
        let painter = StatusPainter { picture: None, ..StatusPainter::new(&test_font()).unwrap() };
        assert!(drawn(&painter, (640, 400), "")[..640 * 360].iter().all(|&p| p == STATUS_BG));
        assert!(drawn(&painter, (640, 400), "text").contains(&TEXT));
    }

    #[test] fn never_panics_on_tiny_or_degenerate_screens_or_odd_text() {
        let p = StatusPainter::new(&test_font()).unwrap();
        for (w, h) in [(0, 0), (1, 1), (5, 400), (640, 3), (30, 30)] {
            let mut s = MemScreen::new(w, h);
            p.draw(&mut s, "A very long line of text that cannot possibly fit… 日本語 \u{0}\u{301}").unwrap();
            p.draw(&mut s, "").unwrap();
        }
    }

    #[test] fn the_panel_is_centred_holds_the_text_and_fits_the_screen() {
        let p = StatusPainter::new(&test_font()).unwrap();
        let (r, px) = p.panel("Remove it", (640, 400));
        assert_eq!(px.len(), (r.w * r.h) as usize);
        assert!((r.x * 2 + r.w).abs_diff(640) <= 1 && (r.y * 2 + r.h).abs_diff(400) <= 1, "{r:?}");
        assert!(px.contains(&0xffffff) && px[0] == STATUS_BG);
        for size in [(0, 0), (1, 1), (30, 30), (640, 3)] {
            let (r, px) = p.panel("A line that is far too long for this screen", size);
            assert!(r.x + r.w <= size.0 && r.y + r.h <= size.1 && px.len() == (r.w * r.h) as usize);
        }
    }

    #[test] fn rejects_garbage_font() {
        assert!(StatusPainter::new(b"not a font").is_err());
    }

    #[test] fn blend_extremes() {
        assert_eq!(blend(0x242424, 0xffffff, 0), 0x242424);
        assert_eq!(blend(0x242424, 0xffffff, 255), 0xffffff);
    }
}
