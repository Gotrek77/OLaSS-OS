// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The V4L2 calls the webcam needs, on the `v4l` crate's bindings of <linux/videodev2.h> and
//! its ioctl wrapper. Its higher-level types are not used: they unwrap the device's strings
//! as UTF-8, `expect` known enum values and panic when closing fails, and with
//! `panic = "abort"` a webcam must not be able to end the client (M3 D5).

use super::encode::YUYV_BYTES;
use super::{Mode, SizeIntervals};
use rustix::event::{PollFd, PollFlags, Timespec};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::ptr::NonNull;
use std::time::Duration;
use v4l::v4l_sys::{
    V4L2_BUF_FLAG_ERROR, V4L2_CAP_DEVICE_CAPS, V4L2_CAP_STREAMING, V4L2_CAP_VIDEO_CAPTURE,
    v4l2_buf_type_V4L2_BUF_TYPE_VIDEO_CAPTURE, v4l2_buffer, v4l2_capability, v4l2_field_V4L2_FIELD_NONE, v4l2_fmtdesc,
    v4l2_format, v4l2_fract, v4l2_frmivalenum, v4l2_frmivaltypes_V4L2_FRMIVAL_TYPE_DISCRETE, v4l2_frmsizeenum,
    v4l2_frmsizetypes_V4L2_FRMSIZE_TYPE_DISCRETE, v4l2_memory_V4L2_MEMORY_MMAP, v4l2_requestbuffers, v4l2_streamparm,
};
use v4l::v4l2::vidioc;

/// The YUYV (YUY2) pixel format: `v4l2_fourcc('Y', 'U', 'Y', 'V')`, a macro bindgen skips.
pub(super) const YUYV: u32 = u32::from_le_bytes(*b"YUYV");
/// Bound on every enumeration: a broken driver must not keep the client in a loop.
const MAX_ENUM: u32 = 64;
const CAPTURE: u32 = v4l2_buf_type_V4L2_BUF_TYPE_VIDEO_CAPTURE;
/// Buffers asked of the driver, as FreeRDP does: one being filled, one being read, spares.
const BUFFERS: u32 = 4;
/// Fewest buffers a stream works with.
const MIN_BUFFERS: u32 = 2;

/// One open device node. Closing ignores errors (`File`), unlike `v4l::Device`.
pub(super) struct Node(File);

/// What VIDIOC_QUERYCAP says about a node, its strings still raw.
pub(super) struct Caps {
    /// Single-planar video capture with streaming I/O (not metadata, not output).
    pub capture: bool,
    pub card: [u8; 32],
    pub bus: [u8; 32],
}

/// Where <linux/ioctl.h> puts the argument size in a request (v4l keeps its `_IOC_*` private).
/// On musl the request is a signed `c_int`: the mask drops the sign bits the shift brings in.
const IOC_SIZE_SHIFT: vidioc::_IOC_TYPE = 16;
const IOC_SIZE_MASK: vidioc::_IOC_TYPE = (1 << 14) - 1;

/// Runs one ioctl on `file` with `arg`, the struct the kernel expects for `request`. A request
/// whose encoded size is not that of `T` is refused before the kernel sees it.
fn ioctl<T>(file: &File, request: vidioc::_IOC_TYPE, arg: &mut T) -> io::Result<()> {
    if usize::try_from((request >> IOC_SIZE_SHIFT) & IOC_SIZE_MASK).ok() != Some(std::mem::size_of::<T>()) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    // SAFETY: the size check above guarantees the kernel reads and writes no more than `T`
    // holds; every call below pairs a request with its struct from the same <linux/videodev2.h>
    // (the bindings are generated from it); `arg` is a live, exclusive reference for the call.
    unsafe { v4l::v4l2::ioctl(file.as_raw_fd(), request, std::ptr::from_mut(arg).cast()) }
}

impl Node {
    /// Opens without blocking: a dequeue waits in `poll`, with a timeout.
    pub fn open(path: &Path) -> io::Result<Node> {
        OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(path).map(Node)
    }

