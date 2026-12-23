// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Giuseppe Patanè <https://www.pataneconsulting.com/>
//! SRP-6a with the 3072-bit group of RFC 5054 and SHA-256: both sides prove that they know the
//! code without sending it, and a recorded exchange does not let anyone search for it offline.
//! The formulas are those of PROTOCOL.md §11.3. The arithmetic with secrets is constant time.

use crypto_bigint::modular::{FixedMontyForm, FixedMontyParams};
use crypto_bigint::{Odd, U256, U512, U3072};
use ring::digest::{Context, SHA256};
use ring::rand::{SecureRandom as _, SystemRandom};

/// Length of the group's prime, to which numbers are padded before hashing.
pub const N_BYTES: usize = 384;
pub const SALT_BYTES: usize = 16;
const IDENTITY: &[u8] = b"opendisplay-pair";
const G: U3072 = U3072::from_u8(5);
const N: U3072 = U3072::from_be_hex(concat!(
    "ffffffffffffffffc90fdaa22168c234c4c6628b80dc1cd129024e088a67cc74020bbea63b139b22514a08798e3404dd",
    "ef9519b3cd3a431b302b0a6df25f14374fe1356d6d51c245e485b576625e7ec6f44c42e9a637ed6b0bff5cb6f406b7ed",
    "ee386bfb5a899fa5ae9f24117c4b1fe649286651ece45b3dc2007cb8a163bf0598da48361c55d39a69163fa8fd24cf5f",
    "83655d23dca3ad961c62f356208552bb9ed529077096966d670c354e4abc9804f1746c08ca18217c32905e462e36ce3b",
    "e39e772c180e86039b2783a2ec07a28fb5c55df06f4c52c9de2bcbf6955817183995497cea956ae515d2261898fa0510",
    "15728e5a8aaac42dad33170d04507a33a85521abdf1cba64ecfb850458dbef0a8aea71575d060c7db3970f85a6e1e4c7",
    "abf5ae8cdb0933d71e8c94e04a25619dcee3d2261ad2ee6bf12ffa06d98a0864d87602733ec86a64521f2b18177b200c",
    "bbe117577a615d6c770988c0bad946e208e24fa074e5ab3143db5bfce0fd108e4b82d120a93ad2caffffffffffffffff",
));
/// Bits of `a + u * x`: two 256-bit numbers multiplied, plus one.
const CLIENT_EXPONENT_BITS: u32 = 513;

pub type Hash = [u8; 32];
type Element = FixedMontyForm<{ U3072::LIMBS }>;

/// The other side's number is not usable: too long, or zero modulo N, which would make the
/// shared secret predictable.
#[derive(Debug, PartialEq, Eq)]
pub struct BadNumber;

/// What both sides end up with.
pub struct Shared {
    /// The session key, K.
    pub key: Hash,
    /// The sender's proof, M1.
    pub client_proof: Hash,
    /// The receiver's proof, M2.
    pub server_proof: Hash,
}

pub fn hash(parts: &[&[u8]]) -> Hash {
    let mut context = Context::new(&SHA256);
    parts.iter().for_each(|part| context.update(part));
    context.finish().as_ref().try_into().expect("SHA-256 is 32 bytes")
}

/// Random bytes from the system; without them nothing here may go on.
pub fn random<const SIZE: usize>() -> [u8; SIZE] {
    let mut bytes = [0; SIZE];
    SystemRandom::new().fill(&mut bytes).expect("the system's random numbers");
    bytes
}

fn element(n: &U3072) -> Element {
    FixedMontyForm::new(n, &FixedMontyParams::new_vartime(Odd::new(N).expect("N is odd")))
}

fn pad(n: &U3072) -> [u8; N_BYTES] {
    n.to_be_bytes().into()
}

/// The number of the other side, reduced modulo N; it is hashed as it came, padded.
fn received(bytes: &[u8]) -> Result<(Element, [u8; N_BYTES]), BadNumber> {
    if bytes.len() > N_BYTES {
        return Err(BadNumber);
    }
    let mut padded = [0; N_BYTES];
    padded[N_BYTES - bytes.len()..].copy_from_slice(bytes);
    let number = element(&U3072::from_be_slice(&padded));
    if number.retrieve() == U3072::ZERO { Err(BadNumber) } else { Ok((number, padded)) }
}

/// x: the code, salted and hashed.
fn private_key(code: &str, salt: &[u8]) -> U256 {
    let inner = hash(&[IDENTITY, b":", code.as_bytes()]);
    U256::from_be_slice(&hash(&[salt, &inner]))
}

