// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The pointer the host sends (spec §9): on the hardware cursor plane when the screen has
//! one and the shape fits, otherwise blended into the frame.
//!
//! The pointer is drawn only once the host has sent a shape and a position. A view-only
//! client never moves the pointer itself, and RDP sends the position only when the host moves
//! it by itself: a shape without a position has no place to go.
//!
//! Software cursor: the back buffer is always clean. `paint` saves the pixels under the
//! cursor and blends it in right before the flip; `unpaint` puts the saved pixels into the
//! new back buffer right after. The flip copies the two cursor rectangles like any other
//! damage, so both buffers stay equal apart from the cursor on the front one.

use super::{Rect, Screen};
use crate::syslog::log;

/// Largest pointer side of RDP (the large pointer of MS-RDPBCGR 2.2.9.1.1.4.9).
pub const MAX_SHAPE_SIDE: u32 = 384;
const BYTES_PER_PIXEL: usize = 4;
const OPAQUE: u32 = 255;

/// A pointer shape: `w * h` pixels, ARGB8888 with the colours already multiplied by alpha
/// (what a KMS cursor plane wants), and the pixel of the shape that sits on the position.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shape {
    pub w: u32,
    pub h: u32,
    pub hot: (i32, i32),
    pub argb: Vec<u32>,
}

impl Shape {
    /// From RGBA bytes with straight alpha, as IronRDP decodes a pointer. `None` when the
    /// size is zero, too large, or does not match the data.
    pub fn from_rgba(w: u16, h: u16, hot_x: u16, hot_y: u16, rgba: &[u8]) -> Option<Shape> {
        let (w, h) = (u32::from(w), u32::from(h));
        if w == 0 || h == 0 || w > MAX_SHAPE_SIDE || h > MAX_SHAPE_SIDE {
            return None;
        }
        if rgba.len() != w as usize * h as usize * BYTES_PER_PIXEL {
            return None;
        }
        let premultiplied = |c: u8, a: u32| (u32::from(c) * a + OPAQUE / 2) / OPAQUE;
        let argb = rgba
            .as_chunks::<BYTES_PER_PIXEL>()
            .0
            .iter()
            .map(|&[r, g, b, a]| {
                let a = u32::from(a);
                a << 24 | premultiplied(r, a) << 16 | premultiplied(g, a) << 8 | premultiplied(b, a)
            })
            .collect();
        Some(Shape { w, h, hot: (i32::from(hot_x), i32::from(hot_y)), argb })
    }
}

/// What the session tells the screen about the pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CursorUpdate {
    /// A new shape; it also makes a hidden pointer visible again.
    Shape(Shape),
    Move { x: u16, y: u16 },
    /// Hidden by the host. Also for "system default pointer": this client has none.
    Hide,
}

/// One premultiplied pixel over one XRGB pixel.
fn blend(over: u32, under: u32) -> u32 {
    let keep = OPAQUE - (over >> 24);
    let channel = |shift: u32| {
        let (o, u) = ((over >> shift) & 0xff, (under >> shift) & 0xff);
        (o + (u * keep + OPAQUE / 2) / OPAQUE).min(OPAQUE) << shift
    };
    channel(16) | channel(8) | channel(0)
}

/// Puts the shape (when `set`) and its position on the hardware plane.
fn to_plane(screen: &mut dyn Screen, shape: &Shape, at: (i32, i32), set: bool) -> std::io::Result<()> {
    if set {
        screen.set_cursor(Some(shape))?;
    }
    screen.move_cursor(at.0 - shape.hot.0, at.1 - shape.hot.1)
}

#[derive(Default)]
pub struct Cursor {
    shape: Option<Shape>,
    at: Option<(i32, i32)>,
    hidden: bool,
    /// The shape is on the hardware plane right now.
    on_plane: bool,
    /// The hardware plane refused a call: software from now on.
    plane_failed: bool,
    /// Draw the shape into the frames.
    software: bool,
    /// Where the front buffer has the software cursor, and the clean pixels under it.
    shown: Option<Rect>,
    saved: Vec<u32>,
}

