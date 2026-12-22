// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The VA-API side: finding a GPU that decodes H.264, filling libva's buffers from the parsed
//! headers, and reading the decoded picture back as planes.
//!
//! The buffers follow the VA-API decoder of `cros-codecs` (ChromeOS), reduced to the subset
//! `stream` lets through: frames only, references from list 0.
//! `Picture::lists` has one list per slice, so no slice goes without its parameters.

use super::Backend;
use super::stream::{Picture, RefPic, slots_for};
use cros_codecs::codec::h264::parser::{Level, Pps, Slice, Sps};
use cros_libva as va;
use ironrdp_egfx::decode::Yuv420Frame;
use std::rc::Rc;
use va::{BufferType, Context, Display, IQMatrix, PictureParameter, SliceParameter, Surface};

/// profile_idc values of the H.264 profiles decoded here (A.2).
const PROFILE_BASELINE: u8 = 66;
const PROFILE_MAIN: u8 = 77;
const PROFILE_HIGH: u8 = 100;
/// Entries of the reference arrays in libva's H.264 buffers.
const VA_REFERENCE_FRAMES: usize = 16;
const VA_LIST_ENTRIES: usize = 32;
/// Macroblock side: the coded size is a multiple of it.
const MACROBLOCK: u32 = 16;

fn va_profile(sps: &Sps) -> Result<va::VAProfile::Type, String> {
    match sps.profile_idc {
        // Plain Baseline adds slice groups, which `stream` refuses: what is left is the
        // constrained profile.
        PROFILE_BASELINE => Ok(va::VAProfile::VAProfileH264ConstrainedBaseline),
        PROFILE_MAIN => Ok(va::VAProfile::VAProfileH264Main),
        PROFILE_HIGH => Ok(va::VAProfile::VAProfileH264High),
        other => Err(format!("H.264 profile {other} is not decoded in hardware")),
    }
}

fn decodes_h264(display: &Display) -> bool {
    let Ok(profiles) = display.query_config_profiles() else { return false };
    [va::VAProfile::VAProfileH264High, va::VAProfile::VAProfileH264Main, va::VAProfile::VAProfileH264ConstrainedBaseline]
        .iter()
        .filter(|profile| profiles.contains(profile))
        .any(|profile| display.query_config_entrypoints(*profile).is_ok_and(|e| e.contains(&va::VAEntrypoint::VAEntrypointVLD)))
}

/// What exists per stream: created at its first key frame, replaced when the SPS changes.
struct Sequence {
    context: Rc<Context>,
    /// One surface per slot; `None` only while a picture is being decoded into it.
    surfaces: Vec<Option<Surface<()>>>,
    /// The surface ids, which stay valid while a surface is lent to a picture.
    ids: Vec<va::VASurfaceID>,
    coded: (u32, u32),
    visible: (u32, u32),
    /// The VAConfig the context was created from. `Context` does not keep it, and libva wants
    /// it alive as long as the context: fields drop in declaration order, so it goes last.
    _config: va::Config,
}

pub struct Va {
    display: Rc<Display>,
    nv12: va::VAImageFormat,
    sequence: Option<Sequence>,
    /// Scratch for the chroma planes (the GPU gives them interleaved).
    u: Vec<u8>,
    v: Vec<u8>,
}

impl Va {
    /// The first render node whose driver decodes H.264 and can give the picture back as
    /// NV12, with the name of its driver; `None` when there is none (as in a VM).
    pub fn open() -> Option<(Va, String)> {
        va::DrmDeviceIterator::default().find_map(|node| {
            let display = Display::open_drm_display(&node).ok()?;
            if !decodes_h264(&display) {
                return None;
            }
            let nv12 = display.query_image_formats().ok()?.into_iter().find(|f| f.fourcc == va::VA_FOURCC_NV12)?;
            let vendor = display.query_vendor_string().unwrap_or_default();
            Some((Va { display, nv12, sequence: None, u: Vec::new(), v: Vec::new() }, format!("{}: {vendor}", node.display())))
        })
    }

