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
        // Since the code was shown somebody may have connected, and this peer may claim its id.
        if self.signal.is_busy() {
            return Err(io::Error::other("the screen is in use"));
        }
        let mut me = self.me.lock().expect("identity lock");
        // A computer that lost its key has a new id too.
        if me.peers.iter().any(|p| p.id == peer.id && p.spki != peer.spki) {
            return Err(io::Error::other("another computer has this id"));
        }
        let mut new = me.clone();
        new.add(peer);
        new.save(&self.path).inspect_err(|e| log(&format!("olass-client: {}: {e}", self.path.display())))?;
        *me = new;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test] fn a_pairing_that_ends_while_the_screen_is_in_use_is_not_kept() {
        let (me, a, b) = (Identity::generate().unwrap(), Identity::generate().unwrap(), Identity::generate().unwrap());
        let dir = std::env::temp_dir().join(format!("olass-od-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let signal = Arc::new(Signal::new().unwrap());
        let pairing = Pairing {
            listener: TcpListener::bind("127.0.0.1:0").unwrap(), me: Arc::new(Mutex::new(me)), path: dir.join("identity.json"),
            name: "HP".into(), signal: signal.clone(), events: channel().0,
        };
        let key_of_a = a.spki().unwrap();
        pairing.keep(Peer { id: a.id.clone(), name: "A".into(), spki: key_of_a.clone() }).unwrap();
        assert!(pairing.keep(Peer { id: a.id.clone(), name: "B".into(), spki: b.spki().unwrap() }).is_err(), "the id is taken");
        signal.begin(Some(a.id.clone()));
        assert!(pairing.keep(Peer { id: b.id.clone(), name: "B".into(), spki: b.spki().unwrap() }).is_err());
        let me = pairing.me.lock().unwrap();
        assert_eq!((me.peers.len(), &me.peers[0].spki), (1, &key_of_a));
        drop(me);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
