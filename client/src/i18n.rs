// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! User-visible text from lang/*.lang (installed in /usr/lib/olass/lang), the same files
//! and fallbacks lang/i18n.sh uses.

use std::collections::HashMap;
use std::path::Path;

/// Language used when nothing else is valid, as SD_LANG_FALLBACK in i18n.sh.
const FALLBACK: &str = "en";
/// Environment variables that name the locale, in the order i18n.sh reads them.
const LOCALE_VARS: [&str; 3] = ["LC_ALL", "LC_MESSAGES", "LANG"];
/// Where the stick installs the language files.
pub const LANG_DIR: &str = "/usr/lib/olass/lang";

pub struct Messages {
    chosen: HashMap<String, String>,
    fallback: HashMap<String, String>,
}

/// Parse `key=value` lines. Later lines win, as `tail -n 1` in i18n.sh; empty values count
/// as missing, as `[ -n "$_v" ]` does there.
fn read(dir: &Path, lang: &str) -> Option<HashMap<String, String>> {
    let text = std::fs::read_to_string(dir.join(format!("{lang}.lang"))).ok()?;
    Some(
        text.lines()
            .filter_map(|l| l.split_once('='))
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
    )
}

/// Two lowercase ASCII letters, the only shape allowed in a file path (as sd_lang_valid).
fn is_valid_code(lang: &str) -> bool {
    lang.len() == 2 && lang.chars().all(|c| c.is_ascii_lowercase())
}

/// Cut a locale name such as `it_IT.UTF-8` or `de@euro` down to its language code.
fn language_of(locale: &str) -> &str {
    locale.split(['_', '.', '@']).next().unwrap_or("")
}

impl Messages {
    /// Load the catalogs, reading the locale from the process environment.
    pub fn load(dir: &Path, lang: Option<&str>) -> Messages {
        let env: Vec<String> = LOCALE_VARS.iter().filter_map(|v| std::env::var(v).ok()).collect();
        Self::load_with(dir, lang, &env)
    }

    /// Load the catalogs, with `env` as the locale values in priority order (LC_ALL, LC_MESSAGES, LANG).
    fn load_with(dir: &Path, lang: Option<&str>, env: &[String]) -> Messages {
        let chosen = lang
            .into_iter()
            .chain(env.iter().map(String::as_str))
            .map(language_of)
            .filter(|code| is_valid_code(code))
            .find_map(|code| read(dir, code));
        let fallback = read(dir, FALLBACK).unwrap_or_default();
        Messages { chosen: chosen.unwrap_or_else(|| fallback.clone()), fallback }
    }

    /// The message for `key` with its first `%s` replaced by `arg`. A missing key falls back
    /// to English, then to the key itself: the text is never empty.
    pub fn get(&self, key: &str, arg: &str) -> String {
        let fmt = self.chosen.get(key).or_else(|| self.fallback.get(key)).map_or(key, String::as_str);
        fmt.replacen("%s", arg, 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Own directory per test: tests run in parallel and must not share files.
    fn dir(test: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("olass-i18n-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("en.lang"), "client_searching=Looking for %s.local…\nonly_en=E\npartial=Full\n").unwrap();
        std::fs::write(d.join("it.lang"), "client_searching=Cerco %s.local…\npartial=\n").unwrap();
        d
    }

    #[test]
    fn picks_requested_language() {
        let d = dir("picks_requested_language");
        assert_eq!(Messages::load_with(&d, Some("it"), &[]).get("client_searching", "pc"), "Cerco pc.local…");
    }

    #[test]
    fn falls_back_to_english_then_key() {
        let d = dir("falls_back_to_english_then_key");
        let m = Messages::load_with(&d, Some("it"), &[]);
        assert_eq!(m.get("only_en", ""), "E");
        assert_eq!(m.get("nope", ""), "nope");
    }

    #[test]
    fn empty_value_falls_back_like_i18n_sh() {
        let d = dir("empty_value_falls_back_like_i18n_sh");
        // "partial=" is empty in it.lang: i18n.sh treats it as missing
        assert_eq!(Messages::load_with(&d, Some("it"), &[]).get("partial", ""), "Full");
    }

    #[test]
    fn unknown_language_is_english() {
        let d = dir("unknown_language_is_english");
        assert_eq!(Messages::load_with(&d, Some("xx"), &[]).get("client_searching", "pc"), "Looking for pc.local…");
    }

    #[test]
    fn locale_from_environment_is_honoured_without_explicit_language() {
        let d = dir("locale_from_environment_is_honoured_without_explicit_language");
        let env = ["it_IT.UTF-8".to_owned()];
        assert_eq!(Messages::load_with(&d, None, &env).get("client_searching", "pc"), "Cerco pc.local…");
    }
}