    fn new_sequence(&mut self, sps: &Sps) -> Result<(), String> {
        self.sequence = None; // the old surfaces go before the new ones are asked
        let (profile, entrypoint) = (va_profile(sps)?, va::VAEntrypoint::VAEntrypointVLD);
        let mut attrs = vec![va::VAConfigAttrib { type_: va::VAConfigAttribType::VAConfigAttribRTFormat, value: 0 }];
        self.display.get_config_attributes(profile, entrypoint, &mut attrs).map_err(|e| e.to_string())?;
        if attrs[0].value == va::VA_ATTRIB_NOT_SUPPORTED || attrs[0].value & va::VA_RT_FORMAT_YUV420 == 0 {
            return Err("the driver does not decode this profile to 4:2:0".into());
        }
        let config = self.display.create_config(attrs, profile, entrypoint).map_err(|e| e.to_string())?;
        let coded = (sps.width().next_multiple_of(MACROBLOCK), sps.height().next_multiple_of(MACROBLOCK));
        let surfaces = self
            .display
            .create_surfaces(va::VA_RT_FORMAT_YUV420, None, coded.0, coded.1, Some(va::UsageHint::USAGE_HINT_DECODER), vec![(); slots_for(sps)])
            .map_err(|e| e.to_string())?;
        let context = self.display.create_context(&config, coded.0, coded.1, Some(&surfaces), true).map_err(|e| e.to_string())?;
        let crop = sps.visible_rectangle();
        let visible = (crop.max.x.min(coded.0), crop.max.y.min(coded.1));
        let ids = surfaces.iter().map(Surface::id).collect();
        let surfaces = surfaces.into_iter().map(Some).collect();
        self.sequence = Some(Sequence { context, surfaces, ids, coded, visible, _config: config });
        Ok(())
    }

    /// Copies the NV12 image of the decoded surface into three planes.
    fn read_back(&mut self, picture: &mut va::Picture<va::PictureSync, Surface<()>>, coded: (u32, u32), visible: (u32, u32), out: &mut Yuv420Frame) -> Result<(), String> {
        let image = picture.create_image(self.nv12, coded, visible).map_err(|e| e.to_string())?;
        let (info, data) = (*image.image(), image.as_ref());
        let (width, height) = (visible.0 as usize, visible.1 as usize);
        let (luma_stride, chroma_stride) = (info.pitches[0] as usize, info.pitches[1] as usize);
        let (luma_at, chroma_at) = (info.offsets[0] as usize, info.offsets[1] as usize);
        let (chroma_width, chroma_height) = (width.div_ceil(2), height.div_ceil(2));
        let luma = data.get(luma_at..luma_at + luma_stride * height).ok_or("the image is smaller than its luma plane")?;
        let chroma = data.get(chroma_at..chroma_at + chroma_stride * chroma_height).ok_or("the image is smaller than its chroma plane")?;
        if chroma_stride < chroma_width * 2 {
            return Err("the chroma plane is narrower than the picture".into());
        }
        self.u.clear();
        self.v.clear();
        for row in chroma.chunks_exact(chroma_stride) {
            for [u, v] in row[..chroma_width * 2].as_chunks::<2>().0 {
                self.u.push(*u);
                self.v.push(*v);
            }
        }
        let (Ok(w), Ok(h)) = (u16::try_from(width), u16::try_from(height)) else { return Err("picture dimensions exceed 65535".into()) };
        out.refill(w, h, luma, luma_stride, &self.u, &self.v, chroma_width).map_err(|e| e.to_string())
    }
}

fn va_picture(id: va::VASurfaceID, pic: &RefPic, flags: u32) -> va::PictureH264 {
    va::PictureH264::new(id, u32::from(pic.frame_num), flags, pic.poc, pic.poc)
}

fn no_picture() -> va::PictureH264 {
    va::PictureH264::new(va::VA_INVALID_ID, 0, va::VA_PICTURE_H264_INVALID, 0, 0)
}

/// The references as libva's fixed arrays, padded with invalid entries.
fn va_references<const N: usize>(ids: &[va::VASurfaceID], refs: &[RefPic]) -> Result<[va::PictureH264; N], String> {
    let mut pictures = Vec::with_capacity(N);
    for r in refs.iter().take(N) {
        let id = *ids.get(r.slot).ok_or("a reference outside the surfaces")?;
        pictures.push(va_picture(id, r, va::VA_PICTURE_H264_SHORT_TERM_REFERENCE));
    }
    pictures.resize_with(N, no_picture);
    pictures.try_into().map_err(|_| "reference array of the wrong length".to_string())
}

