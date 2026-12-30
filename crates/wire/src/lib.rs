//! The connection between a Kapelle and what drives it from elsewhere, another Kapelle's window or
//! the Android app: keys and pairing links, the Noise handshake and the sealed stream after it,
//! and kwire, the compact codec of its messages, whose second kind outlives its connection
//! (`steady`). It knows a message only as JSON: what they say is
//! `kapelle_core::access`'s, and the app's.

pub mod client;
pub mod deflate;
pub mod kwire;
pub mod link;
pub mod noise;
pub mod steady;

use std::fmt;
use std::io;
use std::path::Path;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The version of the protocol this build speaks.
pub const PROTOCOL: u32 = 1;

/// What a connection's messages are read as.
pub trait FromMessage: Sized {
    /// `Err`: the connection can't go on.
    fn from_message(message: Value) -> Result<Self, String>;

    /// The message `{"event": event}`, which the codec keeps and only lends.
    fn from_event(event: &Value) -> Result<Self, String> {
        Self::from_message(kwire::Said::Event(event).into_message())
    }

    fn from_said(said: kwire::Said) -> Result<Self, String> {
        match said {
            kwire::Said::Event(event) => Self::from_event(event),
            kwire::Said::Message(message) => Self::from_message(message),
        }
    }
}

impl FromMessage for Value {
    fn from_message(message: Value) -> Result<Value, String> {
        Ok(message)
    }
}

/// Whether the Kapelle of the version `kapelle` (`0.11.2+20261226.gabc`) can what came with `since`:
/// one of this very version can what this one does.
pub fn is_since(kapelle: &str, since: (u32, u32, u32)) -> bool {
    kapelle == env!("CARGO_PKG_VERSION") || version(kapelle).is_some_and(|version| version >= since)
}

/// The numbers of a version, without what follows them.
pub fn version(kapelle: &str) -> Option<(u32, u32, u32)> {
    let mut parts = kapelle.split(['.', '+', '-']).map(|part| part.parse::<u32>().ok());
    let mut part = || parts.next().flatten();
    part().zip(part()).zip(part()).map(|((major, minor), patch)| (major, minor, patch))
}

/// An installation's public key: who it is to its peers and to the relay.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key(pub [u8; 32]);

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex(&self.0))
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Key({})", &hex(&self.0)[..16])
    }
}

impl FromStr for Key {
    type Err = String;
    fn from_str(text: &str) -> Result<Key, String> {
        let bytes = unhex(text.trim()).filter(|bytes| bytes.len() == 32).ok_or_else(|| format!("`{text}` isn't a key (64 hex digits)"))?;
        let mut key = [0; 32];
        key.copy_from_slice(&bytes);
        Ok(Key(key))
    }
}

impl Serialize for Key {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Key, D::Error> {
        String::deserialize(deserializer)?.parse().map_err(serde::de::Error::custom)
    }
}

impl Key {
    /// The first 8 digits, for showing which key is which.
    pub fn short(&self) -> String {
        hex(&self.0[..4])
    }
}

/// This installation's key pair.
#[derive(Clone)]
pub struct Identity {
    private: [u8; 32],
    public: Key,
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Identity({:?})", self.public)
    }
}

impl Identity {
    pub fn generate() -> Identity {
        let pair = snow::Builder::new(noise::params()).generate_keypair().expect("the platform has randomness");
        let mut private = [0; 32];
        private.copy_from_slice(&pair.private);
        let mut public = [0; 32];
        public.copy_from_slice(&pair.public);
        Identity { private, public: Key(public) }
    }

    /// The pair whose private half is `private`.
    pub fn from_private(private: [u8; 32]) -> Identity {
        use snow::resolvers::{CryptoResolver, DefaultResolver};
        let mut dh = DefaultResolver.resolve_dh(&snow::params::DHChoice::Curve25519).expect("snow has the curve it is built with");
        dh.set(&private);
        let mut public = [0; 32];
        public.copy_from_slice(dh.pubkey());
        Identity { private, public: Key(public) }
    }

