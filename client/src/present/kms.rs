// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The real screen: DRM/KMS through libseat (seatd on the stick), two XRGB8888 dumb buffers
//! and page flips. Drawing goes to a shadow frame in RAM (see shadow.rs): the CPU never reads
//! the dumb buffers, which are slow to read on many GPUs. No runtime value is unwrapped: every DRM or seat failure is an error.

use super::cursor::Shape;
use super::shadow::Shadow;
use super::{rows, Rect, Screen};
use drm::buffer::DrmFourcc;
use drm::{Device as _, DriverCapability};
use drm::control::dumbbuffer::{DumbBuffer, DumbMapping};
use drm::control::{
    connector, crtc, framebuffer, Device as ControlDevice, Event, Mode, ModeTypeFlags,
    PageFlipFlags,
};
use libseat::{Seat, SeatEvent};
use rustix::event::{poll, PollFd, PollFlags, Timespec};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const DRI_DIR: &str = "/dev/dri";
/// How long to wait for seatd to hand us the seat.
const SEAT_ENABLE_TIMEOUT: Duration = Duration::from_secs(5);
const SEAT_DISPATCH_MS: i32 = 100;
/// A flip completes within one vblank; this only guards against a lost event.
const FLIP_TIMEOUT: Timespec = Timespec { tv_sec: 1, tv_nsec: 0 };
const BYTES_PER_PIXEL: u32 = 4;

#[derive(Debug)]
pub enum KmsError {
    /// No seat, or no /dev/dri/card* with a connected connector: the caller exits EXIT_NO_KMS.
    NoDevice(String),
    Other(String),
}

impl std::fmt::Display for KmsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KmsError::NoDevice(m) => write!(f, "no usable DRM device: {m}"),
            KmsError::Other(m) => write!(f, "DRM/KMS error: {m}"),
        }
    }
}

fn other(what: &str, e: impl std::fmt::Display) -> KmsError {
    KmsError::Other(format!("{what}: {e}"))
}

/// A DRM device fd handed over by libseat.
struct Card(OwnedFd);
impl AsFd for Card {
    fn as_fd(&self) -> BorrowedFd<'_> { self.0.as_fd() }
}
impl drm::Device for Card {}
impl ControlDevice for Card {}

/// What open() picked on a card: connector, CRTC and mode.
struct Output { conn: connector::Handle, crtc: crtc::Handle, mode: Mode }

/// Cursor side when the driver does not say (DRM_CAP_CURSOR_WIDTH/HEIGHT): the size every
/// driver takes.
const DEFAULT_CURSOR_SIDE: u32 = 64;

