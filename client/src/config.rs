// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! sd.conf, read the way stick/files/sd-client-lib.sh reads it. The file lives on a FAT
//! partition anybody can edit: every value is untrusted and checked against the small
//! character set it may legitimately use.

use std::net::Ipv4Addr;
use std::path::Path;

/// Minimum RDP password length, as host-setup.sh generates it.
const MIN_PASSWORD_LEN: usize = 16;
const CLIENT_OPENDISPLAY: &str = "opendisplay";

pub struct Config {
    pub host: String,
    pub host_addr: Option<Ipv4Addr>,
    pub user: String,
    pub password: String,
    pub cert_sha256: [u8; 32],
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config").field("host", &self.host).field("host_addr", &self.host_addr)
            .field("user", &self.user).field("password", &"***").finish_non_exhaustive()
    }
}

/// The first invalid key, named as in sd.conf ("file" when it cannot be read).
#[derive(Debug, PartialEq, Eq)]
pub struct ConfigError { pub key: &'static str }

/// Value of the last `KEY=` line, like `sed -n "s/^KEY=//p" | tail -n 1`. A CR before the newline stays
/// in the value (so it fails validation), as with sed; `str::lines` would strip it.
fn get<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.split('\n').filter_map(|l| l.strip_prefix(key)?.strip_prefix('=')).next_back()
}

fn all(s: &str, ok: impl Fn(char) -> bool) -> bool { !s.is_empty() && s.chars().all(ok) }

fn required(text: &str, key: &'static str, ok: impl Fn(char) -> bool) -> Result<String, ConfigError> {
    get(text, key).filter(|v| all(v, &ok)).map(str::to_owned).ok_or(ConfigError { key })
}

fn fingerprint(text: &str) -> Result<[u8; 32], ConfigError> {
    let err = ConfigError { key: "SD_CERT_SHA256" };
    let hex: String = get(text, "SD_CERT_SHA256").unwrap_or("").chars()
        .filter(|&c| c != ':').map(|c| c.to_ascii_lowercase()).collect();
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) { return Err(err); }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| ConfigError { key: "SD_CERT_SHA256" })?;
    }
    Ok(out)
}

/// SD_LANG, if it is two lowercase letters (anything else is ignored, as in i18n.sh).
fn lang(text: &str) -> Option<String> {
    get(text, "SD_LANG").filter(|v| v.len() == 2 && v.chars().all(|c| c.is_ascii_lowercase())).map(str::to_owned)
}

/// SD_LANG alone: it picks the language even when the rest of the file does not load.
pub fn load_lang(path: &Path) -> Option<String> {
    lang(&std::fs::read_to_string(path).ok()?)
}

/// True if the file asks for the OpenDisplay side of this client, which needs nothing else from it.
pub fn is_opendisplay(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|text| get(&text, "SD_CLIENT") == Some(CLIENT_OPENDISPLAY))
}

pub fn parse(text: &str) -> Result<Config, ConfigError> {
    let host = required(text, "SD_HOST", |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')?;
    let host_addr = match get(text, "SD_HOST_ADDR") {
        None | Some("") => None,
        Some(v) if all(v, |c| c.is_ascii_digit() || c == '.') =>
            Some(v.parse().map_err(|_| ConfigError { key: "SD_HOST_ADDR" })?),
        Some(_) => return Err(ConfigError { key: "SD_HOST_ADDR" }),
    };
    let user = required(text, "SD_USER", |c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')?;
    let password = required(text, "SD_PASS", |c| c.is_ascii_alphanumeric())?;
    if password.len() < MIN_PASSWORD_LEN { return Err(ConfigError { key: "SD_PASS" }); }
    let cert_sha256 = fingerprint(text)?;
    // Which client runs is sd-session's choice; the value is still checked, as sd_conf_load does.
    if !matches!(get(text, "SD_CLIENT"), None | Some("" | "freerdp" | "olass" | CLIENT_OPENDISPLAY)) {
        return Err(ConfigError { key: "SD_CLIENT" });
    }
    Ok(Config { host, host_addr, user, password, cert_sha256 })
}

pub fn load(path: &Path) -> Result<Config, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|_| ConfigError { key: "file" })?;
    parse(&text)
}

#[cfg(test)]
mod tests {
    use super::*;
    const FP: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    fn good() -> String {
        format!("SD_HOST=mydesktop\nSD_USER=u\nSD_PASS=Abcdefghijklmnop\nSD_CERT_SHA256={FP}\n")
    }
    fn bad_key(text: &str) -> &'static str { parse(text).unwrap_err().key }

