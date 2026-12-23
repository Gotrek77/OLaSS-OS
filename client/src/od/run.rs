// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! `olass-client run` with `SD_CLIENT=opendisplay`: wait for the computer, showing what to do or
//! the pairing code, and draw its screen while it is connected.

use super::BASE_PORT;
use super::announce::{machine_name, services};
use super::pair::Pairing;
use super::serve::{Event, Security, Server, Setup, Signal};
use super::video::Opener;
use super::side::{Find, POWER_PATH, Side};
use crate::app::notice::Notice;
use crate::app::screen::draw_frames;
use crate::i18n::Messages;
use crate::present::Screen;
use crate::status::StatusPainter;
use crate::syslog::log;
use olass_secure::identity::Identity;
use olass_secure::pairing::Prompt;
use olass_secure::{PAIR_PORT_OFFSET, SIDE_PORT_OFFSET, TLS_PORT_OFFSET, tls};
use std::convert::Infallible;
use std::io;
use std::net::TcpListener;
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Made and saved on the stick by sd-identity.
pub const IDENTITY_PATH: &str = "/var/lib/olass/identity.json";
/// How often to look at the network while nobody is connected.
const POLL: Duration = Duration::from_secs(2);

/// What the main thread needs besides the network.
pub struct View<'a> {
    pub screen: &'a mut dyn Screen,
    pub painter: &'a StatusPainter,
    pub messages: &'a Messages,
    pub notice: Notice,
    /// True if the network is up.
    pub is_online: &'a dyn Fn() -> bool,
}

/// `olass-client od-services FILE`: the avahi service file for the identity in FILE, which is
/// made if there is none.
pub fn print_services(path: &Path) -> io::Result<()> {
    print!("{}", services(&identity(path)?.id, &machine_name()));
    Ok(())
}

/// The identity in `path`. A damaged one is put aside: the laptop has to be paired again, but
/// it works, and nobody could repair it here.
fn identity(path: &Path) -> io::Result<Identity> {
    match Identity::load_or_create(path) {
        Err(e) if e.kind() == io::ErrorKind::InvalidData => {
            log(&format!("olass-client: {}: {e}: starting with a new identity", path.display()));
            std::fs::rename(path, path.with_extension("bad"))?;
            Identity::load_or_create(path)
        }
        result => result,
    }
}

/// Serves for as long as the client runs; returns only what went wrong.
pub fn run(mut view: View<'_>, path: &Path, open: Opener, find: Find) -> io::Result<Infallible> {
    let bind = |offset| TcpListener::bind(("0.0.0.0", BASE_PORT + offset));
    let me = identity(path)?;
    let setup = Setup { id: me.id.clone(), name: machine_name(), panel: view.screen.size(), open };
    let me = Arc::new(Mutex::new(me));
    let config = tls::server(&me)?;
    let security = || Security::Paired { config: config.clone(), me: me.clone() };
    let signal = Arc::new(Signal::new()?);
    let (events, heard) = channel();
    let pairing = Pairing { listener: bind(PAIR_PORT_OFFSET)?, me: me.clone(), path: path.into(), name: setup.name.clone(), signal: signal.clone(), events: events.clone() };
    let side = Side { listener: bind(SIDE_PORT_OFFSET)?, security: security(), signal: signal.clone(), find, power: POWER_PATH.into() };
    let server = Server { listener: bind(TLS_PORT_OFFSET)?, security: security(), setup, signal, events };
    std::thread::spawn(move || pairing.run());
    std::thread::spawn(move || side.run());
    std::thread::spawn(move || {
        // Without this thread the laptop is deaf: start again.
        let end = server.run();
        log(&format!("olass-client: network: {end:?}"));
        std::process::exit(crate::EXIT_ERROR);
    });
    view.draw(&heard, &me)
}

impl View<'_> {
    fn draw(&mut self, events: &Receiver<Event>, me: &Mutex<Identity>) -> io::Result<Infallible> {
        let mut code = None;
        let mut shown = String::new();
        loop {
            let is_paired = !me.lock().expect("identity lock").peers.is_empty();
            let text = status(self.messages, code.as_ref(), (self.is_online)(), is_paired);
            if text != shown {
                self.painter.draw(self.screen, &text)?;
                #[cfg(feature = "plain-listener")]
                println!("status: {text}");
                shown = text;
            }
            match events.recv_timeout(POLL) {
                Ok(Event::Session(frames)) => {
                    draw_frames(self.screen, frames, &mut self.notice)?;
                    shown.clear();
                }
                Ok(Event::Code(new)) => code = new,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(io::Error::other("the network threads ended")),
            }
        }
    }
}

