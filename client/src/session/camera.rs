// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The webcam as an RDPECAM device (spec §4.4): IronRDP's `ironrdp-rdpecam` runs the protocol,
//! `Webcam` is the device behind it.
//!
//! The backend methods run on the session thread, under the device's lock, and never wait for
//! the camera: they hand commands to the camera thread, which owns the device. That thread
//! encodes a frame only when the host has asked for one; other frames are dropped before
//! encoding, never after (an encoded picture the host does not get breaks its decoding until
//! the next key frame). Samples go back through a bounded queue that the session loop empties
//! (`active.rs`); a full queue fails the delivery and the next picture is a key frame.

use crate::cam::encode::H264;
use crate::cam::v4l2::Capture;
use crate::cam::{Camera, Mode};
use crate::syslog::log;
use ironrdp::dvc::DrdynvcClient;
use ironrdp::pdu::pdu_other_err;
use ironrdp::svc::SvcMessage;
use ironrdp_rdpecam::{
    CameraBackend, CameraRedirectionSession, DeviceChannelListener, DeviceDescriptor, EnumerationClient, ErrorCode,
    MediaFormat, MediaType, SampleDelivery, SampleSink, SampleUplink, StartStreamInfo, StreamDescription,
};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;

/// Samples waiting for the session loop (spec §4: queues of 1-2).
const UPLINK_QUEUE: usize = 2;
/// Commands waiting for the camera thread: the host starts and stops streams rarely.
const COMMAND_QUEUE: usize = 2;
/// Longest wait for a frame before the camera counts as gone (a dark room slows a webcam to
/// a few frames per second, not to none).
const FRAME_TIMEOUT: Duration = Duration::from_secs(2);
/// The one stream the camera offers.
const STREAM: u8 = 0;

/// What the session loop reads about the camera.
#[derive(Default)]
pub struct Activity {
    streaming: AtomicBool,
    lost: AtomicBool,
    samples: AtomicU64,
    /// Samples in the uplink queue: the camera encodes only when there is room for one.
    queued: AtomicUsize,
}

impl Activity {
    /// A stream is running: the session reads with a timeout to send its samples (M3 D1).
    pub fn is_streaming(&self) -> bool {
        self.streaming.load(Ordering::Acquire)
    }

    /// True once after the camera failed (unplugged, broken): the host must be told.
    pub fn take_lost(&self) -> bool {
        self.lost.swap(false, Ordering::AcqRel)
    }

    /// `(is_streaming, take_lost)` for the session loop. Streaming is read first: `lost` sets
    /// `lost` before it clears `streaming`, so a stream seen ended is never missed as lost.
    pub fn state(&self) -> (bool, bool) {
        let streaming = self.streaming.load(Ordering::Acquire);
        (streaming, self.take_lost())
    }

    fn has_room(&self) -> bool {
        self.queued.load(Ordering::Acquire) < UPLINK_QUEUE
    }

    /// Samples handed to the session queue.
    pub fn samples(&self) -> u64 {
        self.samples.load(Ordering::Relaxed)
    }
}

/// The session's side of the camera.
pub struct Link {
    /// Sample Responses, already wrapped for DRDYNVC, for the session to encode and send.
    samples: Receiver<Vec<SvcMessage>>,
    pub activity: Arc<Activity>,
    /// The device's channel name, to tell the host the device is gone.
    pub channel: String,
}

impl Link {
    /// The next Sample Response waiting for the session, if any.
    pub fn take_sample(&self) -> Option<Vec<SvcMessage>> {
        let messages = self.samples.try_recv().ok()?;
        self.activity.queued.fetch_sub(1, Ordering::AcqRel);
        Some(messages)
    }
}

/// The DVC processors for DRDYNVC and the session's side of the camera.
pub struct Channels {
    pub enumeration: EnumerationClient,
    pub device: DeviceChannelListener<Webcam>,
    pub link: Link,
}

/// Where frames come from: the V4L2 device, or synthetic frames in the tests.
pub trait Source: Send {
    /// The next YUYV frame; `Ok(None)` for one that was dropped.
    fn next_frame(&mut self) -> io::Result<Option<&[u8]>>;
    /// Bytes from one row to the next.
    fn stride(&self) -> usize;
}

impl Source for Capture {
    fn next_frame(&mut self) -> io::Result<Option<&[u8]>> {
        Capture::next_frame(self, FRAME_TIMEOUT)
    }

