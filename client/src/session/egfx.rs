// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The EGFX graphics pipeline channel: RemoteFX progressive, and H.264 (AVC420) when the
//! session asks for it and the decoder is there.
//!
//! IronRDP's own compositor (ironrdp-egfx) keeps the surfaces and paints each finished frame
//! into the session image, solid fills, surface copies and cache blits included; the active loop
//! then reads the damaged rectangles from that image. This is what `ironrdp-client` does at
//! a150b28 (an empty handler). `on_bitmap_updated` alone would miss everything that is not a
//! decoded bitmap and gives surface coordinates, not screen ones. The handler only records
//! which frame ended, so the loop can queue its flip before the acknowledgement goes out.

use super::Avc;
use super::h264::{Health, SoftwareDecoder};
use super::vaapi::HardwareDecoder;
use super::vaapi::va::Va;
use crate::present::Rect;
use crate::record::Recorder;
use crate::syslog::log;
use ironrdp_egfx::decode::H264Decoder;
use ironrdp::core::impl_as_any;
use ironrdp::graphics::progressive::{TileExecutor, TileJob};
use ironrdp::dvc::{DrdynvcClient, DvcClientProcessor, DvcMessage, DvcProcessor};
use ironrdp::pdu::PduResult;
use ironrdp::pdu::geometry::InclusiveRectangle;
use ironrdp::session::image::DecodedImage;
use ironrdp::session::{SessionResult, composite_graphics_pipeline};
use ironrdp_egfx::CHANNEL_NAME;
use ironrdp_egfx::client::{BitmapUpdate, GraphicsPipelineClient, GraphicsPipelineHandler};
use ironrdp_egfx::pdu::{CapabilitiesV8Flags, CapabilitiesV81Flags, CapabilitySet, Codec1Type, WireToSurface2Pdu};
use std::sync::atomic::{AtomicU64, Ordering};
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

/// What a session received, for the summary line in the system log.
#[derive(Default)]
pub struct Stats {
    /// Painted H.264 rectangles.
    pub avc420: AtomicU64,
    /// RemoteFX progressive updates.
    pub progressive: AtomicU64,
    pub pointer_bitmaps: AtomicU64,
    pub pointer_positions: AtomicU64,
    /// "Hidden" and "default" pointer updates.
    pub pointer_system: AtomicU64,
}

pub fn count(counter: &AtomicU64) {
    counter.fetch_add(1, Ordering::Relaxed);
}

struct Handler {
    completed: Completed,
    stats: Arc<Stats>,
    avc: bool,
}

impl GraphicsPipelineHandler for Handler {
    /// Version 8.1 with AVC420 first when the session wants H.264, then version 8 without.
    /// Not version 10: there grd picks AVC444v2, two H.264 pictures per frame, twice the
    /// decoding work. FreeRDP on the stick negotiates 8.1 too. IronRDP drops the 8.1 set by
    /// itself when it has no decoder.
    fn capabilities(&self) -> Vec<CapabilitySet> {
        let v8 = CapabilitySet::V8 { flags: CapabilitiesV8Flags::SMALL_CACHE };
        if !self.avc {
            return vec![v8];
        }
        vec![CapabilitySet::V8_1 { flags: CapabilitiesV81Flags::AVC420_ENABLED | CapabilitiesV81Flags::SMALL_CACHE }, v8]
    }

    fn on_bitmap_updated(&mut self, update: &BitmapUpdate) {
        if update.codec_id == Codec1Type::Avc420 {
            count(&self.stats.avc420);
        }
    }

    fn on_wire_to_surface2(&mut self, _pdu: &WireToSurface2Pdu) {
        count(&self.stats.progressive);
    }

    fn on_frame_complete(&mut self, frame_id: u32) {
        self.completed.set(frame_id);
    }
}

/// The graphics pipeline, shared between the DVC wrapper (which feeds it) and whoever composites
/// its output into an image: the active loop, or the offline replay.
#[derive(Clone)]
pub struct Pipeline {
    gfx: Arc<Mutex<GraphicsPipelineClient>>,
    stats: Arc<Stats>,
    health: Health,
    decoder: Avc,
}

