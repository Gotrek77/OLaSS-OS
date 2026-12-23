// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! Mutual TLS 1.3 where each side knows the other by its public key (PROTOCOL.md §11.4): no
//! authorities, names or dates. The laptop is the server and accepts the computers it is
//! paired with; the computer accepts only the laptop it means to reach.

use crate::identity::{Identity, invalid, spki_of};
use rustls::client::Resumption;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::NoServerSessionStorage;
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::version::TLS13;
use rustls::{CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName, Error, PeerIncompatible, ServerConfig, SignatureScheme};
use std::io;
use std::sync::{Arc, Mutex};

/// The ring provider: rustls 0.23.48 deprecated it only because ring lacks post-quantum key
/// exchange.
#[allow(deprecated)]
fn provider() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Accepts the certificates whose public key is accepted by `knows`.
struct Pins<F> {
    knows: F,
    provider: CryptoProvider,
}

impl<F> std::fmt::Debug for Pins<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pins")
    }
}

impl<F: Fn(&[u8]) -> bool> Pins<F> {
    fn check(&self, certificate: &CertificateDer<'_>) -> Result<(), Error> {
        let spki = spki_of(certificate).ok_or(CertificateError::BadEncoding)?;
        if (self.knows)(&spki) { Ok(()) } else { Err(CertificateError::ApplicationVerificationFailure.into()) }
    }

    /// Proves that the other side has the private key: without this, showing a copy of a
    /// known certificate would be enough.
    fn verify(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }
}

/// TLS 1.2 is never offered, so its signatures never come.
fn no_tls12() -> Result<HandshakeSignatureValid, Error> {
    Err(PeerIncompatible::ServerDoesNotSupportTls12Or13.into())
}