    /// The key pair kept at `path` (the private key then the public, 64 bytes), made and kept
    /// there (mode 0600, in a private folder) if there is none.
    pub fn load_or_make(path: &Path) -> io::Result<Identity> {
        match std::fs::read(path) {
            Ok(bytes) if bytes.len() == 64 => {
                let mut private = [0; 32];
                private.copy_from_slice(&bytes[..32]);
                let mut public = [0; 32];
                public.copy_from_slice(&bytes[32..]);
                Ok(Identity { private, public: Key(public) })
            }
            Ok(_) => Err(io::Error::new(io::ErrorKind::InvalidData, format!("{} isn't a key Kapelle made", path.display()))),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                use std::io::Write;
                use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
                if let Some(dir) = path.parent() {
                    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
                    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
                }
                let made = Identity::generate();
                let mut file = std::fs::File::options().write(true).create_new(true).mode(0o600).open(path)?;
                file.write_all(&made.private)?;
                file.write_all(&made.public.0)?;
                file.sync_all()?;
                Ok(made)
            }
            Err(err) => Err(err),
        }
    }

    pub fn key(&self) -> Key {
        self.public
    }

    /// The private half, to keep; never to show.
    pub fn private(&self) -> &[u8; 32] {
        &self.private
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok()).collect()
}

/// `count` random bytes, from the kernel's generator.
pub fn random_bytes(count: usize) -> Vec<u8> {
    let mut out = vec![0u8; count];
    let mut filled = 0;
    while filled < count {
        // SAFETY: getrandom writes at most the length it is given into the buffer it is given.
        let n = unsafe { libc::getrandom(out[filled..].as_mut_ptr().cast(), count - filled, 0) };
        if n < 0 {
            let err = io::Error::last_os_error();
            assert!(err.kind() == io::ErrorKind::Interrupted, "the platform has randomness: {err}");
            continue;
        }
        filled += n as usize;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_bytes_are_as_many_as_asked_and_differ() {
        let (one, two) = (random_bytes(100), random_bytes(100));
        assert_eq!((one.len(), random_bytes(0).len()), (100, 0));
        assert_ne!(one, two);
    }

    #[test]
    fn newer_kapelles_are_told_apart() {
        let since = version("0.8.10").unwrap();
        for newer in ["0.8.10", "0.8.11+20261216.gabc", "0.9.0", "0.8.10-demo", "1.0.0", env!("CARGO_PKG_VERSION")] {
            assert!(is_since(newer, since), "{newer}");
        }
        for older in ["0.8.9", "0.7.12", "", "0.9", "later"] {
            assert!(!is_since(older, since), "{older}");
        }
        // What isn't out yet is in this very version.
        assert!(is_since(env!("CARGO_PKG_VERSION"), (99, 0, 0)));
    }

    #[test]
    fn a_key_goes_to_hex_and_back() {
        let key = Identity::generate().key();
        assert_eq!(key.to_string().len(), 64);
        assert_eq!(key.to_string().parse::<Key>().unwrap(), key);
        assert!("abc".parse::<Key>().is_err());
        assert_eq!(serde_json::to_string(&key).unwrap(), format!("\"{key}\""));
    }

    #[test]
    fn a_key_pair_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remote-access/key");
        let made = Identity::load_or_make(&path).unwrap();
        let again = Identity::load_or_make(&path).unwrap();
        assert_eq!(made.key(), again.key());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn a_kept_private_key_is_the_same_pair() {
        // As the Android app keeps it: the private half alone.
        let made = Identity::generate();
        assert_eq!(Identity::from_private(*made.private()).key(), made.key());
        // The key of a known one, as snow's own transcript has it.
        let private = unhex("01080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3da").unwrap().try_into().unwrap();
        assert_eq!(Identity::from_private(private).key().to_string(), "c8feca81be196cdf2cadeabf13c4903d7632dce4955aa68b6e5d9adef54e2616");
    }
}
