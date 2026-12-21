// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! olass-client: the OLaSS-OS stick's RDP client (see LOG_Sviluppo design, 2026-12-21).
#![allow(dead_code)] // ponytail: modules are wired in Task 13, which removes this

/// Normal end.
pub const EXIT_OK: i32 = 0;
/// Wrong command line.
pub const EXIT_USAGE: i32 = 2;
/// Any other failure.
pub const EXIT_ERROR: i32 = 1;
/// No usable DRM/KMS device: sd-session falls back to FreeRDP for this boot.
pub const EXIT_NO_KMS: i32 = 3;

mod config;
mod i18n;
mod logic;
mod pin;
mod present;
mod session;
mod status;

use present::Screen;

const VERSION: &str = include_str!("../../VERSION");
const USAGE: &str = "usage: olass-client --version | test-pattern SECONDS";
/// Red, green, blue, white.
const BANDS: [u32; 4] = [0x00ff0000, 0x0000ff00, 0x000000ff, 0x00ffffff];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--version"] => { println!("olass-client {}", VERSION.trim()); EXIT_OK }
        ["test-pattern", secs] => match secs.parse() {
            Ok(secs) => test_pattern(secs),
            Err(_) => { eprintln!("{USAGE}"); EXIT_USAGE }
        },
        _ => { eprintln!("{USAGE}"); EXIT_USAGE }
    };
    std::process::exit(code);
}

/// Four vertical colour bands, shifted by `shift` bands, in a buffer of `stride` px per row.
fn draw_bands(buf: &mut [u32], w: u32, stride: u32, h: u32, shift: usize) {
    let band_w = w.div_ceil(BANDS.len() as u32);
    for (i, _) in BANDS.iter().enumerate() {
        let r = present::Rect { x: i as u32 * band_w, y: 0, w: band_w, h };
        present::fill(buf, w, stride, r, BANDS[(i + shift) % BANDS.len()]);
    }
}

/// Show the bands on the real screen, flipping once a second (the bands rotate) for `secs` s.
/// Returns the exit code; the screen is dropped (console restored) before main exits.
fn test_pattern(secs: u32) -> i32 {
    let mut screen = match present::kms::KmsScreen::open() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("olass-client: {e}");
            return match e { present::kms::KmsError::NoDevice(_) => EXIT_NO_KMS, _ => EXIT_ERROR };
        }
    };
    let ((w, h), stride) = (screen.size(), screen.stride());
    eprintln!("olass-client: test pattern on {w}x{h} (stride {stride}) for {secs} s");
    let all = present::Rect { x: 0, y: 0, w, h };
    for tick in 0..=secs as usize {
        draw_bands(screen.back(), w, stride, h, tick);
        if let Err(e) = screen.flip(&[all]) {
            eprintln!("olass-client: flip: {e}");
            return EXIT_ERROR;
        }
        if tick < secs as usize { std::thread::sleep(std::time::Duration::from_secs(1)); }
    }
    EXIT_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] fn bands_cover_the_screen_left_to_right() {
        let (w, h) = (8, 2);
        let mut buf = vec![0; 8 * 2];
        draw_bands(&mut buf, w, w, h, 0);
        assert_eq!(buf[..8], [BANDS[0], BANDS[0], BANDS[1], BANDS[1],
                              BANDS[2], BANDS[2], BANDS[3], BANDS[3]]);
        assert_eq!(buf[..8], buf[8..]);
    }
    #[test] fn bands_leave_row_padding_alone() {
        let mut buf = vec![0; 5 * 2];
        draw_bands(&mut buf, 4, 5, 2, 0);
        assert_eq!(buf[..5], [BANDS[0], BANDS[1], BANDS[2], BANDS[3], 0]);
        assert_eq!(buf[5..], buf[..5]);
    }
    #[test] fn bands_shift_rotates_colours() {
        let mut buf = vec![0; 4];
        draw_bands(&mut buf, 4, 4, 1, 1);
        assert_eq!(buf, [BANDS[1], BANDS[2], BANDS[3], BANDS[0]]);
    }
}
