// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The network thread: it listens for as long as the client runs, and keeps one session at a
//! time. The protocol itself is `opendisplay-session`'s; here are the sockets, who may connect,
//! and where things go: video to the decoding thread, the pointer straight to the screen.
//!
//! `closing` is never sent: for od-sender it means "for good", and it stops connecting again.

use super::cursor::Pointer;
use super::link::Link;
use super::video::{Opener, Queue, Stats, Video};
use crate::present::cursor::CursorUpdate;
use crate::session::Frame;
use crate::syslog::log;
use olass_secure::identity::Identity;
use olass_secure::pairing::Prompt;
use opendisplay_proto::control::{ControlMessage, Hello, Panel};
use opendisplay_session::Now;
use opendisplay_session::receiver::{ReceiverAction, ReceiverConfig, ReceiverEvent, ReceiverSession};
use rustls::ServerConfig;
use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use std::io;
use std::net::{TcpListener, TcpStream};
use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How often the session looks at the clock.
const TICK: Duration = Duration::from_millis(100);
/// How long a connection may take to prove itself (as in OpenDisplay's own receivers).
const PROVE_WITHIN: Duration = Duration::from_secs(5);
/// Connections that have not proved themselves yet, at most.
const MAX_CANDIDATES: usize = 4;
const READ_SIZE: usize = 64 * 1024;
/// Reads of one connection in a row before the others get their turn.
const READS_PER_TURN: usize = 16;
/// Frames between the session and the screen: a picture and its end.
const FRAME_QUEUE: usize = 2;
/// Panels of the laptops OLaSS is for; the sender never sends more than this anyway without
/// `videoCaps` that promise it.
const PANEL_HZ: u32 = 60;

/// What the main thread, which owns the screen, hears.
pub enum Event {
    /// A computer is connected: draw these frames until they end.
    Session(Receiver<Frame>),
    /// Show this pairing code, or take it away.
    Code(Option<Prompt>),
}

/// How connections prove who they are.
pub enum Security {
    /// TLS with the keys of the paired computers.
    Paired { me: Arc<Mutex<Identity>>, config: Arc<ServerConfig> },
    /// Only for tests: the package is built without it.
    #[cfg(any(test, feature = "plain-listener"))]
    Plain,
}

impl Security {
    pub fn link(&self, sock: TcpStream) -> io::Result<Link> {
        match self {
            Security::Paired { config, .. } => Link::new(sock, config),
            #[cfg(any(test, feature = "plain-listener"))]
            Security::Plain => Link::plain(sock),
        }
    }

    /// The id of the computer at the other end of a link that is ready.
    pub fn peer(&self, link: &Link) -> Option<String> {
        match self {
            Security::Paired { me, .. } => link.peer(&me.lock().expect("identity lock")),
            #[cfg(any(test, feature = "plain-listener"))]
            Security::Plain => Some("plain".into()),
        }
    }
}

/// Wakes the network thread from other threads.
pub struct Signal {
    fd: OwnedFd,
    lost: AtomicBool,
    stop: AtomicBool,
    user: Mutex<User>,
}

/// Who uses the screen.
#[derive(Default)]
struct User {
    /// Counts the sessions, so that the same computer connecting again is told apart.
    session: u64,
    /// The computer whose session is live.
    peer: Option<String>,
}

impl Signal {
    pub fn new() -> io::Result<Signal> {
        let fd = eventfd(0, EventfdFlags::NONBLOCK | EventfdFlags::CLOEXEC)?;
        Ok(Signal { fd, lost: AtomicBool::new(false), stop: AtomicBool::new(false), user: Mutex::default() })
    }

    fn raise(&self, flag: &AtomicBool) {
        flag.store(true, Ordering::Release);
        // Fails only when the counter is full, and then the thread is waking up already.
        let _ = rustix::io::write(&self.fd, &1u64.to_ne_bytes());
    }

    /// The video needs a key frame.
    fn video_lost(&self) {
        self.raise(&self.lost);
    }

    /// True while a computer uses the screen.
    pub fn is_busy(&self) -> bool {
        self.user.lock().expect("user lock").peer.is_some()
    }

