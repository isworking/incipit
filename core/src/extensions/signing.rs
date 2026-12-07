//! Publisher signing for extension bundles.
//!
//! Checksums in an index prove *integrity* only if the index itself is
//! trustworthy. Signatures prove *authorship*: a bundle carries a detached
//! Ed25519 signature over a **canonical digest** of its contents (sorted file
//! names, each with its own SHA-256, excluding the signature file). Repacking
//! a bundle, reordering zip entries or touching timestamps cannot change that
//! digest, so a signature survives repackaging unchanged.
//!
//! Trust is explicit: signatures are checked against the host's publisher
//! store. An unknown key is reported as untrusted rather than silently
//! accepted, and `require-signed` can make unsigned installs an error.

use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};

use crate::error::Error;

pub const SIG_FILE: &str = "extension.sig";

/// Signature schemes the host understands.
///
/// - `ed25519` — fast, small keys and signatures; the default.
/// - `ecdsa-p256` — NIST curve; for publishers already using ECDSA.
/// - `ml-dsa-65` — post-quantum (FIPS 204). Larger keys/signatures, but
///   signatures harvested today stay unforgeable against a future quantum
///   adversary.
///
/// Publishers pick a scheme in their key; the bundle names it, and the host
/// verifies with the matching primitive.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SignatureScheme {
    Ed25519,
    EcdsaP256,
    MlDsa65,
    /// Default: ECDSA P-384 **and** ML-DSA-65 over the same message. Both
    /// signatures must verify, so the bundle is safe against today's
    /// attackers (P-384) and against a future quantum adversary that
    /// harvested the signature (ML-DSA-65).
    #[serde(rename = "ecdsa-p384+ml-dsa-65")]
    EcdsaP384MlDsa65,
}

impl SignatureScheme {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "ed25519" => Some(Self::Ed25519),
            "ecdsa-p256" | "p256" | "ecdsa" => Some(Self::EcdsaP256),
            "ml-dsa-65" | "mldsa65" | "dilithium3" => Some(Self::MlDsa65),
            "ecdsa-p384+ml-dsa-65" | "hybrid" | "p384+ml-dsa-65" => {
                Some(Self::EcdsaP384MlDsa65)
            }
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ed25519 => "ed25519",
            Self::EcdsaP256 => "ecdsa-p256",
            Self::MlDsa65 => "ml-dsa-65",
            Self::EcdsaP384MlDsa65 => "ecdsa-p384+ml-dsa-65",
        }
    }

    pub fn is_post_quantum(self) -> bool {
        matches!(self, Self::MlDsa65 | Self::EcdsaP384MlDsa65)
    }

    /// Seed length in bytes: P-384 needs 48, everything else 32, the hybrid
    /// concatenates both.
    pub fn seed_len(self) -> usize {
        match self {
            Self::EcdsaP384MlDsa65 => 48 + 32,
            _ => 32,
        }
    }

    pub fn default() -> Self {
        Self::EcdsaP384MlDsa65
    }
}

impl std::fmt::Display for SignatureScheme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A publisher public key trusted by this host.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Publisher {
    pub name: String,
    /// Signature scheme of `key` (defaults to ed25519 for older stores).
    #[serde(default = "default_scheme")]
    pub scheme: SignatureScheme,
    /// Hex-encoded public key (32 bytes Ed25519, 33 bytes compressed
    /// P-256, 1952 bytes ML-DSA-65).
    pub key: String,
}

fn default_scheme() -> SignatureScheme {
    SignatureScheme::default()
}

impl Publisher {
    pub fn key_id(&self) -> String {
        scheme_key_id(self.scheme, &self.key)
    }
}

/// The detached signature file shipped inside a signed bundle.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BundleSignature {
    pub scheme: String,
    pub key_id: String,
    /// Canonical bundle digest (hex SHA-256).
    pub digest: String,
    /// Base64 Ed25519 signature over the digest bytes.
    pub signature: String,
}

/// Signature state of an installed extension.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum SignatureStatus {
    Unsigned,
    Signed { publisher: String, key_id: String },
    Invalid { reason: String },
}

impl SignatureStatus {
    pub fn describe(&self) -> String {
        match self {
            SignatureStatus::Unsigned => "unsigned".into(),
            SignatureStatus::Signed { publisher, .. } => format!("signed by {publisher}"),
            SignatureStatus::Invalid { reason } => format!("invalid signature: {reason}"),
        }
    }

    pub fn is_valid(&self) -> bool {
        matches!(self, SignatureStatus::Signed { .. })
    }
}

