// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! olass-client: the OLaSS-OS stick's client. It draws on DRM/KMS without a compositor what comes
//! from gnome-remote-desktop, with IronRDP, or from OpenDisplay (`od`), as sd.conf says;
//! sd-session falls back to FreeRDP.

/// Normal end.
pub const EXIT_OK: i32 = 0;
/// Wrong command line.
pub const EXIT_USAGE: i32 = 2;
/// Any other failure.
pub const EXIT_ERROR: i32 = 1;
/// No usable screen (no DRM/KMS, no font, or the first paint failed): sd-session falls back
/// to FreeRDP for this boot.
pub const EXIT_NO_KMS: i32 = 3;

mod app;
mod cam;
mod config;
mod i18n;
mod logic;
mod od;
mod pin;
mod record;
mod present;
mod session;
mod status;
mod syslog;

use present::Screen;
use std::path::PathBuf;

const VERSION: &str = include_str!("../../VERSION");
/// The commit the package was made from; see client/.gitattributes.
const COMMIT: &str = include_str!("commit.txt");
const USAGE: &str = "usage: olass-client --version | run [--conf PATH] [--record FILE] [--timing] | test-pattern SECONDS | replay FILE WIDTH HEIGHT | od-services FILE
  --record FILE: record the graphics of the first connection attempt only (if it is refused, the
  file stays empty; later reconnects are not recorded)
  od-services FILE: the avahi service file for the identity in FILE, made if there is none
  --timing: write the decode and present time of every frame to stderr";
/// Where sd-config copies sd.conf from the boot media.
const DEFAULT_CONF: &str = "/etc/olass/sd.conf";
const TIMING_FLAG: &str = "--timing";
/// Largest screen side `replay` allocates for (the session accepts no more either).
const MAX_REPLAY_SIDE: u32 = 8192;
/// Red, green, blue, white.
const BANDS: [u32; 4] = [0x00ff0000, 0x0000ff00, 0x000000ff, 0x00ffffff];

/// The version, with the commit that tells apart two builds of the same version.
fn release(version: &str, commit: &str) -> String {
    let (version, commit) = (version.trim(), commit.trim());
    if commit.starts_with('$') { version.to_owned() } else { format!("{version} ({commit})") }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--version"] => { println!("olass-client {}", release(VERSION, COMMIT)); EXIT_OK }
        ["run", ..] => match run_args(&args[1..]) {
            Some((conf, record, timing)) => app::run(&conf, record.as_deref(), timing),
            None => { eprintln!("{USAGE}"); EXIT_USAGE }
        },
        ["test-pattern", secs] => match secs.parse() {
            Ok(secs) => test_pattern(secs),
            Err(_) => { eprintln!("{USAGE}"); EXIT_USAGE }
        },
        ["replay", file, w, h] => match (w.parse(), h.parse()) {
            (Ok(w), Ok(h)) if (1..=MAX_REPLAY_SIDE).contains(&w) && (1..=MAX_REPLAY_SIDE).contains(&h) => {
                replay(std::path::Path::new(file), w, h)
            }
            _ => { eprintln!("{USAGE}"); EXIT_USAGE }
        },
        ["od-services", file] => match od::run::print_services(std::path::Path::new(file)) {
            Ok(()) => EXIT_OK,
            Err(e) => { eprintln!("olass-client: {file}: {e}"); EXIT_ERROR }
        },
        #[cfg(feature = "plain-listener")]
        ["od-plain", port, w, h, secs, out] => od_plain([port, w, h, secs], out),
        #[cfg(feature = "plain-listener")]
        ["od-paired", identity, w, h, secs, out] => od_paired(identity, [w, h, secs], out),
        _ => { eprintln!("{USAGE}"); EXIT_USAGE }
    };
    std::process::exit(code);
}

/// `od-paired IDENTITY WIDTH HEIGHT SECONDS OUT.ppm`: see `od::plain`.
#[cfg(feature = "plain-listener")]
fn od_paired(identity: &str, numbers: [&str; 3], out: &str) -> i32 {
    let [Ok(w), Ok(h), Ok(secs)] = numbers.map(str::parse::<u32>) else { return EXIT_USAGE };
    match od::plain::run_paired(identity, (w, h), secs.into(), out) {
        Ok(()) => EXIT_OK,
        Err(e) => { eprintln!("olass-client: {e}"); EXIT_ERROR }
    }
}

