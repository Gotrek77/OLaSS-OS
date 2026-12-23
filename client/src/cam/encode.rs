// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! Webcam frames to H.264: YUYV (4:2:2, what a 2007-2012 webcam gives) to I420, then the
//! system's OpenH264, the library the decoder already loads. grd takes only H.264 from a
//! camera, and decodes it with FreeRDP's codec: Annex B, as OpenH264 writes it.

use crate::session::h264::OPENH264_LIB;
use openh264::OpenH264API;
use openh264::encoder::{Encoder, EncoderConfig, RateControlMode};
use openh264::formats::YUVSlices;

/// Bytes per YUYV pixel.
pub const YUYV_BYTES: usize = 2;

/// YUYV rows of `stride` bytes to I420 planes (Y, then U, then V) in `out`. Chroma is the
/// average of each pair of rows. `None`, `out` untouched, when the sides are odd or zero or
/// `src` is too short for `height` rows: the sizes come from the device.
pub fn yuyv_to_i420(src: &[u8], stride: usize, width: usize, height: usize, out: &mut Vec<u8>) -> Option<()> {
    let row = width.checked_mul(YUYV_BYTES)?;
    let needed = stride.checked_mul(height.checked_sub(1)?)?.checked_add(row)?;
    if width == 0 || !width.is_multiple_of(2) || !height.is_multiple_of(2) || stride < row || src.len() < needed {
        return None;
    }
    let (luma, chroma) = (width * height, (width / 2) * (height / 2));
    out.clear();
    out.resize(luma + 2 * chroma, 0);
    let (y, uv) = out.split_at_mut(luma);
    let (u, v) = uv.split_at_mut(chroma);
    for pair in 0..height / 2 {
        let top = &src[2 * pair * stride..][..row];
        let bottom = &src[(2 * pair + 1) * stride..][..row];
        for (x, (t, b)) in top.as_chunks::<4>().0.iter().zip(bottom.as_chunks::<4>().0).enumerate() {
            // Y0 U Y1 V for two pixels of a row.
            y[2 * pair * width + 2 * x..][..2].copy_from_slice(&[t[0], t[2]]);
            y[(2 * pair + 1) * width + 2 * x..][..2].copy_from_slice(&[b[0], b[2]]);
            u[pair * (width / 2) + x] = avg(t[1], b[1]);
            v[pair * (width / 2) + x] = avg(t[3], b[3]);
        }
    }
    Some(())
}

fn avg(a: u8, b: u8) -> u8 {
    // Half the sum of two u8, rounded up, fits back in a u8.
    (u16::from(a) + u16::from(b)).div_ceil(2) as u8
}

/// An H.264 encoder for one stream of one size: the first picture is a key frame with its
/// SPS and PPS.
pub struct H264 {
    encoder: Encoder,
    i420: Vec<u8>,
    width: usize,
    height: usize,
}

impl H264 {
    /// Real-time camera use, constant quantizer (rate control off, as FreeRDP's camera
    /// encoder: QP 26 by OpenH264's default) and never a skipped frame: every picture answers a
    /// request of the host. One thread: the other core decodes the desktop.
    pub fn new(width: usize, height: usize) -> Result<H264, openh264::Error> {
        // SAFETY: as in `session::h264::new_decoder`: the system's OpenH264 with the soname the
        // bindings were generated for, owned by root.
        let api = unsafe { OpenH264API::from_blob_path_unchecked(OPENH264_LIB) }?;
        let config = EncoderConfig::new().rate_control_mode(RateControlMode::Off).skip_frames(false).num_threads(1);
        Ok(H264 { encoder: Encoder::with_api_config(api, config)?, i420: Vec::new(), width, height })
    }

    /// One YUYV frame of the encoder's size, as an Annex B access unit.
    pub fn encode_yuyv(&mut self, yuyv: &[u8], stride: usize) -> Result<Vec<u8>, String> {
        yuyv_to_i420(yuyv, stride, self.width, self.height, &mut self.i420)
            .ok_or_else(|| format!("short or odd YUYV frame ({} bytes, stride {stride})", yuyv.len()))?;
        let (w, h) = (self.width, self.height);
        let (luma, chroma) = (w * h, (w / 2) * (h / 2));
        let (y, uv) = self.i420.split_at(luma);
        let (u, v) = uv.split_at(chroma);
        let picture = YUVSlices::new((y, u, v), (w, h), (w, w / 2, w / 2));
        let sample = self.encoder.encode(&picture).map_err(|e| e.to_string())?.to_vec();
        if sample.is_empty() {
            return Err("OpenH264 produced no picture".to_owned());
        }
        Ok(sample)
    }

