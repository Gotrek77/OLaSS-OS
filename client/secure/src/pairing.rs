// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! Pairing (PROTOCOL.md §11.3): the laptop shows six digits, they are typed on the computer,
//! and each side keeps the other's public key. The code is proved with SRP (`srp`), then
//! vouches for the keys: a man in the middle can neither learn it nor swap a key.
//!
//! The laptop is the receiver (`receive`), the computer the sender (`request`). Both block.

use crate::identity::{Identity, MAX_ID, MAX_NAME, Peer};
use crate::srp::{self, BadNumber, Hash};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ring::{hkdf, hmac};
use serde::{Deserialize, Serialize};
use std::io::{self, ErrorKind, Read as _, Write as _};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// Version of the pairing messages.
const VERSION: u32 = 1;
const MAX_FRAME: usize = 16 * 1024;
const MAX_SPKI: usize = 4096;
/// How long a code can be used.
pub const CODE_LIFETIME: Duration = Duration::from_secs(120);
/// How long the other side may take where nobody has to type.
const REPLY_WITHIN: Duration = Duration::from_secs(10);
/// A wrong code is answered after a moment, which slows guessing down.
const WRONG_CODE_DELAY: Duration = Duration::from_secs(1);
/// This many wrong codes within `FAILURE_WINDOW` stop pairing for `LOCKED_FOR`.
const MAX_FAILURES: usize = 5;
const FAILURE_WINDOW: Duration = Duration::from_secs(60 * 60);
const LOCKED_FOR: Duration = Duration::from_secs(5 * 60);
const LOCKED_AT_MOST: Duration = Duration::from_secs(60 * 60);
const MAX_DOUBLINGS: u32 = 4;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
enum Message {
    #[serde(rename = "pairStart")]
    Start { pv: u32, id: String, #[serde(default)] name: String, #[serde(rename = "A")] a: String },
    #[serde(rename = "pairChallenge")]
    Challenge { id: String, #[serde(default)] name: String, salt: String, #[serde(rename = "B")] b: String },
    #[serde(rename = "pairProof")]
    Proof { #[serde(rename = "M1")] m1: String, spki: String, mac: String },
    #[serde(rename = "pairDone")]
    Done { #[serde(rename = "M2")] m2: String, spki: String, mac: String },
    #[serde(rename = "pairError")]
    Error { reason: String, #[serde(rename = "retryAfter", default, skip_serializing_if = "Option::is_none")] retry_after: Option<u64> },
}

/// Why two sides are not paired.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The connection failed or was closed.
    Connection(String),
    /// The other side did not follow the protocol.
    Malformed,
    WrongCode,
    /// The code was not typed in time.
    Expired,
    /// Too many wrong codes: try again after this many seconds.
    Locked(u64),
    /// The other side did not prove that the key is its own.
    Identity,
    /// The laptop cannot pair now.
    Unavailable,
    /// Another laptop answered than the one that was chosen.
    OtherDevice,
    /// No code was typed.
    Cancelled,
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Connection(why) => write!(f, "connection failed: {why}"),
            Failure::Malformed => f.write_str("the other side does not speak this protocol"),
            Failure::WrongCode => f.write_str("wrong code"),
            Failure::Expired => f.write_str("the code has expired"),
            Failure::Locked(secs) => write!(f, "too many wrong codes, try again in {secs} s"),
            Failure::Identity => f.write_str("the other side could not prove its identity"),
            Failure::Unavailable => f.write_str("pairing is not possible now"),
            Failure::OtherDevice => f.write_str("another device answered"),
            Failure::Cancelled => f.write_str("no code was typed"),
        }
    }
}

impl std::error::Error for Failure {}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Failure {
        match e.kind() {
            ErrorKind::InvalidData => Failure::Malformed,
            ErrorKind::TimedOut => Failure::Expired,
            _ => Failure::Connection(e.to_string()),
        }
    }
}

impl From<BadNumber> for Failure {
    fn from(_: BadNumber) -> Failure {
        Failure::Malformed
    }
}

impl Failure {
    /// The `pairError` that tells the sender.
    fn message(&self) -> Option<Message> {
        let (reason, retry_after) = match self {
            Failure::Malformed => ("malformed", None),
            Failure::WrongCode => ("code", None),
            Failure::Expired => ("expired", None),
            Failure::Locked(secs) => ("locked", Some(*secs)),
            Failure::Identity => ("identity", None),
            Failure::Unavailable => ("unavailable", None),
            Failure::Connection(_) | Failure::OtherDevice | Failure::Cancelled => return None,
        };
        Some(Message::Error { reason: reason.into(), retry_after })
    }