    pub fn ioctl<T>(&self, request: vidioc::_IOC_TYPE, arg: &mut T) -> io::Result<()> {
        ioctl(&self.0, request, arg)
    }

    pub fn caps(&self) -> io::Result<Caps> {
        // SAFETY: a C struct of integers and byte arrays: all zeroes is a valid value.
        let mut cap: v4l2_capability = unsafe { std::mem::zeroed() };
        self.ioctl(vidioc::VIDIOC_QUERYCAP, &mut cap)?;
        // The node's own capabilities when the driver gives them, else the whole device's.
        let caps = if cap.capabilities & V4L2_CAP_DEVICE_CAPS != 0 { cap.device_caps } else { cap.capabilities };
        let wanted = V4L2_CAP_VIDEO_CAPTURE | V4L2_CAP_STREAMING;
        Ok(Caps { capture: caps & wanted == wanted, card: cap.card, bus: cap.bus_info })
    }

    pub fn has_yuyv(&self) -> bool {
        (0..MAX_ENUM).map_while(|index| {
            // SAFETY: as in `caps`.
            let mut desc: v4l2_fmtdesc = unsafe { std::mem::zeroed() };
            desc.index = index;
            desc.type_ = CAPTURE;
            self.ioctl(vidioc::VIDIOC_ENUM_FMT, &mut desc).ok().map(|()| desc.pixelformat)
        })
        .any(|format| format == YUYV)
    }

    /// The discrete YUYV sizes, each with its discrete frame intervals. Stepwise and
    /// continuous ranges are not offered (a webcam lists discrete sizes).
    pub fn yuyv_sizes(&self) -> Vec<SizeIntervals> {
        (0..MAX_ENUM)
            .map_while(|index| {
                // SAFETY: as in `caps`; the union is read only for the discrete type.
                let mut size: v4l2_frmsizeenum = unsafe { std::mem::zeroed() };
                size.index = index;
                size.pixel_format = YUYV;
                self.ioctl(vidioc::VIDIOC_ENUM_FRAMESIZES, &mut size).ok()?;
                if size.type_ != v4l2_frmsizetypes_V4L2_FRMSIZE_TYPE_DISCRETE {
                    return Some(None);
                }
                // SAFETY: the driver filled the discrete member, as `type_` says.
                let d = unsafe { size.__bindgen_anon_1.discrete };
                Some(Some(((d.width, d.height), self.intervals(d.width, d.height))))
            })
            .flatten()
            .collect()
    }

    fn intervals(&self, width: u32, height: u32) -> Vec<(u32, u32)> {
        (0..MAX_ENUM)
            .map_while(|index| {
                // SAFETY: as in `yuyv_sizes`.
                let mut ival: v4l2_frmivalenum = unsafe { std::mem::zeroed() };
                (ival.index, ival.pixel_format, ival.width, ival.height) = (index, YUYV, width, height);
                self.ioctl(vidioc::VIDIOC_ENUM_FRAMEINTERVALS, &mut ival).ok()?;
                if ival.type_ != v4l2_frmivaltypes_V4L2_FRMIVAL_TYPE_DISCRETE {
                    return Some(None);
                }
                // SAFETY: as in `yuyv_sizes`.
                let f = unsafe { ival.__bindgen_anon_1.discrete };
                Some(Some((f.numerator, f.denominator)))
            })
            .flatten()
            .collect()
    }
}

/// One driver buffer mapped into memory. Unmapping ignores errors, unlike `v4l`'s arena.
struct Map {
    ptr: NonNull<u8>,
    len: usize,
}

// SAFETY: the mapping belongs to one `Capture`, which moves to the camera thread whole and is
// only read from there.
unsafe impl Send for Map {}

impl Drop for Map {
    fn drop(&mut self) {
        // SAFETY: `ptr` and `len` are those of a mapping made in `Capture::start`, unmapped once.
        let _ = unsafe { v4l::v4l2::munmap(self.ptr.as_ptr().cast(), self.len) };
    }
}

/// Most bytes mapped for one buffer; a 640x480 YUYV frame, the largest asked for, is 0.6 MB.
const MAX_BUFFER_LEN: usize = 8 * 1024 * 1024;

