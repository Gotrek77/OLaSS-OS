// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! Everything before the active stage: TCP, X.224 negotiation, TLS with the certificate pin,
//! CredSSP and the rest of the connection sequence. Follows `fn connect` in IronRDP's
//! `crates/ironrdp/examples/screenshot.rs` at a150b28.

use super::{SessionError, connector_error, io_error};
use crate::config::Config;
use ironrdp::connector::sspi::generator::NetworkRequest;
use ironrdp::connector::sspi::network_client::NetworkClient;
use ironrdp::connector::{self, ClientConnector, ConnectionResult, Credentials, sspi};
use ironrdp::dvc::DrdynvcClient;
use ironrdp::pdu::gcc::{ConnectionType, KeyboardType, RdpVersion};
use ironrdp::pdu::rdp::capability_sets::{MajorPlatformType, RailSupportLevel};
use ironrdp::pdu::rdp::client_info::{PerformanceFlags, TimezoneInfo};
use rustls::pki_types::ServerName;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

pub const RDP_PORT: u16 = 3389;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Bound on each read and write until the session is active, so that a host that accepts TCP
/// and then goes silent cannot park the session thread. Cleared for the active phase.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const CLIENT_NAME: &str = "olass";
// Liveness while active. grd is legitimately silent on an idle desktop and the client writes
// nothing, so a read timeout would be wrong; TCP keepalive and TCP_USER_TIMEOUT instead detect a
// vanished host (suspended, Wi-Fi dropped) in about 11 s, like FreeRDP's defaults. The read then
// fails, the session ends as Other and the client retries.
const KEEPALIVE_IDLE: Duration = Duration::from_secs(5);
const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(2);
const KEEPALIVE_PROBES: u32 = 3;
const USER_TIMEOUT_MS: u32 = 10_000;

pub type TlsStream = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;
pub type Framed = ironrdp_blocking::Framed<TlsStream>;

fn dim(v: u32) -> u16 {
    u16::try_from(v).unwrap_or(u16::MAX)
}

/// The example's `build_config`, with TLS + CredSSP only, the panel size, the server pointer,
/// the graphics pipeline and no audio.
#[expect(deprecated, reason = "a `Config` literal must name every field, including the deprecated one")]
pub fn build_config(cfg: &Config, size: (u32, u32)) -> connector::Config {
    connector::Config {
        credentials: Credentials::UsernamePassword { username: cfg.user.clone(), password: cfg.password.clone() },
        domain: None,
        enable_tls: true,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_layout: 0,
        keyboard_functional_keys_count: 12,
        connection_type: ConnectionType::Lan,
        ime_file_name: String::new(),
        dig_product_id: String::new(),
        desktop_size: connector::DesktopSize { width: dim(size.0), height: dim(size.1) },
        monitor_layout: None,
        bitmap: None,
        client_build: 0,
        client_name: CLIENT_NAME.to_owned(),
        client_dir: "C:\\Windows\\System32\\mstscax.dll".to_owned(),
        platform: MajorPlatformType::UNIX,
        enable_server_pointer: true,
        request_data: None,
        autologon: false,
        enable_audio_playback: false,
        enable_audio_capture: false,
        redirect_multiple_audio_devices: false,
        audio_playback_mode: None,
        // The bulk history is shared by all PDUs, so they could only be handled in order; the
        // graphics have their own compression.
        compression_type: None,
        pointer_software_rendering: false,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: true,
        rdp_version: RdpVersion::V5_PLUS,
        performance_flags: PerformanceFlags::default(),
        desktop_scale_factor: 0,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        hardware_id: None,
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        dynamic_time_zone: None,
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: RailSupportLevel::empty(),
    }
}

/// CredSSP only needs the network for Kerberos, which the stick does not use.
struct NoNetwork;

impl NetworkClient for NoNetwork {
    fn send(&self, _request: &NetworkRequest) -> sspi::Result<Vec<u8>> {
        Err(sspi::Error::new(sspi::ErrorKind::NoAuthenticatingAuthority, "no network client: Kerberos is not used"))
    }
}