fn picture_parameters(ids: &[va::VASurfaceID], picture: &Picture<'_>) -> Result<BufferType, String> {
    let (sps, pps) = (&*picture.sps, &*picture.pps);
    let current = *ids.get(picture.current.slot).ok_or("the picture is outside the surfaces")?;
    let seq_fields = va::H264SeqFields::new(
        u32::from(sps.chroma_format_idc),
        u32::from(sps.separate_colour_plane_flag),
        u32::from(sps.gaps_in_frame_num_value_allowed_flag),
        u32::from(sps.frame_mbs_only_flag),
        u32::from(sps.mb_adaptive_frame_field_flag),
        u32::from(sps.direct_8x8_inference_flag),
        u32::from(sps.level_idc >= Level::L3_1), // MinLumaBiPredSize8x8, A.3.3.2
        u32::from(sps.log2_max_frame_num_minus4),
        u32::from(sps.pic_order_cnt_type),
        u32::from(sps.log2_max_pic_order_cnt_lsb_minus4),
        u32::from(sps.delta_pic_order_always_zero_flag),
    );
    let pic_fields = va::H264PicFields::new(
        u32::from(pps.entropy_coding_mode_flag),
        u32::from(pps.weighted_pred_flag),
        u32::from(pps.weighted_bipred_idc),
        u32::from(pps.transform_8x8_mode_flag),
        0, // field_pic_flag: frames only
        u32::from(pps.constrained_intra_pred_flag),
        u32::from(pps.bottom_field_pic_order_in_frame_present_flag),
        u32::from(pps.deblocking_filter_control_present_flag),
        u32::from(pps.redundant_pic_cnt_present_flag),
        u32::from(picture.is_reference),
    );
    let flags = if picture.is_reference { va::VA_PICTURE_H264_SHORT_TERM_REFERENCE } else { 0 };
    let parameters = va::PictureParameterBufferH264::new(
        va_picture(current, &picture.current, flags),
        va_references::<VA_REFERENCE_FRAMES>(ids, &picture.refs)?,
        sps.pic_width_in_mbs_minus1,
        sps.pic_height_in_map_units_minus1, // frames only: map units are macroblocks
        sps.bit_depth_luma_minus8,
        sps.bit_depth_chroma_minus8,
        sps.max_num_ref_frames,
        &seq_fields,
        0, // slice groups: refused by `stream`, and VA-API has none
        0,
        0,
        pps.pic_init_qp_minus26,
        pps.pic_init_qs_minus26,
        pps.chroma_qp_index_offset,
        pps.second_chroma_qp_index_offset,
        &pic_fields,
        picture.current.frame_num,
    );
    Ok(BufferType::PictureParameter(PictureParameter::H264(parameters)))
}

/// Table 7-3/7-4 store the scaling lists in zig-zag order; libva wants them in raster order.
const ZIGZAG_4X4: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
const ZIGZAG_8X8: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56,
    57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

fn raster<const N: usize>(zigzag: &[u8; N], order: &[usize; N]) -> [u8; N] {
    let mut out = [0; N];
    for (value, at) in zigzag.iter().zip(order) {
        out[*at] = *value;
    }
    out
}

fn scaling_lists(pps: &Pps) -> BufferType {
    let lists_4x4 = pps.scaling_lists_4x4.map(|list| raster(&list, &ZIGZAG_4X4));
    let lists_8x8 = [raster(&pps.scaling_lists_8x8[0], &ZIGZAG_8X8), raster(&pps.scaling_lists_8x8[1], &ZIGZAG_8X8)];
    BufferType::IQMatrix(IQMatrix::H264(va::IQMatrixBufferH264::new(lists_4x4, lists_8x8)))
}