/// A YUYV stream from one device, from `start` until dropped.
pub struct Capture {
    // Dropped in this order after `drop` stops the stream: the mappings, then the node.
    maps: Vec<Map>,
    node: Node,
    stride: usize,
    /// Bytes a frame must have: `stride` for every row but the last, which needs only its pixels.
    size: usize,
    /// The buffer handed out by the last `next_frame`, given back to the driver by the next one.
    held: Option<u32>,
}

/// Whether a dequeued buffer holds a whole frame: no error flag, at least `size` bytes, and no
/// more than the buffer itself.
fn is_whole(flags: u32, bytesused: u32, size: usize, len: usize) -> bool {
    let used = bytesused as usize;
    flags & V4L2_BUF_FLAG_ERROR == 0 && used >= size && used <= len
}

/// A buffer must hold a frame of `size` bytes, and its length comes from the device: beyond
/// MAX_BUFFER_LEN it is not believed, and neither is the stride a larger `size` came from.
fn check_buffer_len(len: usize, size: usize) -> io::Result<()> {
    if len < size {
        return Err(invalid("driver buffer smaller than a frame"));
    }
    if len > MAX_BUFFER_LEN {
        return Err(invalid("driver buffer far larger than a frame"));
    }
    Ok(())
}

/// The bytes one frame needs with rows of `stride` bytes, `None` if it overflows.
fn frame_size(stride: usize, width: u32, height: u32) -> Option<usize> {
    let row = (width as usize).checked_mul(YUYV_BYTES)?;
    stride.checked_mul((height as usize).checked_sub(1)?)?.checked_add(row)
}

impl Capture {
    /// Opens the device and starts streaming `mode`. Fails when the driver does not take the
    /// size as offered (a size it listed itself).
    pub fn start(path: &Path, mode: Mode) -> io::Result<Capture> {
        let node = Node::open(path)?;
        let stride = set_format(&node, mode)?;
        let size = frame_size(stride, mode.width, mode.height).ok_or_else(|| invalid("frame size overflows"))?;
        set_interval(&node, mode)?;
        let count = request_buffers(&node, BUFFERS)?;
        let mut capture = Capture { maps: Vec::new(), node, stride, size, held: None };
        for index in 0..count {
            let map = capture.map(index)?;
            capture.maps.push(map);
            capture.queue(index)?;
        }
        let mut kind = CAPTURE;
        capture.node.ioctl(vidioc::VIDIOC_STREAMON, &mut kind)?;
        Ok(capture)
    }

    /// Bytes from one row to the next.
    pub fn stride(&self) -> usize {
        self.stride
    }