fn tcp(addr: Ipv4Addr) -> io::Result<TcpStream> {
    let stream = TcpStream::connect_timeout(&SocketAddr::from((addr, RDP_PORT)), CONNECT_TIMEOUT)?;
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT))?;
    stream.set_nodelay(true)?;
    set_liveness(&stream)?;
    Ok(stream)
}

fn set_liveness(stream: &TcpStream) -> io::Result<()> {
    use rustix::net::sockopt;
    sockopt::set_socket_keepalive(stream, true)?;
    sockopt::set_tcp_keepidle(stream, KEEPALIVE_IDLE)?;
    sockopt::set_tcp_keepintvl(stream, KEEPALIVE_INTERVAL)?;
    sockopt::set_tcp_keepcnt(stream, KEEPALIVE_PROBES)?;
    sockopt::set_tcp_user_timeout(stream, USER_TIMEOUT_MS)?;
    Ok(())
}

/// The server's public key from its certificate, which CredSSP binds the credentials to.
fn server_public_key(conn: &rustls::ClientConnection) -> io::Result<Vec<u8>> {
    use x509_cert::der::Decode as _;
    let der = conn.peer_certificates().and_then(|c| c.first()).ok_or_else(|| io::Error::other("server sent no certificate"))?;
    let cert = x509_cert::Certificate::from_der(der).map_err(io::Error::other)?;
    let key = cert.tbs_certificate().subject_public_key_info().subject_public_key.as_bytes();
    key.map(<[u8]>::to_vec).ok_or_else(|| io::Error::other("server public key is not a whole number of bytes"))
}

/// Run the TLS handshake to the end (the pin verifier rejects any other certificate here) and
/// return the stream with the server's public key.
pub fn tls_upgrade<S: Read + Write>(
    sock: S,
    addr: Ipv4Addr,
    tls: Arc<rustls::ClientConfig>,
) -> io::Result<(rustls::StreamOwned<rustls::ClientConnection, S>, Vec<u8>)> {
    let name = ServerName::IpAddress(IpAddr::V4(addr).into());
    let conn = rustls::ClientConnection::new(tls, name).map_err(io::Error::other)?;
    let mut stream = rustls::StreamOwned::new(conn, sock);
    while stream.conn.is_handshaking() {
        stream.conn.complete_io(&mut stream.sock)?;
    }
    let key = server_public_key(&stream.conn)?;
    Ok((stream, key))
}

