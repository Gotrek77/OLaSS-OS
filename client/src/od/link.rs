// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The bytes of one connection, never blocking.

use std::io::{self, ErrorKind, Read as _, Write as _};
use std::net::TcpStream;
use std::os::fd::{AsFd, BorrowedFd};

/// What this side may have waiting to be sent: its messages are small, so a peer that lets
/// this much pile up does not read any more.
const MAX_UNSENT: usize = 1024 * 1024;

pub struct Link {
    sock: TcpStream,
    unsent: Vec<u8>,
}

impl Link {
    pub fn new(sock: TcpStream) -> io::Result<Link> {
        sock.set_nonblocking(true)?;
        sock.set_nodelay(true)?;
        Ok(Link { sock, unsent: Vec::new() })
    }

    /// Reads what has arrived: `None` when nothing has, `Some(0)` at the end of the stream.
    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        would_block(self.sock.read(buf))
    }

    /// Queues `bytes`; `flush` sends them.
    pub fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.unsent.len() + bytes.len() > MAX_UNSENT {
            return Err(io::Error::new(ErrorKind::TimedOut, "the other side does not read"));
        }
        self.unsent.extend_from_slice(bytes);
        Ok(())
    }

    /// Sends what the socket takes now.
    pub fn flush(&mut self) -> io::Result<()> {
        while !self.unsent.is_empty() {
            match would_block(self.sock.write(&self.unsent))? {
                None => break,
                Some(0) => return Err(ErrorKind::WriteZero.into()),
                Some(n) => drop(self.unsent.drain(..n)),
            }
        }
        Ok(())
    }

    /// True while `flush` has something left to send.
    pub fn wants_write(&self) -> bool {
        !self.unsent.is_empty()
    }
}

impl AsFd for Link {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.sock.as_fd()
    }
}

/// `None` for an operation that has to wait.
fn would_block(result: io::Result<usize>) -> io::Result<Option<usize>> {
    match result {
        Ok(n) => Ok(Some(n)),
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Ok(None),
        Err(e) => Err(e),
    }
}
