// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The webcam thread: OLaSS's own channel (`olass_secure::side`) to the computer that uses the
//! screen, and to no other. The webcam is open only while that computer asks for it.

use super::serve::{Security, Signal};
use super::link::Link;
use crate::cam::encode::H264;
use crate::cam::{self, Mode, Opener, Source};
use crate::syslog::log;
use olass_secure::side::{self, Reader};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::net::sockopt::set_socket_send_buffer_size;
use std::io;
use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often to check that the session is still there.
const TICK: Duration = Duration::from_millis(100);
/// How long a connection may take to prove itself and to have a session.
const PROVE_WITHIN: Duration = Duration::from_secs(5);
/// Pause after a failed accept, which would otherwise repeat at once.
const ACCEPT_PAUSE: Duration = Duration::from_secs(1);
const READ_SIZE: usize = 16 * 1024;
/// What the kernel may hold back on a slow network: a few pictures, not seconds of them.
const SEND_BUFFER: usize = 128 * 1024;

/// A webcam to offer and how to open it.
pub struct Found {
    pub name: String,
    pub mode: Mode,
    pub open: Opener,
}

/// Looks for the webcam.
pub type Find = Box<dyn Fn() -> Option<Found> + Send>;

/// The webcam of this laptop, looked for at every connection.
pub fn find() -> Option<Found> {
    let camera = cam::discover()?;
    let mode = *camera.modes.first()?;
    Some(Found { name: camera.name.clone(), mode, open: cam::opener_of(camera.path) })
}

pub struct Webcam {
    pub listener: TcpListener,
    pub security: Security,
    pub signal: Arc<Signal>,
    pub find: Find,
}

impl Webcam {
    /// Serves one connection at a time, for as long as the client runs.
    /// shortcut: somebody who connects and says nothing holds the place for `PROVE_WITHIN`;
    /// take several at a time, as `serve` does, if that is ever a problem.
    pub fn run(self) {
        loop {
            let link = self.listener.accept().and_then(|(sock, _)| {
                set_socket_send_buffer_size(&sock, SEND_BUFFER)?;
                self.security.link(sock)
            });
            match link {
                Ok(link) => {
                    if let Err(e) = self.serve(link) {
                        log(&format!("olass-client: webcam: {e}"));
                    }
                }
                Err(e) => {
                    log(&format!("olass-client: webcam: {e}"));
                    std::thread::sleep(ACCEPT_PAUSE);
                }
            }
        }
    }

    /// Until the computer hangs up, its session ends or the webcam fails.
    fn serve(&self, mut link: Link) -> io::Result<()> {
        let mut heard = Heard { reader: Reader::new(side::MAX_TO_LAPTOP), buf: vec![0; READ_SIZE], is_over: false };
        let Some((peer, session)) = self.wait_for_session(&mut link, &mut heard)? else { return Ok(()) };
        let mut camera = (self.find)();
        if let Some(c) = &camera {
            let about = side::Camera { name: c.name.clone(), width: c.mode.width, height: c.mode.height, fps: c.mode.fps() };
            link.send(&about.message())?;
        }
        let mut stream: Option<Stream> = None;
        while !heard.is_over && self.signal.session_of(&peer) == Some(session) {
            link.flush()?;
            if stream.is_none() {
                wait(&link)?;
            }
            heard.read(&mut link)?;
            // A program that starts turns it on, off and on again in a moment: only the last
            // word counts, but the computer starts decoding anew, from a key frame.
            let (mut is_wanted, mut is_new) = (stream.is_some(), false);
            while let Some((kind, _)) = heard.reader.take()? {
                match kind {
                    side::CAMERA_ON => is_wanted = true,
                    side::CAMERA_OFF => (is_wanted, is_new) = (false, true),
                    _ => {}
                }
            }
            match (&mut stream, &mut camera) {
                (Some(_), _) if !is_wanted => stream = None,
                (Some(s), _) if is_new => s.encoder.force_key_frame(),
                (None, Some(c)) if is_wanted => stream = Some(Stream::open(c)?),
                _ => {}
            }
            if let Some(s) = &mut stream {
                // The device sets the pace. With something still unsent a picture is left out
                // before it is encoded: the computer can decode all it gets.
                let can_send = !link.wants_write();
                if let Some(picture) = s.next(can_send)? {
                    link.send(&side::message(side::PICTURE, &picture))?;
                }
            }
        }
        Ok(())
    }

    /// The computer at the other end and the number of its live session. The computer dials as
    /// soon as it has our `hello`, which may be a moment before the session counts as live.
    fn wait_for_session(&self, link: &mut Link, heard: &mut Heard) -> io::Result<Option<(String, u64)>> {
        let since = Instant::now();
        while since.elapsed() < PROVE_WITHIN && !heard.is_over {
            wait(link)?;
            heard.read(link)?;
            link.flush()?;
            if link.is_ready() {
                let Some(peer) = self.security.peer(link) else { return Ok(None) };
                if let Some(session) = self.signal.session_of(&peer) {
                    return Ok(Some((peer, session)));
                }
            }
        }
        Ok(None)
    }
}