/// A signing keypair held by a publisher. Seeds are 32 bytes for every
/// scheme; the public key encoding follows the scheme.
pub struct SigningKeyPair {
    pub scheme: SignatureScheme,
    seed: Vec<u8>,
}

/// Fixed component lengths of the hybrid scheme.
const P384_SIG_LEN: usize = 96;
const MLDSA_SIG_LEN: usize = 3309;
const MLDSA_PK_LEN: usize = 1952;

impl SigningKeyPair {
    pub fn generate(scheme: SignatureScheme) -> Result<Self, Error> {
        let mut seed = vec![0u8; scheme.seed_len()];

        getrandom::fill(&mut seed).map_err(|e| Error::Config(format!("rng: {e}")))?;

        Ok(SigningKeyPair { scheme, seed })
    }

    pub fn from_seed_hex(scheme: SignatureScheme, hex: &str) -> Result<Self, Error> {
        let seed = hex_to_bytes(hex)?;

        if seed.len() != scheme.seed_len() {
            return Err(Error::Config(format!(
                "{} seed must be {} bytes, got {}",
                scheme,
                scheme.seed_len(),
                seed.len()
            )));
        }

        Ok(SigningKeyPair { scheme, seed })
    }

    pub fn seed_hex(&self) -> String {
        bytes_to_hex(&self.seed)
    }

    pub fn public_key_hex(&self) -> Result<String, Error> {
        public_key_of(self.scheme, &self.seed)
    }

    pub fn key_id(&self) -> Result<String, Error> {
        Ok(scheme_key_id(self.scheme, &self.public_key_hex()?))
    }

    pub fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Error> {
        sign_with(self.scheme, &self.seed, message)
    }
}

fn seed32(seed: &[u8], offset: usize) -> Result<[u8; 32], Error> {
    let slice = seed
        .get(offset..offset + 32)
        .ok_or_else(|| Error::Config("signing seed too short".into()))?;

    let mut out = [0u8; 32];
    out.copy_from_slice(slice);

    Ok(out)
}

fn seed48(seed: &[u8]) -> Result<[u8; 48], Error> {
    let slice = seed
        .get(..48)
        .ok_or_else(|| Error::Config("signing seed too short".into()))?;

    let mut out = [0u8; 48];
    out.copy_from_slice(slice);

    Ok(out)
}

fn p384_public_key(seed48: &[u8; 48]) -> Result<Vec<u8>, Error> {
    use p384::ecdsa::SigningKey;

    let key = SigningKey::from_bytes(seed48.into())
        .map_err(|e| Error::Config(format!("p384 key: {e}")))?;

    Ok(key.verifying_key().to_sec1_point(true).as_bytes().to_vec())
}

fn public_key_of(scheme: SignatureScheme, seed: &[u8]) -> Result<String, Error> {
    match scheme {
        SignatureScheme::Ed25519 => {
            use ed25519_dalek::SigningKey;

            let key = SigningKey::from_bytes(&seed32(seed, 0)?);
            Ok(bytes_to_hex(key.verifying_key().as_bytes()))
        }

        SignatureScheme::EcdsaP256 => {
            use p256::ecdsa::SigningKey;

            let key = SigningKey::from_bytes((&seed32(seed, 0)?).into())
                .map_err(|e| Error::Config(format!("p256 key: {e}")))?;

            let point = key.verifying_key().to_sec1_point(true);

            Ok(bytes_to_hex(point.as_bytes()))
        }

        SignatureScheme::MlDsa65 => {
            use ml_dsa::Keypair;

            let key = signing_key_mldsa(&seed32(seed, 0)?)?;

            Ok(bytes_to_hex(key.verifying_key().encode().as_slice()))
        }

        SignatureScheme::EcdsaP384MlDsa65 => {
            // Public key = 49-byte compressed P-384 point ‖ 1952-byte ML-DSA pk.
            let mut pk = p384_public_key(&seed48(seed)?)?;

            use ml_dsa::Keypair;

            let mldsa = signing_key_mldsa(&seed32(seed, 48)?)?;
            pk.extend_from_slice(mldsa.verifying_key().encode().as_slice());

            Ok(bytes_to_hex(&pk))
        }
    }
}

fn signing_key_mldsa(
    seed: &[u8; 32],
) -> Result<ml_dsa::SigningKey<ml_dsa::MlDsa65>, Error> {
    use ml_dsa::{KeyInit, MlDsa65, SigningKey};

    // Trait used below (ml_dsa re-exports it from the signature crates).

    let key = ml_dsa::common::Key::<SigningKey<MlDsa65>>::clone_from_slice(seed);

    Ok(<SigningKey<MlDsa65> as ml_dsa::KeyInit>::new(&key))
}

