// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! OLaSS's own channel beside the screen, over the same mutual TLS on a port of its own: what
//! OpenDisplay has no message for: the laptop's webcam, and turning the laptop off.
//!
//! A message is its kind (one byte), the length of its body (four, big endian) and the body.
//! Unknown kinds are skipped, so that either end may be newer than the other.

use serde::{Deserialize, Serialize};
use std::io;

/// Laptop to computer: the webcam it has, as JSON ([`Camera`]). Sent once, if there is one.
pub const CAMERA: u8 = 1;
/// Laptop to computer: one picture, an H.264 access unit (Annex B). The first after
/// [`CAMERA_ON`] is a key frame, and none is ever left out.
pub const PICTURE: u8 = 2;
/// Laptop to computer: it is about to do what [`POWER_OFF`] or [`RESTART`] asked.
pub const GOING: u8 = 3;
/// Computer to laptop: a program uses the webcam.
pub const CAMERA_ON: u8 = 1;
/// Computer to laptop: nobody uses it any more.
pub const CAMERA_OFF: u8 = 2;
/// Computer to laptop: the user wants it off, or started again.
pub const POWER_OFF: u8 = 3;
pub const RESTART: u8 = 4;

/// Longest body the laptop accepts, and the computer.
pub const MAX_TO_LAPTOP: usize = 1024;
pub const MAX_TO_COMPUTER: usize = 1024 * 1024;

const HEADER: usize = 5;
/// Pictures the computer accepts: no webcam mode OLaSS offers is outside this.
const SIDES: std::ops::RangeInclusive<u32> = 16..=1920;
const MAX_FPS: u32 = 60;
const MAX_NAME: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Camera {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

impl Camera {
    pub fn message(&self) -> Vec<u8> {
        message(CAMERA, &serde_json::to_vec(self).expect("plain fields"))
    }

    /// From the body of a [`CAMERA`] message, only if it makes sense.
    pub fn parse(body: &[u8]) -> io::Result<Camera> {
        let c: Camera = serde_json::from_slice(body)?;
        let is_size = |n: u32| SIDES.contains(&n) && n.is_multiple_of(2);
        let is_name = !c.name.is_empty() && c.name.len() <= MAX_NAME && !c.name.contains(char::is_control);
        if is_size(c.width) && is_size(c.height) && (1..=MAX_FPS).contains(&c.fps) && is_name { Ok(c) } else { Err(invalid("unusable webcam")) }
    }
}

pub fn message(kind: u8, body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len()).expect("a short message");
    [&[kind][..], &len.to_be_bytes(), body].concat()
}

/// Puts messages together from the bytes that arrive.
pub struct Reader {
    buf: Vec<u8>,
    max: usize,
}

impl Reader {
    /// `max` is the longest body to accept.
    pub fn new(max: usize) -> Reader {
        Reader { buf: Vec::new(), max }
    }

    /// Fails when a whole message is there already and nobody has taken it: the other end may
    /// not fill the memory while it is made to wait.
    pub fn push(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.buf.len() >= HEADER + self.max {
            return Err(invalid("too much at once"));
        }
        self.buf.extend_from_slice(bytes);
        Ok(())
    }

    /// The next whole message: its kind and body. Call it until `None` after every `push`.
    pub fn take(&mut self) -> io::Result<Option<(u8, Vec<u8>)>> {
        let Some((header, rest)) = self.buf.split_first_chunk::<HEADER>() else { return Ok(None) };
        let [kind, len @ ..] = *header;
        let len = u32::from_be_bytes(len) as usize;
        if len > self.max {
            return Err(invalid("message too long"));
        }
        let Some(body) = rest.get(..len).map(<[u8]>::to_vec) else { return Ok(None) };
        self.buf.drain(..HEADER + len);
        Ok(Some((kind, body)))
    }
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] fn messages_survive_any_split() {
        let sent = [message(CAMERA_ON, b""), message(9, b"later"), message(PICTURE, &[7; 300])].concat();
        for step in [1, 4, 6, sent.len()] {
            let (mut reader, mut got) = (Reader::new(300), vec![]);
            for part in sent.chunks(step) {
                reader.push(part).unwrap();
                while let Some(m) = reader.take().unwrap() { got.push(m) }
            }
            assert_eq!(got, [(CAMERA_ON, vec![]), (9, b"later".to_vec()), (PICTURE, vec![7; 300])]);
        }
    }

    #[test] fn a_long_message_is_refused_before_it_arrives() {
        let mut reader = Reader::new(10);
        reader.push(&[1, 0, 0, 0, 11]).unwrap();
        assert!(reader.take().is_err());
    }

    #[test] fn what_nobody_takes_does_not_pile_up() {
        let mut reader = Reader::new(10);
        assert_eq!((0..100).take_while(|_| reader.push(&message(1, b"12345")).is_ok()).count(), 2);
    }

    #[test] fn only_a_plausible_webcam_is_accepted() {
        let good = Camera { name: "HP Webcam".into(), width: 640, height: 480, fps: 30 };
        let parse = |c: &Camera| Camera::parse(&serde_json::to_vec(c).unwrap());
        assert_eq!(parse(&good).unwrap(), good);
        for bad in [Camera { width: 0, ..good.clone() }, Camera { width: 641, ..good.clone() }, Camera { height: 100_000, ..good.clone() },
                    Camera { fps: 0, ..good.clone() }, Camera { name: "a\nb".into(), ..good.clone() }, Camera { name: "x".repeat(65), ..good.clone() }] {
            assert!(parse(&bad).is_err(), "{bad:?}");
        }
        assert!(Camera::parse(b"{").is_err());
    }
}
