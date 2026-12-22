// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! Diagnostics for the system log, through `logger` as sd-client does: sd-session does not keep
//! the client's stderr. Callers pass messages that never hold the password: errors from IronRDP,
//! sspi and rustls carry no credentials, and `Config`'s `Debug` hides it.

use std::any::Any;
use std::io::Write as _;
use std::panic::Location;
use std::process::{Command, ExitStatus, Stdio};

/// The system log tag of sd-client: test-vm.sh and the Debug console read these lines.
pub const LOG_TAG: &str = "sd-client";
const LOGGER: &str = "logger";

/// To stderr and to the system log, tagged as sd-client.
pub fn log(msg: &str) {
    eprintln!("{msg}");
    match send(LOGGER, msg) {
        Ok(s) if s.success() => {}
        Ok(s) => eprintln!("olass-client: logger: {s}"),
        Err(e) => eprintln!("olass-client: logger: {e}"),
    }
}

/// Run `program -t LOG_TAG MSG`: a fixed argv, no shell.
fn send(program: &str, msg: &str) -> std::io::Result<ExitStatus> {
    Command::new(program).args(["-t", LOG_TAG, msg]).stdin(Stdio::null()).status()
}

/// Send the reason of a panic to the system log (spec §6), then to stderr. The release build
/// aborts right after. Nothing here can panic again: no `eprintln!`, every error ignored.
pub fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let line = panic_line(info.payload(), info.location());
        let _ = send(LOGGER, &line);
        let _ = writeln!(std::io::stderr(), "{line}");
    }));
}

/// The panic message (only when it is text) and where it happened.
fn panic_line(payload: &dyn Any, location: Option<&Location<'_>>) -> String {
    let msg = payload.downcast_ref::<&str>().copied().or_else(|| payload.downcast_ref::<String>().map(String::as_str));
    let at = location.map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
    format!("olass-client: panic{at}: {}", msg.unwrap_or("(no message)"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn panic_line_names_the_message_and_place() {
        let here = Location::caller();
        let line = panic_line(&"index out of range", Some(here));
        assert_eq!(line, format!("olass-client: panic at {}:{}: index out of range", here.file(), here.line()));
        assert_eq!(panic_line(&String::from("boom"), None), "olass-client: panic: boom");
        assert_eq!(panic_line(&42u32, None), "olass-client: panic: (no message)");
    }

    #[test]
    fn send_gives_logger_the_tag_and_the_message_as_one_argument() {
        let dir = std::env::temp_dir().join(format!("olass-syslog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (script, out) = (dir.join("logger"), dir.join("args"));
        std::fs::write(&script, format!("#!/bin/sh\nprintf '%s|' \"$@\" > '{}'\n", out.display())).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let status = send(script.to_str().unwrap(), "olass-client: session: read: reset; x").unwrap();
        let args = std::fs::read_to_string(&out).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(status.success());
        assert_eq!(args, "-t|sd-client|olass-client: session: read: reset; x|");
    }
}
