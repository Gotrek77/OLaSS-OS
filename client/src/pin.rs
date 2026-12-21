// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The host certificate is accepted only by its SHA-256 fingerprint (SD_CERT_SHA256), never
//! through CAs or names. This is what makes mDNS safe: a LAN impostor answering for
//! <host>.local fails here, before CredSSP sends the password.

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, Error, SignatureScheme};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

/// The ring provider, for both the handshake and the signature checks. rustls 0.23.48
/// deprecated it only because ring lacks post-quantum key exchange; the pin check and the
/// signature verification are unaffected, and the client deliberately depends on ring only.
#[allow(deprecated)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

#[derive(Debug)]
pub struct PinVerifier {
    expected: [u8; 32],
    last_seen: Mutex<Option<[u8; 32]>>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl PinVerifier {
    pub fn new(expected: [u8; 32]) -> Arc<PinVerifier> {
        let algorithms = ring_provider().signature_verification_algorithms;
        Arc::new(PinVerifier {
            expected,
            last_seen: Mutex::new(None),
            algorithms,
        })
    }

    /// True if the last certificate the server showed was not the pinned one.
    pub fn mismatched(&self) -> bool {
        matches!(*self.last_seen.lock().expect("pin lock"), Some(seen) if seen != self.expected)
    }
}

impl ServerCertVerifier for PinVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let seen: [u8; 32] = Sha256::digest(end_entity.as_ref()).into();
        *self.last_seen.lock().expect("pin lock") = Some(seen);
        if seen == self.expected {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(Error::General(
                "certificate fingerprint does not match SD_CERT_SHA256".into(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

pub fn client_config(v: Arc<PinVerifier>) -> Arc<rustls::ClientConfig> {
    let provider = Arc::new(ring_provider());
    Arc::new(
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("ring supports the default TLS versions")
            .dangerous()
            .with_custom_certificate_verifier(v)
            .with_no_client_auth(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};

    fn cert() -> CertificateDer<'static> {
        rcgen::generate_simple_self_signed(vec!["host".into()])
            .unwrap()
            .cert
            .der()
            .clone()
    }
    fn check(v: &PinVerifier, c: &CertificateDer<'_>) -> bool {
        v.verify_server_cert(
            c,
            &[],
            &ServerName::try_from("10.0.2.2").unwrap(),
            &[],
            UnixTime::now(),
        )
        .is_ok()
    }
    #[test]
    fn accepts_pinned_certificate() {
        let c = cert();
        let v = PinVerifier::new(sha2::Sha256::digest(c.as_ref()).into());
        assert!(check(&v, &c));
        assert!(!v.mismatched());
    }
    #[test]
    fn rejects_any_other_certificate() {
        let v = PinVerifier::new([0xbb; 32]);
        assert!(!check(&v, &cert()));
        assert!(v.mismatched());
    }
    #[test]
    fn builds_client_config_with_the_pin_verifier() {
        let config = client_config(PinVerifier::new([0xbb; 32]));
        assert!(
            !config
                .crypto_provider()
                .signature_verification_algorithms
                .all
                .is_empty()
        );
    }
}
