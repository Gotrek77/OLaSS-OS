// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! H.264 decoding on the GPU with VA-API, behind IronRDP's `H264Decoder` (spec §6).
//!
//! `stream` turns the bytes into pictures with their references; a `Backend` decodes one
//! picture and reads it back as planes (`va` is the real one, on libva). The picture then
//! follows the same path as with the software decoder: IronRDP converts it to RGBA and the
//! presenter copies it. Showing the GPU surface on a KMS plane without the copy is a later
//! step, not this one.
//!
//! One failure ends hardware decoding: the references are lost and the host sends a key frame
//! only when a session starts. The decoder marks `Health` broken, the session ends and the
//! next one uses the software decoder.

pub mod stream;
pub mod va;

use super::h264::Health;
use crate::syslog::log;
use ironrdp_egfx::decode::{DecodedFrame, DecoderError, DecoderResult, H264Decoder, Yuv420Frame};
use ironrdp_egfx::pdu::{avc_to_annex_b_into, is_avc_format};
use stream::{Picture, Stream};

/// Decodes one picture into its surface (`picture.current.slot`) and copies it out.
///
/// # Safety
///
/// `HardwareDecoder` is `Send` whatever the backend, so an implementer must not let any
/// non-`Send` handle escape the decoder: it must not keep an `Rc` it finds in the `Picture`
/// (the parameter sets) after `decode` returns, and any `Rc` (or other non-`Send` value) of
/// its own, such as libva's display and surfaces, must be owned by the backend alone and never
/// handed out, so that moving the decoder moves every clone together.
pub unsafe trait Backend {
    fn decode(&mut self, picture: &Picture<'_>, out: &mut Yuv420Frame) -> Result<(), String>;
}

pub struct HardwareDecoder<B> {
    backend: B,
    stream: Stream,
    /// Scratch for streams in AVC format (length-prefixed NAL units).
    annex_b: Vec<u8>,
    health: Health,
    failed: bool,
}

// SAFETY: IronRDP wants a decoder that can move to another thread. The parser and libva's
// wrappers share their objects with `Rc`, but every clone lives inside this value: the
// `Picture` borrowed during a call is dropped before the call returns, a `Backend` must not
// keep an `Rc` from it nor hand one of its own out (the `unsafe` contract of the trait), and
// no method of the decoder hands an `Rc` out. Moving the decoder
// therefore moves all the clones together, and it is only ever used through `&mut self`, by
// one thread at a time. libva itself is thread-safe.
unsafe impl<B: Backend> Send for HardwareDecoder<B> {}

impl<B: Backend> HardwareDecoder<B> {
    pub fn new(backend: B, health: Health) -> Self {
        HardwareDecoder { backend, stream: Stream::default(), annex_b: Vec::new(), health, failed: false }
    }

    fn picture(&mut self, data: &[u8], out: &mut Yuv420Frame) -> Result<(), String> {
        let HardwareDecoder { backend, stream, annex_b, .. } = self;
        let data = if is_avc_format(data) {
            avc_to_annex_b_into(data, annex_b);
            annex_b.as_slice()
        } else {
            data
        };
        let picture = stream.picture(data).map_err(|e| e.to_string())?;
        backend.decode(&picture, out)?;
        stream.decoded(&picture);
        Ok(())
    }
}

impl<B: Backend> H264Decoder for HardwareDecoder<B> {
    /// Not used by the pipeline (it takes the planes, see `supports_yuv420`), but required.
    fn decode(&mut self, data: &[u8]) -> DecoderResult<DecodedFrame> {
        self.decode_yuv420(data).map(|picture| picture.to_rgba())
    }

    fn decode_yuv420(&mut self, data: &[u8]) -> DecoderResult<Yuv420Frame> {
        let mut picture = Yuv420Frame::default();
        self.decode_yuv420_into(data, &mut picture)?;
        Ok(picture)
    }

    fn decode_yuv420_into(&mut self, data: &[u8], out: &mut Yuv420Frame) -> DecoderResult<()> {
        if self.failed {
            return Err(DecoderError::msg("VA-API decoding has failed in this session"));
        }
        self.picture(data, out).map_err(|why| {
            self.failed = true;
            self.health.fail();
            log(&format!("olass-client: VA-API H.264 decoding failed ({why}): software decoding from the next session"));
            DecoderError::msg("VA-API decoding failed")
        })
    }

    fn supports_yuv420(&self) -> bool {
        true
    }

