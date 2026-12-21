// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! Replays recordings in $OLASS_REPLAY_DIR (never in the repo: they show a real desktop).
//! Each <name>.rec has a <name>.expect with "WIDTH HEIGHT FNV1A_HEX".
#[test]
fn recordings_decode_to_the_same_image() {
    let Ok(dir) = std::env::var("OLASS_REPLAY_DIR") else { eprintln!("OLASS_REPLAY_DIR unset: skipped"); return };
    let bin = env!("CARGO_BIN_EXE_olass-client");
    for e in std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "rec")) {
        let expect = std::fs::read_to_string(e.path().with_extension("expect")).unwrap();
        let [w, h, hash]: [&str; 3] = expect.split_whitespace().collect::<Vec<_>>().try_into().unwrap();
        let out = std::process::Command::new(bin).args(["replay", e.path().to_str().unwrap(), w, h]).output().unwrap();
        let out = String::from_utf8(out.stdout).unwrap();
        assert!(out.contains(&format!("fnv1a={hash}")), "{}: {out}", e.path().display());
    }
}
