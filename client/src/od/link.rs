// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The bytes of one connection, encrypted, never blocking.

use crate::syslog::log;
use olass_secure::identity::Identity;
use olass_secure::tls::peer_id;
use rustls::{ServerConfig, ServerConnection};
use std::io::{self, ErrorKind, Read as _, Write as _};
use std::net::{Shutdown, TcpStream};
use std::os::fd::{AsFd, BorrowedFd};
use std::sync::Arc;

/// What this side may have waiting to be sent: its messages are small, so a peer that lets
/// this much pile up does not read any more.
const MAX_UNSENT: usize = 1024 * 1024;

pub struct Link {
    sock: TcpStream,
    channel: Channel,
}

enum Channel {
    Tls(Box<ServerConnection>),
    /// The other side was refused and told so. Its bytes are thrown away until it hangs up:
    /// closing at once would reset the connection, and it might never see why.
    Refused,
    /// Only for tests: the package is built without it.
    #[cfg(any(test, feature = "plain-listener"))]
    Plain(Vec<u8>),
}

impl Link {
    /// The laptop's end of `sock`; the handshake goes on inside `read` and `flush`.
    pub fn new(sock: TcpStream, config: &Arc<ServerConfig>) -> io::Result<Link> {
        let mut tls = ServerConnection::new(Arc::clone(config)).map_err(io::Error::other)?;
        tls.set_buffer_limit(Some(MAX_UNSENT));
        Link::over(sock, Channel::Tls(Box::new(tls)))
    }

    #[cfg(any(test, feature = "plain-listener"))]
    pub fn plain(sock: TcpStream) -> io::Result<Link> {
        Link::over(sock, Channel::Plain(Vec::new()))
    }

    fn over(sock: TcpStream, channel: Channel) -> io::Result<Link> {
        sock.set_nonblocking(true)?;
        sock.set_nodelay(true)?;
        Ok(Link { sock, channel })
    }

    /// True once the other side has proved who it is.
    pub fn is_ready(&self) -> bool {
        match &self.channel {
            Channel::Tls(tls) => !tls.is_handshaking(),
            Channel::Refused => false,
            #[cfg(any(test, feature = "plain-listener"))]
            Channel::Plain(_) => true,
        }
    }

    /// Which of the peers of `me` is at the other end, when `is_ready`.
    pub fn peer(&self, me: &Identity) -> Option<String> {
        match &self.channel {
            Channel::Tls(tls) => peer_id(me, tls.peer_certificates()),
            Channel::Refused => None,
            #[cfg(any(test, feature = "plain-listener"))]
            Channel::Plain(_) => None,
        }
    }

    /// Reads what has arrived: `None` when nothing has, `Some(0)` at the end of the stream.
    /// `buf` must hold a whole TLS record (16 KiB): what stayed inside `rustls` would not wake
    /// up a `poll` on the socket.
    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        let tls = match &mut self.channel {
            Channel::Tls(tls) => tls,
            Channel::Refused => return Ok(would_block(self.sock.read(buf))?.filter(|&n| n == 0)),
            #[cfg(any(test, feature = "plain-listener"))]
            Channel::Plain(_) => return would_block(self.sock.read(buf)),
        };
        loop {
            if let Some(n) = would_block(tls.reader().read(buf))? {
                return Ok(Some(n));
            }
            match would_block(tls.read_tls(&mut self.sock))? {
                None => return Ok(None),
                Some(0) => return Ok(Some(0)),
                Some(_) => {}
            }
            let was_handshaking = tls.is_handshaking();
            if let Err(e) = tls.process_new_packets() {
                let _ = tls.write_tls(&mut self.sock); // the alert
                if !was_handshaking {
                    return Err(io::Error::new(ErrorKind::InvalidData, e));
                }
                log(&format!("olass-client: connection refused: {e}"));
                self.sock.shutdown(Shutdown::Write)?;
                self.channel = Channel::Refused;
                return Ok(None);
            }
        }
    }

    /// Queues `bytes`; `flush` sends them.
    pub fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        let is_queued = match &mut self.channel {
            Channel::Tls(tls) => tls.writer().write(bytes)? == bytes.len(),
            Channel::Refused => false,
            #[cfg(any(test, feature = "plain-listener"))]
            Channel::Plain(unsent) => {
                unsent.extend_from_slice(bytes);
                unsent.len() <= MAX_UNSENT
            }
        };
        if is_queued { Ok(()) } else { Err(io::Error::new(ErrorKind::TimedOut, "the other side does not read")) }
    }

    /// Sends what the socket takes now.
    pub fn flush(&mut self) -> io::Result<()> {
        while self.wants_write() {
            let written = match &mut self.channel {
                Channel::Tls(tls) => tls.write_tls(&mut self.sock),
                Channel::Refused => break,
                #[cfg(any(test, feature = "plain-listener"))]
                Channel::Plain(unsent) => self.sock.write(unsent).inspect(|&n| drop(unsent.drain(..n))),
            };
            match would_block(written)? {
                None => break,
                Some(0) => return Err(ErrorKind::WriteZero.into()),
                Some(_) => {}
            }
        }
        Ok(())
    }

    /// True while `flush` has something left to send.
    pub fn wants_write(&self) -> bool {
        match &self.channel {
            Channel::Tls(tls) => tls.wants_write(),
            Channel::Refused => false,
            #[cfg(any(test, feature = "plain-listener"))]
            Channel::Plain(unsent) => !unsent.is_empty(),
        }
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
