// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! olass-client: the OLaSS-OS stick's RDP client (see LOG_Sviluppo design, 2026-12-21).
#![allow(dead_code)] // ponytail: modules are wired in Task 13, which removes this

/// Normal end.
pub const EXIT_OK: i32 = 0;
/// Wrong command line.
pub const EXIT_USAGE: i32 = 2;
/// No usable DRM/KMS device: sd-session falls back to FreeRDP for this boot.
pub const EXIT_NO_KMS: i32 = 3;

mod config;
mod i18n;
mod logic;
mod pin;
mod present;

const VERSION: &str = include_str!("../../VERSION");

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") => println!("olass-client {}", VERSION.trim()),
        _ => {
            eprintln!("usage: olass-client --version");
            std::process::exit(EXIT_USAGE);
        }
    }
    std::process::exit(EXIT_OK);
}