    fn stride(&self) -> usize {
        Capture::stride(self)
    }
}

/// Opens the device for one stream.
pub type Opener = Box<dyn FnMut(Mode) -> io::Result<Box<dyn Source>> + Send>;

/// The channels that offer `camera` to the host.
pub fn channels(camera: Camera) -> Option<Channels> {
    let path = camera.path;
    let open: Opener = Box::new(move |mode| Ok(Box::new(Capture::start(&path, mode)?) as Box<dyn Source>));
    channels_with(camera.name, camera.channel, camera.modes, open)
}

/// `channels` with any source of frames.
pub fn channels_with(name: String, channel: String, modes: Vec<Mode>, open: Opener) -> Option<Channels> {
    let descriptor = DeviceDescriptor::new(name, channel.clone()).inspect_err(|e| log(&format!("olass-client: camera not offered: {e}"))).ok()?;
    let session = CameraRedirectionSession::new();
    let device = session.select_device(descriptor).ok()?;
    let enumeration = session.enumeration_client(vec![device.clone()]).ok()?;
    let activity = Arc::new(Activity::default());
    let (sender, samples) = sync_channel(UPLINK_QUEUE);
    let counted = Arc::clone(&activity);
    let uplink: SampleUplink = Arc::new(move |_, messages| {
        // Counted before the send, so the session never takes a sample that is not counted yet.
        counted.queued.fetch_add(1, Ordering::AcqRel);
        sender.try_send(messages).map_err(|_| {
            counted.queued.fetch_sub(1, Ordering::AcqRel);
            pdu_other_err!("camera uplink", "the session has not sent the last samples yet")
        })
    });
    let shared = Arc::clone(&activity);
    // The backend is made once, when the host opens the device channel the first time.
    let mut open = Some(open);
    let device = device.listener(move || Webcam::new(open.take()?, &modes, Arc::clone(&shared)), uplink);
    Some(Channels { enumeration, device, link: Link { samples, activity, channel } })
}

/// Adds the webcam's channels to `dvc` when there is a camera; the session keeps the `Link`.
pub fn register(dvc: DrdynvcClient, camera: Option<Camera>) -> (DrdynvcClient, Option<Link>) {
    match camera.and_then(channels) {
        Some(Channels { enumeration, device, link }) => (dvc.with_dynamic_channel(enumeration).with_listener(device), Some(link)),
        None => (dvc, None),
    }
}

/// The camera's part of the session summary in the system log.
pub fn summary(link: Option<&Link>) -> String {
    link.map_or_else(|| "camera=none".to_owned(), |link| format!("camera samples={}", link.activity.samples()))
}

/// Only H.264 is offered: grd decodes nothing else and picks a media type by size and frame
/// rate alone, so one YUYV description would reach its H.264 decoder (M3 D3).
fn media_type(mode: Mode) -> Option<MediaType> {
    let (num, den) = mode.interval;
    MediaType::new(MediaFormat::H264, mode.width, mode.height, den, num, 1, 1, MediaType::DECODING_REQUIRED).ok()
}

enum Command {
    Start(Mode, SampleSink),
    Stop,
}

/// The device behind the RDPECAM state machine of IronRDP.
pub struct Webcam {
    /// Each offered media type with the mode it is captured in.
    offered: Vec<(MediaType, Mode)>,
    commands: Option<SyncSender<Command>>,
    worker: Option<JoinHandle<()>>,
    activity: Arc<Activity>,
}

impl Webcam {
    fn new(open: Opener, modes: &[Mode], activity: Arc<Activity>) -> Option<Webcam> {
        let offered: Vec<_> = modes.iter().filter_map(|&mode| Some((media_type(mode)?, mode))).collect();
        if offered.is_empty() {
            return None;
        }
        let (commands, inbox) = sync_channel(COMMAND_QUEUE);
        let shared = Arc::clone(&activity);
        let worker = std::thread::Builder::new()
            .name("camera".into())
            .spawn(move || work(&inbox, open, &shared))
            .inspect_err(|e| log(&format!("olass-client: camera thread did not start: {e}")))
            .ok()?;
        Some(Webcam { offered, commands: Some(commands), worker: Some(worker), activity })
    }