    #[test] fn accepts_a_valid_file() {
        let c = parse(&good()).unwrap();
        assert_eq!(c.host, "mydesktop");
        assert_eq!(c.cert_sha256, [0xbb; 32]);
        assert_eq!(c.host_addr, None);
    }
    #[test] fn last_line_wins() {
        let c = parse(&format!("{}SD_HOST=other\n", good())).unwrap();
        assert_eq!(c.host, "other");
    }
    #[test] fn normalises_openssl_fingerprint() {
        let colon = FP.to_uppercase().as_bytes().chunks(2)
            .map(|p| std::str::from_utf8(p).unwrap()).collect::<Vec<_>>().join(":");
        let c = parse(&good().replace(FP, &colon)).unwrap();
        assert_eq!(c.cert_sha256, [0xbb; 32]);
    }
    #[test] fn rejects_shell_metacharacters() {
        assert_eq!(bad_key(&good().replace("mydesktop", "my;desk")), "SD_HOST");
        assert_eq!(bad_key(&good().replace("SD_USER=u", "SD_USER=u u")), "SD_USER");
        assert_eq!(bad_key(&good().replace("Abcdefghijklmnop", "Abcdefghijklmno'")), "SD_PASS");
    }
    #[test] fn rejects_short_password() {
        assert_eq!(bad_key(&good().replace("Abcdefghijklmnop", "Abcdefghijklmno")), "SD_PASS");
    }
    #[test] fn rejects_bad_fingerprint() {
        assert_eq!(bad_key(&good().replace(FP, &FP[1..])), "SD_CERT_SHA256");
        assert_eq!(bad_key(&good().replace(FP, &FP.replace('b', "g"))), "SD_CERT_SHA256");
    }
    #[test] fn missing_host_is_invalid() {
        assert_eq!(bad_key(&good().replace("SD_HOST=mydesktop\n", "")), "SD_HOST");
    }
    #[test] fn host_addr_must_be_ipv4() {
        assert_eq!(parse(&format!("{}SD_HOST_ADDR=10.0.2.2\n", good())).unwrap().host_addr,
                   Some("10.0.2.2".parse().unwrap()));
        assert_eq!(bad_key(&format!("{}SD_HOST_ADDR=10.0.2.x\n", good())), "SD_HOST_ADDR");
        assert_eq!(bad_key(&format!("{}SD_HOST_ADDR=999.1.1.1\n", good())), "SD_HOST_ADDR");
    }
    #[test] fn client_kind() {
        assert!(parse(&format!("{}SD_CLIENT=olass\n", good())).is_ok());
        assert!(parse(&format!("{}SD_CLIENT=freerdp\n", good())).is_ok());
        assert_eq!(bad_key(&format!("{}SD_CLIENT=other\n", good())), "SD_CLIENT");
    }
    #[test] fn opendisplay_needs_no_host() {
        let p = std::env::temp_dir().join(format!("olass-config-{}-od", std::process::id()));
        for (text, expected) in [("SD_CLIENT=opendisplay\n", true), ("SD_CLIENT=opendisplay\nSD_CLIENT=olass\n", false), ("", false)] {
            std::fs::write(&p, text).unwrap();
            assert_eq!(is_opendisplay(&p), expected, "{text}");
        }
        std::fs::remove_file(&p).unwrap();
        assert!(!is_opendisplay(&p));
    }
    #[test] fn invalid_lang_is_ignored() {
        assert_eq!(lang(&format!("{}SD_LANG=it\n", good())).as_deref(), Some("it"));
        assert_eq!(lang(&format!("{}SD_LANG=ita\n", good())), None);
        assert!(parse(&format!("{}SD_LANG=ita\n", good())).is_ok(), "an invalid SD_LANG does not invalidate the file");
    }
    #[test] fn lang_is_read_from_an_otherwise_invalid_file() {
        let p = std::env::temp_dir().join(format!("olass-config-{}-lang", std::process::id()));
        std::fs::write(&p, "SD_HOST=bad;host\nSD_LANG=it\n").unwrap();
        assert_eq!(load_lang(&p).as_deref(), Some("it"));
        std::fs::remove_file(&p).unwrap();
        assert_eq!(load_lang(&p), None);
    }
    #[test] fn crlf_line_endings_are_rejected_like_the_shell() {
        // sed keeps the trailing CR, so the shell reader rejects such a value.
        assert_eq!(bad_key(&good().replace('\n', "\r\n")), "SD_HOST");
    }
    #[test] fn unreadable_file_names_file() {
        assert_eq!(load(std::path::Path::new("/nonexistent/sd.conf")).unwrap_err().key, "file");
    }
    #[test] fn debug_hides_password() {
        assert!(!format!("{:?}", parse(&good()).unwrap()).contains("Abcdefghijklmnop"));
    }
}