impl Cursor {
    /// Takes an update from the host. True when the frame must be presented again because
    /// the software cursor changed (the caller then calls `paint`, flips, calls `unpaint`).
    pub fn apply(&mut self, screen: &mut dyn Screen, update: CursorUpdate) -> bool {
        let new_shape = matches!(update, CursorUpdate::Shape(_));
        match update {
            CursorUpdate::Shape(shape) => (self.shape, self.hidden) = (Some(shape), false),
            CursorUpdate::Move { x, y } => self.at = Some((i32::from(x), i32::from(y))),
            CursorUpdate::Hide => self.hidden = true,
        }
        let (mut visible, mut on_plane) = (false, false);
        if let (Some(shape), Some(at), false) = (&self.shape, self.at, self.hidden) {
            visible = true;
            let fits = screen.cursor_size().is_some_and(|(w, h)| shape.w <= w && shape.h <= h);
            if fits && !self.plane_failed {
                match to_plane(screen, shape, at, new_shape || !self.on_plane) {
                    Ok(()) => on_plane = true,
                    Err(e) => {
                        log(&format!("olass-client: no hardware cursor ({e}): the pointer is drawn into the frames"));
                        self.plane_failed = true;
                    }
                }
            }
        }
        if self.on_plane && !on_plane {
            // Best effort: a plane that fails here has nothing on it anyway.
            let _ = screen.set_cursor(None);
        }
        self.on_plane = on_plane;
        self.software = visible && !on_plane;
        self.software || self.shown.is_some()
    }

    /// The part of the shape that is on a `w`x`h` screen: its rectangle and the first
    /// column and row of the shape inside it.
    fn visible_part(&self, w: u32, h: u32) -> Option<(Rect, usize, usize)> {
        let (shape, at) = (self.shape.as_ref()?, self.at?);
        let (left, top) = (i64::from(at.0 - shape.hot.0), i64::from(at.1 - shape.hot.1));
        let (x0, y0) = (left.max(0), top.max(0));
        let (x1, y1) = ((left + i64::from(shape.w)).min(i64::from(w)), (top + i64::from(shape.h)).min(i64::from(h)));
        if x0 >= x1 || y0 >= y1 {
            return None;
        }
        let rect = Rect { x: x0 as u32, y: y0 as u32, w: (x1 - x0) as u32, h: (y1 - y0) as u32 };
        Some((rect, (x0 - left) as usize, (y0 - top) as usize))
    }

    /// Before the flip: blends the software cursor into the back buffer, keeping the pixels
    /// under it, and adds to `damage` what the flip must copy to keep the buffers equal.
    pub fn paint(&mut self, screen: &mut dyn Screen, damage: &mut Vec<Rect>) {
        damage.extend(self.shown.take());
        let ((w, h), stride) = (screen.size(), screen.stride() as usize);
        let Some((rect, skip_x, skip_y)) = self.visible_part(w, h).filter(|_| self.software) else { return };
        let Some(shape) = &self.shape else { return };
        let back = screen.back();
        self.saved.clear();
        for row in 0..rect.h as usize {
            let at = (rect.y as usize + row) * stride + rect.x as usize;
            let from = (skip_y + row) * shape.w as usize + skip_x;
            let (Some(under), Some(over)) = (back.get_mut(at..at + rect.w as usize), shape.argb.get(from..from + rect.w as usize)) else {
                return; // a buffer smaller than the screen says: nothing is drawn
            };
            self.saved.extend_from_slice(under);
            for (u, o) in under.iter_mut().zip(over) {
                *u = blend(*o, *u);
            }
        }
        self.shown = Some(rect);
        damage.push(rect);
    }

