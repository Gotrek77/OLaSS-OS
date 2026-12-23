// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The V4L2 calls the webcam needs, on the `v4l` crate's bindings of <linux/videodev2.h> and
//! its ioctl wrapper. Its higher-level types are not used: they unwrap the device's strings
//! as UTF-8, `expect` known enum values and panic when closing fails, and with
//! `panic = "abort"` a webcam must not be able to end the client (M3 D5).

use super::SizeIntervals;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use v4l::v4l_sys::{
    V4L2_CAP_DEVICE_CAPS, V4L2_CAP_STREAMING, V4L2_CAP_VIDEO_CAPTURE, v4l2_buf_type_V4L2_BUF_TYPE_VIDEO_CAPTURE,
    v4l2_capability, v4l2_fmtdesc, v4l2_frmivalenum, v4l2_frmivaltypes_V4L2_FRMIVAL_TYPE_DISCRETE, v4l2_frmsizeenum,
    v4l2_frmsizetypes_V4L2_FRMSIZE_TYPE_DISCRETE,
};
use v4l::v4l2::vidioc;

/// The YUYV (YUY2) pixel format: `v4l2_fourcc('Y', 'U', 'Y', 'V')`, a macro bindgen skips.
pub(super) const YUYV: u32 = u32::from_le_bytes(*b"YUYV");
/// Bound on every enumeration: a broken driver must not keep the client in a loop.
const MAX_ENUM: u32 = 64;
const CAPTURE: u32 = v4l2_buf_type_V4L2_BUF_TYPE_VIDEO_CAPTURE;

/// One open device node. Closing ignores errors (`File`), unlike `v4l::Device`.
pub(super) struct Node(File);

/// What VIDIOC_QUERYCAP says about a node, its strings still raw.
pub(super) struct Caps {
    /// Single-planar video capture with streaming I/O (not metadata, not output).
    pub capture: bool,
    pub card: [u8; 32],
    pub bus: [u8; 32],
}

/// Runs one ioctl on `file` with `arg`, the struct the kernel expects for `request`.
fn ioctl<T>(file: &File, request: vidioc::_IOC_TYPE, arg: &mut T) -> io::Result<()> {
    // SAFETY: every call below pairs a request with its struct from the same <linux/videodev2.h>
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yuyv_is_the_v4l2_fourcc() {
        assert_eq!(YUYV, 0x5659_5559);
    }

    #[test]
    fn a_node_that_is_not_a_device_answers_nothing() {
        let node = Node::open(Path::new("/dev/null")).expect("/dev/null");
        assert!(node.caps().is_err());
        assert!(!node.has_yuyv());
        assert!(node.yuyv_sizes().is_empty());
    }

    #[test]
    fn a_missing_node_is_an_error() {
        assert!(Node::open(Path::new("/dev/video-missing")).is_err());
    }
}