    /// The number of the live session, if it is `peer`'s.
    pub fn session_of(&self, peer: &str) -> Option<u64> {
        let user = self.user.lock().expect("user lock");
        (user.peer.as_deref() == Some(peer)).then_some(user.session)
    }

    pub fn begin(&self, peer: Option<String>) {
        let mut user = self.user.lock().expect("user lock");
        *user = User { session: user.session + 1, peer };
    }

    pub fn end(&self) {
        self.user.lock().expect("user lock").peer = None;
    }

    /// Ends `Server::run`.
    #[cfg_attr(not(any(test, feature = "plain-listener")), expect(dead_code, reason = "the stick's client never stops listening"))]
    pub fn stop(&self) {
        self.raise(&self.stop);
    }

    fn clear(&self) {
        let _ = rustix::io::read(&self.fd, &mut [0u8; 8]);
    }
}

/// What this laptop is and how it decodes.
#[derive(Clone)]
pub struct Setup {
    /// Stable identity of this laptop, the same as in its announcements.
    pub id: String,
    /// The name the computer shows.
    pub name: String,
    pub panel: (u32, u32),
    pub open: Opener,
}

impl Setup {
    fn hello(&self) -> Hello {
        let (w, h) = self.panel;
        Hello {
            pixels_wide: w,
            pixels_high: h,
            scale: 1.0,
            device: Some(self.name.clone()),
            id: Some(self.id.clone()),
            display_max_frame_rate: Some(PANEL_HZ),
            panel: Some(Panel { pixels_wide: Some(w), pixels_high: Some(h), scale: Some(1.0), ..Panel::default() }),
            ..Hello::default()
        }
    }
}

pub struct Server {
    pub listener: TcpListener,
    pub security: Security,
    pub setup: Setup,
    pub signal: Arc<Signal>,
    pub events: Sender<Event>,
}

/// A connection that is not the session (yet).
struct Candidate {
    link: Link,
    since: Instant,
    /// The computer at the other end, once it has proved it.
    peer: Option<String>,
    /// It got our `hello`, while another session was live.
    greeted: bool,
    /// What it has sent so far.
    first: Vec<u8>,
}

/// The session.
struct Live {
    link: Link,
    peer: Option<String>,
    session: ReceiverSession,
    pointer: Pointer,
    frames: SyncSender<Frame>,
    queue: Arc<Queue>,
    video: JoinHandle<Stats>,
}

impl Server {
    /// Listens until `Signal::stop`, or until the main thread is gone.
    pub fn run(self) -> io::Result<()> {
        self.listener.set_nonblocking(true)?;
        let start = Instant::now();
        let mut buf = vec![0; READ_SIZE];
        let mut live: Option<Live> = None;
        let mut candidates: Vec<Candidate> = Vec::new();
        let mut ticked = Instant::now();
        while !self.signal.stop.load(Ordering::Acquire) {
            wait(&self.listener, &self.signal, live.as_ref(), &candidates)?;
            self.signal.clear();
            self.accept(&mut candidates);
            if let Some(l) = live.as_mut() {
                let mut result = l.read(now(start), &mut buf);
                if result.is_ok() && self.signal.lost.swap(false, Ordering::AcqRel) {
                    result = l.handle(now(start), ReceiverEvent::DecodeLost);
                }
                if result.is_ok() && ticked.elapsed() >= TICK {
                    ticked = Instant::now();
                    result = l.handle(now(start), ReceiverEvent::Tick);
                }
                if let Err(why) = result.and_then(|()| l.link.flush().map_err(|e| e.to_string())) {
                    self.signal.end(); // first: the webcam goes off without waiting for the video
                    live.take().expect("a live session").end(&why);
                }
            }
            let user = live.as_ref().map(|l| l.peer.clone());
            candidates.retain_mut(|c| {
                c.since.elapsed() < PROVE_WITHIN && c.read(&mut buf).is_ok() && self.is_welcome(c, user.as_ref())
            });
            // One at a time: the first that may be the session becomes it.
            if let Some(i) = candidates.iter_mut().position(|c| c.may_take_over(live.is_some(), &self.setup)) {
                let chosen = candidates.swap_remove(i);
                if let Some(old) = live.take() {
                    self.signal.end();
                    old.end("the same computer connected again");
                }
                match self.go_live(chosen, now(start)) {
                    Ok(started) => {
                        live = started;
                        if let Some(l) = &live {
                            self.signal.begin(l.peer.clone());
                        }
                    }
                    Err(_) => break, // the main thread is gone
                }
            }
            if live.is_none() {
                self.signal.end();
            }
        }
        if let Some(l) = live {
            l.end("the client stops");
        }
        Ok(())
    }

