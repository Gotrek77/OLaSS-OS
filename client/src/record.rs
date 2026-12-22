// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! Record the raw EGFX payloads of a session and replay them offline.
//!
//! File: the header `OLASSREC1\n`, then records of a little-endian `u32` length and that many
//! bytes. A recording shows the user's desktop: it is created readable by the owner only, and it
//! never belongs in the repository.

use crate::present::{MemScreen, Screen, blit_rgba};
use crate::session::Avc;
use crate::session::egfx::{Completed, Pipeline, Tap, copy_rect, full_rect};
use ironrdp::dvc::DvcProcessor as _;
use ironrdp::graphics::image_processing::PixelFormat;
use ironrdp::session::image::DecodedImage;
use std::fs::{File, Permissions};
use std::io::{self, BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, Instant};

const HEADER: &[u8] = b"OLASSREC1\n";
/// Largest record read back: a recording from outside is untrusted, and the length picks the
/// allocation. A DVC message is capped far below this by IronRDP.
const MAX_RECORD_LEN: usize = 64 * 1024 * 1024;
/// File mode of a new recording: the owner only.
const RECORD_MODE: u32 = 0o600;
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

pub struct Recorder(File);

impl Recorder {
    /// A symlink at `path` is refused (O_NOFOLLOW), and an existing file is made owner-only
    /// before anything is written to it.
    pub fn create(path: &Path) -> io::Result<Recorder> {
        let mut f = File::options()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(RECORD_MODE)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        f.set_permissions(Permissions::from_mode(RECORD_MODE))?;
        f.write_all(HEADER)?;
        Ok(Recorder(f))
    }

    /// Append one payload; one `write` call, so a killed client leaves whole records.
    pub fn write(&mut self, payload: &[u8]) -> io::Result<()> {
        let len = u32::try_from(payload.len()).map_err(|_| invalid("payload too large"))?;
        let mut record = Vec::with_capacity(4 + payload.len());
        record.extend_from_slice(&len.to_le_bytes());
        record.extend_from_slice(payload);
        self.0.write_all(&record)
    }
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, msg.to_owned())
}

pub fn read_all(path: &Path) -> io::Result<Vec<Vec<u8>>> {
    let mut r = BufReader::new(File::open(path)?);
    let mut header = [0u8; HEADER.len()];
    r.read_exact(&mut header).map_err(|_| invalid("not an OLaSS recording"))?;
    if header != HEADER {
        return Err(invalid("not an OLaSS recording"));
    }
    let mut records = Vec::new();
    loop {
        let mut len = [0u8; 4];
        match r.read(&mut len[..1])? {
            0 => return Ok(records),
            _ => r.read_exact(&mut len[1..]).map_err(|_| invalid("truncated record length"))?,
        }
        let len = u32::from_le_bytes(len) as usize;
        if len > MAX_RECORD_LEN {
            return Err(invalid("record too large"));
        }
        // `take` grows the buffer with the bytes that exist, not with the claimed length.
        let mut body = Vec::new();
        (&mut r).take(len as u64).read_to_end(&mut body)?;
        if body.len() != len {
            return Err(invalid("truncated record"));
        }
        records.push(body);
    }
}

/// FNV-1a over the pixels as little-endian bytes.
pub fn fnv1a(pixels: &[u32]) -> u64 {
    pixels.iter().flat_map(|p| p.to_le_bytes()).fold(FNV_OFFSET, |h, b| (h ^ u64::from(b)).wrapping_mul(FNV_PRIME))
}

