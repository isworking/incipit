//! Reversible font obfuscation (EPUB OCF §4 and Adobe's RC4-free XOR).
//!
//! Both algorithms are a repeating-key XOR of a short prefix of the file:
//!
//! * **IDPF**: key = SHA-1(unique-identifier value without `urn:uuid:`),
//!   applied to the first 1040 bytes.
//! * **Adobe**: key = SHA-1(16 raw UUID bytes), applied to the first 1024
//!   bytes.
//!
//! The same function decrypts and re-encrypts, which keeps round-trip tests
//! honest.

use crate::error::Error;

const IDPF_PREFIX: usize = 1040;
const ADOBE_PREFIX: usize = 1024;

/// Strips the `urn:uuid:` prefix and whitespace the OCF spec tells
/// implementations to ignore.
pub fn normalize_unique_identifier(identifier: &str) -> String {
    identifier
        .trim()
        .trim_start_matches("urn:uuid:")
        .trim_start_matches("URN:UUID:")
        .to_string()
}

pub fn idpf_key(unique_identifier: &str) -> [u8; 20] {
    let normalized = normalize_unique_identifier(unique_identifier);

    let digest = sha1(normalized.as_bytes());

    digest
}

/// Adobe's key is the SHA-1 of the 16 raw UUID bytes, so a non-UUID
/// identifier cannot produce a key.
pub fn adobe_key(unique_identifier: &str) -> Option<[u8; 20]> {
    let normalized = normalize_unique_identifier(unique_identifier);

    let hex: String = normalized.chars().filter(|c| *c != '-').collect();

    if hex.len() != 32 {
        return None;
    }

    let bytes = (0..32)
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect::<Option<Vec<u8>>>()?;

    if bytes.len() != 16 {
        return None;
    }

    Some(sha1(&bytes))
}

fn apply_key(data: &mut [u8], key: &[u8; 20], prefix: usize) {
    let limit = data.len().min(prefix);

    for (i, byte) in data.iter_mut().take(limit).enumerate() {
        *byte ^= key[i % key.len()];
    }
}

/// Deobfuscates an IDPF-protected font in place.
pub fn idpf_deobfuscate(data: &mut [u8], unique_identifier: &str) {
    apply_key(data, &idpf_key(unique_identifier), IDPF_PREFIX);
}

/// Deobfuscates an Adobe-protected font in place.
pub fn adobe_deobfuscate(data: &mut [u8], unique_identifier: &str) -> Result<(), Error> {
    let key = adobe_key(unique_identifier).ok_or_else(|| {
        Error::Config("Adobe font obfuscation needs a UUID unique identifier".into())
    })?;

    apply_key(data, &key, ADOBE_PREFIX);

    Ok(())
}

/// Re-obfuscates a font (the XOR is symmetric).
pub fn idpf_obfuscate(data: &mut [u8], unique_identifier: &str) {
    idpf_deobfuscate(data, unique_identifier);
}

// ---------------------------------------------------------------------------
// SHA-1 — needed only for legacy font keys, so it lives here rather than as a
// dependency.
// ---------------------------------------------------------------------------

pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];

    let mut message = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);

    message.push(0x80);

    while message.len() % 64 != 56 {
        message.push(0);
    }

    message.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in message.chunks_exact(64) {
        let mut w = [0u32; 80];

        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }

        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);

        for (i, word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };

            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*word);

            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];

    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha1_matches_known_vectors() {
        assert_eq!(
            crate::extensions::signing::bytes_to_hex(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            crate::extensions::signing::bytes_to_hex(&sha1(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            crate::extensions::signing::bytes_to_hex(&sha1(
                b"The quick brown fox jumps over the lazy dog"
            )),
            "2fd4e1c67a2d28fced849ee1bb76e7391b93eb12"
        );
    }

    #[test]
    fn idpf_round_trips() {
        let mut data: Vec<u8> = (0..3000u32).map(|i| (i % 251) as u8).collect();
        let original = data.clone();

        idpf_obfuscate(&mut data, "urn:uuid:0e04a1a3-6f3e-4a8c-8e58-1c3e0b7d5e0a");
        assert_ne!(data, original);

        idpf_deobfuscate(&mut data, "urn:uuid:0e04a1a3-6f3e-4a8c-8e58-1c3e0b7d5e0a");
        assert_eq!(data, original);
    }

    #[test]
    fn only_the_prefix_changes() {
        let mut data = vec![0u8; 2000];
        idpf_obfuscate(&mut data, "id-1");

        assert!(data[..1040].iter().any(|b| *b != 0));
        assert!(data[1040..].iter().all(|b| *b == 0));
    }

    #[test]
    fn adobe_needs_uuid() {
        let mut data = vec![0u8; 64];

        assert!(adobe_deobfuscate(&mut data, "not-a-uuid").is_err());
        assert!(
            adobe_deobfuscate(&mut data, "urn:uuid:0e04a1a3-6f3e-4a8c-8e58-1c3e0b7d5e0a").is_ok()
        );
    }

    #[test]
    fn identifier_normalization() {
        assert_eq!(normalize_unique_identifier(" urn:uuid:abc "), "abc");
    }
}