    fn accept(&self, candidates: &mut Vec<Candidate>) {
        while let Ok((sock, _)) = self.listener.accept() {
            if candidates.len() >= MAX_CANDIDATES {
                continue; // dropped
            }
            if let Ok(link) = self.security.link(sock) {
                candidates.push(Candidate { link, since: Instant::now(), peer: None, greeted: false, first: Vec::new() });
            }
        }
    }

    /// False for a computer that may not stay: unknown, or another one than `user`, whose
    /// session is live.
    fn is_welcome(&self, c: &mut Candidate, user: Option<&Option<String>>) -> bool {
        if c.peer.is_none() && c.link.is_ready() {
            c.peer = self.security.peer(&c.link);
            if c.peer.is_none() {
                return false; // forgotten a moment ago
            }
        }
        c.peer.is_none() || user.is_none_or(|user| *user == c.peer)
    }

    /// Starts the session of `c`; `Ok(None)` if it ended at once, `Err` if nobody draws.
    fn go_live(&self, c: Candidate, now: Now) -> Result<Option<Live>, ()> {
        let (frames, drawn) = sync_channel(FRAME_QUEUE);
        self.events.send(Event::Session(drawn)).map_err(|_| ())?;
        let queue = Arc::new(Queue::default());
        let video = std::thread::spawn({
            let (queue, frames, signal) = (Arc::clone(&queue), frames.clone(), Arc::clone(&self.signal));
            let (panel, open) = (self.setup.panel, self.setup.open);
            move || Video { queue: &queue, frames, panel, open, lost: &|| signal.video_lost() }.run()
        });
        log("olass-client: a computer is connected");
        let session = ReceiverSession::new(ReceiverConfig::new(self.setup.hello()));
        let mut live = Live { link: c.link, peer: c.peer, session, pointer: Pointer::new(self.setup.panel), frames, queue, video };
        let begun = live.handle(now, ReceiverEvent::Connected)
            .and_then(|()| live.handle(now, ReceiverEvent::Bytes(&c.first)))
            .and_then(|()| live.link.flush().map_err(|e| e.to_string()));
        Ok(match begun {
            Ok(()) => Some(live),
            Err(why) => { live.end(&why); None }
        })
    }
}

impl Candidate {
    /// Reads what it sent; an error when it has gone.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<()> {
        // What it says is looked at only once it is the session: a little is enough here.
        if self.first.is_empty() {
            match self.link.read(buf)? {
                Some(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Some(n) => self.first.extend_from_slice(&buf[..n]),
                None => {}
            }
        }
        self.link.flush()
    }

    /// With no session, any paired computer may be it. A live session is replaced only by a connection that
    /// has sent something: a probe, or the loser of a race, must not end it (§1, §6.4). It
    /// speaks only after our `hello`.
    fn may_take_over(&mut self, is_live: bool, setup: &Setup) -> bool {
        if self.peer.is_none() {
            return false;
        }
        if !is_live {
            return true;
        }
        if !self.greeted {
            self.greeted = true;
            let hello = ReceiverSession::new(ReceiverConfig::new(setup.hello()));
            if let ReceiverAction::Send(bytes) = hello.control(&ControlMessage::Hello(hello.hello().clone())) {
                let _ = self.link.send(&bytes).and_then(|()| self.link.flush());
            }
        }
        !self.first.is_empty()
    }
}

