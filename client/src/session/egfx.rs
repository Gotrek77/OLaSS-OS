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
use crate::record::Recorder;
use ironrdp::core::impl_as_any;
use ironrdp::dvc::{DrdynvcClient, DvcClientProcessor, DvcMessage, DvcProcessor};
use ironrdp::pdu::PduResult;
use ironrdp::pdu::geometry::InclusiveRectangle;
use ironrdp::session::image::DecodedImage;
use ironrdp::session::{SessionResult, composite_graphics_pipeline};
use ironrdp_egfx::CHANNEL_NAME;
use ironrdp_egfx::client::{GraphicsPipelineClient, GraphicsPipelineHandler};
use ironrdp_egfx::pdu::{CapabilitiesV8Flags, CapabilitySet};
use std::sync::{Arc, Mutex, MutexGuard};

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

/// The graphics pipeline, shared between the DVC wrapper (which feeds it) and whoever composites
/// its output into an image: the active loop, or the offline replay.
#[derive(Clone)]
pub struct Pipeline(Arc<Mutex<GraphicsPipelineClient>>);

impl Pipeline {
    pub fn new(completed: Completed) -> Pipeline {
        let gfx = GraphicsPipelineClient::new(Box::new(Handler(completed)), None);
        Pipeline(Arc::new(Mutex::new(gfx)))
    }

    fn lock(&self) -> MutexGuard<'_, GraphicsPipelineClient> {
        self.0.lock().expect("pipeline lock")
    }

    /// Composite what the pipeline decoded since the last call into `image` (IronRDP's own
    /// compositor: a reset resizes and clears the image, then each finished frame is painted)
    /// and say what changed.
    pub fn composite(&self, image: &mut DecodedImage) -> SessionResult<Composited> {
        let done = composite_graphics_pipeline(&mut self.lock(), image)?;
        Ok(Composited { reset: done.reset, regions: done.regions.iter().map(rect_of).collect() })
    }
}

/// What one `Pipeline::composite` changed in the image.
pub struct Composited {
    /// The image was reset (resized and cleared): all of it changed, not only `regions`.
    pub reset: bool,
    /// The rectangles finished frames painted.
    pub regions: Vec<Rect>,
}

/// The whole of `image`, as a rectangle.
pub fn full_rect(image: &DecodedImage) -> Rect {
    Rect { x: 0, y: 0, w: u32::from(image.width()), h: u32::from(image.height()) }
}

/// The DVC processor registered for the graphics channel: records each raw payload (as received,
/// before any processing) when asked to, then hands it to the pipeline. Only what arrives on
/// this channel is recorded, which is after authentication: no credentials can be in it.
pub struct Tap {
    pipeline: Pipeline,
    recorder: Option<Recorder>,
}

impl Tap {
    pub fn new(pipeline: Pipeline, recorder: Option<Recorder>) -> Tap {
        Tap { pipeline, recorder }
    }

    fn record(&mut self, payload: &[u8]) {
        let Some(recorder) = self.recorder.as_mut() else { return };
        if let Err(e) = recorder.write(payload) {
            crate::syslog::log(&format!("olass-client: recording stopped: {e}"));
            self.recorder = None;
        }
    }
}

impl_as_any!(Tap);

impl DvcProcessor for Tap {
    fn channel_name(&self) -> &str {
        CHANNEL_NAME
    }

    fn start(&mut self, channel_id: u32) -> PduResult<Vec<DvcMessage>> {
        self.pipeline.lock().start(channel_id)
    }

    fn process(&mut self, channel_id: u32, payload: &[u8]) -> PduResult<Vec<DvcMessage>> {
        self.record(payload);
        self.pipeline.lock().process(channel_id, payload)
    }

    fn close(&mut self, channel_id: u32) {
        self.pipeline.lock().close(channel_id);
    }
}

impl DvcClientProcessor for Tap {}

/// The DRDYNVC static channel carrying the graphics pipeline. `ActiveStage` finds a pipeline by
/// type and so does not see the one behind the `Tap`: the active loop composites it itself.
pub fn channel(pipeline: Pipeline, recorder: Option<Recorder>) -> DrdynvcClient {
    DrdynvcClient::new().with_dynamic_channel(Tap::new(pipeline, recorder))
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
