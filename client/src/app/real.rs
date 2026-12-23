// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The real `Env`: the same external commands sd-client uses (`ip`, `avahi-resolve`, `logger`),
//! the RDP session, and the KMS screen with the status text. External commands get a fixed argv
//! and no shell; nothing here ever formats the password.

use super::notice::{NOTE_PATH, Notice, TIMING};
use super::screen::{FRAME_QUEUE, draw_frames};
use super::{Env, run_loop};
use crate::config::{self, Config};
use crate::i18n::{LANG_DIR, Messages};
use crate::logic::{SessionEnd, State};
use crate::od::run::{self as od, View};
use crate::od::webcam;
use crate::present::Screen;
use crate::present::kms::KmsScreen;
use crate::record::Recorder;
use crate::session::{self, egfx::open_decoder};
use crate::status::{FONT_PATH, StatusPainter};
use crate::syslog::{install_panic_hook, log};
use crate::{EXIT_ERROR, EXIT_NO_KMS, EXIT_OK};
use std::net::Ipv4Addr;
use std::path::Path;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::sync_channel;
use std::time::Duration;

/// Seconds avahi-resolve may take, as RESOLVE_TIMEOUT in sd-client.
const RESOLVE_TIMEOUT_SECS: &str = "5";
/// Sleep between nothing at all when the configuration is invalid, as IDLE_SLEEP in sd-client.
const IDLE_SLEEP_SECS: u64 = 3600;

/// `olass-client run`: own the screen and keep the session going. Returns only on a startup
/// failure: EXIT_NO_KMS when there is no usable screen (no DRM/KMS, no font, or the first paint
/// failed: sd-session falls back to FreeRDP for this boot), EXIT_ERROR otherwise.
pub fn run(conf: &Path, record: Option<&Path>, timing: bool) -> i32 {
    install_panic_hook();
    let mut screen = match KmsScreen::open() {
        Ok(s) => s,
        Err(e) => { log(&format!("olass-client: {e}; falling back to FreeRDP")); return EXIT_NO_KMS }
    };
    // Without the font there is no status text: FreeRDP's session can still show it.
    let painter = match std::fs::read(FONT_PATH).map_err(|e| e.to_string()).and_then(|b| StatusPainter::new(&b)) {
        Ok(p) => Rc::new(p),
        Err(e) => { log(&format!("olass-client: font {FONT_PATH}: {e}; falling back to FreeRDP")); return EXIT_NO_KMS }
    };
    // The config may be invalid; its SD_LANG still picks the language, as sd_lang_from_conf.
    let messages = Messages::load(Path::new(LANG_DIR), config::load_lang(conf).as_deref());
    if let Err(code) = first_paint(&mut screen, &painter, &messages.get("status_starting", "")) { return code }
    let recorder = match record.map(Recorder::create).transpose() {
        Ok(r) => r,
        Err(e) => { log(&format!("olass-client: cannot record: {e}")); return EXIT_ERROR }
    };
    if config::is_opendisplay(conf) {
        let notice = Notice::new(NOTE_PATH, Rc::clone(&painter), TIMING);
        let view = View { screen: &mut screen, painter: &painter, messages: &messages, notice, is_online: &has_ipv4 };
        let Err(e) = od::run(view, Path::new(od::IDENTITY_PATH), |avc| open_decoder(avc, &Default::default()), Box::new(webcam::find));
        log(&format!("olass-client: {e}; restarting"));
        return EXIT_ERROR;
    }
    match config::load(conf) {
        Ok(cfg) => {
            let notice = Notice::new(NOTE_PATH, Rc::clone(&painter), TIMING);
            let mut env = RealEnv { cfg: &cfg, screen: &mut screen, notice, painter, messages, recorder, options: session::Options { avc: session::Avc::Hardware, timing } };
            run_loop(&mut env, &cfg, None);
            EXIT_OK
        }
        Err(e) => idle_on_bad_config(&mut screen, &painter, &messages, e.key),
    }
}

/// Show the first status line. A screen that opens but cannot flip would otherwise fail the
/// same way after every restart: EXIT_NO_KMS sends sd-session to FreeRDP instead.
fn first_paint(screen: &mut dyn Screen, painter: &StatusPainter, text: &str) -> Result<(), i32> {
    painter.draw(screen, text).map_err(|e| {
        log(&format!("olass-client: first paint: {e}; falling back to FreeRDP"));
        EXIT_NO_KMS
    })
}

/// Say the configuration is invalid and stay: exiting would make sd-session start us again
/// every few seconds, to fail the same way.
fn idle_on_bad_config(screen: &mut dyn Screen, painter: &StatusPainter, messages: &Messages, key: &str) -> ! {
    log(&format!("olass-client: invalid sd.conf: {key}"));
    paint(screen, painter, messages, State::BadConf, "");
    loop { std::thread::sleep(Duration::from_secs(IDLE_SLEEP_SECS)) }
}

struct RealEnv<'a> {
    cfg: &'a Config,
    screen: &'a mut KmsScreen,
    painter: Rc<StatusPainter>,
    notice: Notice,
    messages: Messages,
    /// Only the first connection attempt of the process is recorded: `session::run` consumes it.
    recorder: Option<Recorder>,
    /// `avc` steps down for the rest of the process each time a session's H.264 decoder fails
    /// for good (spec §6): VA-API, then OpenH264, then no H.264 (RemoteFX progressive).
    options: session::Options,
}

