// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The EGFX graphics pipeline channel, without H.264.
//!
//! IronRDP's own compositor (ironrdp-egfx) keeps the surfaces and paints each finished frame
//! into the session image, solid fills, surface copies and cache blits included; the active loop
//! then reads the damaged rectangles from that image. This is what `ironrdp-client` does at
//! a150b28 (an empty handler). `on_bitmap_updated` alone would miss everything that is not a
//! decoded bitmap and gives surface coordinates, not screen ones. The handler only records
//! which frame ended, so the loop can flip it before the acknowledgement goes out.

use crate::present::Rect;
use ironrdp::dvc::DrdynvcClient;
use ironrdp::pdu::geometry::InclusiveRectangle;
use ironrdp_egfx::client::{GraphicsPipelineClient, GraphicsPipelineHandler};
use ironrdp_egfx::pdu::{CapabilitiesV8Flags, CapabilitySet};
use std::sync::{Arc, Mutex};

/// The id of the last frame the server ended and nobody took yet.
#[derive(Clone, Default)]
pub struct Completed(Arc<Mutex<Option<u32>>>);

impl Completed {
    fn set(&self, frame_id: u32) {
        *self.0.lock().expect("frame lock") = Some(frame_id);
    }

    pub fn take(&self) -> Option<u32> {
        self.0.lock().expect("frame lock").take()
    }
}

struct Handler(Completed);

impl GraphicsPipelineHandler for Handler {
    /// Version 8 without AVC: there is no H.264 decoder on the stick, and Phase 0 showed that
    /// grd accepts it. (IronRDP would also filter the AVC sets out of its default list.)
    fn capabilities(&self) -> Vec<CapabilitySet> {
        vec![CapabilitySet::V8 { flags: CapabilitiesV8Flags::SMALL_CACHE }]
    }

    fn on_frame_complete(&mut self, frame_id: u32) {
        self.0.set(frame_id);
    }
}

/// The DRDYNVC static channel carrying the graphics pipeline.
///
/// Task 12's raw-payload tap goes here: register, in place of the `GraphicsPipelineClient`, a
/// `DvcProcessor` named `ironrdp_egfx::CHANNEL_NAME` that records each payload and forwards it
/// to the pipeline. `ActiveStage` finds the pipeline by type, so with a wrapper the loop must
/// call `ironrdp::session::composite_graphics_pipeline` itself (see its documentation).
pub fn channel(completed: Completed) -> DrdynvcClient {
    let gfx = GraphicsPipelineClient::new(Box::new(Handler(completed)), None);
    DrdynvcClient::new().with_dynamic_channel(gfx)
}

pub fn rect_of(r: &InclusiveRectangle) -> Rect {
    let (x, y) = (u32::from(r.left), u32::from(r.top));
    Rect { x, y, w: (u32::from(r.right) + 1).saturating_sub(x), h: (u32::from(r.bottom) + 1).saturating_sub(y) }
}

/// The RGBA pixels of `r`, tightly packed, from an image of `stride` bytes per row; `None` if
/// `r` does not lie inside the image (ActiveStage reports only regions it applied, but a panic
/// here would abort the client).
pub fn copy_rect(image: &[u8], stride: usize, r: Rect) -> Option<Vec<u8>> {
    let (x, w) = (r.x as usize * 4, r.w as usize * 4);
    if x + w > stride {
        return None;
    }
    let mut out = Vec::with_capacity(w * r.h as usize);
    for row in r.y as usize..r.y as usize + r.h as usize {
        let start = row * stride + x;
        out.extend_from_slice(image.get(start..start + w)?);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inclusive_rectangle_becomes_rect() {
        let r = InclusiveRectangle { left: 2, top: 3, right: 5, bottom: 3 };
        assert_eq!(rect_of(&r), Rect { x: 2, y: 3, w: 4, h: 1 });
    }

    #[test]
    fn copy_rect_packs_the_rows() {
        // 3x2 image, pixel value = index; take the right column.
        let image: Vec<u8> = (0..6u8).flat_map(|p| [p; 4]).collect();
        let data = copy_rect(&image, 3 * 4, Rect { x: 2, y: 0, w: 1, h: 2 });
        assert_eq!(data, Some(vec![2, 2, 2, 2, 5, 5, 5, 5]));
    }

    #[test]
    fn copy_rect_refuses_rects_outside_the_image() {
        let image = vec![0u8; 3 * 2 * 4];
        assert_eq!(copy_rect(&image, 12, Rect { x: 2, y: 0, w: 2, h: 1 }), None);
        assert_eq!(copy_rect(&image, 12, Rect { x: 0, y: 1, w: 1, h: 2 }), None);
    }

    #[test]
    fn completed_is_taken_once() {
        let c = Completed::default();
        c.set(7);
        c.set(8);
        assert_eq!(c.take(), Some(8));
        assert_eq!(c.take(), None);
    }

    #[test]
    fn advertises_no_avc() {
        let caps = Handler(Completed::default()).capabilities();
        assert_eq!(caps.len(), 1);
        assert!(matches!(caps[0], CapabilitySet::V8 { .. }));
    }
}