/// Connect and authenticate, with `dvc` (the graphics pipeline, and the webcam if any) as the
/// DRDYNVC channel; on success the session is ready for the active stage.
pub fn connect(
    cfg: &Config,
    addr: Ipv4Addr,
    size: (u32, u32),
    tls: Arc<rustls::ClientConfig>,
    dvc: DrdynvcClient,
) -> Result<(ConnectionResult, Framed), SessionError> {
    let stream = tcp(addr).map_err(|e| io_error("TCP connect", &e))?;
    let local = stream.local_addr().map_err(|e| io_error("local address", &e))?;
    let mut framed = ironrdp_blocking::Framed::new(stream);
    let mut connector = ClientConnector::new(build_config(cfg, size), local).with_static_channel(dvc);
    let should_upgrade = ironrdp_blocking::connect_begin(&mut framed, &mut connector)
        .map_err(|e| connector_error("negotiation", &e))?;
    let (stream, key) =
        tls_upgrade(framed.into_inner_no_leftover(), addr, tls).map_err(|e| io_error("TLS handshake", &e))?;
    let upgraded = ironrdp_blocking::mark_as_upgraded(should_upgrade, &mut connector);
    let mut framed = ironrdp_blocking::Framed::new(stream);
    let result = ironrdp_blocking::connect_finalize(
        upgraded,
        connector,
        &mut framed,
        &mut NoNetwork,
        addr.to_string().into(),
        key,
        None,
    )
    .and_then(connector::ConnectionOutcome::into_connected)
    .map_err(|e| connector_error("connection sequence", &e))?;
    Ok((result, framed))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::pin::{PinVerifier, client_config};
    use sha2::{Digest, Sha256};
    use std::os::unix::net::UnixStream;

    fn config() -> Config {
        Config {
            host: "pc".into(),
            host_addr: None,
            user: "alice".into(),
            password: "0123456789abcdef".into(),
            cert_sha256: [0; 32],
        }
    }

    #[test]
    fn build_config_uses_tls_credssp_and_the_panel() {
        let c = build_config(&config(), (1920, 1080));
        assert!(c.enable_tls && c.enable_credssp && !c.enable_standard_rdp_security);
        assert_eq!((c.desktop_size.width, c.desktop_size.height), (1920, 1080));
        assert_eq!(c.client_name, "olass");
        assert!(matches!(c.credentials, Credentials::UsernamePassword { ref username, .. } if username == "alice"));
    }

    #[test]
    #[expect(deprecated, reason = "enable_audio_playback is the field the brief names")]
    fn build_config_enables_gfx_and_server_pointer_without_audio() {
        let c = build_config(&config(), (800, 600));
        assert!(c.support_dyn_vc_gfx_protocol);
        assert!(c.enable_server_pointer && !c.pointer_software_rendering);
        assert!(!c.enable_audio_playback && !c.enable_audio_capture && c.audio_playback_mode.is_none());
    }

    #[test]
    fn build_config_saturates_oversized_panels() {
        let c = build_config(&config(), (70_000, 600));
        assert_eq!(c.desktop_size.width, u16::MAX);
    }

    #[test]
    fn liveness_options_are_set_on_the_socket() {
        use rustix::net::sockopt;
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        set_liveness(&stream).unwrap();
        assert!(sockopt::socket_keepalive(&stream).unwrap());
        assert_eq!(sockopt::tcp_keepidle(&stream).unwrap(), KEEPALIVE_IDLE);
        assert_eq!(sockopt::tcp_keepintvl(&stream).unwrap(), KEEPALIVE_INTERVAL);
        assert_eq!(sockopt::tcp_keepcnt(&stream).unwrap(), KEEPALIVE_PROBES);
        assert_eq!(sockopt::tcp_user_timeout(&stream).unwrap(), USER_TIMEOUT_MS);
    }

    #[allow(deprecated)] // ring is the client's only provider, see pin.rs
    pub(in crate::session) fn server_config(cert: &rcgen::CertifiedKey) -> Arc<rustls::ServerConfig> {
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der()));
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(cert.cert.der().to_vec())], key)
            .unwrap();
        Arc::new(config)
    }

    fn server(sock: UnixStream, cert: rcgen::CertifiedKey) -> std::thread::JoinHandle<()> {
        let config = server_config(&cert);
        std::thread::spawn(move || {
            let mut conn = rustls::ServerConnection::new(config).unwrap();
            let mut sock = sock;
            while conn.is_handshaking() {
                if conn.complete_io(&mut sock).is_err() {
                    return; // the client rejected the certificate
                }
            }
        })
    }

    fn handshake(pin: impl FnOnce(&[u8]) -> [u8; 32]) -> (io::Result<Vec<u8>>, Arc<PinVerifier>, Vec<u8>) {
        let cert = rcgen::generate_simple_self_signed(vec!["host".into()]).unwrap();
        let public_key = cert.key_pair.public_key_raw().to_vec();
        let verifier = PinVerifier::new(pin(cert.cert.der()));
        let (client, srv) = UnixStream::pair().unwrap();
        let server = server(srv, cert);
        let result = tls_upgrade(client, Ipv4Addr::LOCALHOST, client_config(verifier.clone())).map(|(_, k)| k);
        server.join().unwrap();
        (result, verifier, public_key)
    }

    #[test]
    fn tls_handshake_with_the_pinned_certificate_yields_its_public_key() {
        let (result, verifier, public_key) = handshake(|der| Sha256::digest(der).into());
        assert_eq!(result.unwrap(), public_key);
        assert!(!verifier.mismatched());
    }

    #[test]
    fn tls_handshake_with_another_certificate_fails_as_a_mismatch() {
        let (result, verifier, _) = handshake(|_| [0xbb; 32]);
        assert!(result.is_err());
        assert!(verifier.mismatched());
    }

    /// One TPKT-framed PDU (what `Framed::read_pdu` cuts the stream into) of `len` bytes.
    fn tpkt(len: u16, fill: u8) -> Vec<u8> {
        let mut pdu = vec![fill; usize::from(len)];
        pdu[..2].copy_from_slice(&[3, 0]);
        pdu[2..4].copy_from_slice(&len.to_be_bytes());
        pdu
    }

    /// Where the TLS bytes are cut: inside the first record header, inside its body, and
    /// inside the second record (the last cuts are `wire.len()` minus `LAST_CUT`, then the end).
    const CUTS: [usize; 4] = [2, 7, 1000, 16_500];
    const LAST_CUT: usize = 10;
    /// The sample the client writes between two timeouts.
    const SAMPLE_LEN: usize = 9000;
    /// How long the server waits after each cut: longer than the client's read timeout.
    const PAUSE: Duration = Duration::from_millis(40);

    /// The server of the spike: sends `pdus` (the first in one record, the others together in
    /// a second one) cut at `CUTS`, then returns the `wanted` bytes the client wrote.
    fn serve_cut_records(
        listener: std::net::TcpListener,
        config: Arc<rustls::ServerConfig>,
        pdus: Vec<Vec<u8>>,
        wanted: usize,
    ) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut conn = rustls::ServerConnection::new(config).unwrap();
            while conn.is_handshaking() {
                conn.complete_io(&mut sock).unwrap();
            }
            conn.writer().write_all(&pdus[0]).unwrap();
            conn.writer().write_all(&pdus[1..].concat()).unwrap();
            let mut wire = Vec::new();
            while conn.wants_write() {
                conn.write_tls(&mut wire).unwrap();
            }
            let mut at = 0;
            for cut in CUTS.into_iter().chain([wire.len() - LAST_CUT, wire.len()]) {
                sock.write_all(&wire[at..cut]).unwrap();
                at = cut;
                std::thread::sleep(PAUSE);
            }
            let mut got = vec![0; wanted];
            let mut filled = 0;
            while filled < wanted {
                conn.complete_io(&mut sock).unwrap();
                match conn.reader().read(&mut got[filled..]) {
                    Ok(0) => panic!("the client closed after {filled} of {wanted} bytes"),
                    Ok(n) => filled += n,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    Err(e) => panic!("server read: {e}"),
                }
            }
            got
        })
    }

    /// Spike for the camera uplink (M3 D1): the session reads with a short timeout while a
    /// camera streams, and writes samples between reads. A timeout can hit anywhere in a TLS
    /// record; the bytes read so far must stay in rustls and in `Framed`.
    #[test]
    fn a_read_timeout_mid_record_loses_nothing_and_a_write_in_between_arrives() {
        const POLL: Duration = Duration::from_millis(10);
        let cert = rcgen::generate_simple_self_signed(vec!["host".into()]).unwrap();
        let verifier = PinVerifier::new(Sha256::digest(cert.cert.der()).into());
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        // A PDU across two TLS records, then two PDUs in one record.
        let pdus = vec![tpkt(20_000, 0xaa), tpkt(300, 0xbb), tpkt(40, 0xcc)];
        let sample = vec![0x5a; SAMPLE_LEN];
        let server = serve_cut_records(listener, server_config(&cert), pdus.clone(), SAMPLE_LEN);
        let (stream, _) = tls_upgrade(client, Ipv4Addr::LOCALHOST, client_config(verifier)).unwrap();
        stream.sock.set_read_timeout(Some(POLL)).unwrap();
        let mut framed = ironrdp_blocking::Framed::new(stream);
        let (mut received, mut timeouts) = (Vec::new(), 0);
        while received.len() < pdus.len() {
            match framed.read_pdu() {
                Ok((_, pdu)) => received.push(pdu.to_vec()),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    timeouts += 1;
                    if timeouts == 3 {
                        framed.write_all(&sample).unwrap();
                    }
                }
                Err(e) => panic!("read failed after {timeouts} timeouts: {e}"),
            }
        }
        assert_eq!(received, pdus);
        assert!(timeouts >= 5, "every pause should time out at least once: {timeouts}");
        assert_eq!(server.join().unwrap(), sample, "the sample written between two timeouts arrives whole");
    }
}