    fn map(&self, index: u32) -> io::Result<Map> {
        // SAFETY: as in `Node::caps`.
        let mut buf: v4l2_buffer = unsafe { std::mem::zeroed() };
        (buf.index, buf.type_, buf.memory) = (index, CAPTURE, v4l2_memory_V4L2_MEMORY_MMAP);
        self.node.ioctl(vidioc::VIDIOC_QUERYBUF, &mut buf)?;
        let len = buf.length as usize;
        check_buffer_len(len, self.size)?;
        // SAFETY: QUERYBUF on an MMAP buffer fills `offset`; the kernel checks the offset and
        // length it gave us, and the mapping is read-only and shared with the driver.
        let ptr = unsafe {
            let offset = libc::off_t::from(buf.m.offset);
            v4l::v4l2::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_SHARED, self.node.0.as_raw_fd(), offset)?
        };
        let ptr = NonNull::new(ptr.cast()).ok_or_else(|| invalid("mmap returned null"))?;
        Ok(Map { ptr, len })
    }

    fn queue(&self, index: u32) -> io::Result<()> {
        // SAFETY: as in `Node::caps`.
        let mut buf: v4l2_buffer = unsafe { std::mem::zeroed() };
        (buf.index, buf.type_, buf.memory) = (index, CAPTURE, v4l2_memory_V4L2_MEMORY_MMAP);
        self.node.ioctl(vidioc::VIDIOC_QBUF, &mut buf)
    }

    /// The next frame, waiting at most `timeout`: `Ok(None)` for a frame the driver marked
    /// broken or cut short (dropped, the next one comes), `TimedOut` when nothing came.
    pub fn next_frame(&mut self, timeout: Duration) -> io::Result<Option<&[u8]>> {
        if let Some(index) = self.held.take() {
            self.queue(index)?;
        }
        let limit = Timespec::try_from(timeout).map_err(|_| invalid("timeout"))?;
        let mut fds = [PollFd::new(&self.node.0, PollFlags::IN)];
        if rustix::event::poll(&mut fds, Some(&limit))? == 0 {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "no frame from the camera"));
        }
        // SAFETY: as in `Node::caps`.
        let mut buf: v4l2_buffer = unsafe { std::mem::zeroed() };
        (buf.type_, buf.memory) = (CAPTURE, v4l2_memory_V4L2_MEMORY_MMAP);
        match self.node.ioctl(vidioc::VIDIOC_DQBUF, &mut buf) {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
            other => other?,
        }
        let map = self.maps.get(buf.index as usize).ok_or_else(|| invalid("driver returned an unknown buffer"))?;
        self.held = Some(buf.index);
        if !is_whole(buf.flags, buf.bytesused, self.size, map.len) {
            return Ok(None);
        }
        // SAFETY: the buffer is dequeued (the driver does not write it until `queue`), mapped
        // for `map.len` bytes, and `bytesused` is not above that (`is_whole`).
        Ok(Some(unsafe { std::slice::from_raw_parts(map.ptr.as_ptr(), buf.bytesused as usize) }))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let mut kind = CAPTURE;
        // Errors ignored: an unplugged device fails here, and its node is closed next anyway.
        let _ = self.node.ioctl(vidioc::VIDIOC_STREAMOFF, &mut kind);
    }
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("camera: {what}"))
}

/// Asks for YUYV at the mode's size; returns the bytes per row the driver chose.
fn set_format(node: &Node, mode: Mode) -> io::Result<usize> {
    // SAFETY: as in `Node::caps`.
    let mut format: v4l2_format = unsafe { std::mem::zeroed() };
    format.type_ = CAPTURE;
    // SAFETY: `pix` is the member of the union for a single-planar capture format.
    let pix = unsafe { &mut format.fmt.pix };
    (pix.width, pix.height, pix.pixelformat, pix.field) = (mode.width, mode.height, YUYV, v4l2_field_V4L2_FIELD_NONE);
    node.ioctl(vidioc::VIDIOC_S_FMT, &mut format)?;
    // SAFETY: as above; the driver answered with the same member.
    let pix = unsafe { format.fmt.pix };
    if (pix.width, pix.height, pix.pixelformat) != (mode.width, mode.height, YUYV) {
        return Err(invalid("driver changed the format"));
    }
    let row = mode.width as usize * YUYV_BYTES;
    // Zero means packed rows.
    Ok(if pix.bytesperline == 0 { row } else { (pix.bytesperline as usize).max(row) })
}

/// Asks for the mode's frame interval. Only frames that answer a request are encoded, so a
/// driver that keeps a faster rate costs only the capture.
fn set_interval(node: &Node, mode: Mode) -> io::Result<()> {
    // SAFETY: as in `Node::caps`.
    let mut parm: v4l2_streamparm = unsafe { std::mem::zeroed() };
    parm.type_ = CAPTURE;
    // `capture` is the member of the union for a capture stream.
    parm.parm.capture.timeperframe = v4l2_fract { numerator: mode.interval.0, denominator: mode.interval.1 };
    node.ioctl(vidioc::VIDIOC_S_PARM, &mut parm)
}