fn sign_with(scheme: SignatureScheme, seed: &[u8], message: &[u8]) -> Result<Vec<u8>, Error> {
    match scheme {
        SignatureScheme::Ed25519 => {
            use ed25519_dalek::{Signer, SigningKey};

            let key = SigningKey::from_bytes(&seed32(seed, 0)?);

            Ok(key.sign(message).to_bytes().to_vec())
        }

        SignatureScheme::EcdsaP256 => {
            use p256::ecdsa::{SigningKey, signature::Signer};

            let key = SigningKey::from_bytes((&seed32(seed, 0)?).into())
                .map_err(|e| Error::Config(format!("p256 key: {e}")))?;

            let signature: p256::ecdsa::Signature = key.sign(message);

            Ok(signature.to_bytes().to_vec())
        }

        SignatureScheme::MlDsa65 => {
            use ml_dsa::{SignatureEncoding, Signer};

            let key = signing_key_mldsa(&seed32(seed, 0)?)?;

            Ok(key.sign(message).to_bytes().to_vec())
        }

        SignatureScheme::EcdsaP384MlDsa65 => {
            use ml_dsa::{SignatureEncoding, Signer};
            use p384::ecdsa::{SigningKey, signature::Signer as _};

            let classical = SigningKey::from_bytes((&seed48(seed)?).into())
                .map_err(|e| Error::Config(format!("p384 key: {e}")))?;

            let pq = signing_key_mldsa(&seed32(seed, 48)?)?;

            let classical_sig: p384::ecdsa::Signature = classical.sign(message);
            let pq_sig = pq.sign(message);

            // Fixed layout: P-384 signature (96) ‖ ML-DSA signature (3309).
            let mut out = classical_sig.to_bytes().to_vec();
            out.extend_from_slice(&pq_sig.to_bytes());

            Ok(out)
        }
    }
}

fn verify_signature(
    scheme: SignatureScheme,
    public_key: &[u8],
    message: &[u8],
    signature: &[u8],
) -> bool {
    match scheme {
        SignatureScheme::Ed25519 => {
            use ed25519_dalek::{Signature, VerifyingKey};

            let Ok(key_bytes) = <[u8; 32]>::try_from(public_key) else {
                return false;
            };

            let Ok(key) = VerifyingKey::from_bytes(&key_bytes) else {
                return false;
            };

            let Ok(sig_bytes) = <[u8; 64]>::try_from(signature) else {
                return false;
            };

            key.verify_strict(message, &Signature::from_bytes(&sig_bytes))
                .is_ok()
        }

        SignatureScheme::EcdsaP256 => {
            use p256::ecdsa::{
                Signature, VerifyingKey,
                signature::Verifier,
            };

            let Ok(key) = VerifyingKey::from_sec1_bytes(public_key) else {
                return false;
            };

            let Ok(sig) = Signature::from_slice(signature) else {
                return false;
            };

            key.verify(message, &sig).is_ok()
        }

        SignatureScheme::MlDsa65 => verify_mldsa(public_key, message, signature),

        SignatureScheme::EcdsaP384MlDsa65 => {
            // Both halves must verify. P-384 gives classical assurance,
            // ML-DSA-65 assurance against a future quantum adversary.
            const P384_PK_LEN: usize = 49;

            if public_key.len() != P384_PK_LEN + MLDSA_PK_LEN {
                return false;
            }

            if signature.len() != P384_SIG_LEN + MLDSA_SIG_LEN {
                return false;
            }

            let classical_ok = verify_p384(
                &public_key[..P384_PK_LEN],
                message,
                &signature[..P384_SIG_LEN],
            );

            let pq_ok = verify_mldsa(
                &public_key[P384_PK_LEN..],
                message,
                &signature[P384_SIG_LEN..],
            );

            classical_ok && pq_ok
        }
    }
}

fn verify_p384(public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
    use p384::ecdsa::{Signature, VerifyingKey, signature::Verifier};

    let Ok(key) = VerifyingKey::from_sec1_bytes(public_key) else {
        return false;
    };

    let Ok(sig) = Signature::from_slice(signature) else {
        return false;
    };

    key.verify(message, &sig).is_ok()
}

