// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! One pairing over TCP, to try this crate against other implementations:
//! `pair receive ADDR CODE_FILE` (the laptop, writes the code) or
//! `pair request ADDR CODE_FILE` (the computer, waits for the code and reads it).

use olass_secure::identity::Identity;
use olass_secure::pairing::{Guard, receive, request};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [role, addr, file] = &args[..] else { return Err("usage: pair receive|request ADDR CODE_FILE".into()) };
    let me = Identity::generate()?;
    let peer = if role == "receive" {
        let sock = TcpListener::bind(addr)?.accept()?.0;
        let mut show = |prompt: Option<olass_secure::pairing::Prompt>| {
            let _ = prompt.map(|p| std::fs::write(file, p.code));
        };
        receive(&sock, &me, "Rust laptop", &mut Guard::default(), &mut show, &mut |_| Ok(()))?
    } else {
        let mut code = |_: &str| (0..100).find_map(|_| {
            std::thread::sleep(Duration::from_millis(50));
            std::fs::read_to_string(file).ok().filter(|code| code.len() == 6)
        });
        request(&TcpStream::connect(addr)?, &me, "Rust computer", None, &mut code)?
    };
    println!("paired with {} ({}), key of {} bytes", peer.name, peer.id, peer.spki.len());
    Ok(())
}
