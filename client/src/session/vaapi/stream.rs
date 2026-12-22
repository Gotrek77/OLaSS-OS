// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! From one H.264 access unit (Annex B) to the picture a stateless hardware decoder needs:
//! the parsed headers, the slot to decode into and the reference pictures.
//!
//! The headers are parsed by `cros-codecs` (ChromeOS). What a hardware decoder does not do by
//! itself is kept here, for a deliberately small subset of H.264: progressive 4:2:0 8-bit
//! pictures, I and P slices, short-term references with the sliding window, reordered when
//! a slice asks for it. This is what screen encoders send (gnome-remote-desktop: High
//! profile, one reference, no B pictures; OpenH264 and x264 reorder their lists).
//! Everything else is `Unsupported`: the session then goes on with the software decoder.
//! The bytes come from the network: no input may panic.

use cros_codecs::codec::h264::parser::{Nalu, NaluType, Parser, Pps, Slice, SliceHeader, Sps};
use std::io::Cursor;
use std::rc::Rc;

/// Largest coded side accepted, in pixels: 4096 covers every screen the stick drives and keeps
/// the surfaces asked to the GPU bounded whatever the stream says.
pub const MAX_CODED_SIDE: u32 = 4096;
/// H.264 allows up to 16 reference frames (A.3.1); the SPS says how many the stream uses.
pub const MAX_REFERENCE_FRAMES: usize = 16;
/// Entries of a reference list (num_ref_idx_l0_active_minus1 is at most 31).
pub const MAX_LIST_ENTRIES: usize = 32;
/// Slices of one picture. A parsed slice takes about 1 KB while its NAL unit can be a few
/// bytes: without a bound a 64 MiB message would ask for gigabytes. With the header parsed
/// from `MAX_SLICE_HEADER_BYTES` at most, a hostile slice still takes up to about 64 KiB, so
/// one picture stays below about 16 MiB. 256 is far above what screen encoders send
/// (gnome-remote-desktop and x264 send one, OpenH264 a few per picture).
pub const MAX_SLICES: usize = 256;
/// Bytes of a slice NAL unit the header parser sees. `cros-codecs` keeps every list
/// modification and marking operation it reads, at 16 bytes each for as little as 2 bits of
/// input: given a whole 64 MiB NAL unit it would ask for gigabytes. A legitimate header is
/// below 512 bytes (32 list modifications and a 32-entry weight table at their longest codes);
/// the slice data handed to the GPU is still the whole NAL unit.
pub const MAX_SLICE_HEADER_BYTES: usize = 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum StreamError {
    /// Broken or truncated data.
    Invalid(String),
    /// Valid H.264 outside the subset decoded in hardware.
    Unsupported(&'static str),
}

impl std::fmt::Display for StreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StreamError::Invalid(why) => write!(f, "invalid H.264: {why}"),
            StreamError::Unsupported(what) => write!(f, "H.264 not decoded in hardware: {what}"),
        }
    }
}

/// A decoded picture kept as reference, or the one being decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefPic {
    /// Index of the surface that holds the picture, below `slots_for(sps)`.
    pub slot: usize,
    pub frame_num: u16,
    /// Picture order count (top and bottom are the same for the frames of the subset).
    pub poc: i32,
}

/// Everything needed to decode one picture.
pub struct Picture<'a> {
    pub sps: Rc<Sps>,
    pub pps: Rc<Pps>,
    /// The slices of the picture, in stream order; each keeps its NAL unit.
    pub slices: Vec<Slice<'a>>,
    pub current: RefPic,
    /// The picture will be used as reference by later ones.
    pub is_reference: bool,
    /// The short-term references, newest first: the initial order of list 0 (8.2.4.2.1).
    pub refs: Vec<RefPic>,
    /// List 0 of each slice, in the order of `slices`: `refs` cut to the references the
    /// slice uses, reordered as the slice asks (8.2.4.3.1). Empty for an I slice.
    pub lists: Vec<Vec<RefPic>>,
    /// First picture decoded with this SPS: the decoder must (re)create its surfaces.
    pub new_sequence: bool,
}

/// Surfaces the decoder needs for a stream: its references plus the picture being decoded.
pub fn slots_for(sps: &Sps) -> usize {
    usize::from(sps.max_num_ref_frames).clamp(1, MAX_REFERENCE_FRAMES) + 1
}

/// Decoding state that survives from one picture to the next.
#[derive(Default)]
pub struct Stream {
    parser: Parser,
    /// Reference pictures, oldest first.
    dpb: Vec<RefPic>,
    sequence: Option<Rc<Sps>>,
    order: OrderCount,
}