impl Live {
    /// Reads and handles what has arrived. The error says why the session is over.
    fn read(&mut self, now: Now, buf: &mut [u8]) -> Result<(), String> {
        for _ in 0..READS_PER_TURN {
            match self.link.read(buf).map_err(|e| e.to_string())? {
                None => break,
                Some(0) => return Err("the computer closed the connection".into()),
                Some(n) => self.handle(now, ReceiverEvent::Bytes(&buf[..n]))?,
            }
        }
        Ok(())
    }

    fn handle(&mut self, now: Now, event: ReceiverEvent<'_>) -> Result<(), String> {
        let mut pointer = Vec::new();
        let mut result = Ok(());
        let mut lost = false;
        for action in self.session.handle(now, event) {
            match action {
                ReceiverAction::Send(bytes) => self.link.send(&bytes).map_err(|e| e.to_string())?,
                ReceiverAction::ResetDecoder => self.queue.reset(),
                ReceiverAction::Video(video) => {
                    if let Some(sps) = video.sps {
                        self.pointer.video_size((sps.width, sps.height));
                    }
                    lost |= !self.queue.push(video.annexb, video.is_idr);
                }
                ReceiverAction::Cursor { x, y, visible } => {
                    for update in self.pointer.moved(x, y, visible) {
                        // Behind, only the last position matters.
                        if matches!((&update, pointer.last()), (CursorUpdate::Move { .. }, Some(CursorUpdate::Move { .. }))) {
                            pointer.pop();
                        }
                        pointer.push(update);
                    }
                }
                ReceiverAction::CursorImage(image) => pointer.extend(self.pointer.image(&image)),
                ReceiverAction::Close(why) => result = Err(format!("{why:?}")),
                ReceiverAction::SenderOutdated { sender_pv, required } => {
                    log(&format!("olass-client: the computer speaks version {sender_pv} of the protocol, {required} is needed: update OpenDisplay there"));
                }
                ReceiverAction::UpdateRequired(_) => log("olass-client: the computer needs a newer OLaSS-OS"),
                ReceiverAction::StreamConfig(s) => log(&format!("olass-client: video {} {}x{} at {}", s.codec, s.width, s.height, s.frames_per_second)),
                ReceiverAction::Warn(what) => log(&format!("olass-client: {what}")),
                ReceiverAction::Welcome(_) | ReceiverAction::SenderHealth(_) => {}
            }
        }
        for update in pointer {
            self.frames.send(Frame::Cursor(update)).map_err(|_| "the screen is gone")?;
        }
        if lost {
            self.handle(now, ReceiverEvent::DecodeLost)?;
        }
        result
    }

    fn end(self, why: &str) {
        self.queue.close();
        drop((self.link, self.frames));
        let stats = self.video.join().unwrap_or_default();
        log(&format!("olass-client: session: video shown={} skipped={} failed={} decoder={}", stats.shown, stats.skipped, stats.failed, stats.decoder));
        log(&format!("olass-client end {why}"));
    }
}

