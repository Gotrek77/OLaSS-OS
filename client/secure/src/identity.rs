// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! The long-term key of this side and the keys it knows, in one file (PROTOCOL.md §11.2).

use crate::srp::random;
use rcgen::{CertificateParams, DnType, IsCa, KeyPair, PKCS_ECDSA_P256_SHA256};
use serde::{Deserialize, Serialize};
use std::io::{self, Write as _};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use x509_cert::der::{Decode as _, Encode as _};

/// Longest id and name accepted from the other side.
pub const MAX_ID: usize = 128;
pub const MAX_NAME: usize = 64;

/// Bytes as base64 in the file.
mod b64 {
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use serde::{Deserialize as _, Deserializer, Serializer, de::Error as _};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        STANDARD.decode(String::deserialize(d)?).map_err(D::Error::custom)
    }
}

/// Someone this side is paired with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub id: String,
    /// For people only.
    pub name: String,
    /// The public key (DER SubjectPublicKeyInfo), compared byte for byte.
    #[serde(with = "b64")]
    pub spki: Vec<u8>,
}

/// This side's id and key, and its peers.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub id: String,
    /// The private key, PKCS#8.
    #[serde(with = "b64")]
    pub(crate) key: Vec<u8>,
    /// Its self-signed certificate: only a container for the key, it is never checked.
    #[serde(with = "b64")]
    pub(crate) certificate: Vec<u8>,
    #[serde(default)]
    pub peers: Vec<Peer>,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity").field("id", &self.id).field("peers", &self.peers.len()).finish_non_exhaustive()
    }
}

impl Identity {
    /// A new id and P-256 key.
    pub fn generate() -> io::Result<Identity> {
        let id = uuid(random());
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(io::Error::other)?;
        let mut params = CertificateParams::default();
        params.distinguished_name.push(DnType::CommonName, id.as_str());
        params.is_ca = IsCa::ExplicitNoCa;
        let certificate = params.self_signed(&key).map_err(io::Error::other)?;
        Ok(Identity { id, key: key.serialize_der(), certificate: certificate.der().to_vec(), peers: Vec::new() })
    }

    /// This side's public key.
    pub fn spki(&self) -> io::Result<Vec<u8>> {
        spki_of(&self.certificate).ok_or_else(|| invalid("the certificate has no readable key"))
    }

    /// Adds a peer, in place of the one with the same id.
    pub fn add(&mut self, peer: Peer) {
        self.forget(&peer.id);
        self.peers.push(peer);
    }

    /// True if there was such a peer.
    pub fn forget(&mut self, id: &str) -> bool {
        let before = self.peers.len();
        self.peers.retain(|p| p.id != id);
        self.peers.len() < before
    }

    pub fn load(path: &Path) -> io::Result<Identity> {
        let identity: Identity = serde_json::from_slice(&std::fs::read(path)?)?;
        // A file cut short or edited must not turn into a listener nobody can use.
        crate::tls::check(&identity)?;
        Ok(identity)
    }

    /// The identity in `path`; a new one, saved there, if there is no such file. A file that
    /// exists but cannot be used is an error: replacing it would lose the pairings.
    pub fn load_or_create(path: &Path) -> io::Result<Identity> {
        match Identity::load(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let identity = Identity::generate()?;
                identity.save(path)?;
                Ok(identity)
            }
            result => result,
        }
    }

    /// Replaces the file in one step, readable by its owner only. Windows has no mode: there the
    /// file gets the permissions of its directory, which must be one of the user's own.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let new = path.with_extension("new");
        let _ = std::fs::remove_file(&new); // left over from a crash
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&new)?;
        file.write_all(&serde_json::to_vec_pretty(self)?)?;
        file.sync_all()?;
        std::fs::rename(&new, path)
    }
}

/// The public key inside a certificate, as DER.
pub(crate) fn spki_of(certificate: &[u8]) -> Option<Vec<u8>> {
    let certificate = x509_cert::Certificate::from_der(certificate).ok()?;
    certificate.tbs_certificate().subject_public_key_info().to_der().ok()
}

pub(crate) fn invalid(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// A random (version 4) UUID, in capitals like OpenDisplay's ids.
fn uuid(mut b: [u8; 16]) -> String {
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let hex: String = b.iter().map(|b| format!("{b:02X}")).collect();
    [&hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]].join("-")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;

    pub fn peer(id: &str, of: &Identity) -> Peer {
        Peer { id: id.into(), name: "Test".into(), spki: of.spki().unwrap() }
    }

    struct Dir(std::path::PathBuf);
    impl Dir {
        fn new(name: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("olass-secure-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }
    impl Drop for Dir { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

    #[test] fn a_new_identity_has_a_p256_key_and_an_id() {
        let i = Identity::generate().unwrap();
        assert_eq!((i.id.len(), i.id.as_bytes()[14]), (36, b'4'));
        let spki = i.spki().unwrap();
        assert_eq!(spki.len(), 91, "an uncompressed P-256 point");
        assert_ne!(spki, Identity::generate().unwrap().spki().unwrap());
        assert!(!format!("{i:?}").contains(&STANDARD.encode(&i.key)));
    }

    #[test] fn the_file_keeps_identity_and_peers_and_is_private() {
        let dir = Dir::new("keep");
        let path = dir.0.join("identity.json");
        let mut i = Identity::load_or_create(&path).unwrap();
        i.add(peer("PC", &Identity::generate().unwrap()));
        i.add(peer("PC", &Identity::generate().unwrap()));
        assert_eq!(i.peers.len(), 1, "the same id is replaced");
        i.save(&path).unwrap();
        assert!(Identity::load_or_create(&path).unwrap() == i);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(i.forget("PC") && !i.forget("PC"));
    }

    #[test] fn a_damaged_file_is_an_error_and_is_not_replaced() {
        let dir = Dir::new("damaged");
        let path = dir.0.join("identity.json");
        let good = serde_json::to_string(&Identity::generate().unwrap()).unwrap();
        for bad in ["", "{}", &good[..good.len() / 2], &good.replace("\"key\":\"", "\"key\":\"AAAA")] {
            std::fs::write(&path, bad).unwrap();
            assert!(Identity::load_or_create(&path).is_err(), "{bad:.40}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bad);
        }
    }
}