    /// A new stream starts (ResetGraphics, surface deleted): it must begin with a key frame.
    fn reset(&mut self) {
        self.stream.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::stream::tests::{HIGH_64X64, access_units};
    use super::*;
    use crate::session::h264::{OPENH264_LIB, SoftwareDecoder};
    use openh264::OpenH264API;
    use openh264::encoder::{Encoder, EncoderConfig};
    use openh264::formats::YUVSlices;

    /// Three 64x64 pictures from the encoder of the system's OpenH264 (Constrained Baseline,
    /// CAVLC): a key frame and two P pictures of a bright bar that moves down.
    pub(super) fn openh264_pictures() -> Vec<Vec<u8>> {
        const SIDE: usize = 64;
        // SAFETY: as in `h264::new_decoder`.
        let api = unsafe { OpenH264API::from_blob_path_unchecked(OPENH264_LIB) }
            .unwrap_or_else(|e| panic!("{OPENH264_LIB}: {e} (apk add openh264)"));
        let mut encoder = Encoder::with_api_config(api, EncoderConfig::new()).expect("encoder");
        (0..3)
            .map(|n| {
                let mut luma = vec![40u8; SIDE * SIDE];
                luma[n * 8 * SIDE..(n * 8 + 8) * SIDE].fill(200);
                let chroma = vec![128u8; (SIDE / 2) * (SIDE / 2)];
                let picture = YUVSlices::new((&luma, &chroma, &chroma), (SIDE, SIDE), (SIDE, SIDE / 2, SIDE / 2));
                encoder.encode(&picture).expect("encode").to_vec()
            })
            .collect()
    }

    /// Stands in for the GPU: remembers what it was asked and returns a grey picture.
    #[derive(Default)]
    struct Fake {
        slots: Vec<usize>,
        fail_at: Option<usize>,
    }

    // SAFETY: `Fake` holds only plain data and keeps nothing from the `Picture`.
    unsafe impl Backend for Fake {
        fn decode(&mut self, picture: &Picture<'_>, out: &mut Yuv420Frame) -> Result<(), String> {
            if self.fail_at == Some(self.slots.len()) {
                return Err("the GPU said no".into());
            }
            self.slots.push(picture.current.slot);
            let (w, h) = (picture.sps.width() as usize, picture.sps.height() as usize);
            let (luma, chroma) = (vec![128; w * h], vec![128; (w / 2) * (h / 2)]);
            out.refill(w as u16, h as u16, &luma, w, &chroma, &chroma, w / 2).map_err(|e| e.to_string())
        }
    }

    #[test]
    fn every_picture_of_the_fixture_reaches_the_backend() {
        let health = Health::default();
        let mut decoder = HardwareDecoder::new(Fake::default(), health.clone());
        for unit in access_units(HIGH_64X64) {
            let picture = decoder.decode_yuv420(unit).expect("picture");
            assert_eq!((picture.width(), picture.height()), (64, 64));
        }
        assert_eq!(decoder.backend.slots.len(), 4);
        assert!(!health.is_broken());
    }

    #[test]
    fn one_failure_breaks_hardware_decoding_for_the_session() {
        let health = Health::default();
        let mut decoder = HardwareDecoder::new(Fake { fail_at: Some(1), ..Fake::default() }, health.clone());
        let units = access_units(HIGH_64X64);
        assert!(decoder.decode_yuv420(units[0]).is_ok());
        assert!(decoder.decode_yuv420(units[1]).is_err());
        assert!(health.is_broken(), "no second chance: the references are gone");
        assert!(decoder.decode_yuv420(units[2]).is_err());
        assert_eq!(decoder.backend.slots.len(), 1, "the backend is not asked again");
    }

    #[test]
    fn rubbish_breaks_hardware_decoding_without_a_panic() {
        let health = Health::default();
        let mut decoder = HardwareDecoder::new(Fake::default(), health.clone());
        assert!(decoder.decode_yuv420(&[0, 0, 0, 1, 0x65, 0xff, 0xff]).is_err());
        assert!(health.is_broken());
    }

    #[test]
    fn a_reset_asks_for_a_key_frame_again() {
        let mut decoder = HardwareDecoder::new(Fake::default(), Health::default());
        let units = access_units(HIGH_64X64);
        assert!(decoder.decode_yuv420(units[0]).is_ok());
        decoder.reset();
        assert!(decoder.decode_yuv420(units[0]).is_ok(), "a key frame after the reset is fine");
    }

    /// The other end of the subset: Constrained Baseline with CAVLC, as the system's OpenH264
    /// encodes; its P slices carry the list modification syntax.
    #[test]
    fn pictures_from_the_openh264_encoder_are_inside_the_subset() {
        let mut decoder = HardwareDecoder::new(Fake::default(), Health::default());
        for (i, unit) in openh264_pictures().iter().enumerate() {
            decoder.decode_yuv420(unit).unwrap_or_else(|e| panic!("picture {i}: {e:?}"));
        }
        assert_eq!(decoder.backend.slots.len(), 3);
    }

    /// The stream gnome-remote-desktop sends is High profile with CABAC, which the encoder of
    /// OpenH264 cannot produce: the software decoder is checked on the fixture too.
    #[test]
    fn the_software_decoder_decodes_the_high_profile_fixture() {
        let mut decoder = SoftwareDecoder::open(Health::default()).expect("the system OpenH264 decoder (apk add openh264)");
        for unit in access_units(HIGH_64X64) {
            let picture = decoder.decode_yuv420(unit).expect("picture");
            assert_eq!((picture.width(), picture.height()), (64, 64));
        }
    }
}