/// Feed `payloads` through the session's own wrapper and compositor and show each finished frame
/// on `screen`, answering `done` at once. Returns the frames shown and the time spent. Stops at
/// the first payload the pipeline refuses (as the live session would end there).
pub fn replay(payloads: &[Vec<u8>], screen: &mut MemScreen) -> (u32, Duration) {
    let started = Instant::now();
    let (w, h) = screen.size();
    let stride = screen.stride();
    let completed = Completed::default();
    // With AVC: a recording made with H.264 replays if libopenh264 is installed.
    let pipeline = Pipeline::new(completed.clone(), Avc::Software);
    let mut tap = Tap::new(pipeline.clone(), None);
    // A live session starts the channel (the capabilities go out) before any payload arrives.
    if let Err(e) = tap.start(0) {
        eprintln!("olass-client: replay: start: {e}");
        return (0, started.elapsed());
    }
    let side = |n: u32| u16::try_from(n).unwrap_or(u16::MAX);
    let mut image = DecodedImage::new(PixelFormat::RgbA32, side(w), side(h));
    let (mut frames, mut damage) = (0, Vec::new());
    for (i, payload) in payloads.iter().enumerate() {
        if let Err(e) = tap.process(0, payload) {
            eprintln!("olass-client: replay: payload {i}: {e}");
            break;
        }
        // A reset counts as a change to the whole image.
        let rects = match pipeline.composite(&mut image) {
            Ok(c) if c.reset => vec![full_rect(&image)],
            Ok(c) => c.regions,
            Err(e) => {
                eprintln!("olass-client: replay: payload {i}: {e}");
                break;
            }
        };
        for r in rects {
            let Some(data) = copy_rect(image.data(), image.stride(), r) else { continue };
            blit_rgba(screen.back(), w, stride, &data, r);
            damage.push(r);
        }
        if completed.take().is_some() {
            if screen.flip(&damage).is_err() {
                break;
            }
            damage.clear();
            frames += 1;
        }
    }
    (frames, started.elapsed())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::present::MemScreen;
    use crate::session::egfx::{Completed, Pipeline, Tap};
    use ironrdp::core::encode_vec;
    use ironrdp::graphics::zgfx::wrap_uncompressed;
    use ironrdp::pdu::geometry::ExclusiveRectangle;
    use ironrdp_egfx::pdu::{
        CapabilitiesConfirmPdu, Color, CreateSurfacePdu, EndFramePdu, GfxPdu, MapSurfaceToOutputPdu, PixelFormat,
        ResetGraphicsPdu, SolidFillPdu, StartFramePdu, Timestamp,
    };
    use ironrdp_egfx::pdu::{CapabilitiesV8Flags, CapabilitySet};
    use std::path::PathBuf;

    /// A temp file named after the test, removed on drop.
    struct Tmp(PathBuf);
    impl Tmp {
        fn new(test: &str) -> Tmp {
            Tmp(std::env::temp_dir().join(format!("olass-{test}-{}", std::process::id())))
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn with_header(records: &[u8]) -> Vec<u8> {
        [&b"OLASSREC1\n"[..], records].concat()
    }

    #[test]
    fn roundtrip() {
        let p = Tmp::new("roundtrip");
        let mut r = Recorder::create(&p.0).unwrap();
        r.write(b"abc").unwrap();
        r.write(b"").unwrap();
        drop(r);
        assert_eq!(read_all(&p.0).unwrap(), vec![b"abc".to_vec(), vec![]]);
    }

    #[test]
    fn refuses_a_symlink_and_leaves_its_target_alone() {
        let (target, link) = (Tmp::new("symlink-target"), Tmp::new("symlink"));
        std::fs::write(&target.0, b"keep").unwrap();
        std::os::unix::fs::symlink(&target.0, &link.0).unwrap();
        assert!(Recorder::create(&link.0).is_err());
        assert_eq!(std::fs::read(&target.0).unwrap(), b"keep");
    }

    #[test]
    fn an_existing_file_becomes_owner_only() {
        let p = Tmp::new("existing-mode");
        std::fs::write(&p.0, b"old").unwrap();
        std::fs::set_permissions(&p.0, Permissions::from_mode(0o644)).unwrap();
        drop(Recorder::create(&p.0).unwrap());
        assert_eq!(std::fs::metadata(&p.0).unwrap().permissions().mode() & 0o777, RECORD_MODE);
        assert_eq!(read_all(&p.0).unwrap(), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn header_only_file_has_no_records() {
        let p = Tmp::new("header-only");
        drop(Recorder::create(&p.0).unwrap());
        assert_eq!(read_all(&p.0).unwrap(), Vec::<Vec<u8>>::new());
    }

    #[test]
    fn rejects_foreign_file() {
        let p = Tmp::new("foreign");
        std::fs::write(&p.0, b"nope").unwrap();
        assert!(read_all(&p.0).is_err());
        std::fs::write(&p.0, b"").unwrap();
        assert!(read_all(&p.0).is_err());
    }

    #[test]
    fn rejects_truncated_length() {
        let p = Tmp::new("trunc-len");
        std::fs::write(&p.0, with_header(&[1, 0])).unwrap();
        assert!(read_all(&p.0).is_err());
    }

    #[test]
    fn rejects_truncated_body() {
        let p = Tmp::new("trunc-body");
        std::fs::write(&p.0, with_header(&[5, 0, 0, 0, b'a', b'b'])).unwrap();
        assert!(read_all(&p.0).is_err());
    }

    #[test]
    fn rejects_oversized_record_before_allocating() {
        let p = Tmp::new("oversized");
        std::fs::write(&p.0, with_header(&u32::MAX.to_le_bytes())).unwrap();
        let e = read_all(&p.0).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidData);
        let too_big = (MAX_RECORD_LEN as u32 + 1).to_le_bytes();
        std::fs::write(&p.0, with_header(&too_big)).unwrap();
        assert_eq!(read_all(&p.0).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    }

    #[test]
    fn fnv1a_known_values() {
        assert_eq!(fnv1a(&[]), 0xcbf29ce484222325);
        assert_eq!(fnv1a(&[0]), 0x4d25767f9dce13f5);
        assert_eq!(fnv1a(&[0x00112233, 1]), 0xa923e1a51ccb4df8);
    }

    const W: u32 = 64;
    const H: u32 = 32;
    /// The filled rectangle: x 8..24, y 4..12 (exclusive right/bottom).
    const FILL: (u16, u16, u16, u16) = (8, 4, 24, 12);
    const FILL_XRGB: u32 = 0x0010_2030;

    fn payload(pdu: &GfxPdu) -> Vec<u8> {
        wrap_uncompressed(&encode_vec(pdu).expect("encode PDU"))
    }

    /// What grd sends after negotiation, minus pixels: confirm V8, reset, one surface mapped to
    /// the output, one frame with a solid fill.
    fn synthetic_session() -> Vec<Vec<u8>> {
        let confirm = CapabilitySet::V8 { flags: CapabilitiesV8Flags::SMALL_CACHE };
        let t0 = Timestamp { milliseconds: 0, seconds: 0, minutes: 0, hours: 0 };
        [
            GfxPdu::CapabilitiesConfirm(CapabilitiesConfirmPdu::from_typed(&confirm)),
            GfxPdu::ResetGraphics(ResetGraphicsPdu { width: W, height: H, monitors: Vec::new() }),
            GfxPdu::CreateSurface(CreateSurfacePdu {
                surface_id: 1,
                width: W as u16,
                height: H as u16,
                pixel_format: PixelFormat::XRgb,
            }),
            GfxPdu::MapSurfaceToOutput(MapSurfaceToOutputPdu { surface_id: 1, output_origin_x: 0, output_origin_y: 0 }),
            GfxPdu::StartFrame(StartFramePdu { timestamp: t0, frame_id: 1 }),
            GfxPdu::SolidFill(SolidFillPdu {
                surface_id: 1,
                fill_pixel: Color { b: 0x30, g: 0x20, r: 0x10, xa: 0xff },
                rectangles: vec![ExclusiveRectangle { left: FILL.0, top: FILL.1, right: FILL.2, bottom: FILL.3 }],
            }),
            GfxPdu::EndFrame(EndFramePdu { frame_id: 1 }),
        ]
        .iter()
        .map(payload)
        .collect()
    }

    fn pixel(screen: &MemScreen, x: u32, y: u32) -> u32 {
        screen.front()[(y * W + x) as usize]
    }

    #[test]
    fn replay_paints_the_solid_fill_and_counts_the_frame() {
        let mut screen = MemScreen::new(W, H);
        let (frames, _) = replay(&synthetic_session(), &mut screen);
        assert_eq!(frames, 1);
        for (x, y) in [(8, 4), (23, 11), (10, 5)] {
            assert_eq!(pixel(&screen, x, y), FILL_XRGB, "inside at {x},{y}");
        }
        for (x, y) in [(7, 4), (24, 4), (8, 3), (8, 12), (0, 0), (63, 31)] {
            assert_eq!(pixel(&screen, x, y), 0, "outside at {x},{y}");
        }
        let filled = screen.front().iter().filter(|&&p| p == FILL_XRGB).count();
        assert_eq!(filled, 16 * 8);
        assert_eq!(fnv1a(screen.front()), SYNTHETIC_HASH);
    }

    /// fnv1a of the 64x32 image: 128 pixels of FILL_XRGB at x 8..24, y 4..12, the rest 0.
    const SYNTHETIC_HASH: u64 = 0x8731_0d6f_1b02_a325;

    #[test]
    fn replay_is_deterministic_and_matches_the_recorded_file() {
        let p = Tmp::new("replay-file");
        let payloads = synthetic_session();
        // Record through the same wrapper the session registers, then replay from the file.
        let mut tap = Tap::new(Pipeline::new(Completed::default(), Avc::Off), Some(Recorder::create(&p.0).unwrap()));
        tap.start(0).unwrap();
        for pl in &payloads {
            tap.process(0, pl).unwrap();
        }
        drop(tap);
        let read = read_all(&p.0).unwrap();
        assert_eq!(read, payloads);
        let (mut a, mut b) = (MemScreen::new(W, H), MemScreen::new(W, H));
        replay(&payloads, &mut a);
        replay(&read, &mut b);
        assert_eq!(fnv1a(a.front()), fnv1a(b.front()));
    }

    #[test]
    fn replay_stops_at_a_corrupt_payload_without_panicking() {
        let mut payloads = synthetic_session();
        payloads.insert(1, vec![0xff, 0xff, 0xff]);
        let mut screen = MemScreen::new(W, H);
        let (frames, _) = replay(&payloads, &mut screen);
        assert_eq!(frames, 0);
    }

    #[test]
    fn replay_into_a_smaller_screen_clips() {
        let mut screen = MemScreen::new(16, 8);
        let (frames, _) = replay(&synthetic_session(), &mut screen);
        assert_eq!(frames, 1);
        assert_eq!(screen.front()[(5 * 16 + 10) as usize], FILL_XRGB);
    }
}