impl Env for RealEnv<'_> {
    fn has_ipv4(&self) -> bool {
        has_ipv4()
    }

    fn resolve(&self, host: &str) -> Option<Ipv4Addr> {
        // "--": SD_HOST may start with "-", which avahi-resolve must not read as an option.
        let name = format!("{host}.local");
        let out = output(Command::new("timeout").args([RESOLVE_TIMEOUT_SECS, "avahi-resolve", "-4", "-n", "--", &name]))?;
        parse_resolved(&out)
    }

    /// The session runs on its own thread; this one draws its frames (spec §4).
    fn connect(&mut self, addr: Ipv4Addr) -> (SessionEnd, Duration) {
        let (tx, rx) = sync_channel(FRAME_QUEUE);
        let (cfg, recorder, size, options) = (self.cfg, self.recorder.take(), self.screen.size(), self.options);
        let (screen, notice) = (&mut *self.screen, &mut self.notice);
        let (joined, drawn) = std::thread::scope(|s| {
            let session = s.spawn(move || session::run(cfg, addr, size, tx, recorder, options));
            let drawn = draw_frames(screen, rx, notice);
            (session.join(), drawn)
        });
        // A panic aborts the release build; in a debug build it is just a failed session.
        let outcome = joined.unwrap_or(session::Outcome { end: SessionEnd::Other, active: Duration::ZERO, avc: self.options.avc });
        log(&format!("olass-client end {:?}", outcome.end));
        if outcome.avc != self.options.avc {
            log(&format!("olass-client: H.264 decoding failed: the next sessions use {}", outcome.avc.name()));
            self.options.avc = outcome.avc;
        }
        if let Err(e) = drawn { screen_failed(&e) }
        (outcome.end, outcome.active)
    }

    fn show(&mut self, state: State) {
        paint(self.screen, &self.painter, &self.messages, state, &self.cfg.host);
    }

    fn sleep(&mut self, secs: u64) {
        std::thread::sleep(Duration::from_secs(secs));
    }
}

/// Draw the status line for `state`; the screen failing is fatal (see `screen_failed`).
fn paint(screen: &mut dyn Screen, painter: &StatusPainter, messages: &Messages, state: State, host: &str) {
    let text = messages.get(&format!("client_{}", state.key()), host);
    if let Err(e) = painter.draw(screen, &text) { screen_failed(&e) }
}

/// A failed flip leaves the screen unusable. Exit (the session has already ended): sd-session
/// starts us again in 3 s, which opens the screen afresh, or falls back to FreeRDP if it cannot.
fn screen_failed(e: &std::io::Error) -> ! {
    log(&format!("olass-client: screen: {e}; restarting"));
    std::process::exit(EXIT_ERROR)
}

fn has_ipv4() -> bool {
    output(Command::new("ip").args(["-4", "-o", "addr", "show"])).is_some_and(|out| has_non_lo_ipv4(&out))
}

/// Standard output of a command, None if it could not run or failed.
fn output(cmd: &mut Command) -> Option<String> {
    let out = cmd.stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// True if a line of `ip -4 -o addr show` names an interface other than lo (as sd_has_ipv4: a
/// link-local address counts, a direct cable has nothing else).
fn has_non_lo_ipv4(out: &str) -> bool {
    out.lines().any(|l| l.split_whitespace().nth(1).is_some_and(|ifc| ifc != "lo"))
}

/// The address in avahi-resolve's first line (`name<TAB>address`). Whatever the network
/// answered is accepted only as a numeric IPv4 address.
fn parse_resolved(out: &str) -> Option<Ipv4Addr> {
    out.lines().next()?.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::app::screen::tests::BrokenScreen;
    use crate::present::MemScreen;
    use crate::status::tests::test_font;

    #[test] fn a_screen_that_cannot_show_the_first_status_falls_back_to_freerdp() {
        let painter = StatusPainter::new(&test_font()).unwrap();
        let mut broken = BrokenScreen(MemScreen::new(64, 48), 0);
        assert_eq!(first_paint(&mut broken, &painter, "Starting…"), Err(EXIT_NO_KMS));
        assert_eq!(broken.1, 1);
        assert_eq!(first_paint(&mut MemScreen::new(64, 48), &painter, "Starting…"), Ok(()));
    }

    #[test] fn ipv4_outside_lo_counts() {
        let lo = "1: lo    inet 127.0.0.1/8 scope host lo\\       valid_lft forever\n";
        assert!(!has_non_lo_ipv4(lo));
        assert!(!has_non_lo_ipv4(""));
        let eth = format!("{lo}2: eth0    inet 169.254.3.4/16 scope link eth0\\       valid_lft forever\n");
        assert!(has_non_lo_ipv4(&eth));
    }

    #[test] fn resolved_address_must_be_numeric_ipv4() {
        assert_eq!(parse_resolved("mydesktop.local\t192.0.2.10\n"), Some(Ipv4Addr::new(192, 0, 2, 10)));
        assert_eq!(parse_resolved("mydesktop.local\t1.2.3.4;reboot\n"), None);
        assert_eq!(parse_resolved("mydesktop.local\tfe80::1\n"), None);
        assert_eq!(parse_resolved("mydesktop.local\n"), None);
        assert_eq!(parse_resolved(""), None);
    }
}