/// State of the picture order count (8.2.1), for types 0 and 2.
#[derive(Default)]
struct OrderCount {
    prev_msb: i32,
    prev_lsb: i32,
    prev_frame_num: u32,
    frame_num_offset: u32,
}

impl OrderCount {
    fn next(&mut self, sps: &Sps, header: &SliceHeader, idr: bool, is_reference: bool) -> Result<i32, StreamError> {
        match sps.pic_order_cnt_type {
            0 => Ok(self.type_0(sps, header, idr, is_reference)),
            2 => Ok(self.type_2(sps, header, idr, is_reference)),
            _ => Err(StreamError::Unsupported("picture order count type 1")),
        }
    }

    /// 8.2.1.1, for frames.
    fn type_0(&mut self, sps: &Sps, header: &SliceHeader, idr: bool, is_reference: bool) -> i32 {
        if idr {
            (self.prev_msb, self.prev_lsb) = (0, 0);
        }
        let max_lsb = 1i32 << (u32::from(sps.log2_max_pic_order_cnt_lsb_minus4.min(12)) + 4);
        let lsb = i32::from(header.pic_order_cnt_lsb);
        let msb = if lsb < self.prev_lsb && self.prev_lsb - lsb >= max_lsb / 2 {
            self.prev_msb.saturating_add(max_lsb)
        } else if lsb > self.prev_lsb && lsb - self.prev_lsb > max_lsb / 2 {
            self.prev_msb.saturating_sub(max_lsb)
        } else {
            self.prev_msb
        };
        if is_reference {
            (self.prev_msb, self.prev_lsb) = (msb, lsb);
        }
        msb.saturating_add(lsb)
    }

    /// 8.2.1.3, for frames: the output order is the decoding order.
    fn type_2(&mut self, sps: &Sps, header: &SliceHeader, idr: bool, is_reference: bool) -> i32 {
        let frame_num = u32::from(header.frame_num);
        self.frame_num_offset = match (idr, self.prev_frame_num > frame_num) {
            (true, _) => 0,
            (false, true) => self.frame_num_offset.saturating_add(sps.max_frame_num()),
            (false, false) => self.frame_num_offset,
        };
        self.prev_frame_num = frame_num;
        let count = self.frame_num_offset.saturating_add(frame_num).saturating_mul(2);
        let count = if idr || is_reference { count } else { count.saturating_sub(1) };
        i32::try_from(count).unwrap_or(i32::MAX)
    }
}

fn check_sequence(sps: &Sps) -> Result<(), StreamError> {
    if !sps.frame_mbs_only_flag {
        return Err(StreamError::Unsupported("interlaced video"));
    }
    if sps.chroma_format_idc != 1 || sps.bit_depth_luma_minus8 != 0 || sps.bit_depth_chroma_minus8 != 0 {
        return Err(StreamError::Unsupported("not 4:2:0 with 8 bits per sample"));
    }
    // Missing frame numbers would need placeholder references (8.2.5.2), not kept here.
    if sps.gaps_in_frame_num_value_allowed_flag {
        return Err(StreamError::Unsupported("gaps in frame_num"));
    }
    if sps.width() == 0 || sps.height() == 0 || sps.width() > MAX_CODED_SIDE || sps.height() > MAX_CODED_SIDE {
        return Err(StreamError::Unsupported("picture size out of range"));
    }
    // The picture is read back from the top left corner of the surface.
    let visible = sps.visible_rectangle();
    if visible.min.x != 0 || visible.min.y != 0 {
        return Err(StreamError::Unsupported("cropping from the left or the top"));
    }
    if visible.max.x == 0 || visible.max.y == 0 {
        return Err(StreamError::Unsupported("nothing left visible after cropping"));
    }
    Ok(())
}

fn check_slice(header: &SliceHeader, pps: &Pps, idr: bool) -> Result<(), StreamError> {
    if !(header.slice_type.is_i() || header.slice_type.is_p()) {
        return Err(StreamError::Unsupported("B, SP or SI slice"));
    }
    if idr && !header.slice_type.is_i() {
        return Err(StreamError::Invalid("IDR picture with a slice that is not I".into()));
    }
    if header.field_pic_flag {
        return Err(StreamError::Unsupported("field picture"));
    }
    if pps.num_slice_groups_minus1 != 0 {
        return Err(StreamError::Unsupported("slice groups"));
    }
    let marking = &header.dec_ref_pic_marking;
    if marking.adaptive_ref_pic_marking_mode_flag || marking.long_term_reference_flag {
        return Err(StreamError::Unsupported("long-term or adaptive reference marking"));
    }
    Ok(())
}