fn verify_mldsa(public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
    use ml_dsa::{MlDsa65, SignatureEncoding, Verifier, VerifyingKey};

    if public_key.len() != MLDSA_PK_LEN {
        return false;
    }

    let key = ml_dsa::common::Key::<VerifyingKey<MlDsa65>>::clone_from_slice(public_key);
    let verifying = <VerifyingKey<MlDsa65> as ml_dsa::KeyInit>::new(&key);

    let Ok(sig) = ml_dsa::Signature::<MlDsa65>::try_from(signature) else {
        return false;
    };

    verifying.verify(message, &sig).is_ok()
}

/// `key_id` binds the key to its scheme, so an Ed25519 key can never be
/// confused with a P-256 or ML-DSA key that happens to share bytes.
pub fn scheme_key_id(scheme: SignatureScheme, public_key_hex: &str) -> String {
    let material = format!("{}:{}", scheme.as_str(), public_key_hex.to_lowercase());

    sha256::digest(material.as_bytes())[..16].to_string()
}

/// Deterministic digest of a bundle's contents: `path\0sha256\n` lines in
/// sorted order, excluding the signature file itself.
pub fn canonical_digest(files: &[(String, Vec<u8>)]) -> String {
    let mut entries: Vec<(String, String)> = files
        .iter()
        .filter(|(name, _)| name != SIG_FILE)
        .map(|(name, data)| (name.clone(), sha256::digest(data)))
        .collect();

    entries.sort();

    let mut canonical = String::new();

    for (name, digest) in entries {
        canonical.push_str(&name);
        canonical.push('\0');
        canonical.push_str(&digest);
        canonical.push('\n');
    }

    sha256::digest(canonical.as_bytes())
}

/// Signs a bundle's files and returns the `extension.sig` contents.
pub fn sign_bundle(files: &[(String, Vec<u8>)], keypair: &SigningKeyPair) -> BundleSignature {
    let digest = canonical_digest(files);
    let signature = keypair.sign(digest.as_bytes()).unwrap_or_default();

    BundleSignature {
        scheme: keypair.scheme.as_str().to_string(),
        key_id: keypair.key_id().unwrap_or_default(),
        digest,
        signature: STANDARD.encode(signature),
    }
}

/// Verifies a bundle signature against the trusted publishers.
pub fn verify_bundle(
    files: &[(String, Vec<u8>)],
    signature: &BundleSignature,
    publishers: &[Publisher],
) -> SignatureStatus {
    let Some(scheme) = SignatureScheme::parse(&signature.scheme) else {
        return SignatureStatus::Invalid {
            reason: format!("unsupported signature scheme '{}'", signature.scheme),
        };
    };

    let actual_digest = canonical_digest(files);

    if actual_digest != signature.digest {
        return SignatureStatus::Invalid {
            reason: "bundle contents do not match the signed digest".into(),
        };
    }

    let Some(publisher) = publishers.iter().find(|p| p.key_id() == signature.key_id) else {
        return SignatureStatus::Invalid {
            reason: format!("untrusted publisher key {}", signature.key_id),
        };
    };

    if publisher.scheme != scheme {
        return SignatureStatus::Invalid {
            reason: format!(
                "publisher key is {}, signature is {}",
                publisher.scheme, scheme
            ),
        };
    }

    let Ok(key_bytes) = hex_to_bytes(&publisher.key) else {
        return SignatureStatus::Invalid {
            reason: "malformed publisher key".into(),
        };
    };

    let Ok(raw) = STANDARD.decode(signature.signature.trim()) else {
        return SignatureStatus::Invalid {
            reason: "malformed signature".into(),
        };
    };

    if verify_signature(scheme, &key_bytes, actual_digest.as_bytes(), &raw) {
        SignatureStatus::Signed {
            publisher: publisher.name.clone(),
            key_id: publisher.key_id(),
        }
    } else {
        SignatureStatus::Invalid {
            reason: "signature does not match publisher key".into(),
        }
    }
}

// ---------------------------------------------------------------------------
// Trust store
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TrustStore {
    #[serde(default)]
    pub publishers: Vec<Publisher>,
}

impl TrustStore {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn load_default() -> Self {
        Self::load(&crate::paths::trusted_publishers_file())
    }