/// What the computer has sent.
struct Heard {
    reader: Reader,
    buf: Vec<u8>,
    is_over: bool,
}

impl Heard {
    fn read(&mut self, link: &mut Link) -> io::Result<()> {
        match link.read(&mut self.buf)? {
            Some(0) => self.is_over = true,
            Some(n) => self.reader.push(&self.buf[..n])?,
            None => {}
        }
        Ok(())
    }
}

/// The webcam while it is on; dropping it turns it off.
struct Stream {
    source: Box<dyn Source>,
    encoder: H264,
}

impl Stream {
    fn open(camera: &mut Found) -> io::Result<Stream> {
        let Mode { width, height, .. } = camera.mode;
        let encoder = H264::new(width as usize, height as usize).map_err(io::Error::other)?;
        let source = (camera.open)(camera.mode)?;
        log("olass-client: the webcam is on");
        Ok(Stream { source, encoder })
    }

    /// Waits for the next picture; `None` if it is not to be sent.
    fn next(&mut self, can_send: bool) -> io::Result<Option<Vec<u8>>> {
        let stride = self.source.stride();
        let Some(frame) = self.source.next_frame()?.filter(|_| can_send) else { return Ok(None) };
        self.encoder.encode_yuyv(frame, stride).map(Some).map_err(io::Error::other)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        log("olass-client: the webcam is off");
    }
}

