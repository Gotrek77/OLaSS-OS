// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! H.264 decoding in software with the system's OpenH264 (Alpine package `openh264`), loaded
//! at run time: no C++ is built into the client, and the library gets Alpine's security fixes.
//! The pictures come from the network: every failure is an error for IronRDP (which drops the
//! update), and `Health` counts them so the session can give H.264 up (spec §6).

use crate::syslog::log;
use ironrdp_egfx::decode::{DecodedFrame, DecoderError, DecoderResult, H264Decoder, Yuv420Frame};
use ironrdp_egfx::pdu::{avc_to_annex_b_into, is_avc_format};
use openh264::OpenH264API;
use openh264::decoder::{Decoder, DecoderConfig};
use openh264::formats::YUVSource;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// The library of Alpine's `openh264` package. The soname is part of the path on purpose: the
/// bindings of the `openh264` crate match ABI 8 (OpenH264 2.6/2.7) and nothing else is loaded.
pub const OPENH264_LIB: &str = "/usr/lib/libopenh264.so.8";

/// Failed pictures in a row after which H.264 is given up. One bad picture can be a glitch;
/// after a few the stream stays broken until a key frame that the client cannot ask for.
pub const MAX_DECODE_FAILURES: u32 = 3;

/// Failed H.264 pictures in a row, shared between the decoder and the session loop.
#[derive(Clone, Default)]
pub struct Health(Arc<AtomicU32>);

impl Health {
    pub(super) fn record(&self, ok: bool) {
        if ok {
            self.0.store(0, Ordering::Relaxed);
        } else {
            // Saturating: a long broken session must not wrap back to "healthy".
            let _ = self.0.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| Some(n.saturating_add(1)));
        }
    }

    /// Gives the decoder up at once: for a failure that the next pictures cannot recover from.
    pub(super) fn fail(&self) {
        self.0.store(MAX_DECODE_FAILURES, Ordering::Relaxed);
    }

    pub fn failures(&self) -> u32 {
        self.0.load(Ordering::Relaxed)
    }

    pub fn is_broken(&self) -> bool {
        self.failures() >= MAX_DECODE_FAILURES
    }
}

pub struct SoftwareDecoder {
    decoder: Decoder,
    /// Scratch for streams in AVC format (length-prefixed NAL units); grd sends Annex B.
    annex_b: Vec<u8>,
    health: Health,
}

fn new_decoder() -> Result<Decoder, openh264::Error> {
    // SAFETY: the path names the system's OpenH264 with the soname (ABI 8) the bindings of the
    // openh264 crate were generated for; the file belongs to root, like the client itself.
    // The checked loader only accepts Cisco's own binaries, which Alpine does not ship.
    let api = unsafe { OpenH264API::from_blob_path_unchecked(OPENH264_LIB) }?;
    Decoder::with_api_config(api, DecoderConfig::new())
}

impl SoftwareDecoder {
    /// The decoder, or `None` (logged) when the library is missing or does not start: the
    /// pipeline then advertises no H.264 and the session is RemoteFX progressive.
    pub fn open(health: Health) -> Option<Box<dyn H264Decoder>> {
        match new_decoder() {
            Ok(decoder) => Some(Box::new(SoftwareDecoder { decoder, annex_b: Vec::new(), health })),
            Err(e) => {
                log(&format!("olass-client: no H.264 decoder ({OPENH264_LIB}: {e}): RemoteFX only"));
                None
            }
        }
    }

    fn picture(&mut self, data: &[u8], out: &mut Yuv420Frame) -> DecoderResult<()> {
        let annex_b = if is_avc_format(data) {
            avc_to_annex_b_into(data, &mut self.annex_b);
            &self.annex_b
        } else {
            data
        };
        let yuv = self
            .decoder
            .decode(annex_b)
            .map_err(|e| DecoderError::new("OpenH264 decode failed", e))?
            .ok_or_else(|| DecoderError::msg("OpenH264 returned no picture"))?;
        let (width, height) = yuv.dimensions();
        let (y_stride, u_stride, v_stride) = yuv.strides();
        let (Ok(width), Ok(height)) = (u16::try_from(width), u16::try_from(height)) else {
            return Err(DecoderError::msg("OpenH264 picture dimensions exceed 65535"));
        };
        if u_stride != v_stride {
            return Err(DecoderError::msg("OpenH264 chroma planes have different strides"));
        }
        // refill checks every plane against its stride and height before copying.
        out.refill(width, height, yuv.y(), y_stride, yuv.u(), yuv.v(), u_stride)
    }
}