/// PicNum of a short-term reference frame, seen from the picture `frame_num` (8.2.4.1): a
/// frame_num larger than the current one wrapped around.
fn pic_num(r: &RefPic, frame_num: u16, max_frame_num: u32) -> i64 {
    let n = i64::from(r.frame_num);
    if r.frame_num > frame_num { n - i64::from(max_frame_num) } else { n }
}

/// modification_of_pic_nums_idc (table 7-7): subtract or add a PicNum difference, or stop.
const MODIFY_SUBTRACT: u8 = 0;
const MODIFY_ADD: u8 = 1;
const MODIFY_END: u8 = 3;

/// List 0 of a P slice (8.2.4.3.1): `active` entries, at first the newest references (fewer
/// when the stream has not sent that many yet); then each picture a change names
/// (`(idc, abs_diff_pic_num_minus1)`) is put at the next position from the front and leaves
/// the place it had further down. A picture may be named twice (x264 does, to give one
/// reference two prediction weights). The result has no empty entries.
fn reorder(refs: &[RefPic], changes: &[(u8, u32)], active: usize, frame_num: u16, max_frame_num: u32) -> Result<Vec<RefPic>, StreamError> {
    if active > MAX_LIST_ENTRIES {
        return Err(StreamError::Invalid("more than 32 references in a list".into()));
    }
    let (current, max) = (i64::from(frame_num), i64::from(max_frame_num));
    let mut list: Vec<Option<RefPic>> = refs.iter().copied().map(Some).chain(std::iter::repeat(None)).take(active).collect();
    let mut predicted = current;
    for (index, (idc, diff)) in changes.iter().enumerate() {
        let diff = i64::from(*diff) + 1;
        predicted = match *idc {
            MODIFY_SUBTRACT if predicted - diff < 0 => predicted - diff + max,
            MODIFY_SUBTRACT => predicted - diff,
            MODIFY_ADD if predicted + diff >= max => predicted + diff - max,
            MODIFY_ADD => predicted + diff,
            MODIFY_END => break,
            _ => return Err(StreamError::Unsupported("long-term reference in a list modification")),
        };
        let wanted = if predicted > current { predicted - max } else { predicted };
        let named = refs.iter().find(|r| pic_num(r, frame_num, max_frame_num) == wanted);
        let picture = *named.ok_or_else(|| StreamError::Invalid("a list modification names a missing picture".into()))?;
        if index >= active {
            return Err(StreamError::Invalid("more list modifications than list entries".into()));
        }
        list.insert(index, Some(picture));
        if let Some(later) = list.iter().skip(index + 1).position(|r| r.is_some_and(|r| r.slot == picture.slot)) {
            list.remove(index + 1 + later);
        }
        list.truncate(active);
    }
    // Empty entries can only be at the end: the slice must not use them.
    let list: Vec<RefPic> = list.into_iter().flatten().collect();
    if list.is_empty() {
        return Err(StreamError::Invalid("a P slice without a reference picture".into()));
    }
    Ok(list)
}

fn slice_list(header: &SliceHeader, refs: &[RefPic], frame_num: u16, max_frame_num: u32) -> Result<Vec<RefPic>, StreamError> {
    if !header.slice_type.is_p() {
        return Ok(Vec::new());
    }
    let changes: Vec<(u8, u32)> = if header.ref_pic_list_modification_flag_l0 {
        // One change more than the longest list: `reorder` refuses it without copying the rest.
        let changes = header.ref_pic_list_modification_l0.iter().take(MAX_LIST_ENTRIES + 1);
        changes.map(|c| (c.modification_of_pic_nums_idc, c.abs_diff_pic_num_minus1)).collect()
    } else {
        Vec::new()
    };
    reorder(refs, &changes, usize::from(header.num_ref_idx_l0_active_minus1) + 1, frame_num, max_frame_num)
}

/// The header of a slice parsed from its first `limit` bytes at most, with the whole NAL unit.
/// A header that does not fit in them is `Unsupported`, like any stream outside the subset.
fn parse_slice<'a>(parser: &Parser, nalu: Nalu<'a>, limit: usize) -> Result<Slice<'a>, StreamError> {
    if nalu.size <= limit {
        return parser.parse_slice_header(nalu).map_err(StreamError::Invalid);
    }
    // `data` starts at the start code, `offset` bytes before the NAL unit. The header's bit
    // size counts from the start of the NAL unit, so it is the same on the prefix.
    let prefix = nalu.data.get(..nalu.offset + limit).ok_or_else(|| StreamError::Invalid("slice shorter than its size".into()))?;
    let head = Nalu::next(&mut Cursor::new(prefix)).map_err(StreamError::Invalid)?;
    let header = parser.parse_slice_header(head).map(|slice| slice.header);
    let header = header.map_err(|_| StreamError::Unsupported("slice header longer than MAX_SLICE_HEADER_BYTES"))?;
    Ok(Slice { header, nalu })
}