    fn from_message(reason: &str, retry_after: Option<u64>) -> Failure {
        match reason {
            "code" => Failure::WrongCode,
            "expired" => Failure::Expired,
            "locked" => Failure::Locked(retry_after.unwrap_or(LOCKED_FOR.as_secs())),
            "identity" => Failure::Identity,
            "unavailable" => Failure::Unavailable,
            _ => Failure::Malformed,
        }
    }
}

/// What the laptop shows while it waits for the proof.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    pub code: String,
    /// The name the computer gave: anyone on the network can put anything here.
    pub name: String,
}

/// Counts wrong codes: six digits hold only as long as nobody can try many of them.
#[derive(Default)]
pub struct Guard {
    failures: Vec<Instant>,
    locked_until: Option<Instant>,
    /// How often it locked since the last pairing.
    locks: u32,
}

impl Guard {
    fn check(&self, now: Instant) -> Result<(), Failure> {
        match self.locked_until {
            Some(until) if until > now => Err(Failure::Locked((until - now).as_secs() + 1)),
            _ => Ok(()),
        }
    }

    fn wrong_code(&mut self, now: Instant) {
        self.failures.retain(|&at| now.duration_since(at) < FAILURE_WINDOW);
        self.failures.push(now);
        if self.failures.len() >= MAX_FAILURES {
            // Longer every time: a laptop that is on all day must not be worth guessing at.
            self.locked_until = Some(now + (LOCKED_FOR * 2u32.pow(self.locks)).min(LOCKED_AT_MOST));
            self.locks = (self.locks + 1).min(MAX_DOUBLINGS);
            self.failures.clear();
        }
    }
}

/// The laptop's side of one attempt. `prompt` shows the code (`None`: takes it away); `keep`
/// stores the computer before it is told that all went well.
pub fn receive(
    sock: &TcpStream,
    me: &Identity,
    name: &str,
    guard: &mut Guard,
    prompt: &mut dyn FnMut(Option<Prompt>),
    keep: &mut dyn FnMut(Peer) -> io::Result<()>,
) -> Result<Peer, Failure> {
    let mut prompted = false;
    let result = attempt(sock, me, name, guard, &mut |p| { prompted = true; prompt(Some(p)) }, keep);
    if prompted {
        prompt(None);
    }
    if result.is_ok() {
        *guard = Guard::default();
    }
    if let Err(failure) = &result {
        if *failure == Failure::WrongCode {
            guard.wrong_code(Instant::now());
            std::thread::sleep(WRONG_CODE_DELAY);
        }
        if let Some(message) = failure.message() {
            let _ = write(sock, &message); // it may have gone
        }
    }
    result
}

/// Answers an attempt that cannot be served now.
pub fn refuse(sock: &TcpStream) {
    // Read first: closing with unread bytes would lose the answer.
    if read(sock, REPLY_WITHIN).is_ok() {
        let _ = Failure::Unavailable.message().map(|m| write(sock, &m));
    }
}

