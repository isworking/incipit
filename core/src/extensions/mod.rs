//! Extensions.
//!
//! An extension is a directory with an `extension.json` manifest plus any
//! assets. It declares:
//!
//! - `capabilities` — what it contributes (storage backends today; importers,
//!   metadata sources and formatters later). Capabilities are typed, so the
//!   host never parses free-form behaviour out of a manifest.
//! - `permissions` — what the host may do on its behalf (`network` hosts,
//!   `filesystem` path prefixes). Declared up front and shown in the client.
//! - `config` — typed configuration fields, so clients can render settings
//!   (and the Add Storage flow) without knowing the extension.
//!
//! Safety model (v1): everything that executes is compiled into the host and
//! is therefore trusted; extensions contribute *declarations* (presets,
//! metadata, config schemas) and are validated strictly — id/scheme syntax,
//! `api_version` compatibility, safe zip extraction with traversal and size
//! checks, atomic install, and enable/disable state kept outside the
//! extension directory. Executing third-party *code* is the next milestone and
//! will run inside a WASM sandbox behind these same capability traits; native
//! dynamic loading is intentionally not supported.

pub mod install;
pub mod manifest;
pub mod registry;
pub mod signing;

pub use install::{IndexEntry, UpdateInfo, fetch_index, scaffold, version_cmp};
pub use manifest::{
    API_VERSION, Capability, ConfigField, ExtensionManifest, FieldKind, Permission,
};
pub use registry::{ExtensionRegistry, InstalledExtension};
pub use signing::{
    BundleSignature, Publisher, SIG_FILE, SignatureScheme, SignatureStatus, SigningKeyPair,
    TrustStore, canonical_digest, read_dir_files, sign_bundle, verify_bundle,
};

/// Signature state of an unpacked extension directory. A missing
/// `extension.sig` is `Unsigned`; a present but unparsable one is `Invalid`.
pub fn signature_of_dir(dir: &std::path::Path, trust: &signing::TrustStore) -> signing::SignatureStatus {
    let sig_path = dir.join(signing::SIG_FILE);

    let Ok(raw) = std::fs::read(&sig_path) else {
        return signing::SignatureStatus::Unsigned;
    };

    let Ok(signature) = serde_json::from_slice::<signing::BundleSignature>(&raw) else {
        return signing::SignatureStatus::Invalid {
            reason: format!("{} is not a valid signature file", signing::SIG_FILE),
        };
    };

    let Ok(files) = signing::read_dir_files(dir) else {
        return signing::SignatureStatus::Invalid {
            reason: "extension directory is unreadable".into(),
        };
    };

    signing::verify_bundle(&files, &signature, &trust.publishers)
}