/// k * v.
fn multiplied(verifier: &Element) -> Element {
    let k = U256::from_be_slice(&hash(&[&pad(&N), &pad(&G)]));
    element(&k.resize()).mul(verifier)
}

/// u: ties the secret to both public numbers.
fn scrambler(a: &[u8], b: &[u8]) -> U256 {
    U256::from_be_slice(&hash(&[a, b]))
}

fn shared(secret: &Element, salt: &[u8], a: &[u8], b: &[u8]) -> Shared {
    let key = hash(&[&pad(&secret.retrieve())]);
    let (n, g) = (hash(&[&pad(&N)]), hash(&[&pad(&G)]));
    let group: Hash = std::array::from_fn(|i| n[i] ^ g[i]);
    let client_proof = hash(&[&group, &hash(&[IDENTITY]), salt, a, b, &key]);
    Shared { key, client_proof, server_proof: hash(&[a, &client_proof, &key]) }
}

/// The receiver's half: one per attempt, with a new code, salt and key.
pub struct Server {
    salt: [u8; SALT_BYTES],
    secret: U256,
    verifier: Element,
    public: [u8; N_BYTES],
}

impl Server {
    pub fn new(code: &str) -> Server {
        Server::with(code, random(), U256::from_be_slice(&random::<32>()))
    }

    fn with(code: &str, salt: [u8; SALT_BYTES], secret: U256) -> Server {
        let g = element(&G);
        let verifier = g.pow(&private_key(code, &salt));
        let public = pad(&multiplied(&verifier).add(&g.pow(&secret)).retrieve());
        Server { salt, secret, verifier, public }
    }

    pub fn salt(&self) -> &[u8] {
        &self.salt
    }

    /// B.
    pub fn public(&self) -> &[u8] {
        &self.public
    }

    /// `a` is the sender's public number.
    pub fn shared(&self, a: &[u8]) -> Result<Shared, BadNumber> {
        let (number, a) = received(a)?;
        let u = scrambler(&a, &self.public);
        let secret = number.mul(&self.verifier.pow(&u)).pow(&self.secret);
        Ok(shared(&secret, &self.salt, &a, &self.public))
    }
}

/// The sender's half.
pub struct Client {
    secret: U256,
    public: [u8; N_BYTES],
}

impl Client {
    pub fn new() -> Client {
        Client::with(U256::from_be_slice(&random::<32>()))
    }

    fn with(secret: U256) -> Client {
        Client { secret, public: pad(&element(&G).pow(&secret).retrieve()) }
    }

    /// A.
    pub fn public(&self) -> &[u8] {
        &self.public
    }

    /// `b` is the receiver's public number.
    pub fn shared(&self, code: &str, salt: &[u8], b: &[u8]) -> Result<Shared, BadNumber> {
        let (number, b) = received(b)?;
        let x = private_key(code, salt);
        let u = scrambler(&self.public, &b);
        let base = number.sub(&multiplied(&element(&G).pow(&x)));
        let product: U512 = u.concatenating_mul(&x);
        let exponent = self.secret.resize::<{ U3072::LIMBS }>().wrapping_add(&product.resize());
        let secret = base.pow_bounded_exp(&exponent, CLIENT_EXPONENT_BITS);
        Ok(shared(&secret, salt, &self.public, &b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] fn the_right_code_gives_both_sides_the_same_secret() {
        let (server, client) = (Server::new("042137"), Client::new());
        let s = server.shared(client.public()).unwrap();
        let c = client.shared("042137", server.salt(), server.public()).unwrap();
        assert_eq!((s.key, s.client_proof, s.server_proof), (c.key, c.client_proof, c.server_proof));
    }

    #[test] fn a_wrong_code_gives_another_secret() {
        let (server, client) = (Server::new("111111"), Client::new());
        let s = server.shared(client.public()).unwrap();
        let c = client.shared("111112", server.salt(), server.public()).unwrap();
        assert!(s.key != c.key && s.client_proof != c.client_proof && s.server_proof != c.server_proof);
    }

    #[test] fn numbers_that_are_zero_or_too_long_are_refused() {
        let (server, client) = (Server::new("123456"), Client::new());
        for bad in [&[][..], &[0; N_BYTES], &pad(&N), &[1; N_BYTES + 1]] {
            assert!(server.shared(bad).is_err());
            assert!(client.shared("123456", server.salt(), bad).is_err());
        }
    }
}
