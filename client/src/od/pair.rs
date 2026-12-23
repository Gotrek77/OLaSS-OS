// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The pairing thread: one attempt at a time, and only while nobody uses the screen, which has
//! to show the code.

use super::serve::{Event, Signal};
use crate::syslog::log;
use olass_secure::identity::{Identity, Peer};
use olass_secure::pairing::{Guard, receive, refuse};
use std::io;
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Pause after a failed accept (out of files, say), which would otherwise repeat at once.
const ACCEPT_PAUSE: Duration = Duration::from_secs(1);

pub struct Pairing {
    pub listener: TcpListener,
    pub me: Arc<Mutex<Identity>>,
    /// Where `me` is saved.
    pub path: PathBuf,
    /// The name the computer shows.
    pub name: String,
    pub signal: Arc<Signal>,
    pub events: Sender<Event>,
}

impl Pairing {
    /// Serves attempts until the main thread is gone.
    pub fn run(self) {
        let mut guard = Guard::default();
        loop {
            let sock = match self.listener.accept() {
                Ok((sock, _)) => sock,
                Err(e) => {
                    log(&format!("olass-client: pairing: {e}"));
                    std::thread::sleep(ACCEPT_PAUSE);
                    continue;
                }
            };
            if self.signal.is_busy() {
                refuse(&sock);
                continue;
            }
            let me = self.me.lock().expect("identity lock").clone();
            let mut is_heard = true;
            let mut prompt = |code| is_heard &= self.events.send(Event::Code(code)).is_ok();
            match receive(&sock, &me, &self.name, &mut guard, &mut prompt, &mut |peer| self.keep(peer)) {
                Ok(peer) => log(&format!("olass-client: paired with {} ({:?})", peer.id.escape_debug(), peer.name)),
                Err(why) => log(&format!("olass-client: pairing: {why}")),
            }
            if !is_heard {
                return;
            }
        }
    }

    /// Saves the computer, then trusts it: never one without the other.
    fn keep(&self, peer: Peer) -> io::Result<()> {
        let mut me = self.me.lock().expect("identity lock");
        let mut new = me.clone();
        new.add(peer);
        new.save(&self.path).inspect_err(|e| log(&format!("olass-client: {}: {e}", self.path.display())))?;
        *me = new;
        Ok(())
    }
}