/// The first slice, once every slice is seen to belong to the same picture as it.
fn one_picture<'s, 'a>(slices: &'s [Slice<'a>]) -> Result<&'s Slice<'a>, StreamError> {
    let first = slices.first().ok_or_else(|| StreamError::Invalid("access unit without a slice".into()))?;
    let (nalu, header) = (&first.nalu.header, &first.header);
    let other_picture = |s: &Slice<'_>| {
        s.header.frame_num != header.frame_num
            || s.header.pic_parameter_set_id != header.pic_parameter_set_id
            || s.nalu.header.idr_pic_flag != nalu.idr_pic_flag
            || (s.nalu.header.ref_idc != 0) != (nalu.ref_idc != 0)
    };
    if slices.iter().any(other_picture) {
        return Err(StreamError::Unsupported("more than one picture in an access unit"));
    }
    Ok(first)
}

impl Stream {
    /// Forgets the stream: the next picture must be a key frame with its parameter sets.
    pub fn reset(&mut self) {
        *self = Stream::default();
    }

    /// Parses one access unit and returns the picture to decode. The parameter sets and the
    /// picture order count move on here; the references only with `decoded`, after the
    /// hardware accepted the picture. After an error the stream must be given up or `reset`.
    pub fn picture<'a>(&mut self, annex_b: &'a [u8]) -> Result<Picture<'a>, StreamError> {
        let slices = self.slices(annex_b)?;
        let first = one_picture(&slices)?;
        let idr = first.nalu.header.idr_pic_flag;
        let is_reference = first.nalu.header.ref_idc != 0;
        let (pps_id, frame_num) = (first.header.pic_parameter_set_id, first.header.frame_num);
        let pps = Rc::clone(self.parser.get_pps(pps_id).ok_or_else(|| StreamError::Invalid("slice without its PPS".into()))?);
        let sps = Rc::clone(&pps.sps);
        check_sequence(&sps)?;
        for slice in &slices {
            check_slice(&slice.header, &pps, idr)?;
        }
        let new_sequence = self.sequence.as_ref() != Some(&sps);
        if new_sequence && !idr {
            return Err(StreamError::Invalid("the stream does not start with a key frame".into()));
        }
        let refs = if idr { Vec::new() } else { self.list_0(frame_num, sps.max_frame_num()) };
        let lists = slices.iter().map(|s| slice_list(&s.header, &refs, frame_num, sps.max_frame_num())).collect::<Result<Vec<_>, _>>()?;
        let poc = self.order.next(&sps, &first.header, idr, is_reference)?;
        let slot = self.free_slot(idr, slots_for(&sps))?;
        Ok(Picture { sps, pps, slices, current: RefPic { slot, frame_num, poc }, is_reference, refs, lists, new_sequence })
    }

    /// The picture was decoded: it becomes a reference if the stream says so (8.2.5.3).
    pub fn decoded(&mut self, picture: &Picture<'_>) {
        let idr = picture.slices.first().is_some_and(|s| s.nalu.header.idr_pic_flag);
        if idr {
            self.dpb.clear();
        }
        self.sequence = Some(Rc::clone(&picture.sps));
        if !picture.is_reference {
            return;
        }
        let capacity = slots_for(&picture.sps) - 1;
        while self.dpb.len() >= capacity {
            self.dpb.remove(0);
        }
        self.dpb.push(picture.current);
    }

    fn slices<'a>(&mut self, annex_b: &'a [u8]) -> Result<Vec<Slice<'a>>, StreamError> {
        let mut cursor = Cursor::new(annex_b);
        let mut slices = Vec::new();
        while let Ok(nalu) = Nalu::next(&mut cursor) {
            match nalu.header.type_ {
                NaluType::Sps => {
                    self.parser.parse_sps(&nalu).map_err(StreamError::Invalid)?;
                }
                NaluType::Pps => {
                    self.parser.parse_pps(&nalu).map_err(StreamError::Invalid)?;
                }
                NaluType::Slice | NaluType::SliceIdr => {
                    if slices.len() == MAX_SLICES {
                        return Err(StreamError::Unsupported("too many slices in a picture"));
                    }
                    slices.push(parse_slice(&self.parser, nalu, MAX_SLICE_HEADER_BYTES)?);
                }
                NaluType::SliceDpa | NaluType::SliceDpb | NaluType::SliceDpc => {
                    return Err(StreamError::Unsupported("data partitioning"));
                }
                // Delimiters, SEI, filler: nothing to decode.
                _ => {}
            }
        }
        Ok(slices)
    }

    /// References ordered by descending PicNum (8.2.4.2.1).
    fn list_0(&self, frame_num: u16, max_frame_num: u32) -> Vec<RefPic> {
        let mut refs = self.dpb.clone();
        refs.sort_by_key(|r| std::cmp::Reverse(pic_num(r, frame_num, max_frame_num)));
        refs
    }

    fn free_slot(&self, idr: bool, slots: usize) -> Result<usize, StreamError> {
        if idr {
            return Ok(0);
        }
        (0..slots)
            .find(|slot| self.dpb.iter().all(|r| r.slot != *slot))
            .ok_or_else(|| StreamError::Invalid("more references than the stream declared".into()))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 4 pictures of 64x64 (FFmpeg's `testsrc2`) from x264: High profile, CABAC, one reference,
    /// no B pictures, sliding window. The kind of stream gnome-remote-desktop sends.
    pub const HIGH_64X64: &[u8] = include_bytes!("../../../tests/data/high-64x64.h264");
    /// The same pictures from FFmpeg's VA-API encoder (Intel), which drops its references
    /// with memory management commands: valid H.264 outside the subset.
    pub const MMCO_64X64: &[u8] = include_bytes!("../../../tests/data/mmco-64x64.h264");
    /// 8 pictures from x264 with three references: its P slices reorder list 0.
    pub const REFS3_64X64: &[u8] = include_bytes!("../../../tests/data/refs3-64x64.h264");

    /// The access units of an Annex B stream. A unit ends where, after a slice, comes a NAL
    /// unit that is not a slice or a slice that starts a picture (first_mb_in_slice = 0, which
    /// is a single 1 bit right after the NAL header).
    pub fn access_units(stream: &[u8]) -> Vec<&[u8]> {
        let mut cursor = Cursor::new(stream);
        let (mut starts, mut has_slice) = (vec![0usize], false);
        while let Ok(nalu) = Nalu::next(&mut cursor) {
            let slice = matches!(nalu.header.type_, NaluType::Slice | NaluType::SliceIdr);
            let first = nalu.as_ref().get(1).is_some_and(|b| b & 0x80 != 0);
            if has_slice && (!slice || first) {
                // `next` leaves the cursor on the NAL header. Back over the start code:
                // 00 00 01, with one more 00 in front if there.
                let code = cursor.position() as usize - 3;
                starts.push(if code > 0 && stream[code - 1] == 0 { code - 1 } else { code });
                has_slice = false;
            }
            has_slice |= slice;
        }
        starts.push(stream.len());
        starts.windows(2).map(|w| &stream[w[0]..w[1]]).collect()
    }

    fn decode_all(stream: &mut Stream, units: &[&[u8]]) -> Vec<(RefPic, Vec<RefPic>, bool)> {
        units
            .iter()
            .map(|unit| {
                let picture = stream.picture(unit).expect("picture");
                stream.decoded(&picture);
                (picture.current, picture.refs.clone(), picture.new_sequence)
            })
            .collect()
    }

    #[test]
    fn the_fixture_is_four_access_units_of_high_profile() {
        let units = access_units(HIGH_64X64);
        assert_eq!(units.len(), 4);
        let mut stream = Stream::default();
        let picture = stream.picture(units[0]).expect("key frame");
        assert_eq!((picture.sps.width(), picture.sps.height(), picture.sps.profile_idc), (64, 64, 100));
        assert!(picture.pps.entropy_coding_mode_flag, "CABAC");
        assert_eq!(slots_for(&picture.sps), usize::from(picture.sps.max_num_ref_frames) + 1);
    }

    #[test]
    fn each_p_picture_refers_to_the_previous_one_and_takes_a_free_slot() {
        let units = access_units(HIGH_64X64);
        let pictures = decode_all(&mut Stream::default(), &units);
        assert!(pictures[0].2, "the key frame starts the sequence");
        assert!(pictures[0].1.is_empty(), "a key frame has no references");
        for i in 1..pictures.len() {
            let (current, refs, new_sequence) = &pictures[i];
            assert!(!new_sequence);
            assert_eq!(refs.first(), Some(&pictures[i - 1].0), "picture {i}");
            assert!(refs.iter().all(|r| r.slot != current.slot), "picture {i} decodes over a reference");
            assert!(current.poc > pictures[i - 1].0.poc, "picture {i}");
        }
    }

    #[test]
    fn a_stream_that_starts_without_a_key_frame_is_refused() {
        let units = access_units(HIGH_64X64);
        let mut stream = Stream::default();
        let key = stream.picture(units[0]).expect("key frame");
        drop(key); // parsed (the parameter sets are known) but never decoded
        assert!(matches!(stream.picture(units[1]), Err(StreamError::Invalid(_))));
    }

    #[test]
    fn adaptive_reference_marking_is_outside_the_subset() {
        let units = access_units(MMCO_64X64);
        let mut stream = Stream::default();
        decode_all(&mut stream, &units[..1]);
        assert_eq!(stream.picture(units[1]).err(), Some(StreamError::Unsupported("long-term or adaptive reference marking")));
    }

    #[test]
    fn a_p_picture_after_a_reset_is_refused() {
        let units = access_units(HIGH_64X64);
        let mut stream = Stream::default();
        decode_all(&mut stream, &units[..2]);
        stream.reset();
        assert!(stream.picture(units[2]).is_err());
    }

    #[test]
    fn the_window_keeps_only_the_references_the_stream_declared() {
        let units = access_units(HIGH_64X64);
        let mut stream = Stream::default();
        decode_all(&mut stream, &units);
        let capacity = slots_for(stream.sequence.as_ref().expect("sequence")) - 1;
        assert!(stream.dpb.len() <= capacity);
        assert_eq!(stream.dpb.last().map(|r| r.frame_num), Some(3));
    }

    #[test]
    fn list_0_is_newest_first_across_a_frame_num_wrap() {
        let pic = |slot, frame_num| RefPic { slot, frame_num, poc: 0 };
        let stream = Stream { dpb: vec![pic(0, 14), pic(1, 15), pic(2, 0)], ..Stream::default() };
        let order: Vec<u16> = stream.list_0(1, 16).iter().map(|r| r.frame_num).collect();
        assert_eq!(order, [0, 15, 14]);
    }

    #[test]
    fn a_slice_can_move_any_reference_to_the_front_of_its_list() {
        let pic = |slot, frame_num| RefPic { slot, frame_num, poc: 0 };
        let refs = [pic(0, 5), pic(1, 4), pic(2, 3)]; // seen from picture 6
        let order = |changes: &[(u8, u32)], active| reorder(&refs, changes, active, 6, 16).map(|l| l.iter().map(|r| r.frame_num).collect::<Vec<_>>());
        assert_eq!(order(&[], 3), Ok(vec![5, 4, 3]));
        assert_eq!(order(&[], 1), Ok(vec![5]), "only the references the slice uses");
        assert_eq!(order(&[(MODIFY_SUBTRACT, 1)], 3), Ok(vec![4, 5, 3]), "6 - 2 = picture 4 first");
        assert_eq!(order(&[(MODIFY_SUBTRACT, 1), (MODIFY_SUBTRACT, 0)], 3), Ok(vec![4, 3, 5]), "then 4 - 1 = picture 3");
        assert_eq!(order(&[(MODIFY_SUBTRACT, 2), (MODIFY_ADD, 0)], 3), Ok(vec![3, 4, 5]), "3, then 3 + 1");
        assert_eq!(order(&[(MODIFY_SUBTRACT, 2), (MODIFY_END, 0), (MODIFY_SUBTRACT, 0)], 1), Ok(vec![3]), "a picture beyond the cut, and nothing after the end");
        assert!(matches!(order(&[(MODIFY_SUBTRACT, 7)], 3), Err(StreamError::Invalid(_))), "picture 14 is not there");
        assert_eq!(order(&[(2, 0)], 3), Err(StreamError::Unsupported("long-term reference in a list modification")));
        assert_eq!(order(&[], 4), Ok(vec![5, 4, 3]), "four references declared, three there yet");
        assert_eq!(order(&[(MODIFY_SUBTRACT, 0), (MODIFY_SUBTRACT, 15), (MODIFY_SUBTRACT, 0)], 4), Ok(vec![5, 5, 4, 3]), "the same picture twice");
        assert!(matches!(order(&[(MODIFY_SUBTRACT, 0), (MODIFY_SUBTRACT, 15)], 1), Err(StreamError::Invalid(_))), "two changes, one entry");
        assert!(matches!(order(&[], 33), Err(StreamError::Invalid(_))));
        assert!(matches!(reorder(&[], &[], 1, 6, 16), Err(StreamError::Invalid(_))), "a P slice needs one reference");
    }

    #[test]
    fn list_modifications_wrap_around_with_frame_num() {
        let pic = |slot, frame_num| RefPic { slot, frame_num, poc: 0 };
        let refs = [pic(0, 0), pic(1, 15), pic(2, 14)]; // seen from picture 1, MaxFrameNum 16
        let list = reorder(&refs, &[(MODIFY_SUBTRACT, 1)], 3, 1, 16).expect("list");
        assert_eq!(list.iter().map(|r| r.frame_num).collect::<Vec<_>>(), [15, 0, 14], "1 - 2 wraps to picture 15");
    }

    #[test]
    fn the_three_reference_fixture_reorders_its_lists() {
        let units = access_units(REFS3_64X64);
        assert_eq!(units.len(), 8);
        let mut stream = Stream::default();
        let (mut reordered, mut most) = (0, 0);
        for unit in units {
            let picture = stream.picture(unit).expect("picture");
            for (slice, list) in picture.slices.iter().zip(&picture.lists) {
                assert_eq!(list.is_empty(), !slice.header.slice_type.is_p());
                reordered += usize::from(list.iter().ne(picture.refs.iter().take(list.len())));
                most = most.max(list.len());
            }
            stream.decoded(&picture);
        }
        assert!(most > 1, "more than one reference in use");
        assert!(reordered > 0, "at least one slice changed the order of its list");
    }

    #[test]
    fn picture_order_count_type_0_follows_the_lsb_across_its_wrap() {
        use cros_codecs::codec::h264::parser::{PpsBuilder, SliceHeaderBuilder, SpsBuilder};
        let sps = SpsBuilder::new().pic_order_cnt_type(0).max_pic_order_cnt_lsb(16).build();
        let pps = PpsBuilder::new(Rc::clone(&sps)).build();
        let mut order = OrderCount::default();
        let mut next = |lsb: u16, idr: bool| {
            let header = SliceHeaderBuilder::new(&pps).pic_order_cnt_lsb(lsb).build();
            order.next(&sps, &header, idr, true).expect("type 0")
        };
        let counts: Vec<i32> = [(0, true), (6, false), (12, false), (2, false), (8, false)].map(|(lsb, idr)| next(lsb, idr)).to_vec();
        assert_eq!(counts, [0, 6, 12, 18, 24], "the lsb wrapped from 12 to 2: one period of 16 further");
        assert_eq!(next(4, true), 4, "a key frame starts again");
    }

    #[test]
    fn picture_order_count_type_1_is_outside_the_subset() {
        use cros_codecs::codec::h264::parser::{PpsBuilder, SliceHeaderBuilder, SpsBuilder};
        let sps = SpsBuilder::new().pic_order_cnt_type(1).build();
        let header = SliceHeaderBuilder::new(&PpsBuilder::new(Rc::clone(&sps)).build()).build();
        assert_eq!(OrderCount::default().next(&sps, &header, true, true), Err(StreamError::Unsupported("picture order count type 1")));
    }

    /// The key frame of `HIGH_64X64` split at its slice: the parameter sets, and the slice NAL
    /// unit with its start code (00 00 01 65).
    fn key_frame_parts() -> (&'static [u8], &'static [u8]) {
        let unit = access_units(HIGH_64X64)[0];
        let at = unit.windows(4).position(|w| w == [0, 0, 1, 0x65]).expect("the IDR slice");
        unit.split_at(at)
    }

    fn key_frame_with_slices(slices: &[&[u8]]) -> Vec<u8> {
        let (headers, _) = key_frame_parts();
        let mut unit = headers.to_vec();
        slices.iter().for_each(|s| unit.extend_from_slice(s));
        unit
    }

    #[test]
    fn a_picture_may_have_up_to_max_slices_and_no_more() {
        let (_, slice) = key_frame_parts();
        let most = key_frame_with_slices(&vec![slice; MAX_SLICES]);
        assert!(Stream::default().picture(&most).is_ok());
        let too_many = key_frame_with_slices(&vec![slice; MAX_SLICES + 1]);
        assert_eq!(Stream::default().picture(&too_many).err(), Some(StreamError::Unsupported("too many slices in a picture")));
    }

    #[test]
    fn the_slices_of_a_picture_agree_on_idr_and_reference() {
        let expected = Some(StreamError::Unsupported("more than one picture in an access unit"));
        // The key frame's slice again with nal_ref_idc 0 (NAL header 0x65 → 0x05).
        let (_, slice) = key_frame_parts();
        let mut not_reference = slice.to_vec();
        not_reference[3] = 0x05;
        assert_eq!(Stream::default().picture(&key_frame_with_slices(&[slice, &not_reference])).err(), expected);
        // An IDR slice next to a non-IDR one: flipping the NAL type shifts the bits of the
        // header (idr_pic_id), so the flag is changed on the parsed slice.
        let unit = key_frame_with_slices(&[slice, slice]);
        let mut slices = Stream::default().slices(&unit).expect("two slices");
        assert!(one_picture(&slices).is_ok());
        slices[1].nalu.header.idr_pic_flag = false;
        assert_eq!(one_picture(&slices).err(), expected);
    }

    #[test]
    fn rubbish_and_truncated_data_are_errors_and_never_panic() {
        let units = access_units(HIGH_64X64);
        let mut stream = Stream::default();
        assert!(stream.picture(&[]).is_err());
        assert!(stream.picture(&[0, 0, 0, 1, 0x65, 0xff, 0xff]).is_err());
        assert!(stream.picture(&[0xff; 64]).is_err());
        for cut in 0..units[0].len() {
            // Any result is fine; reaching the end of the loop is the assertion.
            let _ = Stream::default().picture(&units[0][..cut]);
        }
        for i in 0..units[1].len() {
            let mut broken = units[1].to_vec();
            broken[i] ^= 0xff;
            let mut stream = Stream::default();
            decode_all(&mut stream, &units[..1]);
            let _ = stream.picture(&broken);
        }
    }

    #[test]
    fn a_slice_header_parsed_from_a_prefix_is_the_one_parsed_from_the_whole_unit() {
        const SHORT_PREFIX: usize = 64;
        let mut cut = 0;
        for fixture in [HIGH_64X64, REFS3_64X64, MMCO_64X64] {
            let (mut parser, mut cursor) = (Parser::default(), Cursor::new(fixture));
            let mut again = cursor.clone();
            while let Ok(nalu) = Nalu::next(&mut cursor) {
                let copy = Nalu::next(&mut again).expect("the same unit");
                match nalu.header.type_ {
                    NaluType::Sps => drop(parser.parse_sps(&nalu).expect("SPS")),
                    NaluType::Pps => drop(parser.parse_pps(&nalu).expect("PPS")),
                    NaluType::Slice | NaluType::SliceIdr => {
                        cut += usize::from(nalu.size > SHORT_PREFIX);
                        let whole = parser.parse_slice_header(nalu).expect("slice").header;
                        let prefix = parse_slice(&parser, copy, SHORT_PREFIX).expect("slice from its prefix");
                        assert_eq!(prefix.header, whole);
                    }
                    _ => {}
                }
            }
        }
        assert!(cut > 0, "some slices are longer than the prefix");
    }

    #[test]
    fn a_slice_header_that_never_ends_is_refused_after_max_slice_header_bytes() {
        const HOSTILE_TAIL: usize = 16 << 20;
        const QUICKLY: std::time::Duration = std::time::Duration::from_secs(2);
        // A P slice (9B: first_mb_in_slice 0, slice_type 5, PPS 0) whose bits are 1 from there
        // on: past the frame number and the order count, a list modification every 2 bits.
        // Parsed whole, 16 MiB of it would ask for about 1 GiB.
        let mut unit = key_frame_parts().0.to_vec();
        unit.extend_from_slice(&[0, 0, 1, 0x41, 0x9b]);
        unit.resize(unit.len() + HOSTILE_TAIL, 0xff);
        let started = std::time::Instant::now();
        let refused = Stream::default().picture(&unit).err();
        assert_eq!(refused, Some(StreamError::Unsupported("slice header longer than MAX_SLICE_HEADER_BYTES")));
        assert!(started.elapsed() < QUICKLY, "took {:?}", started.elapsed());
    }

    /// A 64x64 SPS of the subset, without the `Rc`, for the checks below.
    fn sequence_64x64() -> Sps {
        use cros_codecs::codec::h264::parser::SpsBuilder;
        let sps = SpsBuilder::new().chroma_format_idc(1).frame_mbs_only_flag(true).resolution(64, 64).build();
        Rc::try_unwrap(sps).expect("the only reference")
    }

    #[test]
    fn cropping_is_accepted_only_from_the_right_and_the_bottom() {
        let crop = |left, right, top, bottom| {
            let mut sps = sequence_64x64();
            sps.frame_cropping_flag = true;
            (sps.frame_crop_left_offset, sps.frame_crop_right_offset) = (left, right);
            (sps.frame_crop_top_offset, sps.frame_crop_bottom_offset) = (top, bottom);
            check_sequence(&sps)
        };
        assert_eq!(check_sequence(&sequence_64x64()), Ok(()));
        assert_eq!(crop(0, 4, 0, 4), Ok(()), "8 pixels off the right and the bottom");
        let shifted = Err(StreamError::Unsupported("cropping from the left or the top"));
        assert_eq!(crop(1, 0, 0, 0), shifted);
        assert_eq!(crop(0, 0, 1, 0), shifted);
        let empty = Err(StreamError::Unsupported("nothing left visible after cropping"));
        assert_eq!(crop(0, 32, 0, 0), empty, "the whole width");
        assert_eq!(crop(0, 0, 0, 32), empty, "the whole height");
    }

    #[test]
    fn gaps_in_frame_num_are_outside_the_subset() {
        let mut sps = sequence_64x64();
        sps.gaps_in_frame_num_value_allowed_flag = true;
        assert_eq!(check_sequence(&sps), Err(StreamError::Unsupported("gaps in frame_num")));
    }
}