fn attempt(
    sock: &TcpStream,
    me: &Identity,
    name: &str,
    guard: &Guard,
    prompt: &mut dyn FnMut(Prompt),
    keep: &mut dyn FnMut(Peer) -> io::Result<()>,
) -> Result<Peer, Failure> {
    let Message::Start { pv: VERSION, id, name: their_name, a } = read(sock, REPLY_WITHIN)? else { return Err(Failure::Malformed) };
    if id.is_empty() || id.len() > MAX_ID {
        return Err(Failure::Malformed);
    }
    guard.check(Instant::now())?;
    let a = from_hex(&a)?;
    let code = new_code();
    let server = srp::Server::new(&code);
    let shared = server.shared(&a)?;
    let their_name = printable(&their_name);
    prompt(Prompt { code, name: their_name.clone() });
    write(sock, &Message::Challenge { id: me.id.clone(), name: name.into(), salt: hex(server.salt()), b: hex(server.public()) })?;

    let Message::Proof { m1, spki, mac } = read(sock, CODE_LIFETIME)? else { return Err(Failure::Malformed) };
    if !same(&from_hex(&m1)?, &shared.client_proof) {
        return Err(Failure::WrongCode);
    }
    let spki = vouched(&shared.key, "sender", &id, &spki, &mac)?;
    let ours = me.spki()?;
    let peer = Peer { id, name: their_name, spki };
    keep(peer.clone()).map_err(|_| Failure::Unavailable)?;
    let mac = hmac::sign(&identity_key(&shared.key), &vouch("receiver", &me.id, &ours));
    write(sock, &Message::Done { m2: hex(&shared.server_proof), spki: STANDARD.encode(ours), mac: STANDARD.encode(mac) })?;
    Ok(peer)
}

/// The computer's side: asks the laptop at the other end of `sock` to pair. `ask` gets the
/// laptop's name and returns the code that was typed; `expected` is the id of the chosen
/// laptop, when it is known. The caller stores the result.
pub fn request(
    sock: &TcpStream,
    me: &Identity,
    name: &str,
    expected: Option<&str>,
    ask: &mut dyn FnMut(&str) -> Option<String>,
) -> Result<Peer, Failure> {
    let client = srp::Client::new();
    write(sock, &Message::Start { pv: VERSION, id: me.id.clone(), name: name.into(), a: hex(client.public()) })?;
    let Message::Challenge { id, name: their_name, salt, b } = reply(sock)? else { return Err(Failure::Malformed) };
    if id.is_empty() || id.len() > MAX_ID {
        return Err(Failure::Malformed);
    }
    if expected.is_some_and(|e| e != id) {
        return Err(Failure::OtherDevice);
    }
    let their_name = printable(&their_name);
    let code = ask(&their_name).ok_or(Failure::Cancelled)?;
    let code = normalized(&code).ok_or(Failure::WrongCode)?;
    let shared = client.shared(&code, &from_hex(&salt)?, &from_hex(&b)?)?;
    let ours = me.spki()?;
    let mac = hmac::sign(&identity_key(&shared.key), &vouch("sender", &me.id, &ours));
    write(sock, &Message::Proof { m1: hex(&shared.client_proof), spki: STANDARD.encode(ours), mac: STANDARD.encode(mac) })?;

    let Message::Done { m2, spki, mac } = reply(sock)? else { return Err(Failure::Malformed) };
    if !same(&from_hex(&m2)?, &shared.server_proof) {
        return Err(Failure::Identity);
    }
    let spki = vouched(&shared.key, "receiver", &id, &spki, &mac)?;
    Ok(Peer { id, name: their_name, spki })
}

/// The laptop's next message; its `pairError` is an error here.
fn reply(sock: &TcpStream) -> Result<Message, Failure> {
    match read(sock, REPLY_WITHIN)? {
        Message::Error { reason, retry_after } => Err(Failure::from_message(&reason, retry_after)),
        message => Ok(message),
    }
}

/// Six random digits, all codes equally likely.
fn new_code() -> String {
    const CODES: u32 = 1_000_000;
    loop {
        let n = u32::from_be_bytes(srp::random());
        // The last, incomplete, run of a million would favour its codes.
        if n < u32::MAX / CODES * CODES {
            return format!("{:06}", n % CODES);
        }
    }
}