/// The line on the screen while nobody is connected.
fn status(messages: &Messages, code: Option<&Prompt>, is_online: bool, is_paired: bool) -> String {
    match code {
        // In two groups, easier to read out.
        Some(p) => messages.get("client_od_code", &format!("{} {} ({})", &p.code[..3], &p.code[3..], p.name)),
        None if !is_online => messages.get("client_nonet", ""),
        None if is_paired => messages.get("client_od_waiting", &machine_name()),
        None => messages.get("client_od_unpaired", &machine_name()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::notice::TIMING;
    use crate::od::video::tests::software;
    use crate::present::MemScreen;
    use olass_secure::pairing::{Failure, request};
    use std::net::TcpStream;
    use std::rc::Rc;
    use std::sync::Mutex as StdMutex;

    /// A catalog of its own: the package is tested without the repository's lang/.
    fn messages() -> Messages {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("olass-od-lang-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("en.lang"), "client_nonet=offline\nclient_od_code=code %s\nclient_od_waiting=%s waits\nclient_od_unpaired=pair %s\n").unwrap();
        let messages = Messages::load(&dir, Some("en"));
        std::fs::remove_dir_all(&dir).unwrap();
        messages
    }

    #[test] fn the_line_says_what_to_do() {
        let m = messages();
        let code = Prompt { code: "042137".into(), name: "PC".into() };
        assert_eq!(status(&m, Some(&code), false, false), "code 042 137 (PC)");
        assert_eq!(status(&m, None, false, true), "offline");
        assert!(status(&m, None, true, false).starts_with("pair OLaSS"));
        assert!(status(&m, None, true, true).ends_with(" waits"));
    }

    /// The whole laptop on local ports: a computer pairs with the code, connects, and while it
    /// is connected nobody else can pair.
    #[test] fn a_computer_pairs_and_then_connects() {
        let dir = std::env::temp_dir().join(format!("olass-od-run-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("identity.json");
        std::fs::write(&path, "damaged").unwrap();
        let (tls_port, pair_port) = (TcpListener::bind("127.0.0.1:0").unwrap(), TcpListener::bind("127.0.0.1:0").unwrap());
        let (tls_addr, pair_addr) = (tls_port.local_addr().unwrap(), pair_port.local_addr().unwrap());
        // The code comes from the pairing thread's events, which `View::draw` would show.
        let me = identity(&path).unwrap();
        assert!(dir.join("identity.bad").exists());
        let me = Arc::new(StdMutex::new(me));
        let signal = Arc::new(Signal::new().unwrap());
        let (events, heard) = channel();
        let pairing = Pairing { listener: pair_port, me: me.clone(), path: path.clone(), name: "HP".into(), signal: signal.clone(), events: events.clone() };
        let setup = Setup { id: me.lock().unwrap().id.clone(), name: "HP".into(), panel: (320, 180), open: software };
        let server = Server { listener: tls_port, security: Security::Paired { config: tls::server(&me).unwrap(), me: me.clone() }, setup, signal, events };
        std::thread::spawn(move || pairing.run());
        std::thread::spawn(move || server.run());

        let pc = Identity::generate().unwrap();
        let mut ask = |_: &str| match heard.recv().unwrap() { Event::Code(Some(p)) => Some(p.code), _ => None };
        let laptop = request(&TcpStream::connect(pair_addr).unwrap(), &pc, "PC", None, &mut ask).unwrap();
        assert_eq!(laptop.id, me.lock().unwrap().id);
        assert_eq!(Identity::load(&path).unwrap().peers[0].id, pc.id, "saved");
        assert!(matches!(heard.recv().unwrap(), Event::Code(None)));

        use std::io::Read as _;
        let tls = rustls::ClientConnection::new(tls::client(&pc, &laptop.spki).unwrap(), tls::server_name()).unwrap();
        let mut link = rustls::StreamOwned::new(tls, TcpStream::connect(tls_addr).unwrap());
        assert!(link.read(&mut [0; 4096]).unwrap() > 0, "the laptop's hello");
        assert!(matches!(heard.recv().unwrap(), Event::Session(_)));
        std::thread::sleep(Duration::from_millis(50));
        let refused = request(&TcpStream::connect(pair_addr).unwrap(), &Identity::generate().unwrap(), "X", None, &mut |_| None);
        assert_eq!(refused, Err(Failure::Unavailable));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test] fn the_code_is_drawn_and_taken_away() {
        let painter = Rc::new(StatusPainter::new(&crate::status::tests::test_font()).unwrap());
        let mut screen = MemScreen::new(640, 360);
        let (events, heard) = channel();
        let me = StdMutex::new(Identity::generate().unwrap());
        let m = messages();
        let drawn = |code: Option<Prompt>| {
            let mut s = MemScreen::new(640, 360);
            painter.draw(&mut s, &status(&m, code.as_ref(), true, false)).unwrap();
            s.front().to_vec()
        };
        let code = Prompt { code: "123456".into(), name: "PC".into() };
        events.send(Event::Code(Some(code.clone()))).unwrap();
        drop(events);
        let mut view = View { screen: &mut screen, painter: &painter, messages: &m, notice: Notice::new("/nonexistent", painter.clone(), TIMING), is_online: &|| true };
        assert!(view.draw(&heard, &me).is_err(), "ends with the threads");
        assert_eq!(screen.front(), drawn(Some(code)));
    }
}
