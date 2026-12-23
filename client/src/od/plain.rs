// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! `olass-client od-plain` and `od-paired`: the receiver, without encryption or as it is on a
//! laptop, on a screen in memory, to run it against real senders in a container. Compiled only
//! with the feature `plain-listener`.

use super::serve::{Event, Security, Server, Setup, Signal};
use super::webcam::Found;
use crate::cam::{Mode, fake};
use crate::app::notice::{NOTE_PATH, Notice, TIMING};
use crate::app::screen::draw_frames;
use crate::present::{MemScreen, Rect, Screen, cursor::Shape};
use crate::i18n::Messages;
use crate::session::egfx::open_decoder;
use crate::status::{FONT_PATH, StatusPainter};
use std::io;
use std::net::TcpListener;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// Listens on `port` for `secs` seconds with a panel of `size`, says every second what the
/// screen got, and writes the last picture to `out` as PPM.
pub fn run(port: u16, size: (u32, u32), secs: u64, out: &str) -> io::Result<()> {
    let painter = StatusPainter::new(&std::fs::read(FONT_PATH)?).map_err(io::Error::other)?;
    let mut notice = Notice::new(NOTE_PATH, Rc::new(painter), TIMING);
    let signal = Arc::new(Signal::new()?);
    let (events, sessions) = channel();
    let setup = Setup { id: format!("OLASS-TEST-{}x{}", size.0, size.1), name: "OLaSS test".into(), panel: size, open: |avc| open_decoder(avc, &Default::default()) };
    let server = Server { listener: TcpListener::bind(("0.0.0.0", port))?, security: Security::Plain, setup, signal: signal.clone(), events };
    let network = std::thread::spawn(move || server.run());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(secs));
        signal.stop();
    });
    let mut screen = Counted { screen: MemScreen::new(size.0, size.1), flips: 0, moves: 0, shapes: 0, since: Instant::now(), out: None };
    while let Ok(event) = sessions.recv() {
        let Event::Session(frames) = event else { continue };
        println!("session");
        draw_frames(&mut screen, frames, &mut notice)?;
    }
    network.join().expect("the network thread")?;
    write_ppm(&screen.screen, out)
}

/// The laptop itself, with the identity in `path`, for `secs` seconds: says the status line and
/// the pairing code too, and writes the picture every second.
pub fn run_paired(path: &str, size: (u32, u32), secs: u64, out: &str) -> io::Result<()> {
    let painter = Rc::new(StatusPainter::new(&std::fs::read(FONT_PATH)?).map_err(io::Error::other)?);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(secs));
        std::process::exit(crate::EXIT_OK);
    });
    let mut screen = Counted { screen: MemScreen::new(size.0, size.1), flips: 0, moves: 0, shapes: 0, since: Instant::now(), out: Some(out.into()) };
    let view = super::run::View {
        screen: &mut screen,
        painter: &painter,
        messages: &Messages::load(Path::new(crate::i18n::LANG_DIR), Some("en")),
        notice: Notice::new(NOTE_PATH, painter.clone(), TIMING),
        is_online: &|| true,
    };
    // The webcam's picture moves, one row and column a frame.
    let mode = Mode { width: 640, height: 480, interval: (1, 30) };
    let find = move || Some(Found { name: format!("Fake {}", size.0), mode, open: fake::opener(Duration::from_millis(33), None, Arc::default(), Arc::default()) });
    match super::run::run(view, Path::new(path), |avc| open_decoder(avc, &Default::default()), Box::new(find))? {}
}

fn write_ppm(screen: &MemScreen, out: &str) -> io::Result<()> {
    let (w, h) = screen.size();
    let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
    ppm.extend(screen.front().iter().flat_map(|px| [(px >> 16) as u8, (px >> 8) as u8, *px as u8]));
    std::fs::write(out, ppm)
}

/// A screen in memory with a cursor plane, which counts.
struct Counted {
    screen: MemScreen,
    flips: u32,
    moves: u32,
    shapes: u32,
    since: Instant,
    /// Where to write the picture at every report.
    out: Option<String>,
}

impl Counted {
    fn report(&mut self) {
        if self.since.elapsed() >= Duration::from_secs(1) {
            println!("flips={} moves={} shapes={}", self.flips, self.moves, self.shapes);
            if let Some(Err(e)) = self.out.as_ref().map(|out| write_ppm(&self.screen, out)) {
                println!("picture: {e}");
            }
            (self.flips, self.moves, self.shapes, self.since) = (0, 0, 0, Instant::now());
        }
    }
}

impl Screen for Counted {
    fn size(&self) -> (u32, u32) { self.screen.size() }
    fn stride(&self) -> u32 { self.screen.stride() }
    fn back(&mut self) -> &mut [u32] { self.screen.back() }
    fn flip(&mut self, damage: &[Rect]) -> io::Result<()> {
        self.flips += 1;
        self.report();
        self.screen.flip(damage)
    }
    fn cursor_size(&self) -> Option<(u32, u32)> { Some((256, 256)) }
    fn set_cursor(&mut self, _: Option<&Shape>) -> io::Result<()> {
        self.shapes += 1;
        Ok(())
    }
    fn move_cursor(&mut self, _: i32, _: i32) -> io::Result<()> {
        self.moves += 1;
        self.report();
        Ok(())
    }
}