fn slice_parameters(ids: &[va::VASurfaceID], picture: &Picture<'_>, slice: &Slice<'_>, list_0: &[RefPic]) -> Result<BufferType, String> {
    let (header, table) = (&slice.header, &slice.header.pred_weight_table);
    let p_slice = header.slice_type.is_p();
    let list_0 = va_references::<VA_LIST_ENTRIES>(ids, list_0)?;
    // Explicit weights exist only for P slices here (no B slices in the subset).
    let weighted = picture.pps.weighted_pred_flag && p_slice;
    let size = u32::try_from(slice.nalu.size).map_err(|_| "slice larger than 4 GiB")?;
    let parameters = va::SliceParameterBufferH264::new(
        size,
        0,
        va::VA_SLICE_DATA_FLAG_ALL,
        u16::try_from(header.header_bit_size).map_err(|_| "slice header too long")?,
        u16::try_from(header.first_mb_in_slice).map_err(|_| "first_mb_in_slice out of range")?,
        header.slice_type as u8,
        u8::from(header.direct_spatial_mv_pred_flag),
        header.num_ref_idx_l0_active_minus1,
        header.num_ref_idx_l1_active_minus1,
        header.cabac_init_idc,
        header.slice_qp_delta,
        header.disable_deblocking_filter_idc,
        header.slice_alpha_c0_offset_div2,
        header.slice_beta_offset_div2,
        list_0,
        va_references::<VA_LIST_ENTRIES>(ids, &[])?,
        table.luma_log2_weight_denom,
        table.chroma_log2_weight_denom,
        u8::from(weighted),
        if weighted { table.luma_weight_l0 } else { [0; VA_LIST_ENTRIES] },
        if weighted { table.luma_offset_l0.map(i16::from) } else { [0; VA_LIST_ENTRIES] },
        u8::from(weighted),
        if weighted { table.chroma_weight_l0 } else { [[0; 2]; VA_LIST_ENTRIES] },
        if weighted { table.chroma_offset_l0.map(|pair| pair.map(i16::from)) } else { [[0; 2]; VA_LIST_ENTRIES] },
        0,
        [0; VA_LIST_ENTRIES],
        [0; VA_LIST_ENTRIES],
        0,
        [[0; 2]; VA_LIST_ENTRIES],
        [[0; 2]; VA_LIST_ENTRIES],
    );
    Ok(BufferType::SliceParameter(SliceParameter::H264(parameters)))
}

