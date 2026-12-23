// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The webcam (spec §3 `cam`, §4.4): the first V4L2 capture device that gives YUYV, the modes
//! it can offer, its frames and their H.264 encoding. Nothing here knows about RDP.
//!
//! Everything a device reports is untrusted (a USB device writes its own name): names are
//! checked before use and sizes are checked before any buffer is read or allocated.

pub mod encode;
#[cfg(any(test, feature = "plain-listener"))]
pub mod fake;
pub mod v4l2;

use std::cmp::Reverse;
use std::io;
use std::path::PathBuf;
use std::time::Duration;
use v4l2::Capture;

/// Largest picture offered to the host: VGA is what a 2007-2012 webcam gives, and what a
/// Core 2 Duo can encode at the frame rate (M3 D3).
pub const MAX_WIDTH: u32 = 640;
pub const MAX_HEIGHT: u32 = 480;
/// Highest frame rate offered, in frames per second.
pub const MAX_FPS: u32 = 30;
/// Smallest side accepted from a device: below this a picture is a driver bug, not a webcam.
const MIN_SIDE: u32 = 16;
/// Most modes offered: a VGA webcam lists about ten sizes.
const MAX_MODES: usize = 16;
/// Device nodes looked at, /dev/video0 to /dev/video63.
const MAX_NODES: u32 = 64;
/// Shown to the host when the device's own name is unusable.
const FALLBACK_NAME: &str = "Webcam";
/// The RDPECAM channel name when the bus name is unusable (one camera per session, D4).
const FALLBACK_CHANNEL: &str = "olass-webcam";

/// Longest wait for a frame before the camera counts as gone (a dark room slows a webcam to
/// a few frames per second, not to none).
const FRAME_TIMEOUT: Duration = Duration::from_secs(2);

/// One way the camera captures: YUYV at this size, one frame every `interval.0 / interval.1`
/// seconds (V4L2's own fraction).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub interval: (u32, u32),
}

impl Mode {
    /// Whole frames per second.
    pub fn fps(&self) -> u32 {
        (self.interval.1 + self.interval.0 / 2) / self.interval.0
    }
}

/// A discrete YUYV size of a device and its discrete frame intervals, as the device lists them.
pub type SizeIntervals = ((u32, u32), Vec<(u32, u32)>);

/// A camera this client can offer.
#[derive(Debug, PartialEq, Eq)]
pub struct Camera {
    pub path: PathBuf,
    /// What the host shows, from the device's card name.
    pub name: String,
    /// The RDPECAM channel name, from the device's bus name (as FreeRDP does).
    pub channel: String,
    /// Largest first; never empty.
    pub modes: Vec<Mode>,
}

/// Where frames come from: the V4L2 device, or synthetic frames in the tests.
pub trait Source: Send {
    /// The next YUYV frame; `Ok(None)` for one that was dropped.
    fn next_frame(&mut self) -> io::Result<Option<&[u8]>>;
    /// Bytes from one row to the next.
    fn stride(&self) -> usize;
}

impl Source for Capture {
    fn next_frame(&mut self) -> io::Result<Option<&[u8]>> {
        Capture::next_frame(self, FRAME_TIMEOUT)
    }

    fn stride(&self) -> usize {
        Capture::stride(self)
    }
}

/// Opens the device for one stream.
pub type Opener = Box<dyn FnMut(Mode) -> io::Result<Box<dyn Source>> + Send>;

/// Opens the V4L2 device at `path`.
pub fn opener_of(path: PathBuf) -> Opener {
    Box::new(move |mode| Ok(Box::new(Capture::start(&path, mode)?) as Box<dyn Source>))
}

/// The first V4L2 capture device with YUYV modes this client offers, if any (D4: looked for
/// when a session starts, no hotplug). Devices that fail to answer are skipped.
pub fn discover() -> Option<Camera> {
    (0..MAX_NODES).find_map(|n| probe(PathBuf::from(format!("/dev/video{n}"))))
}