impl H264Decoder for SoftwareDecoder {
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
        let result = self.picture(data, out);
        self.health.record(result.is_ok());
        result
    }

    fn supports_yuv420(&self) -> bool {
        true
    }

    /// A new stream starts (ResetGraphics, surface deleted): a fresh decoder, no old references.
    fn reset(&mut self) {
        match new_decoder() {
            Ok(decoder) => self.decoder = decoder,
            Err(e) => log(&format!("olass-client: H.264 decoder reset failed, keeping the old one: {e}")),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use openh264::encoder::{Encoder, EncoderConfig};
    use openh264::formats::YUVSlices;

    /// Mid grey in YUV: with the full-range BT.709 transform of MS-RDPEGFX it is RGB 128,128,128.
    pub const GREY: u8 = 128;

    /// One H.264 key frame (Annex B) of a `w`x`h` picture, every sample `GREY`, from the
    /// encoder of the same system library. Panics without the library: the tests need it.
    pub fn grey_key_frame(w: usize, h: usize) -> Vec<u8> {
        // SAFETY: as in `new_decoder`.
        let api = unsafe { OpenH264API::from_blob_path_unchecked(OPENH264_LIB) }
            .unwrap_or_else(|e| panic!("{OPENH264_LIB}: {e} (apk add openh264)"));
        let mut encoder = Encoder::with_api_config(api, EncoderConfig::new()).expect("encoder");
        let (luma, chroma) = (vec![GREY; w * h], vec![GREY; (w / 2) * (h / 2)]);
        let picture = YUVSlices::new((&luma, &chroma, &chroma), (w, h), (w, w / 2, w / 2));
        encoder.encode(&picture).expect("encode").to_vec()
    }

    fn decoder(health: &Health) -> Box<dyn H264Decoder> {
        SoftwareDecoder::open(health.clone()).expect("the system OpenH264 decoder (apk add openh264)")
    }

    #[test]
    fn decodes_a_key_frame_into_planes_of_the_right_size() {
        let health = Health::default();
        let picture = decoder(&health).decode_yuv420(&grey_key_frame(64, 48)).unwrap();
        assert_eq!((picture.width(), picture.height()), (64, 48));
        let luma = picture.luma_row(47).unwrap();
        assert_eq!(luma.len(), 64);
        assert!(luma.iter().all(|&y| y.abs_diff(GREY) <= 2), "{luma:?}");
        assert_eq!(picture.u_row(23).unwrap().len(), 32);
        assert_eq!(health.failures(), 0);
    }

    #[test]
    fn garbage_is_an_error_and_counts_as_a_failure() {
        let health = Health::default();
        let mut d = decoder(&health);
        assert!(d.decode_yuv420(&[0, 0, 0, 1, 0x65, 0xff, 0xff, 0xff]).is_err());
        assert!(d.decode_yuv420(&[]).is_err());
        assert_eq!(health.failures(), 2);
        assert!(!health.is_broken());
    }

    #[test]
    fn three_failures_in_a_row_break_the_health_and_a_good_picture_heals_it() {
        let health = Health::default();
        let mut d = decoder(&health);
        for _ in 0..MAX_DECODE_FAILURES - 1 {
            let _ = d.decode_yuv420(&[1, 2, 3]);
        }
        assert!(!health.is_broken());
        d.decode_yuv420(&grey_key_frame(64, 48)).unwrap();
        assert_eq!(health.failures(), 0, "a decoded picture resets the count");
        for _ in 0..MAX_DECODE_FAILURES {
            let _ = d.decode_yuv420(&[1, 2, 3]);
        }
        assert!(health.is_broken());
    }

    #[test]
    fn the_failure_count_saturates() {
        let health = Health(Arc::new(AtomicU32::new(u32::MAX)));
        health.record(false);
        assert_eq!(health.failures(), u32::MAX);
        assert!(health.is_broken());
    }

    #[test]
    fn after_a_reset_a_key_frame_of_another_size_decodes() {
        let health = Health::default();
        let mut d = decoder(&health);
        d.decode_yuv420(&grey_key_frame(64, 48)).unwrap();
        d.reset();
        let picture = d.decode_yuv420(&grey_key_frame(32, 32)).unwrap();
        assert_eq!((picture.width(), picture.height()), (32, 32));
    }

    #[test]
    fn avc_format_input_is_converted_to_annex_b() {
        // Annex B start codes replaced by 4-byte big-endian lengths, NAL by NAL.
        let annex_b = grey_key_frame(64, 48);
        let mut avc = Vec::new();
        for nal in openh264::nal_units(&annex_b) {
            let body = nal.strip_prefix(&[0, 0, 0, 1]).or_else(|| nal.strip_prefix(&[0, 0, 1])).unwrap();
            avc.extend_from_slice(&(body.len() as u32).to_be_bytes());
            avc.extend_from_slice(body);
        }
        assert!(is_avc_format(&avc));
        let picture = decoder(&Health::default()).decode_yuv420(&avc).unwrap();
        assert_eq!((picture.width(), picture.height()), (64, 48));
    }
}