/// Waits until `link` has something to read or can send what is left, or for a tick.
fn wait(link: &Link) -> io::Result<()> {
    let write = if link.wants_write() { PollFlags::OUT } else { PollFlags::empty() };
    let tick = Timespec { tv_sec: 0, tv_nsec: TICK.as_nanos() as _ };
    match poll(&mut [PollFd::new(link, PollFlags::IN | write)], Some(&tick)) {
        Ok(_) | Err(rustix::io::Errno::INTR) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cam::encode::tests::{IDR, nal_types};
    use crate::cam::fake;
    use olass_secure::identity::{Identity, Peer};
    use olass_secure::tls;
    use std::io::{Read as _, Write as _};
    use std::net::{SocketAddr, TcpStream};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const MODE: Mode = Mode { width: 64, height: 48, interval: (1, 30) };

    const PACE: Duration = Duration::from_millis(5);

    struct Laptop { addr: SocketAddr, signal: Arc<Signal>, spki: Vec<u8> }

    fn laptop(known: &Identity, find: impl Fn() -> Option<Found> + Send + 'static) -> Laptop {
        let mut me = Identity::generate().unwrap();
        me.add(Peer { id: known.id.clone(), name: "PC".into(), spki: known.spki().unwrap() });
        let spki = me.spki().unwrap();
        let me = Arc::new(Mutex::new(me));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (addr, signal) = (listener.local_addr().unwrap(), Arc::new(Signal::new().unwrap()));
        let security = Security::Paired { config: tls::server(&me).unwrap(), me };
        let webcam = Webcam { listener, security, signal: signal.clone(), find: Box::new(find) };
        std::thread::spawn(move || webcam.run());
        Laptop { addr, signal, spki }
    }

    struct Computer { link: rustls::StreamOwned<rustls::ClientConnection, TcpStream>, reader: Reader }

    impl Computer {
        fn dial(me: &Identity, to: &Laptop) -> Computer {
            let sock = TcpStream::connect(to.addr).unwrap();
            sock.set_read_timeout(Some(Duration::from_millis(400))).unwrap();
            let tls = rustls::ClientConnection::new(tls::client(me, &to.spki).unwrap(), tls::server_name()).unwrap();
            Computer { link: rustls::StreamOwned::new(tls, sock), reader: Reader::new(side::MAX_TO_COMPUTER) }
        }
        fn say(&mut self, kind: u8) { self.link.write_all(&side::message(kind, b"")).unwrap(); }
        /// `Err` when nothing comes for a while, or once the laptop has hung up.
        fn hear(&mut self) -> io::Result<(u8, Vec<u8>)> {
            let mut buf = [0; 4096];
            loop {
                if let Some(m) = self.reader.take()? { return Ok(m) }
                match self.link.read(&mut buf)? { 0 => return Err(io::ErrorKind::UnexpectedEof.into()), n => self.reader.push(&buf[..n])? }
            }
        }
        /// True if the laptop hangs up within a second or so.
        fn is_hung_up(&mut self) -> bool {
            let since = Instant::now();
            while since.elapsed() < Duration::from_secs(2) {
                match self.hear() {
                    Err(e) if !matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return true,
                    _ => {}
                }
            }
            false
        }
    }

    fn soon(what: impl Fn() -> bool) -> bool {
        (0..100).any(|_| { std::thread::sleep(Duration::from_millis(20)); what() })
    }

    #[test] fn the_webcam_is_on_only_while_the_computer_with_the_screen_asks() {
        let (open, opened) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let counts = (open.clone(), opened.clone());
        let pc = Identity::generate().unwrap();
        let laptop = laptop(&pc, move || Some(Found { name: "Fake".into(), mode: MODE, open: fake::opener(PACE, None, counts.0.clone(), counts.1.clone()) }));
        let mut computer = Computer::dial(&pc, &laptop);
        assert!(computer.hear().is_err(), "paired, but it has no screen here");
        laptop.signal.begin(Some(pc.id.clone()));
        let (kind, about) = computer.hear().unwrap();
        assert_eq!((kind, side::Camera::parse(&about).unwrap()), (side::CAMERA, side::Camera { name: "Fake".into(), width: 64, height: 48, fps: 30 }));
        assert!(computer.hear().is_err());
        assert_eq!(opened.load(Ordering::SeqCst), 0, "not opened to describe it");

        for time in 1..=2 {
            computer.say(side::CAMERA_ON);
            computer.say(side::CAMERA_ON);
            for n in 0..5 {
                let (kind, picture) = computer.hear().unwrap();
                assert_eq!((kind, nal_types(&picture).contains(&IDR)), (side::PICTURE, n == 0), "picture {n}");
            }
            assert_eq!(opened.load(Ordering::SeqCst), time);
            let again = [side::message(side::CAMERA_OFF, b""), side::message(side::CAMERA_ON, b"")].concat();
            computer.link.write_all(&again).unwrap();
            assert!((0..20).any(|_| nal_types(&computer.hear().unwrap().1).contains(&IDR)), "a new start");
            assert_eq!(opened.load(Ordering::SeqCst), time, "without closing the device");
            computer.say(side::CAMERA_OFF);
            assert!(soon(|| open.load(Ordering::SeqCst) == 0));
            while computer.hear().is_ok() {}
        }

        computer.say(side::CAMERA_ON);
        computer.hear().unwrap();
        // The same computer again: what belonged to its old session ends too.
        laptop.signal.begin(Some(pc.id.clone()));
        assert!(computer.is_hung_up());
        assert!(soon(|| open.load(Ordering::SeqCst) == 0));

        let mut computer = Computer::dial(&pc, &laptop);
        computer.hear().unwrap();
        computer.say(side::CAMERA_ON);
        computer.hear().unwrap();
        laptop.signal.end();
        assert!(computer.is_hung_up());
        assert!(soon(|| open.load(Ordering::SeqCst) == 0));
    }

    #[test] fn nobody_else_gets_anything() {
        let (pc, stranger) = (Identity::generate().unwrap(), Identity::generate().unwrap());
        let laptop = laptop(&pc, || Some(Found { name: "Fake".into(), mode: MODE, open: Box::new(|_| panic!("opened")) }));
        laptop.signal.begin(Some("another computer".into()));
        let mut computer = Computer::dial(&pc, &laptop);
        computer.say(side::CAMERA_ON);
        assert!(computer.hear().is_err(), "another computer has the screen");
        drop(computer);
        let mut computer = Computer::dial(&stranger, &laptop);
        assert_eq!(computer.hear().unwrap_err().kind(), io::ErrorKind::InvalidData, "a TLS alert");
    }

    #[test] fn a_webcam_that_fails_ends_the_connection_and_the_next_one_works() {
        let (open, opened) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let counts = (open.clone(), opened.clone());
        let pc = Identity::generate().unwrap();
        let laptop = laptop(&pc, move || Some(Found { name: "Fake".into(), mode: MODE, open: fake::opener(PACE, Some(2), counts.0.clone(), counts.1.clone()) }));
        laptop.signal.begin(Some(pc.id.clone()));
        for _ in 0..2 {
            let mut computer = Computer::dial(&pc, &laptop);
            computer.hear().unwrap();
            computer.say(side::CAMERA_ON);
            assert!(computer.is_hung_up());
            assert_eq!(open.load(Ordering::SeqCst), 0);
        }
    }

    #[test] fn a_laptop_without_a_webcam_stays_connected_and_silent() {
        let pc = Identity::generate().unwrap();
        let laptop = laptop(&pc, || None);
        laptop.signal.begin(Some(pc.id.clone()));
        let mut computer = Computer::dial(&pc, &laptop);
        computer.say(side::CAMERA_ON);
        assert!(matches!(computer.hear().unwrap_err().kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut));
    }
}