/// Waits until a socket or the signal has something, or for a tick when somebody is connected.
fn wait(listener: &TcpListener, signal: &Signal, live: Option<&Live>, candidates: &[Candidate]) -> io::Result<()> {
    let mut fds = vec![PollFd::new(listener, PollFlags::IN), PollFd::new(&signal.fd, PollFlags::IN)];
    // What a candidate sent stays unread until it is the session: do not wake up for it again.
    let waiting = candidates.iter().filter(|c| c.first.is_empty()).map(|c| &c.link);
    for link in live.map(|l| &l.link).into_iter().chain(waiting) {
        let write = if link.wants_write() { PollFlags::OUT } else { PollFlags::empty() };
        fds.push(PollFd::new(link, PollFlags::IN | write));
    }
    let tick = Timespec { tv_sec: 0, tv_nsec: TICK.as_nanos() as _ };
    let is_idle = live.is_none() && candidates.is_empty();
    match poll(&mut fds, (!is_idle).then_some(&tick)) {
        Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

fn now(start: Instant) -> Now {
    let wall = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    Now::new(start.elapsed(), wall.as_secs_f64() * 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::od::cursor::tests::sprite;
    use crate::od::video::tests::software;
    use opendisplay_proto::control::StreamConfig;
    use opendisplay_session::sender::{SenderAction, SenderConfig, SenderEvent, SenderSession};
    use std::io::{Read as _, Write as _};
    use std::net::{SocketAddr, TcpStream};
    use std::sync::mpsc::{TryRecvError, channel};

    const PANEL: (u32, u32) = (320, 180);

    /// The server on a port of its own, stopped at the end of the test.
    struct Laptop { addr: SocketAddr, events: Receiver<Event>, signal: Arc<Signal>, thread: Option<JoinHandle<io::Result<()>>> }
    impl Laptop {
        fn start() -> Laptop { Laptop::with(Security::Plain) }
        fn with(security: Security) -> Laptop {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let (events, rx) = channel();
            let (addr, signal) = (listener.local_addr().unwrap(), Arc::new(Signal::new().unwrap()));
            let setup = Setup { id: "laptop-1".into(), name: "Test".into(), panel: PANEL, open: software };
            let server = Server { listener, security, setup, signal: signal.clone(), events };
            Laptop { addr, events: rx, signal, thread: Some(std::thread::spawn(move || server.run())) }
        }
        fn session(&self) -> Receiver<Frame> {
            let Ok(Event::Session(frames)) = self.events.recv_timeout(Duration::from_secs(3)) else { panic!("no session") };
            frames
        }
    }
    impl Drop for Laptop {
        fn drop(&mut self) {
            self.signal.stop();
            if let Some(Err(e)) = self.thread.take().map(|t| t.join().unwrap()) { panic!("{e}") }
        }
    }

    /// A computer: OpenDisplay's own sender half on a socket.
    struct Computer { sock: Box<dyn Wire>, session: SenderSession, start: Instant, key_frames_asked: u32, hellos: Vec<Hello>, closing: bool }
    trait Wire: io::Read + io::Write {}
    impl<T: io::Read + io::Write> Wire for T {}
    fn dial(laptop: &Laptop) -> TcpStream {
        let sock = TcpStream::connect(laptop.addr).unwrap();
        sock.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        sock
    }
    impl Computer {
        fn connect(laptop: &Laptop) -> Computer { Computer::over(Box::new(dial(laptop))) }
        /// Through TLS, as `me`, to the laptop whose key is `spki`.
        fn connect_as(me: &Identity, laptop: &Laptop, spki: &[u8]) -> Computer {
            let tls = rustls::ClientConnection::new(olass_secure::tls::client(me, spki).unwrap(), olass_secure::tls::server_name()).unwrap();
            Computer::over(Box::new(rustls::StreamOwned::new(tls, dial(laptop))))
        }
        fn over(sock: Box<dyn Wire>) -> Computer {
            let mut session = SenderSession::new(SenderConfig::default());
            session.handle(now(Instant::now()), SenderEvent::Connected);
            Computer { sock, session, start: Instant::now(), key_frames_asked: 0, hellos: vec![], closing: false }
        }
        fn act(&mut self, actions: Vec<SenderAction>) {
            for action in actions {
                match action {
                    SenderAction::Send(bytes) => self.sock.write_all(&bytes).unwrap(),
                    SenderAction::Hello(hello) => self.hellos.push(hello),
                    SenderAction::RequestKeyframe => self.key_frames_asked += 1,
                    SenderAction::ReceiverClosing => self.closing = true,
                    _ => {}
                }
            }
        }
        /// Reads for a moment; false once the laptop has hung up.
        fn listen(&mut self) -> bool {
            let mut buf = [0; 4096];
            let read = self.sock.read(&mut buf);
            let t = now(self.start);
            let actions = match read {
                Ok(0) => return false,
                Ok(n) => self.session.handle(t, SenderEvent::Bytes(&buf[..n])),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => self.session.handle(t, SenderEvent::Tick),
                Err(_) => return false,
            };
            self.act(actions);
            true
        }
        /// Listens until `done`, 3 s at most.
        fn until(&mut self, done: impl Fn(&Computer) -> bool) {
            let started = Instant::now();
            while !done(self) {
                assert!(started.elapsed() < Duration::from_secs(3), "nothing happened");
                assert!(self.listen() || done(self), "hung up");
            }
        }
        /// Sends an access unit the fake decoder shows as grey `luma` after `ms`.
        fn video(&mut self, luma: u8, ms: u8, is_key: bool) {
            let mut unit = if is_key { vec![0, 0, 0, 1] } else { vec![0, 0, 0, 1, 0x41] };
            if is_key { unit.extend(SPS); unit.extend([0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80, 0, 0, 0, 1, 0x65]) }
            unit.extend([luma, ms, 0x80]);
            let actions = self.session.push_encoded_frame(now(self.start), &unit, is_key, None);
            assert!(!actions.is_empty(), "the sender half dropped the frame");
            self.act(actions);
        }
        fn pointer(&mut self, x: f64, y: f64) {
            let actions = self.session.cursor(now(self.start), x, y, true);
            self.act(actions);
        }
    }

    /// 320x180, from the test clip of OpenDisplay.
    const SPS: [u8; 23] = [0x67, 0x42, 0xc0, 0x0d, 0xda, 0x05, 0x06, 0x7e, 0x7c, 0x04, 0x40, 0x00, 0x00, 0x03, 0x00, 0x40, 0x00, 0x00, 0x0f, 0x23, 0xc5, 0x0a, 0xa8];

    fn next(frames: &Receiver<Frame>) -> Frame { frames.recv_timeout(Duration::from_secs(3)).expect("a frame") }

    #[test] fn a_computer_learns_the_panel_and_its_messages_reach_the_screen() {
        let laptop = Laptop::start();
        let mut pc = Computer::connect(&laptop);
        let frames = laptop.session();
        pc.until(|pc| !pc.hellos.is_empty());
        let hello = &pc.hellos[0];
        assert_eq!((hello.pixels_wide, hello.pixels_high, hello.id.as_deref(), hello.device.as_deref()), (320, 180, Some("laptop-1"), Some("Test")));
        assert!(hello.panel_facts().is_some() && hello.cursor_port.is_none());
        let config = pc.session.stream_config(StreamConfig { codec: "h264".into(), width: 320, height: 180, frames_per_second: 60 });
        let image = pc.session.cursor_image(sprite(8, 8.0));
        pc.act(vec![config, image]);
        pc.pointer(0.5, 0.5);
        assert!(matches!(next(&frames), Frame::Cursor(CursorUpdate::Shape(_))));
        assert!(matches!(next(&frames), Frame::Cursor(CursorUpdate::Move { x: 160, y: 90 })));
    }

    #[test] fn a_session_that_ends_makes_room_for_the_next_and_never_says_closing() {
        let laptop = Laptop::start();
        for _ in 0..3 {
            let mut pc = Computer::connect(&laptop);
            let frames = laptop.session();
            pc.until(|pc| !pc.hellos.is_empty());
            assert!(!pc.closing);
            drop(pc);
            assert!(frames.recv_timeout(Duration::from_secs(3)).is_err(), "the frames end with the session");
        }
    }

    #[test] fn a_silent_second_connection_does_not_disturb_the_session() {
        let laptop = Laptop::start();
        let mut pc = Computer::connect(&laptop);
        let frames = laptop.session();
        pc.until(|pc| !pc.hellos.is_empty());
        let mut probe = TcpStream::connect(laptop.addr).unwrap();
        probe.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        assert!(probe.read(&mut [0; 64]).unwrap() > 0, "it gets a hello");
        pc.pointer(0.0, 0.0);
        assert!(matches!(next(&frames), Frame::Cursor(_)));
        assert!(matches!(laptop.events.try_recv(), Err(TryRecvError::Empty)));
    }

    #[test] fn a_second_connection_that_speaks_replaces_the_session() {
        let laptop = Laptop::start();
        let mut first = Computer::connect(&laptop);
        let frames = laptop.session();
        first.until(|pc| !pc.hellos.is_empty());
        let mut second = Computer::connect(&laptop);
        second.until(|pc| !pc.hellos.is_empty()); // its welcome goes out with this
        let new_frames = laptop.session();
        assert!(frames.recv_timeout(Duration::from_secs(3)).is_err());
        second.pointer(0.0, 0.0);
        assert!(matches!(next(&new_frames), Frame::Cursor(_)));
        assert!(!first.closing);
    }

    #[test] fn garbage_ends_only_its_own_session() {
        let laptop = Laptop::start();
        let mut bad = TcpStream::connect(laptop.addr).unwrap();
        let frames = laptop.session();
        bad.write_all(&[0xff; 64]).unwrap();
        assert!(frames.recv_timeout(Duration::from_secs(3)).is_err());
        let mut pc = Computer::connect(&laptop);
        let _frames = laptop.session();
        pc.until(|pc| !pc.hellos.is_empty());
    }

    /// The red value of the next picture, whose flip is acknowledged; pointer moves before it.
    fn next_picture(frames: &Receiver<Frame>) -> (u8, u32) {
        let mut moves = 0;
        loop {
            match next(frames) {
                Frame::Cursor(_) => moves += 1,
                Frame::Rgba { rect, data } if (rect.w, rect.h) == (4, 2) => {
                    let Frame::End { done, .. } = next(frames) else { panic!("no end") };
                    let _ = done.send(());
                    return (data[0], moves);
                }
                Frame::Rgba { .. } => {} // the borders: the fake pictures are tiny
                Frame::End { .. } => panic!("an end without a picture"),
            }
        }
    }

    #[test] fn video_is_shown_and_an_error_asks_for_a_key_frame() {
        let laptop = Laptop::start();
        let mut pc = Computer::connect(&laptop);
        let frames = laptop.session();
        pc.until(|pc| !pc.hellos.is_empty());
        pc.video(235, 0, true);
        assert_eq!(next_picture(&frames).0, 255);
        pc.key_frames_asked = 0;
        pc.video(0, 0, false); // broken
        pc.until(|pc| pc.key_frames_asked == 1);
        pc.video(16, 0, true);
        assert_eq!(next_picture(&frames).0, 0);
    }

    #[test] fn the_pointer_does_not_wait_for_a_slow_decoder() {
        let laptop = Laptop::start();
        let mut pc = Computer::connect(&laptop);
        let frames = laptop.session();
        pc.until(|pc| !pc.hellos.is_empty());
        pc.video(100, 250, true);
        let sent = Instant::now();
        for n in 0..10 {
            pc.pointer(f64::from(n) / 10.0, 0.0);
            assert!(matches!(next(&frames), Frame::Cursor(CursorUpdate::Move { .. })));
        }
        assert!(sent.elapsed() < Duration::from_millis(200), "{:?}", sent.elapsed());
        assert_eq!(next_picture(&frames).1, 0);
    }

    #[test] fn a_decoder_too_far_behind_starts_again_from_a_key_frame() {
        let laptop = Laptop::start();
        let mut pc = Computer::connect(&laptop);
        let frames = laptop.session();
        pc.until(|pc| !pc.hellos.is_empty());
        pc.video(100, 250, true);
        for _ in 0..40 { pc.video(100, 250, false) }
        pc.until(|pc| pc.key_frames_asked > 0);
        pc.video(235, 0, true);
        while next_picture(&frames).0 != 255 {}
    }

    #[test] fn a_computer_that_goes_silent_is_given_up() {
        let laptop = Laptop::start();
        let _silent = TcpStream::connect(laptop.addr).unwrap();
        let frames = laptop.session();
        let started = Instant::now();
        assert!(frames.recv_timeout(Duration::from_secs(8)).is_err());
        assert!((5..7).contains(&started.elapsed().as_secs()), "{:?}", started.elapsed());
    }

    /// A laptop paired with `computers`, and its public key.
    fn paired(computers: &[(&str, &Identity)]) -> (Laptop, Vec<u8>) {
        let mut me = Identity::generate().unwrap();
        for (id, pc) in computers {
            me.add(olass_secure::identity::Peer { id: (*id).into(), name: (*id).into(), spki: pc.spki().unwrap() });
        }
        let spki = me.spki().unwrap();
        let me = Arc::new(Mutex::new(me));
        (Laptop::with(Security::Paired { config: olass_secure::tls::server(&me).unwrap(), me }), spki)
    }

    #[test] fn a_paired_computer_gets_its_session_encrypted() {
        let pc_id = Identity::generate().unwrap();
        let (laptop, spki) = paired(&[("PC", &pc_id)]);
        for _ in 0..2 {
            let mut pc = Computer::connect_as(&pc_id, &laptop, &spki);
            pc.until(|pc| !pc.hellos.is_empty());
            let frames = laptop.session();
            pc.pointer(0.5, 0.5);
            assert!(matches!(next(&frames), Frame::Cursor(_)));
            pc.video(235, 0, true);
            assert_eq!(next_picture(&frames).0, 255);
        }
    }

    #[test] fn a_large_message_arrives_whole_through_tls() {
        let pc_id = Identity::generate().unwrap();
        let (laptop, spki) = paired(&[("PC", &pc_id)]);
        let mut pc = Computer::connect_as(&pc_id, &laptop, &spki);
        pc.until(|pc| !pc.hellos.is_empty());
        let frames = laptop.session();
        // Several megabytes in one burst: more than any buffer on the way.
        let mut unit = vec![0, 0, 0, 1];
        unit.extend(SPS);
        unit.extend([0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80, 0, 0, 0, 1, 0x65]);
        unit.resize(3 << 20, 0x55);
        unit.extend([235, 0, 0x80]);
        let actions = pc.session.push_encoded_frame(now(pc.start), &unit, true, None);
        pc.act(actions);
        assert_eq!(next_picture(&frames).0, 255);
    }

    #[test] fn a_stranger_and_a_plain_connection_never_get_a_session() {
        let (pc_id, stranger) = (Identity::generate().unwrap(), Identity::generate().unwrap());
        let (laptop, spki) = paired(&[("PC", &pc_id)]);
        let mut unknown = rustls::StreamOwned::new(
            rustls::ClientConnection::new(olass_secure::tls::client(&stranger, &spki).unwrap(), olass_secure::tls::server_name()).unwrap(),
            TcpStream::connect(laptop.addr).unwrap());
        let refused = unknown.read(&mut [0; 64]).unwrap_err();
        assert!(olass_secure::tls::is_not_paired(&refused), "{refused:?}: it must learn why");
        let mut plain = TcpStream::connect(laptop.addr).unwrap();
        plain.write_all(&[0, 0, 0, 2, b'{', b'}']).unwrap();
        let _silent = TcpStream::connect(laptop.addr).unwrap();
        assert!(laptop.events.recv_timeout(Duration::from_millis(500)).is_err());
        // Still there for the computer it knows.
        Computer::connect_as(&pc_id, &laptop, &spki).until(|pc| !pc.hellos.is_empty());
        laptop.session();
    }

    #[test] fn another_paired_computer_does_not_take_the_screen() {
        let (first_id, second_id) = (Identity::generate().unwrap(), Identity::generate().unwrap());
        let (laptop, spki) = paired(&[("PC-1", &first_id), ("PC-2", &second_id)]);
        let mut first = Computer::connect_as(&first_id, &laptop, &spki);
        first.until(|pc| !pc.hellos.is_empty());
        let frames = laptop.session();
        let mut second = Computer::connect_as(&second_id, &laptop, &spki);
        while second.listen() {}
        assert!(second.hellos.is_empty());
        first.pointer(0.0, 0.0);
        assert!(matches!(next(&frames), Frame::Cursor(_)));
        // The same one again: its old connection is dead, whatever TCP thinks.
        let mut again = Computer::connect_as(&first_id, &laptop, &spki);
        again.until(|pc| !pc.hellos.is_empty());
        laptop.session();
    }
}