// SAFETY: `Va` owns its `Rc<Display>`, the `Rc<Context>`, the surfaces and the `Config` (each
// holding an `Rc<Display>` clone) privately: no method returns or lends them, `open` hands
// out the whole `Va` (moved, with every clone inside it), and `decode` drops the `va::Picture`
// job (its `Rc<Context>` clone) before it returns. Of the `Picture` it reads the parameter
// sets through `&` and keeps no `Rc` of them.
unsafe impl Backend for Va {
    fn decode(&mut self, picture: &Picture<'_>, out: &mut Yuv420Frame) -> Result<(), String> {
        if picture.new_sequence || self.sequence.is_none() {
            self.new_sequence(&picture.sps)?;
        }
        let sequence = self.sequence.as_mut().ok_or("no surfaces")?;
        let (coded, visible, slot) = (sequence.coded, sequence.visible, picture.current.slot);
        let mut buffers = vec![picture_parameters(&sequence.ids, picture)?, scaling_lists(&picture.pps)];
        for (slice, list_0) in picture.slices.iter().zip(&picture.lists) {
            buffers.push(slice_parameters(&sequence.ids, picture, slice, list_0)?);
            buffers.push(BufferType::SliceData(slice.nalu.as_ref().to_vec()));
        }
        let surface = sequence.surfaces.get_mut(slot).and_then(Option::take).ok_or("the picture has no free surface")?;
        let mut job = va::Picture::new(0, Rc::clone(&sequence.context), surface);
        for buffer in buffers {
            job.add_buffer(sequence.context.create_buffer(buffer).map_err(|e| e.to_string())?);
        }
        // A failure below loses the surface with the job: the decoder is given up anyway.
        let job = job.begin().map_err(|e| e.to_string())?;
        let job = job.render().map_err(|e| e.to_string())?;
        let job = job.end().map_err(|e| e.to_string())?;
        let mut job = job.sync().map_err(|(e, _)| e.to_string())?;
        let result = self.read_back(&mut job, coded, visible, out);
        let surface = job.take_surface().map_err(|_| "the decoded surface is still in use")?;
        if let Some(entry) = self.sequence.as_mut().and_then(|sequence| sequence.surfaces.get_mut(slot)) {
            *entry = Some(surface);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::super::HardwareDecoder;
    use super::super::stream::tests::{HIGH_64X64, REFS3_64X64, access_units};
    use super::super::tests::openh264_pictures;
    use super::*;
    use crate::session::h264::{Health, SoftwareDecoder};
    use cros_codecs::codec::h264::parser::SpsBuilder;
    use ironrdp_egfx::decode::H264Decoder;

    #[test]
    fn the_scaling_lists_go_from_zig_zag_to_raster_order() {
        let zigzag: [u8; 16] = std::array::from_fn(|i| i as u8);
        assert_eq!(raster(&zigzag, &ZIGZAG_4X4), [0, 1, 5, 6, 2, 4, 7, 12, 3, 8, 11, 13, 9, 10, 14, 15]);
        let mut seen = ZIGZAG_8X8;
        seen.sort_unstable();
        assert!(seen.iter().copied().eq(0..64), "every position exactly once");
    }

    #[test]
    fn profiles_outside_the_subset_are_refused() {
        let units = access_units(HIGH_64X64);
        let mut stream = super::super::stream::Stream::default();
        let picture = stream.picture(units[0]).expect("key frame");
        assert_eq!(va_profile(&picture.sps), Ok(va::VAProfile::VAProfileH264High));
        const PROFILE_EXTENDED: u8 = 88;
        const PROFILE_HIGH_10: u8 = 110;
        for refused in [PROFILE_EXTENDED, PROFILE_HIGH_10] {
            let mut sps = Rc::try_unwrap(SpsBuilder::new().build()).expect("the only reference");
            sps.profile_idc = refused;
            assert!(va_profile(&sps).is_err(), "profile_idc {refused}");
        }
    }

    #[test]
    fn references_are_padded_with_invalid_pictures_and_checked_against_the_surfaces() {
        let pic = RefPic { slot: 1, frame_num: 7, poc: 14 };
        assert!(va_references::<VA_REFERENCE_FRAMES>(&[10, 11], &[pic]).is_ok());
        assert!(va_references::<VA_REFERENCE_FRAMES>(&[10], &[pic]).is_err(), "slot 1 of one surface");
    }

    /// Decodes `units` with VA-API and with OpenH264 and compares the planes. H.264 decoding
    /// is exact: they must be equal byte for byte.
    fn same_as_software(units: &[&[u8]]) {
        let (backend, driver) = Va::open().expect("a render node that decodes H.264");
        eprintln!("VA-API: {driver}");
        let mut hardware = HardwareDecoder::new(backend, Health::default());
        let mut software = SoftwareDecoder::open(Health::default()).expect("the system OpenH264 decoder (apk add openh264)");
        for (i, unit) in units.iter().enumerate() {
            let (hard, soft) = (hardware.decode_yuv420(unit).expect("VA-API picture"), software.decode_yuv420(unit).expect("OpenH264 picture"));
            assert_eq!((hard.width(), hard.height()), (soft.width(), soft.height()), "picture {i}");
            for row in 0..usize::from(soft.height()) {
                assert_eq!(hard.luma_row(row), soft.luma_row(row), "picture {i} luma row {row}");
            }
            for row in 0..usize::from(soft.height()) / 2 {
                assert_eq!(hard.u_row(row), soft.u_row(row), "picture {i} U row {row}");
                assert_eq!(hard.v_row(row), soft.v_row(row), "picture {i} V row {row}");
            }
        }
    }

    /// The three tests below need a GPU with VA-API (not there in the container or in QEMU):
    /// run them with `cargo test -- --ignored va_decodes` on real hardware.
    #[test]
    #[ignore = "needs a GPU that decodes H.264 with VA-API"]
    fn va_decodes_the_high_profile_fixture_exactly_like_the_software_decoder() {
        same_as_software(&access_units(HIGH_64X64));
    }

    #[test]
    #[ignore = "needs a GPU that decodes H.264 with VA-API"]
    fn va_decodes_reordered_reference_lists_exactly_like_the_software_decoder() {
        same_as_software(&access_units(REFS3_64X64));
    }

    #[test]
    #[ignore = "needs a GPU that decodes H.264 with VA-API"]
    fn va_decodes_pictures_from_the_openh264_encoder_exactly_like_the_software_decoder() {
        let pictures = openh264_pictures();
        same_as_software(&pictures.iter().map(Vec::as_slice).collect::<Vec<_>>());
    }
}