fn request_buffers(node: &Node, count: u32) -> io::Result<u32> {
    // SAFETY: as in `Node::caps`.
    let mut req: v4l2_requestbuffers = unsafe { std::mem::zeroed() };
    (req.count, req.type_, req.memory) = (count, CAPTURE, v4l2_memory_V4L2_MEMORY_MMAP);
    node.ioctl(vidioc::VIDIOC_REQBUFS, &mut req)?;
    if !(MIN_BUFFERS..=count).contains(&req.count) {
        return Err(invalid("driver gave an unusable number of buffers"));
    }
    Ok(req.count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yuyv_is_the_v4l2_fourcc() {
        assert_eq!(YUYV, 0x5659_5559);
    }

    #[test]
    fn a_buffer_must_hold_a_frame_and_be_of_a_plausible_size() {
        const FRAME: usize = 640 * 480 * YUYV_BYTES;
        assert!(check_buffer_len(FRAME, FRAME).is_ok());
        assert!(check_buffer_len(MAX_BUFFER_LEN, FRAME).is_ok(), "drivers may round up");
        assert!(check_buffer_len(FRAME - 1, FRAME).is_err());
        assert!(check_buffer_len(MAX_BUFFER_LEN + 1, FRAME).is_err());
        assert!(check_buffer_len(u32::MAX as usize, u32::MAX as usize).is_err(), "an absurd stride");
    }

    #[test]
    fn a_node_that_is_not_a_device_answers_nothing() {
        let node = Node::open(Path::new("/dev/null")).expect("/dev/null");
        assert!(node.caps().is_err());
        assert!(!node.has_yuyv());
        assert!(node.yuyv_sizes().is_empty());
    }

    #[test]
    fn an_ioctl_argument_of_the_wrong_size_is_refused_before_the_kernel() {
        let node = Node::open(Path::new("/dev/null")).expect("/dev/null");
        let refused = node.ioctl(vidioc::VIDIOC_QUERYCAP, &mut 0u8).expect_err("a 1-byte VIDIOC_QUERYCAP");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
        // The right size reaches the kernel, which answers ENOTTY for a node that is not V4L2.
        let answered = node.caps().err().expect("/dev/null has no capabilities");
        assert_ne!(answered.kind(), io::ErrorKind::InvalidInput, "{answered}");
    }

    #[test]
    fn a_missing_node_is_an_error() {
        assert!(Node::open(Path::new("/dev/video-missing")).is_err());
    }

    #[test]
    fn a_frame_is_whole_only_without_error_and_within_its_buffer() {
        assert!(is_whole(0, 614_400, 614_400, 614_400));
        assert!(is_whole(0, 614_400, 614_400, 1 << 20), "a larger buffer is fine");
        assert!(!is_whole(V4L2_BUF_FLAG_ERROR, 614_400, 614_400, 614_400), "flagged broken");
        assert!(!is_whole(0, 614_399, 614_400, 614_400), "cut short");
        assert!(!is_whole(0, 614_401, 614_400, 614_400), "more than its buffer");
    }

    #[test]
    fn the_frame_size_spares_the_padding_of_the_last_row() {
        assert_eq!(frame_size(1280, 640, 480), Some(640 * 480 * 2));
        assert_eq!(frame_size(1300, 640, 480), Some(1300 * 479 + 1280));
        assert_eq!(frame_size(usize::MAX, 640, 480), None);
        assert_eq!(frame_size(1280, 640, 0), None);
    }

    /// `OLASS_CAM=1 olass_cargo test -- --ignored cam::`: frames from the webcam of this machine,
    /// encoded; nothing is kept or written anywhere (D6).
    #[test]
    #[ignore = "needs a webcam (/dev/video*)"]
    fn captures_and_encodes_frames_from_the_webcam_of_this_machine() {
        let camera = super::super::discover().expect("a camera");
        let mode = *camera.modes.last().expect("a mode");
        let mut capture = Capture::start(&camera.path, mode).expect("start");
        let mut encoder = super::super::encode::H264::new(mode.width as usize, mode.height as usize).expect("encoder");
        let (stride, mut encoded) = (capture.stride(), 0);
        for _ in 0..10 {
            if let Some(frame) = capture.next_frame(Duration::from_secs(2)).expect("frame") {
                assert!(!encoder.encode_yuyv(frame, stride).expect("encode").is_empty());
                encoded += 1;
            }
        }
        assert!(encoded >= 5, "{encoded} of 10 frames whole");
    }
}