impl<F: Fn(&[u8]) -> bool + Send + Sync> ServerCertVerifier for Pins<F> {
    fn verify_server_cert(&self, cert: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, Error> {
        self.check(cert).map(|()| ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        no_tls12()
    }
    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        self.verify(message, cert, dss)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

impl<F: Fn(&[u8]) -> bool + Send + Sync> ClientCertVerifier for Pins<F> {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(&self, cert: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: UnixTime) -> Result<ClientCertVerified, Error> {
        self.check(cert).map(|()| ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, _: &[u8], _: &CertificateDer<'_>, _: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        no_tls12()
    }
    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        self.verify(message, cert, dss)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

fn certificate(me: &Identity) -> (Vec<CertificateDer<'static>>, PrivateKeyDer<'static>) {
    (vec![me.certificate.clone().into()], PrivatePkcs8KeyDer::from(me.key.clone()).into())
}

/// The laptop's side. The peers are looked up at every connection: one added by a pairing can
/// connect at once, a forgotten one cannot any more. No session is ever resumed, which would
/// skip that.
pub fn server(me: &Arc<Mutex<Identity>>) -> io::Result<Arc<ServerConfig>> {
    let peers = Arc::clone(me);
    let knows = move |spki: &[u8]| peers.lock().expect("identity lock").peers.iter().any(|p| p.spki == spki);
    let (chain, key) = certificate(&me.lock().expect("identity lock"));
    let mut config = ServerConfig::builder_with_provider(Arc::new(provider()))
        .with_protocol_versions(&[&TLS13]).map_err(io::Error::other)?
        .with_client_cert_verifier(Arc::new(Pins { knows, provider: provider() }))
        .with_single_cert(chain, key).map_err(io::Error::other)?;
    config.session_storage = Arc::new(NoServerSessionStorage {});
    config.send_tls13_tickets = 0;
    Ok(Arc::new(config))
}

/// The computer's side, for the one laptop whose public key is `spki`.
pub fn client(me: &Identity, spki: &[u8]) -> io::Result<Arc<ClientConfig>> {
    let expected = spki.to_vec();
    let (chain, key) = certificate(me);
    let mut config = ClientConfig::builder_with_provider(Arc::new(provider()))
        .with_protocol_versions(&[&TLS13]).map_err(io::Error::other)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pins { knows: move |spki: &[u8]| spki == expected, provider: provider() }))
        .with_client_auth_cert(chain, key).map_err(io::Error::other)?;
    config.resumption = Resumption::disabled();
    config.enable_sni = false;
    Ok(Arc::new(config))
}

/// The name TLS wants for the laptop; nothing looks at it.
pub fn server_name() -> ServerName<'static> {
    ServerName::try_from("olass.invalid").expect("a valid name")
}

/// The peer that the certificates of a finished handshake belong to.
pub fn peer_id(me: &Identity, certificates: Option<&[CertificateDer<'_>]>) -> Option<String> {
    let spki = spki_of(certificates?.first()?)?;
    me.peers.iter().find(|p| p.spki == spki).map(|p| p.id.clone())
}

/// True for the error of a computer that the laptop does not know (any more), or a laptop with
/// another key: trying again will not help, pairing again will.
pub fn is_not_paired(e: &io::Error) -> bool {
    let error = e.get_ref().and_then(|e| e.downcast_ref::<Error>());
    matches!(error, Some(Error::InvalidCertificate(_) | Error::AlertReceived(_)))
}

/// Fails unless the key and the certificate can be used and belong together.
pub(crate) fn check(me: &Identity) -> io::Result<()> {
    let (_, key) = certificate(me);
    let key = provider().key_provider.load_private_key(key).map_err(|_| invalid("unusable private key"))?;
    let public = key.public_key().ok_or_else(|| invalid("unusable private key"))?;
    if public.as_ref() == me.spki()? { Ok(()) } else { Err(invalid("the certificate is for another key")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::tests::peer;
    use rustls::{ClientConnection, ServerConnection, Stream};
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};

    /// One connection: what the laptop read (and the peer it saw), what the computer read.
    fn connect(server: Arc<ServerConfig>, laptop: &Arc<Mutex<Identity>>, client: Arc<ClientConfig>) -> (io::Result<(String, Option<String>)>, io::Result<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::scope(|s| {
            let at_laptop = s.spawn(move || {
                let mut sock = listener.accept().unwrap().0;
                let mut tls = ServerConnection::new(server).unwrap();
                let mut buf = [0; 4];
                Stream::new(&mut tls, &mut sock).read_exact(&mut buf)?;
                Stream::new(&mut tls, &mut sock).write_all(b"pong")?;
                Ok((String::from_utf8_lossy(&buf).into(), peer_id(&laptop.lock().unwrap(), tls.peer_certificates())))
            });
            let mut sock = TcpStream::connect(addr).unwrap();
            let mut tls = ClientConnection::new(client, server_name()).unwrap();
            let mut talk = || {
                let mut buf = [0; 4];
                Stream::new(&mut tls, &mut sock).write_all(b"ping")?;
                Stream::new(&mut tls, &mut sock).read_exact(&mut buf)?;
                Ok(String::from_utf8_lossy(&buf).into())
            };
            let read = talk();
            drop(sock);
            (at_laptop.join().unwrap(), read)
        })
    }

    #[test] fn paired_sides_talk_until_the_computer_is_forgotten() {
        let (mut laptop, pc) = (Identity::generate().unwrap(), Identity::generate().unwrap());
        laptop.add(peer("PC", &pc));
        let to_laptop = client(&pc, &laptop.spki().unwrap()).unwrap();
        let laptop = Arc::new(Mutex::new(laptop));
        let config = server(&laptop).unwrap();
        for _ in 0..2 {
            let (at_laptop, at_pc) = connect(config.clone(), &laptop, to_laptop.clone());
            assert_eq!(at_laptop.unwrap(), ("ping".into(), Some("PC".into())));
            assert_eq!(at_pc.unwrap(), "pong");
        }
        laptop.lock().unwrap().forget("PC");
        let (at_laptop, at_pc) = connect(config, &laptop, to_laptop);
        assert!(at_laptop.is_err());
        assert!(is_not_paired(&at_pc.unwrap_err()));
    }

    #[test] fn strangers_are_refused_on_both_sides() {
        let (mut laptop, pc, stranger) = (Identity::generate().unwrap(), Identity::generate().unwrap(), Identity::generate().unwrap());
        laptop.add(peer("PC", &pc));
        let spki = laptop.spki().unwrap();
        let laptop = Arc::new(Mutex::new(laptop));
        let (at_laptop, at_pc) = connect(server(&laptop).unwrap(), &laptop, client(&stranger, &spki).unwrap());
        assert!(at_laptop.is_err() && is_not_paired(&at_pc.unwrap_err()), "an unknown computer");
        let (at_laptop, at_pc) = connect(server(&laptop).unwrap(), &laptop, client(&pc, &stranger.spki().unwrap()).unwrap());
        assert!(at_laptop.is_err() && is_not_paired(&at_pc.unwrap_err()), "another laptop answers");
    }

    /// Someone who copied a known certificate, which every handshake shows, but not its key.
    #[test] fn a_known_certificate_without_its_key_is_refused() {
        let (mut laptop, pc, thief) = (Identity::generate().unwrap(), Identity::generate().unwrap(), Identity::generate().unwrap());
        laptop.add(peer("PC", &pc));
        let spki = laptop.spki().unwrap();
        assert!(check(&Identity { key: thief.key.clone(), ..pc.clone() }).is_err());
        let signer = provider().key_provider.load_private_key(certificate(&thief).1).unwrap();
        let mut config = Arc::unwrap_or_clone(client(&thief, &spki).unwrap());
        #[derive(Debug)] struct Stolen(Arc<rustls::sign::CertifiedKey>);
        impl rustls::client::ResolvesClientCert for Stolen {
            fn resolve(&self, _: &[&[u8]], _: &[SignatureScheme]) -> Option<Arc<rustls::sign::CertifiedKey>> { Some(self.0.clone()) }
            fn has_certs(&self) -> bool { true }
        }
        config.client_auth_cert_resolver = Arc::new(Stolen(Arc::new(rustls::sign::CertifiedKey::new(certificate(&pc).0, signer))));
        let laptop = Arc::new(Mutex::new(laptop));
        let (at_laptop, at_pc) = connect(server(&laptop).unwrap(), &laptop, Arc::new(config));
        assert!(at_laptop.is_err() && at_pc.is_err());
    }

    #[test] fn a_computer_without_a_certificate_is_refused() {
        let laptop = Identity::generate().unwrap();
        let spki = laptop.spki().unwrap();
        let laptop = Arc::new(Mutex::new(laptop));
        let config = ClientConfig::builder_with_provider(Arc::new(provider())).with_protocol_versions(&[&TLS13]).unwrap().dangerous()
            .with_custom_certificate_verifier(Arc::new(Pins { knows: move |s: &[u8]| s == spki, provider: provider() })).with_no_client_auth();
        assert!(connect(server(&laptop).unwrap(), &laptop, Arc::new(config)).0.is_err());
    }
}