/// What was typed as six digits, without spaces and dashes.
fn normalized(typed: &str) -> Option<String> {
    let code: String = typed.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    (code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())).then_some(code)
}

/// A name from the network, safe to show: no control characters, not too long.
fn printable(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect();
    if name.trim().is_empty() { "?".into() } else { name.trim().into() }
}

/// The key that vouches for public keys, from the session key.
fn identity_key(session: &Hash) -> hmac::Key {
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, b"OpenDisplay-Pair-v1").extract(session);
    hmac::Key::from(prk.expand(&[b"identity"], hmac::HMAC_SHA256).expect("32 bytes can be derived"))
}

/// What the MAC covers: each field with its length, so that none can grow into the next, and
/// the role, so that a message cannot be sent back to its author.
fn vouch(role: &str, id: &str, spki: &[u8]) -> Vec<u8> {
    let fields = [role.as_bytes(), id.as_bytes(), spki];
    fields.iter().flat_map(|f| (f.len() as u32).to_be_bytes().into_iter().chain(f.iter().copied())).collect()
}

/// The public key of the other side, if its MAC is right.
fn vouched(session: &Hash, role: &str, id: &str, spki: &str, mac: &str) -> Result<Vec<u8>, Failure> {
    let decode = |text: &str| STANDARD.decode(text).map_err(|_| Failure::Malformed);
    let (spki, mac) = (decode(spki)?, decode(mac)?);
    if spki.is_empty() || spki.len() > MAX_SPKI {
        return Err(Failure::Malformed);
    }
    hmac::verify(&identity_key(session), &vouch(role, id, &spki), &mac).map_err(|_| Failure::Identity)?;
    Ok(spki)
}

/// Compares without telling, by the time it takes, where the difference is.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |diff, (a, b)| diff | (a ^ b)) == 0
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Result<Vec<u8>, Failure> {
    if text.is_empty() || !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Failure::Malformed);
    }
    let byte = |pair: &[u8]| u8::from_str_radix(str::from_utf8(pair).unwrap_or_default(), 16).map_err(|_| Failure::Malformed);
    text.as_bytes().chunks(2).map(byte).collect()
}

fn write(mut sock: &TcpStream, message: &Message) -> io::Result<()> {
    let payload = serde_json::to_vec(message)?;
    sock.set_write_timeout(Some(REPLY_WITHIN))?;
    sock.write_all(&[&(payload.len() as u32).to_be_bytes(), &payload[..]].concat())
}

