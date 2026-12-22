//! The login name of a client: a fixed text, or one bound to the server's
//! certificate (decision T16).
//!
//! A bound name is made of the client's own key and the fingerprint of the
//! certificate the server proved to hold in the handshake: HMAC-SHA-256
//! under the key over [`LABEL`] and the fingerprint, its first 16 bytes in
//! the text form of an MD5. The same key gives a server the same name each
//! time and another server another name.

use std::fmt;

use neuron_core::net::pin::CertificateFingerprint;
use neuron_core::util::md5::Md5Words;

use super::verify::sha256;

/// What a bound name's hash starts with.
const LABEL: &[u8] = b"outpost-frontier login name 1\0";

/// SHA-256's block, in bytes.
const BLOCK: usize = 64;

/// The account name a [`super::ConnectConfig`] joins with.
#[derive(Clone, PartialEq, Eq)]
pub enum LoginName {
    /// This text, for every server.
    Fixed(String),
    /// A name made of this key and the server's certificate.
    Bound(Vec<u8>),
}

impl LoginName {
    /// The name for the server that holds the certificate `server`.
    #[must_use]
    pub fn for_server(&self, server: CertificateFingerprint) -> String {
        match self {
            Self::Fixed(name) => name.clone(),
            Self::Bound(key) => {
                let digest = hmac_sha256(key, &[LABEL, server.as_bytes()]);
                let mut name = [0; 16];
                name.copy_from_slice(&digest[..16]);
                Md5Words::from_digest(name).to_text()
            }
        }
    }
}

impl From<&str> for LoginName {
    fn from(name: &str) -> Self {
        Self::Fixed(name.to_owned())
    }
}

impl From<String> for LoginName {
    fn from(name: String) -> Self {
        Self::Fixed(name)
    }
}

/// Neither the name nor the key is printed.
impl fmt::Debug for LoginName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Fixed(_) => "Fixed(..)",
            Self::Bound(_) => "Bound(..)",
        })
    }
}

/// HMAC (RFC 2104) over [`sha256`], of the message's `parts` in order.
fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut block = [0; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&sha256(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner: Vec<u8> = block.iter().map(|b| b ^ 0x36).collect();
    for part in parts {
        inner.extend_from_slice(part);
    }
    let mut outer: Vec<u8> = block.iter().map(|b| b ^ 0x5c).collect();
    outer.extend_from_slice(&sha256(&inner));
    sha256(&outer)
}

/// 16 bytes of the operating system's random numbers; `None` when it gives
/// none.
#[must_use]
pub fn random_key() -> Option<[u8; 16]> {
    let mut key = [0; 16];
    rustls::crypto::ring::default_provider()
        .secure_random
        .fill(&mut key)
        .ok()?;
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// RFC 4231, test cases 1, 2, 3, 4, 6 and 7 (5 is a cut digest).
    #[test]
    fn the_hmac_is_rfc_4231s() {
        let long_key = [0xaa; 131];
        let counted: Vec<u8> = (1..=25).collect();
        let cases: [(&[u8], &[u8], &str); 6] = [
            (
                &[0x0b; 20],
                b"Hi There",
                "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
            ),
            (
                b"Jefe",
                b"what do ya want for nothing?",
                "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
            ),
            (
                &[0xaa; 20],
                &[0xdd; 50],
                "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe",
            ),
            (
                &counted,
                &[0xcd; 50],
                "82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b",
            ),
            (
                &long_key,
                b"Test Using Larger Than Block-Size Key - Hash Key First",
                "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54",
            ),
            (
                &long_key,
                b"This is a test using a larger than block-size key and a larger than \
                  block-size data. The key needs to be hashed before being used by the \
                  HMAC algorithm.",
                "9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2",
            ),
        ];
        for (key, message, expected) in cases {
            assert_eq!(hex(&hmac_sha256(key, &[message])), expected);
            let (a, b) = message.split_at(3);
            assert_eq!(hex(&hmac_sha256(key, &[a, b])), expected, "in parts");
        }
    }

    #[test]
    fn a_bound_name_goes_with_the_key_and_the_certificate() {
        let server = |b| CertificateFingerprint::from_bytes([b; 32]);
        let mine = LoginName::Bound(b"mine".to_vec());
        let name = mine.for_server(server(1));
        assert_eq!(name.len(), 35);
        assert_eq!(name, mine.clone().for_server(server(1)));
        assert_ne!(name, mine.for_server(server(2)));
        assert_ne!(
            name,
            LoginName::Bound(b"other".to_vec()).for_server(server(1))
        );
        // The form is kept for good: the accounts of the servers are named
        // so. (HMAC-SHA-256 computed apart from this code.)
        assert_eq!(name, "3905c147-1bf0ccad-ef720993-ad9636ca");

        let fixed = LoginName::from("pilot");
        assert_eq!(fixed.for_server(server(1)), "pilot");
        assert_eq!(format!("{fixed:?} {mine:?}"), "Fixed(..) Bound(..)");
    }

    #[test]
    fn random_keys_differ() {
        assert_ne!(random_key().unwrap(), random_key().unwrap());
    }
}
