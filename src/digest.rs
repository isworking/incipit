use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A SHA-256 content digest.
///
/// Internally stored as lowercase hex. The type exists so that object keys
/// cannot be arbitrary strings: a `Digest` can only be constructed from raw
/// content (`Digest::of`) or from a validated 64-character hex string.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Digest(String);

impl Digest {
    /// Hash raw content with SHA-256.
    pub fn of(content: &[u8]) -> Self {
        Digest(sha256::digest(content).to_lowercase())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for Digest {
    type Err = crate::error::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let s = s.to_lowercase();

        if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(crate::error::Error::InvalidDigest(s));
        }

        Ok(Digest(s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_content() {
        let d = Digest::of(b"hello");
        assert_eq!(d.as_str(), "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824");
    }

    #[test]
    fn parses_valid_hex() {
        let d = Digest::from_str("2CF24DBA5FB0A30E26E83B2AC5B9E29E1B161E5C1FA7425E73043362938B9824")
            .unwrap();
        assert_eq!(d, Digest::of(b"hello"));
    }

    #[test]
    fn rejects_garbage() {
        assert!(Digest::from_str("hello").is_err());
        assert!(Digest::from_str("").is_err());
        assert!(Digest::from_str(&"a".repeat(63)).is_err());
    }
}