/// `od-plain PORT WIDTH HEIGHT SECONDS OUT.ppm`: see `od::plain`.
#[cfg(feature = "plain-listener")]
fn od_plain(numbers: [&str; 4], out: &str) -> i32 {
    let [Ok(port), Ok(w), Ok(h), Ok(secs)] = numbers.map(str::parse::<u32>) else { return EXIT_USAGE };
    match od::plain::run(port as u16, (w, h), secs.into(), out) {
        Ok(()) => EXIT_OK,
        Err(e) => { eprintln!("olass-client: {e}"); EXIT_ERROR }
    }
}

/// Replay a recording into an in-memory screen and print what it shows.
fn replay(file: &std::path::Path, w: u32, h: u32) -> i32 {
    let payloads = match record::read_all(file) {
        Ok(p) => p,
        Err(e) => { eprintln!("olass-client: {}: {e}", file.display()); return EXIT_ERROR }
    };
    let mut screen = present::MemScreen::new(w, h);
    let (frames, took) = record::replay(&payloads, &mut screen);
    println!("frames={frames} ms_total={} fnv1a={:016x}", took.as_millis(), record::fnv1a(screen.front()));
    EXIT_OK
}

/// Split `--record FILE` out of the arguments of the run command: the file to record to, and
/// the other arguments. `None` when the flag is absent or has no value.
fn take_record_flag(args: &[String]) -> Option<(Option<PathBuf>, Vec<String>)> {
    let Some(i) = args.iter().position(|a| a == "--record") else { return Some((None, args.to_vec())) };
    let file = args.get(i + 1)?;
    let rest = args[..i].iter().chain(&args[i + 2..]).cloned().collect();
    Some((Some(file.into()), rest))
}

/// The config file, the recording file and the timing switch of
/// `run [--conf PATH] [--record FILE] [--timing]`.
fn run_args(args: &[String]) -> Option<(PathBuf, Option<PathBuf>, bool)> {
    let (record, rest) = take_record_flag(args)?;
    let timing = rest.iter().any(|a| a == TIMING_FLAG);
    let rest: Vec<&String> = rest.iter().filter(|a| *a != TIMING_FLAG).collect();
    match &rest[..] {
        [] => Some((DEFAULT_CONF.into(), record, timing)),
        [flag, conf] if *flag == "--conf" => Some((conf.into(), record, timing)),
        _ => None,
    }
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
    #[test] fn the_release_names_the_commit_only_when_it_is_known() {
        assert_eq!(release("0.1.5\n", "6fab615\n"), "0.1.5 (6fab615)");
        assert_eq!(release("0.1.5\n", "$Format:%h$\n"), "0.1.5", "built from a checkout");
    }
    #[test] fn record_flag_is_split_from_the_arguments() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(take_record_flag(&a(&["x", "--record", "f.rec", "y"])), Some((Some("f.rec".into()), a(&["x", "y"]))));
        assert_eq!(take_record_flag(&a(&["x"])), Some((None, a(&["x"]))));
        assert_eq!(take_record_flag(&a(&["x", "--record"])), None);
    }
    #[test] fn run_arguments() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(run_args(&a(&[])), Some((DEFAULT_CONF.into(), None, false)));
        assert_eq!(run_args(&a(&["--conf", "c", "--record", "r"])), Some(("c".into(), Some("r".into()), false)));
        assert_eq!(run_args(&a(&["--record", "r"])), Some((DEFAULT_CONF.into(), Some("r".into()), false)));
        assert_eq!(run_args(&a(&["--timing", "--conf", "c"])), Some(("c".into(), None, true)));
        assert_eq!(run_args(&a(&["--conf", "c", "--timing"])), Some(("c".into(), None, true)));
        assert_eq!(run_args(&a(&["--conf"])), None);
        assert_eq!(run_args(&a(&["--record"])), None);
        assert_eq!(run_args(&a(&["x"])), None);
    }
    #[test] fn bands_shift_rotates_colours() {
        let mut buf = vec![0; 4];
        draw_bands(&mut buf, 4, 4, 1, 1);
        assert_eq!(buf, [BANDS[1], BANDS[2], BANDS[3], BANDS[0]]);
    }
}