    fn send(&self, command: Command) -> Result<(), ErrorCode> {
        let commands = self.commands.as_ref().ok_or(ErrorCode::Unexpected)?;
        commands.try_send(command).map_err(|_| ErrorCode::Unexpected)
    }
}

impl Drop for Webcam {
    /// Ends the camera thread: it notices at its next frame (at most `FRAME_TIMEOUT`) and
    /// releases the device before the next session may open it.
    fn drop(&mut self) {
        self.commands = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl CameraBackend for Webcam {
    /// The device opens when a stream starts, as with FreeRDP: grd activates the camera when
    /// the session starts, but asks for a stream only when an application uses it.
    fn activate(&mut self) -> Result<(), ErrorCode> {
        Ok(())
    }

    fn deactivate(&mut self) -> Result<(), ErrorCode> {
        Ok(())
    }

    fn streams(&mut self) -> Result<Vec<StreamDescription>, ErrorCode> {
        Ok(vec![StreamDescription::color(true, false)])
    }

    fn media_types(&mut self, _stream_index: u8) -> Result<Vec<MediaType>, ErrorCode> {
        Ok(self.offered.iter().map(|(media_type, _)| *media_type).collect())
    }

    fn current_media_type(&mut self, _stream_index: u8) -> Result<MediaType, ErrorCode> {
        self.offered.first().map(|(media_type, _)| *media_type).ok_or(ErrorCode::Unexpected)
    }

    /// IronRDP checked the streams against `streams` and `media_types` already.
    fn start_streams(&mut self, streams: &[StartStreamInfo], sink: SampleSink) -> Result<(), ErrorCode> {
        let wanted = streams.iter().find(|s| s.stream_index == STREAM).ok_or(ErrorCode::InvalidStreamNumber)?;
        let &(_, mode) = self.offered.iter().find(|(media_type, _)| *media_type == wanted.media_type).ok_or(ErrorCode::InvalidMediaType)?;
        // Before the send: a Start that fails at once must find it set, for `lost` to clear it.
        self.activity.streaming.store(true, Ordering::Release);
        self.send(Command::Start(mode, sink)).inspect_err(|_| self.activity.streaming.store(false, Ordering::Release))
    }

    /// Infallible: on an error IronRDP would keep the sink, and the device, running. With a
    /// full queue the Stop is lost, but IronRDP stops the sink and the inactive sink ends the stream.
    fn stop_streams(&mut self) -> Result<(), ErrorCode> {
        let _ = self.send(Command::Stop);
        self.activity.streaming.store(false, Ordering::Release);
        Ok(())
    }

    fn shutdown(&mut self) {
        // Infallible: with a full queue the thread is busy with a Start or a Stop, and it is
        // ended for good when the backend is dropped.
        let _ = self.send(Command::Stop);
        self.activity.streaming.store(false, Ordering::Release);
    }
}

/// One running stream on the camera thread.
struct Stream {
    source: Box<dyn Source>,
    encoder: H264,
    sink: SampleSink,
}

impl Stream {
    fn open(open: &mut Opener, mode: Mode, sink: SampleSink) -> io::Result<Stream> {
        let source = open(mode)?;
        let encoder = H264::new(mode.width as usize, mode.height as usize).map_err(io::Error::other)?;
        Ok(Stream { source, encoder, sink })
    }

    /// Takes one frame; encodes and sends it if the host is waiting for one and the session
    /// has room for it (a frame nobody can send yet is not worth the CPU).
    fn step(&mut self, activity: &Activity) -> io::Result<()> {
        let stride = self.source.stride();
        let Some(frame) = self.source.next_frame()? else { return Ok(()) };
        if self.sink.pending_requests(STREAM) == 0 || !activity.has_room() {
            return Ok(());
        }
        let sample = self.encoder.encode_yuyv(frame, stride).map_err(io::Error::other)?;
        match self.sink.send_sample(STREAM, sample) {
            SampleDelivery::Sent => {
                activity.samples.fetch_add(1, Ordering::Relaxed);
            }
            // A Stop or another Start is on its way.
            SampleDelivery::Stopped => {}
            SampleDelivery::NotRequested | SampleDelivery::Rejected | SampleDelivery::Failed => {
                self.encoder.force_key_frame();
            }
        }
        Ok(())
    }
}

/// The camera thread: runs the commands, and streams in between. Ends when the backend is
/// dropped.
fn work(commands: &Receiver<Command>, mut open: Opener, activity: &Activity) {
    let mut stream: Option<Stream> = None;
    loop {
        let command = if stream.is_some() {
            match commands.try_recv() {
                Ok(command) => Some(command),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        } else {
            match commands.recv() {
                Ok(command) => Some(command),
                Err(_) => return,
            }
        };
        match command {
            Some(Command::Start(mode, sink)) => {
                drop(stream.take()); // the device is released before it is opened again
                stream = start(&mut open, mode, sink, activity);
            }
            Some(Command::Stop) => stream = None,
            None => {}
        }
        if stream.as_ref().is_some_and(|running| !running.sink.is_active()) {
            stream = None; // the host stopped it: a Stop lost to a full queue must not keep the device open
        }
        if let Some(running) = stream.as_mut()
            && let Err(e) = running.step(activity)
        {
            lost(activity, &e);
            stream = None;
        }
    }
}

fn start(open: &mut Opener, mode: Mode, sink: SampleSink, activity: &Activity) -> Option<Stream> {
    match Stream::open(open, mode, sink) {
        Ok(stream) => {
            log(&format!("olass-client: camera streaming {}x{} every {}/{} s", mode.width, mode.height, mode.interval.0, mode.interval.1));
            Some(stream)
        }
        Err(e) => {
            lost(activity, &e);
            None
        }
    }
}

fn lost(activity: &Activity, e: &io::Error) {
    log(&format!("olass-client: camera lost: {e}"));
    activity.lost.store(true, Ordering::Release);
    activity.streaming.store(false, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cam::encode::tests::{IDR, PPS, SPS, nal_types, pattern};
    use crate::session::h264::{Health, SoftwareDecoder};
    use ironrdp::core::{decode, encode_vec};
    use ironrdp::dvc::pdu::{DrdynvcClientPdu, DrdynvcDataPdu};
    use ironrdp::dvc::{DvcChannelListener as _, DvcClientProcessor, DvcMessage, DvcProcessor as _};
    use ironrdp_rdpecam::server::{DesiredCameraFormat, DeviceServer, EnumerationServer};
    use ironrdp_rdpecam::pdu::{DeviceMessage, DevicePdu};
    use ironrdp_rdpecam::{DeviceDescriptor, ProtocolVersion};
    use std::num::NonZeroU8;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;

    const W: usize = 160;
    const H: usize = 120;
    const MODES: [Mode; 2] =
        [Mode { width: 160, height: 120, interval: (1, 30) }, Mode { width: 64, height: 48, interval: (1, 15) }];
    /// Pace of the synthetic camera.
    const FRAME: Duration = Duration::from_millis(5);
    const WAIT: Duration = Duration::from_secs(5);
    const ENUMERATION: u32 = 1;
    const DEVICE: u32 = 2;

    /// Synthetic frames (never a real picture, D6); fails after `fail_after` frames when set.
    struct Pattern {
        mode: Mode,
        t: usize,
        frame: Vec<u8>,
        fail_after: Option<usize>,
    }

    impl Source for Pattern {
        fn next_frame(&mut self) -> io::Result<Option<&[u8]>> {
            std::thread::sleep(FRAME);
            if self.fail_after.is_some_and(|n| self.t >= n) {
                return Err(io::Error::new(io::ErrorKind::NotConnected, "unplugged"));
            }
            self.frame = pattern(self.mode.width as usize, self.mode.height as usize, self.t);
            self.t += 1;
            Ok(Some(&self.frame))
        }

        fn stride(&self) -> usize {
            self.mode.width as usize * 2
        }
    }

    /// An opener of synthetic cameras that counts how many are open at once.
    fn opener(fail_after: Option<usize>, open_now: Arc<AtomicUsize>, opened: Arc<AtomicUsize>) -> Opener {
        struct Counted(Pattern, Arc<AtomicUsize>);
        impl Source for Counted {
            fn next_frame(&mut self) -> io::Result<Option<&[u8]>> {
                self.0.next_frame()
            }
            fn stride(&self) -> usize {
                self.0.stride()
            }
        }
        impl Drop for Counted {
            fn drop(&mut self) {
                self.1.fetch_sub(1, Ordering::SeqCst);
            }
        }
        Box::new(move |mode| {
            assert_eq!(open_now.fetch_add(1, Ordering::SeqCst), 0, "the device is opened while still open");
            opened.fetch_add(1, Ordering::SeqCst);
            let pattern = Pattern { mode, t: 0, frame: Vec::new(), fail_after };
            Ok(Box::new(Counted(pattern, Arc::clone(&open_now))) as Box<dyn Source>)
        })
    }

    /// Polls `ready` until it gives a value, for at most `WAIT`.
    fn wait_for<T>(mut ready: impl FnMut() -> Option<T>) -> Option<T> {
        let deadline = std::time::Instant::now() + WAIT;
        loop {
            if let Some(value) = ready() {
                return Some(value);
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(FRAME);
        }
    }

    fn synthetic(fail_after: Option<usize>) -> Opener {
        opener(fail_after, Arc::default(), Arc::default())
    }

    fn encoded(messages: Vec<DvcMessage>) -> Vec<Vec<u8>> {
        messages.iter().map(|m| encode_vec(&**m).expect("encode")).collect()
    }

    /// The payload of one Sample Response as the server's DRDYNVC would rebuild it from the
    /// DVC data PDUs it came in (a key frame is split across several).
    fn payload(messages: Vec<SvcMessage>) -> Vec<u8> {
        let mut data = Vec::new();
        for message in messages {
            let pdu = message.encode_unframed_pdu().expect("encode");
            match decode::<DrdynvcClientPdu>(&pdu).expect("DRDYNVC PDU") {
                DrdynvcClientPdu::Data(DrdynvcDataPdu::DataFirst(part)) => data.extend_from_slice(part.data()),
                DrdynvcClientPdu::Data(DrdynvcDataPdu::Data(part)) => data.extend_from_slice(part.data()),
                _ => panic!("not a data PDU"),
            }
        }
        data
    }

    /// Each sample the server received, with its media type.
    type Received = Arc<Mutex<Vec<(MediaType, Vec<u8>)>>>;

    /// The client's channels negotiated with IronRDP's server side, in process: the
    /// enumeration, then the device channel up to streaming.
    struct Loopback {
        client: Box<dyn DvcClientProcessor>,
        server: DeviceServer,
        link: Link,
        received: Received,
    }

    impl Loopback {
        fn new(open: Opener, outstanding: u8) -> Loopback {
            let channels = channels_with("Test camera".into(), "usb-test-1".into(), MODES.to_vec(), open).expect("channels");
            let Channels { mut enumeration, mut device, link } = channels;
            let added = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&added);
            let mut enum_server = EnumerationServer::new(
                Box::new(move |_, d: DeviceDescriptor| seen.lock().unwrap().push(d)),
                Box::new(|_, _| {}),
            );
            enum_server.start(ENUMERATION).unwrap();
            let mut to_server = encoded(enumeration.start(ENUMERATION).unwrap());
            while let Some(pdu) = to_server.pop() {
                for answer in encoded(enum_server.process(ENUMERATION, &pdu).unwrap()) {
                    to_server.extend(encoded(enumeration.process(ENUMERATION, &answer).unwrap()));
                }
            }
            let descriptor = added.lock().unwrap().pop().expect("the camera is announced");
            assert_eq!((descriptor.display_name.as_str(), descriptor.channel_name.as_str()), ("Test camera", "usb-test-1"));
            let received = Arc::new(Mutex::new(Vec::new()));
            let sink = Arc::clone(&received);
            let desired = DesiredCameraFormat { width: 160, height: 120, frame_rate: 30.0, max_width: 640, max_height: 480 };
            let server = DeviceServer::new(
                &descriptor,
                ProtocolVersion::V2,
                desired,
                Box::new(move |media_type, sample| sink.lock().unwrap().push((media_type, sample.to_vec()))),
            )
            .with_h264(true)
            .with_outstanding_sample_requests(NonZeroU8::new(outstanding).unwrap());
            let mut client = device.create(DEVICE).expect("the device channel is accepted");
            client.start(DEVICE).unwrap();
            let mut lb = Loopback { client, server, link, received };
            let first = lb.server.start(DEVICE).unwrap();
            lb.exchange(first);
            lb
        }

        /// Hands server messages to the client and the answers back, until nobody answers.
        fn exchange(&mut self, mut to_client: Vec<DvcMessage>) {
            while !to_client.is_empty() {
                let mut next = Vec::new();
                for request in encoded(to_client) {
                    for answer in encoded(self.client.process(DEVICE, &request).unwrap()) {
                        next.extend(self.server.process(DEVICE, &answer).unwrap());
                    }
                }
                to_client = next;
            }
        }

        /// Takes one sample from the session queue and hands it to the server.
        fn deliver(&mut self) {
            let messages = wait_for(|| self.link.take_sample()).expect("a sample from the camera thread");
            let requests = self.server.process(DEVICE, &payload(messages)).unwrap();
            self.exchange(requests);
        }

        /// Hands the client a request the host could send, ignoring the answer.
        fn host(&mut self, pdu: DevicePdu) {
            let request = encode_vec(&DeviceMessage::new(ProtocolVersion::V2, pdu)).unwrap();
            let _ = self.client.process(DEVICE, &request).unwrap();
        }

        fn samples(&self) -> Vec<(MediaType, Vec<u8>)> {
            self.received.lock().unwrap().clone()
        }
    }

    #[test]
    fn only_h264_media_types_are_offered_one_per_mode() {
        let mut webcam = Webcam::new(synthetic(None), &MODES, Arc::default()).unwrap();
        let offered = webcam.media_types(STREAM).unwrap();
        assert!(offered.iter().all(|m| m.format == MediaFormat::H264 && m.flags == MediaType::DECODING_REQUIRED), "{offered:?}");
        let sizes: Vec<_> = offered.iter().map(|m| (m.width, m.height, m.frame_rate_numerator, m.frame_rate_denominator)).collect();
        assert_eq!(sizes, [(160, 120, 30, 1), (64, 48, 15, 1)]);
        assert_eq!(webcam.current_media_type(STREAM).unwrap(), offered[0]);
    }

    #[test]
    fn the_summary_says_whether_a_camera_was_offered_and_how_many_samples_went() {
        assert_eq!(summary(None), "camera=none");
        let Channels { link, .. } = channels_with("Cam".into(), "usb-x".into(), MODES.to_vec(), synthetic(None)).unwrap();
        link.activity.samples.store(42, Ordering::Relaxed);
        assert_eq!(summary(Some(&link)), "camera samples=42");
    }

    #[test]
    fn without_a_camera_nothing_is_registered() {
        let (_, link) = register(DrdynvcClient::new(), None);
        assert!(link.is_none());
    }

    #[test]
    fn a_camera_without_modes_is_not_offered() {
        assert!(Webcam::new(synthetic(None), &[], Arc::default()).is_none());
    }

    #[test]
    fn the_host_gets_decodable_h264_samples_through_the_rdpecam_server() {
        let mut lb = Loopback::new(synthetic(None), 1);
        assert!(lb.link.activity.is_streaming());
        for _ in 0..5 {
            lb.deliver();
        }
        let samples = lb.samples();
        assert_eq!(samples.len(), 5);
        assert!(samples.iter().all(|(m, _)| m.format == MediaFormat::H264 && (m.width, m.height) == (160, 120)));
        let types = nal_types(&samples[0].1);
        assert!([SPS, PPS, IDR].iter().all(|t| types.contains(t)), "{types:?}");
        let mut decoder = SoftwareDecoder::open(Health::default()).expect("decoder (apk add openh264)");
        for (_, sample) in &samples {
            let picture = decoder.decode_yuv420(sample).expect("every sample decodes in order");
            assert_eq!((usize::from(picture.width()), usize::from(picture.height())), (W, H));
        }
        // The server asked for a sixth sample after the fifth: it may be on its way already.
        assert!(lb.link.activity.samples() >= 5);
    }

    #[test]
    fn while_the_session_is_behind_the_camera_encodes_nothing() {
        // Four requests at once and a session that takes nothing: the camera fills the queue
        // (2) and then waits. Had it sent a third sample, the send would fail and the next
        // sample would be a key frame.
        let mut lb = Loopback::new(synthetic(None), 4);
        wait_for(|| (lb.link.activity.samples() == 2).then_some(())).expect("the queue fills");
        std::thread::sleep(FRAME * 10); // room for a wrong encode to happen; cannot fail a right one
        assert_eq!(lb.link.activity.samples(), 2);
        lb.deliver();
        lb.deliver();
        lb.deliver();
        let samples = lb.samples();
        assert!(nal_types(&samples[0].1).contains(&IDR));
        assert!(!nal_types(&samples[1].1).contains(&IDR), "the second queued sample is a P frame");
        assert!(!nal_types(&samples[2].1).contains(&IDR), "no send failed: {:?}", nal_types(&samples[2].1));
    }

    #[test]
    fn stopping_releases_the_device_and_a_new_start_opens_it_again() {
        let (open_now, opened) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let mut lb = Loopback::new(opener(None, Arc::clone(&open_now), Arc::clone(&opened)), 1);
        lb.deliver();
        let stop = lb.server.stop().expect("a Stop Streams Request");
        lb.exchange(vec![stop]);
        assert!(!lb.link.activity.is_streaming());
        let deadline = std::time::Instant::now() + WAIT;
        while open_now.load(Ordering::SeqCst) != 0 {
            assert!(std::time::Instant::now() < deadline, "the device stays open after Stop");
            std::thread::sleep(FRAME);
        }
        assert_eq!(opened.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_camera_that_fails_is_reported_lost_once() {
        let lb = Loopback::new(synthetic(Some(3)), 1);
        let deadline = std::time::Instant::now() + WAIT;
        while !lb.link.activity.take_lost() {
            assert!(std::time::Instant::now() < deadline, "the failure is not reported");
            std::thread::sleep(FRAME);
        }
        assert!(!lb.link.activity.take_lost(), "reported once");
        wait_for(|| (!lb.link.activity.is_streaming()).then_some(())).expect("a lost camera is not streaming");
    }

    #[test]
    fn a_lost_camera_is_seen_stopped_and_lost_together_once() {
        let activity = Activity::default();
        activity.streaming.store(true, Ordering::Relaxed);
        lost(&activity, &io::Error::other("unplugged"));
        assert_eq!(activity.state(), (false, true));
        assert_eq!(activity.state(), (false, false), "reported once");
    }

    #[test]
    fn a_camera_that_cannot_open_ends_the_stream_and_is_reported_lost() {
        let lb = Loopback::new(Box::new(|_| Err(io::Error::other("busy"))), 1);
        wait_for(|| (!lb.link.activity.is_streaming()).then_some(())).expect("still streaming after a failed open");
        assert!(lb.link.activity.take_lost(), "the failed open is not reported");
    }

    #[test]
    fn a_stop_lost_to_a_full_command_queue_still_releases_the_device() {
        // The first open blocks until released, so the commands after it pile up: Stop and Start
        // fill the queue (2) and the last Stop cannot be queued.
        let (open_now, opened) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (entered_tx, entered) = sync_channel(1);
        let (release, release_rx) = sync_channel::<()>(1);
        let mut gate = Some((entered_tx, release_rx));
        let mut counted = opener(None, Arc::clone(&open_now), Arc::clone(&opened));
        let open: Opener = Box::new(move |mode| {
            if let Some((entered, release)) = gate.take() {
                entered.send(()).unwrap();
                release.recv().unwrap();
            }
            counted(mode)
        });
        let mut lb = Loopback::new(open, 1);
        entered.recv_timeout(WAIT).expect("the camera thread opens the device");
        let start = vec![StartStreamInfo { stream_index: STREAM, media_type: media_type(MODES[0]).unwrap() }];
        lb.host(DevicePdu::StopStreamsRequest);
        lb.host(DevicePdu::StartStreamsRequest(start));
        lb.host(DevicePdu::StopStreamsRequest);
        release.send(()).unwrap(); // before any assert: a panic with the thread blocked would hang the drop
        assert!(!lb.link.activity.is_streaming());
        let released = || (opened.load(Ordering::SeqCst) == 2 && open_now.load(Ordering::SeqCst) == 0).then_some(());
        wait_for(released).expect("the device stays open after a lost Stop");
    }

    #[test]
    fn the_device_channel_is_declined_when_the_camera_thread_cannot_be_made() {
        // No modes: the factory returns no backend and IronRDP declines the channel.
        let Channels { mut enumeration, mut device, .. } =
            channels_with("Cam".into(), "usb-x".into(), Vec::new(), synthetic(None)).unwrap();
        let _ = enumeration.start(ENUMERATION).unwrap();
        let response = encode_vec(&ironrdp_rdpecam::pdu::EnumerationPdu::SelectVersionResponse(ProtocolVersion::V2)).unwrap();
        let _ = enumeration.process(ENUMERATION, &response).unwrap();
        assert!(device.create(DEVICE).is_none());
    }
}