    pub fn save(&self, path: &Path) -> Result<(), Error> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        Ok(std::fs::write(path, serde_json::to_vec_pretty(self)?)?)
    }

    pub fn save_default(&self) -> Result<(), Error> {
        self.save(&crate::paths::trusted_publishers_file())
    }

    /// Adds or replaces a publisher by key id.
    pub fn add(
        &mut self,
        name: String,
        scheme: SignatureScheme,
        key_hex: String,
    ) -> Result<(), Error> {
        if hex_to_bytes(&key_hex).is_err() {
            return Err(Error::Config("publisher key must be hex".into()));
        }

        let publisher = Publisher {
            name,
            scheme,
            key: key_hex.to_lowercase(),
        };

        let id = publisher.key_id();

        self.publishers.retain(|p| p.key_id() != id);
        self.publishers.push(publisher);

        Ok(())
    }

    pub fn remove(&mut self, key_id: &str) -> bool {
        let before = self.publishers.len();

        self.publishers.retain(|p| p.key_id() != key_id);

        self.publishers.len() != before
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

pub fn hex_to_bytes(hex: &str) -> Result<Vec<u8>, Error> {
    let hex = hex.trim();

    if hex.len() % 2 != 0 {
        return Err(Error::Config("odd-length hex".into()));
    }

    (0..hex.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&hex[i..i + 2], 16)
                .map_err(|_| Error::Config(format!("invalid hex at {i}")))
        })
        .collect()
}

pub fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);

    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }

    out
}

/// Reads every file in a directory as (relative path, bytes) — the input to
/// digesting and signing.
pub fn read_dir_files(dir: &Path) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let mut files = Vec::new();
    collect(dir, dir, &mut files)?;

    files.sort_by(|a, b| a.0.cmp(&b.0));

    Ok(files)
}

fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) -> Result<(), Error> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();

        if path.is_dir() {
            collect(root, &path, out)?;
        } else {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| Error::Config(e.to_string()))?
                .to_string_lossy()
                .replace('\\', "/");

            out.push((rel, std::fs::read(&path)?));
        }
    }

    Ok(())
}

