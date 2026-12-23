// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! Who may use a screen: a computer and a laptop meet once through a 6-digit code (`pairing`)
//! and from then on recognise each other's key (`identity`, `tls`).
//!
//! This follows section 11 of OpenDisplay's PROTOCOL.md as proposed in its pull request 464,
//! at commit 3b133f2c249af3bf4662aa0f9bb0c8c2a4e08fee. It is not part of a released protocol
//! yet: everything that depends on it is in this crate.

pub mod identity;
pub mod pairing;
pub mod side;
mod srp;
pub mod tls;

/// Ports, from the base port of the protocol (9000), and mDNS services.
pub const TLS_PORT_OFFSET: u16 = 2;
pub const PAIR_PORT_OFFSET: u16 = 3;
/// OLaSS's own channel (`side`), which no service announces: it goes with a live screen.
pub const SIDE_PORT_OFFSET: u16 = 4;
pub const TLS_SERVICE: &str = "_od-tls._tcp";
pub const PAIR_SERVICE: &str = "_od-pair._tcp";