/// The buffer of the hardware cursor: ARGB8888, as large as the driver allows.
struct CursorBuffer { map: DumbMapping<'static>, buf: DumbBuffer }

pub struct KmsScreen {
    // Field order matters for the implicit drops after Drop::drop: mappings, card, seat.
    cursor: Option<CursorBuffer>,
    cursor_size: (u32, u32),
    maps: [DumbMapping<'static>; 2],
    bufs: [DumbBuffer; 2],
    fbs: [framebuffer::Handle; 2],
    front: usize,
    /// What back() hands out; one more frame of RAM (4 MiB at 1280x800).
    shadow: Shadow,
    w: u32,
    h: u32,
    /// Pixels per row: the dumb buffer pitch / 4, padded by most real drivers.
    stride: u32,
    out: Output,
    saved: Option<crtc::Info>,
    card: Card,
    device: Option<libseat::Device>,
    active: Arc<AtomicBool>,
    seat: Seat,
}

impl KmsScreen {
    pub fn open() -> Result<KmsScreen, KmsError> {
        let active = Arc::new(AtomicBool::new(false));
        let mut seat = open_seat(&active)?;
        let (device, card, out) = pick_card(&mut seat)?;
        // From here on a failure must still give the device back to the seat.
        match Self::setup(&card, &out) {
            Ok((bufs, maps, fbs, stride, saved)) => {
                let (w, h) = (u32::from(out.mode.size().0), u32::from(out.mode.size().1));
                let side = |cap| {
                    card.get_driver_capability(cap).ok().and_then(|v| u32::try_from(v).ok()).filter(|v| *v > 0).unwrap_or(DEFAULT_CURSOR_SIDE)
                };
                let cursor_size = (side(DriverCapability::CursorWidth), side(DriverCapability::CursorHeight));
                Ok(KmsScreen {
                    cursor: None, cursor_size, maps, bufs, fbs, front: 0, shadow: Shadow::new(w, h, stride),
                    w, h, stride, out, saved, card,
                    device: Some(device), active, seat,
                })
            }
            Err(e) => {
                let _ = seat.close_device(device);
                Err(e)
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn setup(card: &Card, out: &Output)
        -> Result<([DumbBuffer; 2], [DumbMapping<'static>; 2], [framebuffer::Handle; 2], u32,
                   Option<crtc::Info>), KmsError> {
        let (w, h) = (u32::from(out.mode.size().0), u32::from(out.mode.size().1));
        let a = new_buffer(card, w, h)?;
        let b = new_buffer(card, w, h)?;
        if a.3 != b.3 {
            return Err(KmsError::Other(format!("buffer strides differ: {} and {}", a.3, b.3)));
        }
        let saved = card.get_crtc(out.crtc).ok();
        card.set_crtc(out.crtc, Some(a.1), (0, 0), &[out.conn], Some(out.mode))
            .map_err(|e| other("set_crtc", e))?;
        Ok(([a.0, b.0], [a.2, b.2], [a.1, b.1], a.3, saved))
    }

    /// Show the back buffer and wait until the flip has happened.
    fn page_flip(&mut self) -> io::Result<()> {
        self.seat.dispatch(0).map_err(io::Error::from)?;
        if !self.active.load(Ordering::SeqCst) {
            return Err(io::Error::other("seat disabled (VT switched away)"));
        }
        let back = 1 - self.front;
        self.card.page_flip(self.out.crtc, self.fbs[back], PageFlipFlags::EVENT, None)?;
        loop {
            let mut fds = [PollFd::new(&self.card, PollFlags::IN)];
            match poll(&mut fds, Some(&FLIP_TIMEOUT)) {
                Ok(0) => return Err(io::Error::new(io::ErrorKind::TimedOut, "page flip event lost")),
                Ok(_) => {}
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
            }
            match self.card.receive_events() {
                Ok(mut ev) => if ev.any(|e| matches!(e, Event::PageFlip(_))) { break },
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                Err(e) => return Err(e),
            }
        }
        self.front = back;
        Ok(())
    }
}

/// Open the seat and dispatch until seatd enables it.
fn open_seat(active: &Arc<AtomicBool>) -> Result<Seat, KmsError> {
    let flag = Arc::clone(active);
    let mut seat = Seat::open(move |seat, ev| match ev {
        SeatEvent::Enable => flag.store(true, Ordering::SeqCst),
        SeatEvent::Disable => {
            flag.store(false, Ordering::SeqCst);
            let _ = seat.disable();
        }
    })
    .map_err(|e| KmsError::NoDevice(format!("cannot open a seat: {e}")))?;
    let deadline = Instant::now() + SEAT_ENABLE_TIMEOUT;
    while !active.load(Ordering::SeqCst) {
        if Instant::now() >= deadline {
            return Err(KmsError::NoDevice("the seat was never enabled".into()));
        }
        seat.dispatch(SEAT_DISPATCH_MS)
            .map_err(|e| KmsError::NoDevice(format!("seat dispatch: {e}")))?;
    }
    Ok(seat)
}

/// The first /dev/dri/card* (by name) with a connected connector that has a mode and a CRTC.
fn pick_card(seat: &mut Seat) -> Result<(libseat::Device, Card, Output), KmsError> {
    let entries = std::fs::read_dir(DRI_DIR)
        .map_err(|e| KmsError::NoDevice(format!("{DRI_DIR}: {e}")))?;
    let mut paths: Vec<String> = entries
        .filter_map(|e| e.ok()?.path().to_str().map(String::from)) // libseat needs UTF-8
        .filter(|p| p.rsplit('/').next().is_some_and(|n| n.starts_with("card")))
        .collect();
    paths.sort();
    for path in paths {
        let Ok(device) = seat.open_device(&path) else { continue };
        // SAFETY: libseat hands us this fd and never closes it; Card becomes its only owner.
        let card = Card(unsafe { OwnedFd::from_raw_fd(device.as_fd().as_raw_fd()) });
        match find_output(&card) {
            Some(out) => return Ok((device, card, out)),
            None => { let _ = seat.close_device(device); }
        }
    }
    Err(KmsError::NoDevice(format!("no {DRI_DIR}/card* with a connected display")))
}

fn find_output(card: &Card) -> Option<Output> {
    let res = card.resource_handles().ok()?;
    res.connectors().iter().find_map(|&conn| {
        let info = card.get_connector(conn, true).ok()?;
        if info.state() != connector::State::Connected { return None; }
        let modes = info.modes();
        let mode = modes.iter().find(|m| m.mode_type().contains(ModeTypeFlags::PREFERRED))
            .or(modes.first()).copied()?;
        let encoders: Vec<_> = info.current_encoder().into_iter()
            .chain(info.encoders().iter().copied())
            .filter_map(|e| card.get_encoder(e).ok())
            .collect();
        // Prefer the CRTC already driving this connector, else the first one it can use.
        let crtc = encoders.iter().find_map(|e| e.crtc())
            .or_else(|| encoders.iter()
                .find_map(|e| res.filter_crtcs(e.possible_crtcs()).first().copied()))?;
        Some(Output { conn, crtc, mode })
    })
}

/// One dumb buffer, its framebuffer, its mapping (checked to hold stride*h u32 pixels) and
/// its stride in pixels.
fn new_buffer(card: &Card, w: u32, h: u32)
    -> Result<(DumbBuffer, framebuffer::Handle, DumbMapping<'static>, u32), KmsError> {
    let db = card.create_dumb_buffer((w, h), DrmFourcc::Xrgb8888, 32)
        .map_err(|e| other("create_dumb_buffer", e))?;
    let fb = card.add_framebuffer(&db, 24, 32).map_err(|e| other("add_framebuffer", e))?;
    // The mapping borrows its DumbBuffer for its whole life: leak one small copy per buffer
    // (two per open()) so the mapping can live in KmsScreen. `db` (Copy) is kept for destroy.
    let leaked: &'static mut DumbBuffer = Box::leak(Box::new(db));
    let map = card.map_dumb_buffer(leaked).map_err(|e| other("map_dumb_buffer", e))?;
    let pitch = drm::buffer::Buffer::pitch(&db);
    // Real drivers pad rows (i915: 64 bytes, amdgpu/radeon: 64 px, nouveau: 256 bytes), so
    // the pitch is usually > w*4: the stride is carried through to every drawing function.
    // Only a pitch that is not whole pixels, or shorter than a row, is refused.
    if pitch % BYTES_PER_PIXEL != 0 || pitch / BYTES_PER_PIXEL < w {
        return Err(KmsError::Other(format!("dumb buffer pitch {pitch} unusable for width {w}")));
    }
    let stride = pitch / BYTES_PER_PIXEL;
    let need = stride as usize * h as usize;
    match bytemuck::try_cast_slice::<u8, u32>(&map) {
        Ok(px) if px.len() >= need => Ok((db, fb, map, stride)),
        Ok(px) => Err(KmsError::Other(format!("mapping holds {} pixels, need {need}", px.len()))),
        Err(e) => Err(other("mapping is not u32-aligned", e)),
    }
}

/// The cursor buffer of `w`x`h` pixels, not shown yet.
fn new_cursor_buffer(card: &Card, (w, h): (u32, u32)) -> io::Result<CursorBuffer> {
    let buf = card.create_dumb_buffer((w, h), DrmFourcc::Argb8888, 32)?;
    // As in new_buffer: the mapping borrows a leaked copy, `buf` (Copy) is kept for destroy.
    let leaked: &'static mut DumbBuffer = Box::leak(Box::new(buf));
    match card.map_dumb_buffer(leaked) {
        Ok(map) => Ok(CursorBuffer { map, buf }),
        Err(e) => {
            let _ = card.destroy_dumb_buffer(buf);
            Err(e)
        }
    }
}

/// Writes `shape` into the top left of a cursor buffer of `stride` pixels per row; the rest
/// is transparent. False when the shape is empty or the buffer is too small for it.
fn fill_cursor(pixels: &mut [u32], stride: usize, shape: &Shape) -> bool {
    let (w, h) = (shape.w as usize, shape.h as usize);
    if w == 0 || h == 0 || w > stride || shape.argb.len() != w * h || rows(pixels.len(), stride) < h {
        return false;
    }
    pixels.fill(0);
    for (row, line) in shape.argb.chunks_exact(w).enumerate() {
        pixels[row * stride..row * stride + w].copy_from_slice(line);
    }
    true
}

/// The mapping as exactly stride*h pixels; empty if it does not fit (checked in open()).
fn pixels<'a>(map: &'a mut DumbMapping<'static>, n: usize) -> &'a mut [u32] {
    bytemuck::try_cast_slice_mut(map).ok().and_then(|p| p.get_mut(..n)).unwrap_or_default()
}

impl Screen for KmsScreen {
    fn size(&self) -> (u32, u32) { (self.w, self.h) }
    fn stride(&self) -> u32 { self.stride }

    /// The shadow frame: after a flip it holds what is shown, as the trait asks of back().
    fn back(&mut self) -> &mut [u32] { self.shadow.pixels() }

    /// Writes into the hidden dumb buffer what it lacks of the shadow (this frame's and the
    /// previous frame's damage, everything the first time), then shows it.
    fn flip(&mut self, damage: &[Rect]) -> io::Result<()> {
        let n = self.stride as usize * self.h as usize;
        let back = 1 - self.front;
        self.shadow.write_to(back, pixels(&mut self.maps[back], n), damage);
        self.page_flip()
    }

    fn cursor_size(&self) -> Option<(u32, u32)> { Some(self.cursor_size) }

    // The legacy cursor ioctls: every driver has them (atomic drivers map them to their
    // cursor plane), and one that has no cursor answers with an error, which the caller
    // turns into the software cursor. The drm crate marks them deprecated for that reason.
    #[allow(deprecated)]
    fn set_cursor(&mut self, shape: Option<&Shape>) -> io::Result<()> {
        let Some(shape) = shape else {
            return self.card.set_cursor::<DumbBuffer>(self.out.crtc, None);
        };
        if self.cursor.is_none() {
            self.cursor = Some(new_cursor_buffer(&self.card, self.cursor_size)?);
        }
        let Some(cursor) = self.cursor.as_mut() else { return Err(io::ErrorKind::Unsupported.into()) };
        let stride = (drm::buffer::Buffer::pitch(&cursor.buf) / BYTES_PER_PIXEL) as usize;
        let pixels: &mut [u32] = bytemuck::try_cast_slice_mut(&mut cursor.map).map_err(|e| io::Error::other(e.to_string()))?;
        if !fill_cursor(pixels, stride, shape) {
            return Err(io::Error::other("cursor buffer smaller than the shape"));
        }
        self.card.set_cursor(self.out.crtc, Some(&cursor.buf))
    }

    #[allow(deprecated)]
    fn move_cursor(&mut self, x: i32, y: i32) -> io::Result<()> {
        self.card.move_cursor(self.out.crtc, (x, y))
    }
}

impl Drop for KmsScreen {
    fn drop(&mut self) {
        // Best effort: give the console its old picture back, free buffers, release the card.
        if let Some(s) = &self.saved {
            let _ = self.card.set_crtc(self.out.crtc, s.framebuffer(), s.position(),
                                       &[self.out.conn], s.mode());
        }
        if let Some(cursor) = self.cursor.take() {
            #[allow(deprecated)]
            let _ = self.card.set_cursor::<DumbBuffer>(self.out.crtc, None);
            drop(cursor.map);
            let _ = self.card.destroy_dumb_buffer(cursor.buf);
        }
        for (&fb, &db) in self.fbs.iter().zip(&self.bufs) {
            let _ = self.card.destroy_framebuffer(fb);
            let _ = self.card.destroy_dumb_buffer(db);
        }
        if let Some(device) = self.device.take() {
            let _ = self.seat.close_device(device);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shape_goes_to_the_top_left_of_a_padded_cursor_buffer_and_the_rest_is_transparent() {
        let shape = Shape { w: 2, h: 2, hot: (0, 0), argb: vec![1, 2, 3, 4] };
        let mut pixels = [9u32; 12]; // 4 pixels per row, 3 rows
        assert!(fill_cursor(&mut pixels, 4, &shape));
        assert_eq!(pixels, [1, 2, 0, 0, 3, 4, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn a_shape_larger_than_the_cursor_buffer_is_refused() {
        let shape = Shape { w: 3, h: 1, hot: (0, 0), argb: vec![1, 2, 3] };
        assert!(!fill_cursor(&mut [0u32; 4], 2, &shape), "wider than a row");
        let tall = Shape { w: 1, h: 3, hot: (0, 0), argb: vec![1, 2, 3] };
        assert!(!fill_cursor(&mut [0u32; 4], 2, &tall), "more rows than the buffer");
    }

    #[test]
    fn an_empty_shape_is_refused_without_panicking() {
        let flat = Shape { w: 0, h: 2, hot: (0, 0), argb: Vec::new() };
        assert!(!fill_cursor(&mut [0u32; 4], 2, &flat), "no columns");
        let thin = Shape { w: 2, h: 0, hot: (0, 0), argb: Vec::new() };
        assert!(!fill_cursor(&mut [0u32; 4], 2, &thin), "no rows");
    }
}
