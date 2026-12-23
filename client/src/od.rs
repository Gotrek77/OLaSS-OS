// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The OpenDisplay side of the client: this laptop is the receiver, it listens, and a computer
//! that wants a second screen connects to it (PROTOCOL.md, `pv` 3).

mod cursor;
mod picture;
mod video;