    /// After the flip: the new back buffer got the cursor with the damage; clean it.
    pub fn unpaint(&mut self, screen: &mut dyn Screen) {
        let Some(rect) = self.shown else { return };
        let stride = screen.stride() as usize;
        let back = screen.back();
        for (row, saved) in self.saved.chunks_exact(rect.w as usize).enumerate() {
            let at = (rect.y as usize + row) * stride + rect.x as usize;
            if let Some(under) = back.get_mut(at..at + rect.w as usize) {
                under.copy_from_slice(saved);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::present::MemScreen;
    use std::io;

    const RED: u32 = 0x00ff_0000;

    /// A 2x2 opaque white shape, hot spot on its top left pixel.
    pub fn white_square() -> Shape {
        Shape::from_rgba(2, 2, 0, 0, &[0xff; 16]).expect("shape")
    }

    /// A screen with a hardware cursor of at most `cap` pixels a side; records the calls.
    pub struct PlaneScreen {
        pub mem: MemScreen,
        pub cap: u32,
        pub fail: bool,
        pub calls: Vec<String>,
    }

    impl PlaneScreen {
        pub fn new(w: u32, h: u32, cap: u32) -> PlaneScreen {
            PlaneScreen { mem: MemScreen::new(w, h), cap, fail: false, calls: Vec::new() }
        }
        fn call(&mut self, what: String) -> io::Result<()> {
            self.calls.push(what);
            if self.fail { Err(io::Error::other("no cursor plane")) } else { Ok(()) }
        }
    }

    impl Screen for PlaneScreen {
        fn size(&self) -> (u32, u32) { self.mem.size() }
        fn stride(&self) -> u32 { self.mem.stride() }
        fn back(&mut self) -> &mut [u32] { self.mem.back() }
        fn flip(&mut self, damage: &[Rect]) -> io::Result<()> { self.mem.flip(damage) }
        fn cursor_size(&self) -> Option<(u32, u32)> { Some((self.cap, self.cap)) }
        fn set_cursor(&mut self, shape: Option<&Shape>) -> io::Result<()> {
            self.call(shape.map_or("off".into(), |s| format!("set {}x{}", s.w, s.h)))
        }
        fn move_cursor(&mut self, x: i32, y: i32) -> io::Result<()> { self.call(format!("move {x},{y}")) }
    }

    /// What `draw_frames` does around a flip.
    fn present(cursor: &mut Cursor, screen: &mut dyn Screen) {
        let mut damage = Vec::new();
        cursor.paint(screen, &mut damage);
        screen.flip(&damage).unwrap();
        cursor.unpaint(screen);
    }

    #[test]
    fn straight_alpha_becomes_premultiplied_argb() {
        let shape = Shape::from_rgba(2, 1, 1, 0, &[255, 128, 0, 128, 10, 20, 30, 0]).expect("shape");
        assert_eq!(shape.argb, [0x8080_4000, 0]);
        assert_eq!((shape.w, shape.h, shape.hot), (2, 1, (1, 0)));
    }

    #[test]
    fn shapes_with_a_wrong_size_are_refused() {
        assert_eq!(Shape::from_rgba(0, 1, 0, 0, &[]), None);
        assert_eq!(Shape::from_rgba(2, 2, 0, 0, &[0; 15]), None);
        assert_eq!(Shape::from_rgba(385, 1, 0, 0, &[0; 385 * 4]), None);
    }

    #[test]
    fn blending_keeps_opaque_drops_transparent_and_mixes_the_rest() {
        assert_eq!(blend(0xff12_3456, RED), 0x0012_3456);
        assert_eq!(blend(0, RED), RED);
        assert_eq!(blend(0x8000_0080, 0x00ff_ffff), 0x007f_7fff);
    }

    #[test]
    fn nothing_is_drawn_until_a_shape_and_a_position_are_known() {
        let (mut cursor, mut screen) = (Cursor::default(), MemScreen::new(4, 4));
        assert!(!cursor.apply(&mut screen, CursorUpdate::Shape(white_square())));
        assert!(cursor.apply(&mut screen, CursorUpdate::Move { x: 1, y: 1 }));
    }

    #[test]
    fn the_software_cursor_is_on_the_front_buffer_only_and_follows_the_position() {
        let (mut cursor, mut screen) = (Cursor::default(), MemScreen::new(4, 3));
        screen.back().fill(RED);
        screen.flip(&[Rect { x: 0, y: 0, w: 4, h: 3 }]).unwrap();
        cursor.apply(&mut screen, CursorUpdate::Shape(white_square()));
        assert!(cursor.apply(&mut screen, CursorUpdate::Move { x: 1, y: 1 }));
        present(&mut cursor, &mut screen);
        let w = 0x00ff_ffff;
        assert_eq!(screen.front(), [RED, RED, RED, RED, RED, w, w, RED, RED, w, w, RED]);
        assert!(screen.back().iter().all(|p| *p == RED), "the back buffer stays clean");

        assert!(cursor.apply(&mut screen, CursorUpdate::Move { x: 3, y: 2 }));
        present(&mut cursor, &mut screen);
        let mut expected = [RED; 12];
        expected[11] = w; // only the top left pixel of the shape is on the screen
        assert_eq!(screen.front(), expected);
        assert!(screen.back().iter().all(|p| *p == RED));

        assert!(cursor.apply(&mut screen, CursorUpdate::Hide), "one more flip to take it away");
        present(&mut cursor, &mut screen);
        assert!(screen.front().iter().all(|p| *p == RED));
        assert!(!cursor.apply(&mut screen, CursorUpdate::Hide), "nothing left to repaint");
    }

    #[test]
    fn a_hot_spot_moves_the_shape_up_and_left_and_off_screen_parts_are_clipped() {
        let (mut cursor, mut screen) = (Cursor::default(), MemScreen::new(3, 3));
        let shape = Shape::from_rgba(2, 2, 1, 1, &[0xff; 16]).expect("shape");
        cursor.apply(&mut screen, CursorUpdate::Shape(shape));
        cursor.apply(&mut screen, CursorUpdate::Move { x: 0, y: 0 });
        present(&mut cursor, &mut screen);
        assert_eq!(screen.front(), [0x00ff_ffff, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn a_shape_that_fits_goes_to_the_hardware_plane_and_the_frames_stay_untouched() {
        let (mut cursor, mut screen) = (Cursor::default(), PlaneScreen::new(8, 8, 64));
        let shape = Shape::from_rgba(2, 2, 1, 1, &[0xff; 16]).expect("shape");
        assert!(!cursor.apply(&mut screen, CursorUpdate::Shape(shape)));
        assert!(!cursor.apply(&mut screen, CursorUpdate::Move { x: 5, y: 6 }));
        assert!(!cursor.apply(&mut screen, CursorUpdate::Move { x: 0, y: 0 }));
        assert!(!cursor.apply(&mut screen, CursorUpdate::Hide));
        assert!(!cursor.apply(&mut screen, CursorUpdate::Shape(white_square())));
        assert_eq!(screen.calls, ["set 2x2", "move 4,5", "move -1,-1", "off", "set 2x2", "move 0,0"]);
    }

    #[test]
    fn a_shape_larger_than_the_plane_is_drawn_in_software_and_the_plane_is_cleared() {
        let (mut cursor, mut screen) = (Cursor::default(), PlaneScreen::new(8, 8, 2));
        cursor.apply(&mut screen, CursorUpdate::Move { x: 1, y: 1 });
        assert!(!cursor.apply(&mut screen, CursorUpdate::Shape(white_square())));
        let large = Shape::from_rgba(3, 3, 0, 0, &[0xff; 36]).expect("shape");
        assert!(cursor.apply(&mut screen, CursorUpdate::Shape(large)));
        assert_eq!(screen.calls, ["set 2x2", "move 1,1", "off"]);
        present(&mut cursor, &mut screen);
        assert_eq!(screen.mem.front()[9], 0x00ff_ffff);
        // Back to a shape that fits: the plane again, and one flip to clean the frame.
        assert!(cursor.apply(&mut screen, CursorUpdate::Shape(white_square())));
        present(&mut cursor, &mut screen);
        assert_eq!(screen.mem.front()[9], 0);
    }

    #[test]
    fn a_plane_that_refuses_is_not_asked_again() {
        let (mut cursor, mut screen) = (Cursor::default(), PlaneScreen::new(8, 8, 64));
        screen.fail = true;
        cursor.apply(&mut screen, CursorUpdate::Shape(white_square()));
        assert!(cursor.apply(&mut screen, CursorUpdate::Move { x: 1, y: 1 }), "software instead");
        assert!(cursor.apply(&mut screen, CursorUpdate::Move { x: 2, y: 2 }));
        assert_eq!(screen.calls, ["set 2x2"], "one refused call, then never again");
    }
}
