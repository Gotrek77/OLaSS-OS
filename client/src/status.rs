// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The status screen (what foot + sd-status showed with FreeRDP): one big line of text.

use crate::present::{Rect, Screen, fill};

/// Background colour; test-vm.sh reads it at pixel (10,10) to tell the status screen apart.
pub const STATUS_BG: u32 = 0x242424;
const TEXT: u32 = 0xffffff;
/// font-dejavu is already in the stick's world file.
pub const FONT_PATH: &str = "/usr/share/fonts/dejavu/DejaVuSans.ttf";
/// Text height as a fraction of the screen height.
const TEXT_HEIGHT_DIV: u32 = 20;
/// Smallest text height in pixels, so tiny screens still get legible glyphs.
const MIN_TEXT_PX: u32 = 12;

pub struct StatusPainter { font: fontdue::Font }

impl StatusPainter {
    pub fn new(font_bytes: &[u8]) -> Result<StatusPainter, String> {
        fontdue::Font::from_bytes(font_bytes, fontdue::FontSettings::default())
            .map(|font| StatusPainter { font }).map_err(str::to_owned)
    }

    /// Fill the screen with STATUS_BG, write `text` in white centred horizontally on the baseline
    /// at two thirds of the height, and flip the whole screen. Never panics, whatever the
    /// text or screen size: glyph pixels outside the visible area are clipped.
    pub fn draw(&self, screen: &mut dyn Screen, text: &str) -> std::io::Result<()> {
        let (w, h) = screen.size();
        let stride = screen.stride();
        let full = Rect { x: 0, y: 0, w, h };
        let line = self.line(text, (w, h));
        let origin = ((i64::from(w) - line.width).max(0) / 2, i64::from(h) * 2 / 3);
        let buf = screen.back();
        fill(buf, w, stride, full, STATUS_BG);
        line.draw(buf, (w, h), stride, origin);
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

    #[test] fn paints_background_and_text() {
        let mut s = MemScreen::new(640, 400);
        StatusPainter::new(&test_font()).unwrap().draw(&mut s, "Connecting to pc…").unwrap();
        assert_eq!(s.front()[10 * 640 + 10], STATUS_BG, "test-vm.sh samples (10,10)");
        assert!(s.front().iter().any(|&p| p != STATUS_BG), "some text drawn");
    }

    #[test] fn text_sits_in_lower_third_and_is_white_somewhere() {
        let mut s = MemScreen::new(640, 400);
        StatusPainter::new(&test_font()).unwrap().draw(&mut s, "Searching for the host…").unwrap();
        let f = s.front();
        let rows: Vec<usize> = (0..400).filter(|&y| f[y * 640..(y + 1) * 640].iter().any(|&p| p != STATUS_BG)).collect();
        assert!(rows.iter().all(|&y| (400 * 2 / 3 - 40..400 * 2 / 3 + 20).contains(&y)), "rows {rows:?}");
        assert!(f.contains(&0xffffff), "fully covered pixels are pure white");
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
