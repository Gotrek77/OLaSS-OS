// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The main loop, the same as stick/files/sd-client (lines 47-71) with an `Env` in place of the
//! external commands: check the network, find the host, run the session, show the state, wait.

pub mod notice;
mod real;
pub mod screen;

pub use real::run;

use crate::config::Config;
use crate::logic::{HEALTHY_SESSION_SECS, RETRY_SHORT, SessionEnd, State, classify, next_backoff, retry_delay};
use std::net::Ipv4Addr;
use std::time::Duration;

/// Everything the loop does to the outside world.
pub trait Env {
    /// True if any interface but lo has an IPv4 address.
    fn has_ipv4(&self) -> bool;
    /// The IPv4 address of `<host>.local`, if mDNS answers with one.
    fn resolve(&self, host: &str) -> Option<Ipv4Addr>;
    /// Run a session until it ends: how it ended and how long it was active.
    fn connect(&mut self, addr: Ipv4Addr) -> (SessionEnd, Duration);
    fn show(&mut self, state: State);
    fn sleep(&mut self, secs: u64);
}

/// Run rounds forever, or `max_rounds` of them (tests).
pub fn run_loop(env: &mut dyn Env, cfg: &Config, max_rounds: Option<u32>) {
    let mut backoff = 0;
    let mut round = 0;
    while max_rounds.is_none_or(|max| round < max) {
        round += 1;
        backoff = one_round(env, cfg, backoff);
    }
}

/// One round; returns the backoff for the next one.
fn one_round(env: &mut dyn Env, cfg: &Config, backoff: u64) -> u64 {
    if !env.has_ipv4() {
        env.show(State::NoNet);
        env.sleep(RETRY_SHORT);
        return backoff;
    }
    // SD_HOST_ADDR (test-vm.sh) skips mDNS, as in the shell client.
    let Some(addr) = cfg.host_addr.or_else(|| env.resolve(&cfg.host)) else {
        env.show(State::Searching);
        env.sleep(RETRY_SHORT);
        return backoff;
    };
    env.show(State::Connecting);
    let (end, lasted) = env.connect(addr);
    let state = classify(end);
    env.show(state);
    // A session that lasted a while was a healthy one that ended (host locked, network blip):
    // the backoff starts from the beginning. "More than", as `-gt` in sd-client.
    let base = if lasted > Duration::from_secs(HEALTHY_SESSION_SECS) { 0 } else { backoff };
    let backoff = next_backoff(base);
    env.sleep(retry_delay(state, backoff));
    backoff
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::parse;

    /// Scripted answers in, recorded states and waits out.
    #[derive(Default)]
    struct FakeEnv {
        no_net: bool,
        addr: Option<Ipv4Addr>,
        /// Session outcomes, one per connect, in order.
        ends: Vec<(SessionEnd, u64)>,
        resolves: std::cell::Cell<u32>,
        connected: Vec<Ipv4Addr>,
        shown: Vec<State>,
        slept: Vec<u64>,
    }

    impl Env for FakeEnv {
        fn has_ipv4(&self) -> bool { !self.no_net }
        fn resolve(&self, _host: &str) -> Option<Ipv4Addr> {
            self.resolves.set(self.resolves.get() + 1);
            self.addr
        }
        fn connect(&mut self, addr: Ipv4Addr) -> (SessionEnd, Duration) {
            self.connected.push(addr);
            let (end, secs) = self.ends.remove(0);
            (end, Duration::from_secs(secs))
        }
        fn show(&mut self, state: State) { self.shown.push(state); }
        fn sleep(&mut self, secs: u64) { self.slept.push(secs); }
    }

    // 192.0.2.0/24 is reserved for documentation (RFC 5737).
    const ADDR: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 10);
    const CONF: &str = "SD_HOST=mydesktop\nSD_USER=u\nSD_PASS=Abcdefghijklmnop\n\
                        SD_CERT_SHA256=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb\n";

    fn found(ends: &[(SessionEnd, u64)]) -> FakeEnv {
        FakeEnv { addr: Some(ADDR), ends: ends.to_vec(), ..FakeEnv::default() }
    }

    fn run(env: &mut FakeEnv, rounds: u32) {
        run_loop(env, &parse(CONF).unwrap(), Some(rounds));
    }

    #[test] fn no_network_shows_nonet_and_waits_3s() {
        let mut env = FakeEnv { no_net: true, addr: Some(ADDR), ..FakeEnv::default() };
        run(&mut env, 2);
        assert_eq!(env.shown, [State::NoNet, State::NoNet]);
        assert_eq!(env.slept, [3, 3]);
        assert!(env.connected.is_empty());
        assert_eq!(env.resolves.get(), 0, "no network: the resolver is not asked");
    }

    #[test] fn unresolved_host_shows_searching_and_waits_3s() {
        let mut env = FakeEnv::default();
        run(&mut env, 1);
        assert_eq!(env.shown, [State::Searching]);
        assert_eq!(env.slept, [3]);
        assert!(env.connected.is_empty());
    }

    #[test] fn host_addr_from_the_config_skips_mdns() {
        let mut env = FakeEnv { ends: vec![(SessionEnd::Closed, 0)], ..FakeEnv::default() };
        run_loop(&mut env, &parse(&format!("{CONF}SD_HOST_ADDR=10.0.2.2\n")).unwrap(), Some(1));
        assert_eq!(env.connected, [Ipv4Addr::new(10, 0, 2, 2)]);
    }

    #[test] fn auth_failure_shows_auth_and_waits_60s() {
        let mut env = found(&[(SessionEnd::AuthFailed, 0)]);
        run(&mut env, 1);
        assert_eq!(env.shown, [State::Connecting, State::Auth]);
        assert_eq!(env.slept, [60]);
        assert_eq!(env.connected, [ADDR]);
    }

    #[test] fn cert_mismatch_is_retried_every_60s() {
        let mut env = found(&[(SessionEnd::CertMismatch, 0), (SessionEnd::CertMismatch, 0)]);
        run(&mut env, 2);
        assert_eq!(env.slept, [60, 60]);
        assert_eq!(env.shown, [State::Connecting, State::Cert, State::Connecting, State::Cert]);
    }

    #[test] fn short_sessions_back_off_2_then_4() {
        let mut env = found(&[(SessionEnd::Closed, 1), (SessionEnd::Closed, 1)]);
        run(&mut env, 2);
        assert_eq!(env.slept, [2, 4]);
        assert_eq!(env.shown[1], State::Disconnected);
    }

    #[test] fn a_healthy_session_resets_the_backoff() {
        let mut env = found(&[(SessionEnd::Closed, 1), (SessionEnd::Closed, 1), (SessionEnd::Closed, 61)]);
        run(&mut env, 3);
        assert_eq!(env.slept, [2, 4, 2]);
    }

    #[test] fn a_60s_session_is_not_yet_healthy() {
        let mut env = found(&[(SessionEnd::Closed, 1), (SessionEnd::Closed, 60)]);
        run(&mut env, 2);
        assert_eq!(env.slept, [2, 4]);
    }

    #[test] fn one_round_then_stop() {
        let mut env = found(&[(SessionEnd::Refused, 0), (SessionEnd::Refused, 0)]);
        run(&mut env, 1);
        assert_eq!(env.connected.len(), 1);
        assert_eq!(env.shown, [State::Connecting, State::Unreachable]);
        assert_eq!(env.slept, [3]);
    }
}