/// Key storage path for a publisher developing locally.
pub fn default_key_file() -> PathBuf {
    crate::paths::config_dir().join("signing-key.hex")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Vec<(String, Vec<u8>)> {
        vec![
            ("extension.json".into(), br#"{"id":"demo"}"#.to_vec()),
            ("lib/data.txt".into(), b"hello".to_vec()),
        ]
    }

    fn trust(keypair: &SigningKeyPair, name: &str) -> TrustStore {
        let mut store = TrustStore::default();

        store
            .add(
                name.to_string(),
                keypair.scheme,
                keypair.public_key_hex().unwrap(),
            )
            .unwrap();

        store
    }

    #[test]
    fn default_scheme_is_hybrid_pq() {
        assert_eq!(SignatureScheme::default(), SignatureScheme::EcdsaP384MlDsa65);
        assert!(SignatureScheme::default().is_post_quantum());
        assert_eq!(SignatureScheme::default().as_str(), "ecdsa-p384+ml-dsa-65");
        assert_eq!(SignatureScheme::default().seed_len(), 80);
    }

    #[test]
    fn hybrid_signs_and_verifies() {
        let keypair = SigningKeyPair::generate(SignatureScheme::default()).unwrap();
        let store = trust(&keypair, "Hybrid Publisher");

        let sig = sign_bundle(&files(), &keypair);

        assert_eq!(sig.scheme, "ecdsa-p384+ml-dsa-65");

        assert_eq!(
            verify_bundle(&files(), &sig, &store.publishers),
            SignatureStatus::Signed {
                publisher: "Hybrid Publisher".into(),
                key_id: keypair.key_id().unwrap(),
            }
        );
    }

    #[test]
    fn hybrid_requires_both_halfs() {
        let keypair = SigningKeyPair::generate(SignatureScheme::EcdsaP384MlDsa65).unwrap();
        let store = trust(&keypair, "Hybrid");

        let files = files();
        let digest = canonical_digest(&files);

        let mut good = keypair.sign(digest.as_bytes()).unwrap();
        assert!(verify_signature(
            SignatureScheme::EcdsaP384MlDsa65,
            &hex_to_bytes(&keypair.public_key_hex().unwrap()).unwrap(),
            digest.as_bytes(),
            &good
        ));

        // Corrupt the classical half.
        let mut klassical_broken = good.clone();
        klassical_broken[10] ^= 0xFF;
        assert!(!verify_signature(
            SignatureScheme::EcdsaP384MlDsa65,
            &hex_to_bytes(&keypair.public_key_hex().unwrap()).unwrap(),
            digest.as_bytes(),
            &klassical_broken
        ));

        // Corrupt the post-quantum half.
        good[P384_SIG_LEN + 10] ^= 0xFF;
        assert!(!verify_signature(
            SignatureScheme::EcdsaP384MlDsa65,
            &hex_to_bytes(&keypair.public_key_hex().unwrap()).unwrap(),
            digest.as_bytes(),
            &good
        ));

        // A bundle signature truncated in half must fail verification.
        let mut sig = sign_bundle(&files, &keypair);
        let raw = STANDARD.decode(sig.signature.trim()).unwrap();
        sig.signature = STANDARD.encode(&raw[..P384_SIG_LEN]);

        assert!(matches!(
            verify_bundle(&files, &sig, &store.publishers),
            SignatureStatus::Invalid { .. }
        ));
    }

    #[test]
    fn other_schemes_still_work() {
        for scheme in [
            SignatureScheme::Ed25519,
            SignatureScheme::EcdsaP256,
            SignatureScheme::MlDsa65,
        ] {
            let keypair = SigningKeyPair::generate(scheme).unwrap();
            let store = trust(&keypair, "Pub");

            let sig = sign_bundle(&files(), &keypair);

            assert_eq!(sig.scheme, scheme.as_str());
            assert!(
                verify_bundle(&files(), &sig, &store.publishers).is_valid(),
                "{scheme} failed to verify"
            );
        }
    }

    #[test]
    fn scheme_mismatch_is_rejected() {
        let ed = SigningKeyPair::generate(SignatureScheme::Ed25519).unwrap();
        let pq = SigningKeyPair::generate(SignatureScheme::MlDsa65).unwrap();

        // A publisher registered with the Ed25519 key cannot verify a
        // signature that claims ML-DSA.
        let store = trust(&ed, "Ed");
        let sig = sign_bundle(&files(), &pq);

        match verify_bundle(&files(), &sig, &store.publishers) {
            SignatureStatus::Invalid { reason } => assert!(reason.contains("untrusted")),
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    #[test]
    fn detects_tampering() {
        let keypair = SigningKeyPair::generate(SignatureScheme::default()).unwrap();
        let store = trust(&keypair, "Pub");

        let sig = sign_bundle(&files(), &keypair);

        let mut tampered = files();
        tampered[1].1 = b"evil".to_vec();

        match verify_bundle(&tampered, &sig, &store.publishers) {
            SignatureStatus::Invalid { reason } => assert!(reason.contains("do not match")),
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    #[test]
    fn rejects_untrusted_publishers() {
        let keypair = SigningKeyPair::generate(SignatureScheme::default()).unwrap();
        let sig = sign_bundle(&files(), &keypair);

        match verify_bundle(&files(), &sig, &[]) {
            SignatureStatus::Invalid { reason } => assert!(reason.contains("untrusted")),
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    #[test]
    fn digest_ignores_signature_file() {
        let keypair = SigningKeyPair::generate(SignatureScheme::default()).unwrap();
        let sig = sign_bundle(&files(), &keypair);

        let mut with_sig = files();
        with_sig.push((SIG_FILE.into(), serde_json::to_vec(&sig).unwrap()));

        assert_eq!(canonical_digest(&files()), canonical_digest(&with_sig));
    }

    #[test]
    fn digest_is_order_independent() {
        let mut reordered = files();
        reordered.reverse();

        assert_eq!(canonical_digest(&files()), canonical_digest(&reordered));
    }

    #[test]
    fn seeds_roundtrip() {
        for scheme in [
            SignatureScheme::Ed25519,
            SignatureScheme::EcdsaP256,
            SignatureScheme::MlDsa65,
            SignatureScheme::EcdsaP384MlDsa65,
        ] {
            let keypair = SigningKeyPair::generate(scheme).unwrap();
            let restored = SigningKeyPair::from_seed_hex(scheme, &keypair.seed_hex()).unwrap();

            assert_eq!(
                restored.public_key_hex().unwrap(),
                keypair.public_key_hex().unwrap(),
                "{scheme} seed roundtrip"
            );
        }
    }

    #[test]
    fn trust_store_roundtrips_on_disk() {
        let keypair = SigningKeyPair::generate(SignatureScheme::default()).unwrap();
        let store = trust(&keypair, "Disk Pub");

        let path = std::env::temp_dir()
            .join(format!("incipit-trust-{}", uuid::Uuid::new_v4()))
            .join("trusted.json");

        store.save(&path).unwrap();

        let loaded = TrustStore::load(&path);
        assert_eq!(loaded.publishers, store.publishers);
        assert_eq!(loaded.publishers[0].scheme, SignatureScheme::EcdsaP384MlDsa65);

        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
