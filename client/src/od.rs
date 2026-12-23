// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The OpenDisplay side of the client: this laptop is the receiver, it listens, and a computer
//! that wants a second screen connects to it (PROTOCOL.md, `pv` 3).

mod announce;
mod cursor;
mod link;
mod pair;
mod picture;
#[cfg(feature = "plain-listener")]
pub mod plain;
pub mod run;
mod serve;
mod video;
pub mod webcam;

/// The protocol's port for connections in the clear: never opened here, it only numbers the
/// others.
const BASE_PORT: u16 = opendisplay_proto::DEFAULT_PORT;