/// The best decoder that starts, not above `avc`: VA-API when a GPU decodes H.264 (never in
/// a VM), then the system's OpenH264, then none.
fn open_decoder(avc: Avc, health: &Health) -> (Avc, Option<Box<dyn H264Decoder>>) {
    if avc == Avc::Hardware
        && let Some((backend, driver)) = Va::open()
    {
        log(&format!("olass-client: H.264 decoding on the GPU ({driver})"));
        return (Avc::Hardware, Some(Box::new(HardwareDecoder::new(backend, health.clone()))));
    }
    if avc == Avc::Off {
        return (Avc::Off, None);
    }
    match SoftwareDecoder::open(health.clone()) {
        Some(decoder) => (Avc::Software, Some(decoder)),
        None => (Avc::Off, None),
    }
}

impl Pipeline {
    /// H.264 is offered to the host if a decoder not above `avc` starts; otherwise the
    /// session is RemoteFX progressive only.
    pub fn new(completed: Completed, avc: Avc) -> Pipeline {
        let (stats, health) = (Arc::new(Stats::default()), Health::default());
        let (decoder, boxed) = open_decoder(avc, &health);
        let handler = Handler { completed, stats: Arc::clone(&stats), avc: decoder != Avc::Off };
        let gfx = GraphicsPipelineClient::new(Box::new(handler), boxed)
            .with_progressive_tile_executor(Box::new(CoreExecutor::new()));
        Pipeline { gfx: Arc::new(Mutex::new(gfx)), stats, health, decoder }
    }

    /// The decoder this session really has.
    pub fn decoder(&self) -> Avc {
        self.decoder
    }

    fn lock(&self) -> MutexGuard<'_, GraphicsPipelineClient> {
        self.gfx.lock().expect("pipeline lock")
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    /// True once the H.264 decoder of this session has failed too often in a row (or once,
    /// beyond recovery): the session must end and the next one steps down (`Avc::lower`:
    /// VA-API, then OpenH264, then no H.264).
    pub fn h264_broken(&self) -> bool {
        self.health.is_broken()
    }