/// One message, which must be complete `within` this time however slowly it comes.
fn read(sock: &TcpStream, within: Duration) -> io::Result<Message> {
    let deadline = Instant::now() + within;
    let mut length = [0; 4];
    read_exact(sock, &mut length, deadline)?;
    let length = u32::from_be_bytes(length) as usize;
    if length == 0 || length > MAX_FRAME {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut payload = vec![0; length];
    read_exact(sock, &mut payload, deadline)?;
    serde_json::from_slice(&payload).map_err(|_| ErrorKind::InvalidData.into())
}

fn read_exact(mut sock: &TcpStream, mut buf: &mut [u8], deadline: Instant) -> io::Result<()> {
    while !buf.is_empty() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        sock.set_read_timeout(Some(left))?;
        match sock.read(buf) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(n) => buf = &mut buf[n..],
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::Mutex;

    fn sockets() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let pc = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (listener.accept().unwrap().0, pc)
    }

    /// The outcome on the laptop, on the computer, and the computers the laptop kept.
    type Outcome = (Result<Peer, Failure>, Result<Peer, Failure>, Vec<Peer>);

    /// One attempt; `typed` gets the code on the screen and gives the one typed.
    fn pair(guard: &mut Guard, expected: Option<&str>, typed: impl Fn(String) -> Option<String>) -> (Identity, Identity, Outcome) {
        let (laptop, pc) = (Identity::generate().unwrap(), Identity::generate().unwrap());
        let (at_laptop, at_pc) = sockets();
        let (shown, mut kept) = (Mutex::new(Vec::new()), Vec::new());
        let outcome = std::thread::scope(|s| {
            let received = s.spawn(|| {
                let result = receive(&at_laptop, &laptop, "HP", guard, &mut |p| shown.lock().unwrap().push(p), &mut |p| { kept.push(p); Ok(()) });
                drop(at_laptop);
                result
            });
            let ask = &mut |name: &str| {
                assert_eq!(name, "HP");
                typed(shown.lock().unwrap()[0].clone().unwrap().code)
            };
            let requested = request(&at_pc, &pc, "My\u{1b}[2J PC", expected, ask);
            drop(at_pc);
            (received.join().unwrap(), requested)
        });
        let shown = shown.into_inner().unwrap();
        assert!(shown.is_empty() || matches!(&shown[..], [Some(p), None] if p.name == "My[2J PC"), "{shown:?}");
        (laptop, pc, (outcome.0, outcome.1, kept))
    }

    #[test]
    fn guessing_all_day_gets_a_few_codes_an_hour() {
        let (mut guard, start) = (Guard::default(), Instant::now());
        let (mut now, mut tried) = (start, 0);
        while now < start + Duration::from_secs(24 * 3600) {
            if guard.check(now).is_ok() {
                guard.wrong_code(now);
                tried += 1;
            }
            now += Duration::from_secs(1);
        }
        assert!(tried < 150, "{tried}");
    }

    #[test] fn the_right_code_pairs_both_sides() {
        let (laptop, pc, (received, requested, kept)) = pair(&mut Guard::default(), None, |code| Some(format!(" {}-{} ", &code[..3], &code[3..])));
        let (at_laptop, at_pc) = (received.unwrap(), requested.unwrap());
        assert_eq!((&at_laptop.id, &at_laptop.spki), (&pc.id, &pc.spki().unwrap()));
        assert_eq!((&at_pc.id, &at_pc.spki, &at_pc.name[..]), (&laptop.id, &laptop.spki().unwrap(), "HP"));
        assert_eq!(kept, [at_laptop]);
    }

    #[test] fn a_wrong_code_pairs_nobody() {
        let (_, _, outcome) = pair(&mut Guard::default(), None, |code| Some(if code == "000000" { "000001" } else { "000000" }.into()));
        assert_eq!(outcome, (Err(Failure::WrongCode), Err(Failure::WrongCode), vec![]));
    }

    #[test] fn no_code_or_another_laptop_ends_the_attempt() {
        let (_, _, (received, requested, kept)) = pair(&mut Guard::default(), None, |_| None);
        assert!(matches!(received, Err(Failure::Connection(_))) && requested == Err(Failure::Cancelled) && kept.is_empty());
        let (_, _, (_, requested, kept)) = pair(&mut Guard::default(), Some("another id"), |_| unreachable!());
        assert!(requested == Err(Failure::OtherDevice) && kept.is_empty());
    }

    #[test] fn five_wrong_codes_lock_pairing_for_five_minutes() {
        let (mut guard, now) = (Guard::default(), Instant::now());
        for n in 0..5 {
            assert_eq!(guard.check(now), Ok(()), "after {n}");
            guard.wrong_code(now);
        }
        assert_eq!(guard.check(now), Err(Failure::Locked(301)));
        assert_eq!(guard.check(now + LOCKED_FOR), Ok(()));
        let (_, _, (received, requested, _)) = pair(&mut guard, None, |_| unreachable!());
        assert!(matches!((received, requested), (Err(Failure::Locked(_)), Err(Failure::Locked(1..=301)))));
    }

    #[test] fn wrong_codes_far_apart_do_not_lock() {
        let (mut guard, now) = (Guard::default(), Instant::now());
        for n in 0..10 { guard.wrong_code(now + FAILURE_WINDOW / 4 * n) }
        assert_eq!(guard.check(now + FAILURE_WINDOW / 4 * 9), Ok(()));
    }

    /// A man in the middle who passes everything on but puts his own key in one message.
    #[test] fn a_swapped_key_is_noticed_on_either_side() {
        for swap_done in [false, true] {
            let (laptop, pc, evil) = (Identity::generate().unwrap(), Identity::generate().unwrap(), Identity::generate().unwrap());
            let ((at_laptop, to_laptop), (to_pc, at_pc)) = (sockets(), sockets());
            let evil_key = STANDARD.encode(evil.spki().unwrap());
            let (code_tx, code_rx) = std::sync::mpsc::channel();
            let mut kept = 0;
            let (received, requested) = std::thread::scope(|s| {
                let received = s.spawn(|| receive(&at_laptop, &laptop, "HP", &mut Guard::default(), &mut |p| { let _ = p.map(|p| code_tx.send(p.code)); }, &mut |_| { kept += 1; Ok(()) }));
                s.spawn(move || {
                    let pass = |from: &TcpStream, to: &TcpStream, swap: bool| {
                        let Ok(mut m) = read(from, REPLY_WITHIN) else { return };
                        if let (true, Message::Proof { spki, .. } | Message::Done { spki, .. }) = (swap, &mut m) { *spki = evil_key.clone() }
                        let _ = write(to, &m);
                    };
                    pass(&to_pc, &to_laptop, false);
                    pass(&to_laptop, &to_pc, false);
                    pass(&to_pc, &to_laptop, !swap_done);
                    pass(&to_laptop, &to_pc, swap_done);
                });
                let requested = request(&at_pc, &pc, "PC", None, &mut |_| code_rx.recv().ok());
                (received.join().unwrap(), requested)
            });
            assert_eq!(requested, Err(Failure::Identity));
            assert_eq!((received.is_ok(), kept), (swap_done, u32::from(swap_done)));
        }
    }

    #[test] fn garbage_and_silence_end_the_attempt() {
        for bytes in [&b"\0\0\0\0"[..], b"\xff\xff\xff\xff", b"\0\0\0\x02{}", b"\0\0\0\x04null", b"GET / HTTP/1.1\r\n\r\n"] {
            let (at_laptop, mut at_pc) = sockets();
            at_pc.write_all(bytes).unwrap();
            let result = receive(&at_laptop, &Identity::generate().unwrap(), "HP", &mut Guard::default(), &mut |_| panic!("a code"), &mut |_| panic!("a peer"));
            assert_eq!(result, Err(Failure::Malformed));
        }
        let (at_laptop, _silent) = sockets();
        assert_eq!(read(&at_laptop, Duration::from_millis(50)).unwrap_err().kind(), ErrorKind::TimedOut);
    }

    #[test] fn a_refused_attempt_says_so() {
        let (at_laptop, at_pc) = sockets();
        let laptop = std::thread::spawn(move || refuse(&at_laptop));
        let result = request(&at_pc, &Identity::generate().unwrap(), "PC", None, &mut |_| unreachable!());
        assert_eq!(result, Err(Failure::Unavailable));
        laptop.join().unwrap();
    }

    #[test] fn the_macs_fields_cannot_run_into_each_other() {
        assert_ne!(vouch("sender", "ab", b"c"), vouch("sender", "a", b"bc"));
        assert_ne!(vouch("sender", "a", b"b"), vouch("receiver", "a", b"b"));
    }

    #[test] fn codes_have_six_digits_and_typing_is_forgiving() {
        for _ in 0..200 {
            let code = new_code();
            assert_eq!(normalized(&code), Some(code));
        }
        assert_eq!(normalized(" 123 456 ").as_deref(), Some("123456"));
        for bad in ["12345", "1234567", "12345a", "١٢٣٤٥٦", ""] { assert_eq!(normalized(bad), None, "{bad}") }
    }
}