    /// The next picture is a key frame: a picture the host did not get broke the chain of
    /// references.
    pub fn force_key_frame(&mut self) {
        self.encoder.force_intra_frame();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::session::h264::{Health, SoftwareDecoder};

    /// A synthetic YUYV frame (never a real camera picture, D6): a luma ramp that moves with
    /// `t`, chroma at mid grey.
    pub fn pattern(width: usize, height: usize, t: usize) -> Vec<u8> {
        let mut frame = Vec::with_capacity(width * height * YUYV_BYTES);
        for row in 0..height {
            for x in (0..width).step_by(2) {
                let luma = |x: usize| ((x + row + 4 * t) % 200 + 28) as u8;
                frame.extend_from_slice(&[luma(x), 128, luma(x + 1), 128]);
            }
        }
        frame
    }

    /// The types of the NAL units of an Annex B access unit.
    pub fn nal_types(sample: &[u8]) -> Vec<u8> {
        openh264::nal_units(sample).filter_map(|nal| nal.iter().skip_while(|&&b| b == 0).nth(1)).map(|b| b & 0x1f).collect()
    }

    pub const SPS: u8 = 7;
    pub const PPS: u8 = 8;
    pub const IDR: u8 = 5;

    #[test]
    fn yuyv_becomes_planar_with_chroma_averaged_over_two_rows() {
        // 2x2 pixels: rows Y0 U Y1 V.
        let src = [10, 100, 20, 200, 30, 110, 40, 210];
        let mut out = Vec::new();
        yuyv_to_i420(&src, 4, 2, 2, &mut out).unwrap();
        assert_eq!(out, [10, 20, 30, 40, 105, 205]);
    }

    #[test]
    fn padding_at_the_end_of_rows_is_skipped() {
        let src = [10, 100, 20, 200, 0xee, 0xee, 30, 110, 40, 210, 0xee, 0xee];
        let mut out = Vec::new();
        yuyv_to_i420(&src, 6, 2, 2, &mut out).unwrap();
        assert_eq!(out, [10, 20, 30, 40, 105, 205]);
    }

    #[test]
    fn short_odd_or_empty_frames_are_refused() {
        let mut out = vec![1];
        assert_eq!(yuyv_to_i420(&[0; 7], 4, 2, 2, &mut out), None, "one byte short");
        assert_eq!(yuyv_to_i420(&[0; 12], 6, 3, 2, &mut out), None, "odd width");
        assert_eq!(yuyv_to_i420(&[0; 12], 4, 2, 3, &mut out), None, "odd height");
        assert_eq!(yuyv_to_i420(&[0; 8], 2, 2, 2, &mut out), None, "stride below the row");
        assert_eq!(yuyv_to_i420(&[], 0, 0, 0, &mut out), None, "empty");
        assert_eq!(yuyv_to_i420(&[0; 8], usize::MAX, 2, 2, &mut out), None, "overflowing stride");
        assert_eq!(out, [1], "untouched");
    }

    #[test]
    fn the_first_sample_is_a_key_frame_that_the_decoder_reads_back() {
        let (w, h) = (160, 120);
        let mut encoder = H264::new(w, h).expect("the system OpenH264 (apk add openh264)");
        let frame = pattern(w, h, 0);
        let sample = encoder.encode_yuyv(&frame, w * YUYV_BYTES).unwrap();
        assert!(sample.starts_with(&[0, 0, 0, 1]), "Annex B");
        let types = nal_types(&sample);
        assert!([SPS, PPS, IDR].iter().all(|t| types.contains(t)), "{types:?}");
        let health = Health::default();
        let mut decoder = SoftwareDecoder::open(health.clone()).expect("decoder");
        let picture = decoder.decode_yuv420(&sample).unwrap();
        assert_eq!((usize::from(picture.width()), usize::from(picture.height())), (w, h));
        let luma = picture.luma_row(60).unwrap();
        let source: Vec<u8> = frame[60 * w * 2..61 * w * 2].iter().step_by(2).copied().collect();
        let off = luma.iter().zip(&source).filter(|(a, b)| a.abs_diff(**b) > 12).count();
        assert!(off < w / 10, "the decoded row follows the ramp: {off} of {w} samples off");
    }

    #[test]
    fn later_samples_are_not_key_frames_until_one_is_forced() {
        let (w, h) = (64, 48);
        let mut encoder = H264::new(w, h).expect("encoder");
        encoder.encode_yuyv(&pattern(w, h, 0), w * 2).unwrap();
        let second = encoder.encode_yuyv(&pattern(w, h, 1), w * 2).unwrap();
        assert!(!nal_types(&second).contains(&IDR), "{:?}", nal_types(&second));
        encoder.force_key_frame();
        let forced = encoder.encode_yuyv(&pattern(w, h, 2), w * 2).unwrap();
        assert!(nal_types(&forced).contains(&IDR), "{:?}", nal_types(&forced));
    }

    #[test]
    fn a_frame_of_the_wrong_size_is_an_error_not_a_panic() {
        let mut encoder = H264::new(64, 48).expect("encoder");
        assert!(encoder.encode_yuyv(&[0; 100], 128).is_err());
    }
}