    /// One line for the system log: what this session received.
    pub fn summary(&self) -> String {
        let n = |c: &AtomicU64| c.load(Ordering::Relaxed);
        let s = &self.stats;
        format!(
            "updates avc420={} progressive={} h264_failures={} pointer bitmap={} position={} system={} decoder={}",
            n(&s.avc420), n(&s.progressive), self.health.failures(),
            n(&s.pointer_bitmaps), n(&s.pointer_positions), n(&s.pointer_system), self.decoder.name(),
        )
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
            log(&format!("olass-client: recording stopped: {e}"));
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

/// Most threads one REGION's tiles are split across: beyond this, spawning costs more than it saves.
const MAX_TILE_THREADS: usize = 4;

/// Decodes the tiles of a progressive REGION on every core (up to [`MAX_TILE_THREADS`]): on a
/// two-core laptop the single-threaded decoder leaves one core idle while frames queue up.
struct CoreExecutor { threads: usize }

impl CoreExecutor {
    fn new() -> CoreExecutor {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        CoreExecutor { threads: cores.min(MAX_TILE_THREADS) }
    }
}

impl TileExecutor for CoreExecutor {
    fn run(&self, jobs: &mut [TileJob<'_>]) {
        if self.threads < 2 || jobs.len() < 2 {
            return jobs.iter_mut().for_each(TileJob::run);
        }
        let chunk = jobs.len().div_ceil(self.threads);
        std::thread::scope(|scope| {
            let mut chunks = jobs.chunks_mut(chunk);
            let mine = chunks.next();
            for part in chunks {
                // A thread that cannot start leaves its jobs unrun: the decoder runs them itself.
                let _ = std::thread::Builder::new().spawn_scoped(scope, move || part.iter_mut().for_each(TileJob::run));
            }
            // The calling thread takes a share too instead of only waiting.
            mine.into_iter().flatten().for_each(TileJob::run);
        });
    }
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

    fn handler(avc: bool) -> Handler {
        Handler { completed: Completed::default(), stats: Arc::default(), avc }
    }

    #[test]
    fn without_avc_only_version_8_is_advertised() {
        let caps = handler(false).capabilities();
        assert_eq!(caps.len(), 1);
        assert!(matches!(caps[0], CapabilitySet::V8 { .. }));
    }

    #[test]
    fn with_avc_version_8_1_with_avc420_comes_first_and_never_version_10() {
        let caps = handler(true).capabilities();
        assert!(matches!(caps[0], CapabilitySet::V8_1 { flags } if flags.contains(CapabilitiesV81Flags::AVC420_ENABLED)));
        assert!(matches!(caps[1], CapabilitySet::V8 { .. }));
        assert_eq!(caps.len(), 2);
    }

    #[test]
    fn the_summary_names_every_counter() {
        let p = Pipeline::new(Completed::default(), Avc::Off);
        count(&p.stats().progressive);
        count(&p.stats().pointer_system);
        assert_eq!(p.summary(), "updates avc420=0 progressive=1 h264_failures=0 pointer bitmap=0 position=0 system=1 decoder=none");
        assert!(!p.h264_broken());
    }

    use crate::session::h264::MAX_DECODE_FAILURES;
    use crate::session::h264::tests::{GREY, grey_key_frame};
    use ironrdp::core::encode_vec;
    use ironrdp::graphics::image_processing::PixelFormat as ImageFormat;
    use ironrdp::graphics::zgfx::wrap_uncompressed;
    use ironrdp::pdu::geometry::ExclusiveRectangle;
    use ironrdp_egfx::pdu::{
        Avc420BitmapStream, CapabilitiesConfirmPdu, CreateSurfacePdu, EndFramePdu, GfxPdu, MapSurfaceToOutputPdu,
        PixelFormat, QuantQuality, ResetGraphicsPdu, StartFramePdu, Timestamp, WireToSurface1Pdu,
    };

    const W: u16 = 64;
    const H: u16 = 48;

    fn payload(pdu: &GfxPdu) -> Vec<u8> {
        wrap_uncompressed(&encode_vec(pdu).expect("encode PDU"))
    }

    /// What grd sends for one H.264 frame: `h264` as an AVC420 stream covering the surface.
    fn avc420_frame(frame_id: u32, h264: &[u8]) -> Vec<Vec<u8>> {
        let whole = ExclusiveRectangle { left: 0, top: 0, right: W, bottom: H };
        let stream = Avc420BitmapStream {
            rectangles: vec![whole.clone()],
            quant_qual_vals: vec![QuantQuality { quantization_parameter: 22, progressive: false, quality: 100 }],
            data: h264,
        };
        let t0 = Timestamp { milliseconds: 0, seconds: 0, minutes: 0, hours: 0 };
        [
            GfxPdu::StartFrame(StartFramePdu { timestamp: t0, frame_id }),
            GfxPdu::WireToSurface1(WireToSurface1Pdu {
                surface_id: 1,
                codec_id: Codec1Type::Avc420,
                pixel_format: PixelFormat::XRgb,
                destination_rectangle: whole,
                bitmap_data: encode_vec(&stream).expect("encode AVC420 stream"),
            }),
            GfxPdu::EndFrame(EndFramePdu { frame_id }),
        ]
        .iter()
        .map(payload)
        .collect()
    }

    /// Negotiation as grd answers it for version 8.1, and one surface mapped to the output.
    fn avc_session_start() -> Vec<Vec<u8>> {
        let confirm =
            CapabilitySet::V8_1 { flags: CapabilitiesV81Flags::AVC420_ENABLED | CapabilitiesV81Flags::SMALL_CACHE };
        [
            GfxPdu::CapabilitiesConfirm(CapabilitiesConfirmPdu::from_typed(&confirm)),
            GfxPdu::ResetGraphics(ResetGraphicsPdu { width: u32::from(W), height: u32::from(H), monitors: Vec::new() }),
            GfxPdu::CreateSurface(CreateSurfacePdu { surface_id: 1, width: W, height: H, pixel_format: PixelFormat::XRgb }),
            GfxPdu::MapSurfaceToOutput(MapSurfaceToOutputPdu { surface_id: 1, output_origin_x: 0, output_origin_y: 0 }),
        ]
        .iter()
        .map(payload)
        .collect()
    }

    /// Feed `payloads` through the DVC wrapper of an AVC pipeline and composite the result.
    fn run_avc(payloads: &[Vec<u8>]) -> (Pipeline, DecodedImage, Completed) {
        let completed = Completed::default();
        let pipeline = Pipeline::new(completed.clone(), Avc::Software);
        let mut tap = Tap::new(pipeline.clone(), None);
        tap.start(0).expect("start");
        let mut image = DecodedImage::new(ImageFormat::RgbA32, W, H);
        for p in payloads {
            tap.process(0, p).expect("process");
            pipeline.composite(&mut image).expect("composite");
        }
        (pipeline, image, completed)
    }

    #[test]
    fn an_avc420_frame_is_decoded_painted_and_counted() {
        let mut payloads = avc_session_start();
        payloads.extend(avc420_frame(1, &grey_key_frame(usize::from(W), usize::from(H))));
        let (pipeline, image, completed) = run_avc(&payloads);
        assert_eq!(completed.take(), Some(1));
        let pixels = image.data().as_chunks::<4>().0;
        assert_eq!(pixels.len(), usize::from(W) * usize::from(H));
        for (i, px) in pixels.iter().enumerate() {
            assert!(px[..3].iter().all(|&c| c.abs_diff(GREY) <= 3), "pixel {i} is {px:?}");
        }
        assert!(pipeline.summary().starts_with("updates avc420=1 progressive=0 h264_failures=0 "), "{}", pipeline.summary());
        assert!(!pipeline.h264_broken());
    }

    #[test]
    fn undecodable_avc420_frames_keep_the_session_alive_and_then_break_h264() {
        let mut payloads = avc_session_start();
        for id in 1..=MAX_DECODE_FAILURES {
            payloads.extend(avc420_frame(id, &[0, 0, 0, 1, 0x65, 0xff, 0xff]));
        }
        // No panic and no channel error: IronRDP drops each update; only the health reports it.
        let (pipeline, image, completed) = run_avc(&payloads);
        assert_eq!(completed.take(), Some(MAX_DECODE_FAILURES), "frames still end and get acknowledged");
        assert!(image.data().iter().all(|&b| b == 0 || b == 0xff), "nothing painted");
        assert!(pipeline.h264_broken());
        assert!(pipeline.summary().contains("avc420=0 "), "{}", pipeline.summary());
    }

    #[test]
    fn the_decoder_is_never_above_what_was_asked_and_each_failure_is_one_step_down() {
        assert_eq!(Pipeline::new(Completed::default(), Avc::Off).decoder(), Avc::Off);
        let software = Pipeline::new(Completed::default(), Avc::Software);
        assert_eq!(software.decoder(), Avc::Software);
        assert!(software.summary().ends_with(" decoder=openh264"), "{}", software.summary());
        // With a GPU that decodes H.264 this is `Hardware`; in the container and in a VM
        // there is none and the software decoder takes over.
        assert_ne!(Pipeline::new(Completed::default(), Avc::Hardware).decoder(), Avc::Off);
        assert_eq!((Avc::Hardware.lower(), Avc::Software.lower(), Avc::Off.lower()), (Avc::Software, Avc::Off, Avc::Off));
    }

    #[test]
    fn a_session_without_avc_never_reports_h264_broken() {
        let p = Pipeline::new(Completed::default(), Avc::Off);
        assert!(!p.h264_broken());
    }
}