fn probe(path: PathBuf) -> Option<Camera> {
    let node = v4l2::Node::open(&path).ok()?;
    let caps = node.caps().ok()?;
    if !caps.capture || !node.has_yuyv() {
        return None;
    }
    let modes = pick_modes(&node.yuyv_sizes());
    if modes.is_empty() {
        return None;
    }
    Some(Camera { path, name: display_name(&caps.card), channel: channel_name(&caps.bus), modes })
}

/// The bytes of a fixed-size V4L2 string up to its first NUL.
fn c_string(bytes: &[u8]) -> &[u8] {
    bytes.split(|&b| b == 0).next().unwrap_or_default()
}

/// The card name if it is printable ASCII, otherwise a fixed name: no control, bidi or
/// zero-width characters reach the host's camera list. The kernel cuts it at 31 bytes.
fn display_name(card: &[u8]) -> String {
    match std::str::from_utf8(c_string(card)) {
        Ok(name) if !name.trim().is_empty() && name.bytes().all(|b| b == b' ' || b.is_ascii_graphic()) => name.to_owned(),
        _ => FALLBACK_NAME.to_owned(),
    }
}

/// The bus name if it is printable ASCII without spaces, otherwise a fixed name.
fn channel_name(bus: &[u8]) -> String {
    let bus = c_string(bus);
    match std::str::from_utf8(bus) {
        Ok(name) if !name.is_empty() && bus.iter().all(u8::is_ascii_graphic) => name.to_owned(),
        _ => FALLBACK_CHANNEL.to_owned(),
    }
}

/// Frames per second of an interval, compared without division: a/b against c/d.
fn faster(a: (u32, u32), b: (u32, u32)) -> bool {
    u64::from(a.1) * u64::from(b.0) > u64::from(b.1) * u64::from(a.0)
}

/// The fastest interval of a size that is valid and not above [`MAX_FPS`] once rounded to
/// whole frames per second (UVC gives 30 fps as 333333/10000000 seconds, 30.0003 fps).
fn best_interval(intervals: &[(u32, u32)]) -> Option<(u32, u32)> {
    let allowed = |&&(num, den): &&(u32, u32)| {
        num != 0 && den != 0 && 2 * u64::from(den) < (2 * u64::from(MAX_FPS) + 1) * u64::from(num)
    };
    intervals.iter().filter(allowed).copied().reduce(|best, i| if faster(i, best) { i } else { best })
}

fn fits(width: u32, height: u32) -> bool {
    (MIN_SIDE..=MAX_WIDTH).contains(&width)
        && (MIN_SIDE..=MAX_HEIGHT).contains(&height)
        && width.is_multiple_of(2)
        && height.is_multiple_of(2)
}

/// The modes to offer from the discrete YUYV sizes of a device and their intervals: sizes up
/// to [`MAX_WIDTH`]x[`MAX_HEIGHT`] with even sides (4:2:0), each at its fastest interval up to
/// [`MAX_FPS`]; largest first, at most [`MAX_MODES`].
pub fn pick_modes(sizes: &[SizeIntervals]) -> Vec<Mode> {
    let mut modes: Vec<Mode> = sizes
        .iter()
        .filter(|(size, _)| fits(size.0, size.1))
        .filter_map(|((width, height), intervals)| Some(Mode { width: *width, height: *height, interval: best_interval(intervals)? }))
        .collect();
    modes.sort_by_key(|m| Reverse(u64::from(m.width) * u64::from(m.height)));
    modes.dedup_by_key(|m| (m.width, m.height));
    modes.truncate(MAX_MODES);
    modes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name32(s: &[u8]) -> [u8; 32] {
        let mut out = [0; 32];
        out[..s.len()].copy_from_slice(s);
        out
    }

    #[test]
    fn names_are_read_up_to_the_first_nul() {
        assert_eq!(display_name(&name32(b"HP Webcam")), "HP Webcam");
        assert_eq!(channel_name(&name32(b"usb-0000:00:1d.7-4")), "usb-0000:00:1d.7-4");
        let mut card = name32(b"Cam");
        card[10] = b'x'; // garbage after the NUL is ignored
        assert_eq!(display_name(&card), "Cam");
    }

    #[test]
    fn a_name_that_is_not_printable_ascii_is_replaced() {
        let mut cut = name32(b"Kamera ");
        cut[7] = 0xc3; // first byte of a two-byte character, cut by the kernel
        assert_eq!(display_name(&cut), FALLBACK_NAME);
        assert_eq!(display_name(&name32(b"Cam\x1b[2J")), FALLBACK_NAME);
        assert_eq!(display_name(&name32(b"   ")), FALLBACK_NAME);
        assert_eq!(display_name(&[0; 32]), FALLBACK_NAME);
        assert_eq!(display_name(&name32("Caméra".as_bytes())), FALLBACK_NAME);
        assert_eq!(display_name(&name32("Cam\u{202e}".as_bytes())), FALLBACK_NAME); // bidi override
    }

    #[test]
    fn a_bus_name_with_spaces_or_non_ascii_is_replaced() {
        assert_eq!(channel_name(&name32(b"usb 1")), FALLBACK_CHANNEL);
        assert_eq!(channel_name(&name32("usb-é".as_bytes())), FALLBACK_CHANNEL);
        assert_eq!(channel_name(&[0; 32]), FALLBACK_CHANNEL);
        assert_eq!(channel_name(&[b'a'; 32]), "a".repeat(32), "no NUL: the whole field");
    }

    const FPS30: (u32, u32) = (1, 30);
    const FPS15: (u32, u32) = (1, 15);

    #[test]
    fn modes_are_capped_at_vga_and_30_fps_largest_first() {
        let sizes = vec![
            ((320, 240), vec![FPS30, FPS15]),
            ((1280, 720), vec![(1, 10)]),
            ((640, 480), vec![(1, 60), FPS30, FPS15]),
            ((160, 120), vec![FPS15, FPS30]),
        ];
        let modes = pick_modes(&sizes);
        let got: Vec<_> = modes.iter().map(|m| (m.width, m.height, m.interval)).collect();
        assert_eq!(got, [(640, 480, FPS30), (320, 240, FPS30), (160, 120, FPS30)]);
    }

    #[test]
    fn sizes_without_a_usable_interval_or_with_odd_or_tiny_sides_are_dropped() {
        let sizes = vec![
            ((640, 480), vec![(1, 60), (1, 31)]),
            ((320, 240), vec![(0, 30), (1, 0)]),
            ((321, 240), vec![FPS30]),
            ((8, 8), vec![FPS30]),
            ((0, 0), vec![FPS30]),
            ((176, 144), vec![(333_333, 10_000_000)]),
        ];
        assert_eq!(pick_modes(&sizes), [Mode { width: 176, height: 144, interval: (333_333, 10_000_000) }]);
    }

    #[test]
    fn duplicate_sizes_are_offered_once_and_the_list_is_bounded() {
        let mut sizes = vec![((640, 480), vec![FPS30]), ((640, 480), vec![FPS15])];
        sizes.extend((0..40).map(|i| ((16 + 2 * i, 16), vec![FPS30])));
        let modes = pick_modes(&sizes);
        assert_eq!(modes.len(), MAX_MODES);
        assert_eq!(modes[0], Mode { width: 640, height: 480, interval: FPS30 });
        assert_eq!(modes.iter().filter(|m| m.width == 640).count(), 1);
    }

    /// On a machine with a webcam, in the container: `OLASS_CAM=1 olass_cargo test -- --ignored cam::`.
    #[test]
    #[ignore = "needs a webcam (/dev/video*)"]
    fn discovers_the_webcam_of_this_machine() {
        let camera = discover().expect("a V4L2 capture device with YUYV");
        eprintln!("{camera:?}");
        assert!(camera.modes.iter().all(|m| m.width <= MAX_WIDTH && m.height <= MAX_HEIGHT));
    }
}
