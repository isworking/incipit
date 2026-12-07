//! S3-compatible storage extension for Incipit.
//!
//! Kept out of the core crate on purpose: it is the only backend that needs
//! HTTP, request signing and credentials, and a library on a local disk
//! should not carry any of that. The host decides whether to link it in and
//! registers it at startup:
//!
//! ```ignore
//! incipit_storage_s3::register();
//! ```
//!
//! The extension ships the same manifest, permissions and typed config that
//! a separately downloaded extension would declare, so clients render its
//! settings form without knowing it is compiled in.

pub mod s3;
pub mod sigv4;

use std::sync::Arc;

use incipit::{
    error::Error,
    extensions::manifest::{Capability, ConfigField, ExtensionManifest, FieldKind, Permission},
    storage::{Storage, register_backend},
};

pub const SCHEME: &str = "s3";

fn field(
    name: &str,
    label: &str,
    kind: FieldKind,
    required: bool,
    secret: bool,
    default: Option<&str>,
) -> ConfigField {
    ConfigField {
        name: name.to_string(),
        label: label.to_string(),
        description: String::new(),
        kind,
        required,
        secret,
        default: default.map(|d| d.to_string()),
    }
}

/// The manifest this extension installs with.
pub fn manifest() -> ExtensionManifest {
    ExtensionManifest {
        id: "storage-s3".into(),
        name: "S3 / S3-compatible".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        api_version: incipit::extensions::API_VERSION,
        description: "A library stored in an S3 bucket (AWS, MinIO, R2, Backblaze).".into(),
        author: "Incipit".into(),
        capabilities: vec![Capability::Storage {
            scheme: SCHEME.into(),
        }],
        permissions: vec![
            Permission::Network {
                hosts: vec![
                    "s3.amazonaws.com".into(),
                    "*.s3.amazonaws.com".into(),
                ],
            },
            Permission::Filesystem {
                prefixes: Vec::new(),
            },
        ],
        config: vec![
            field("bucket", "Bucket", FieldKind::Text, true, false, None),
            field("prefix", "Prefix", FieldKind::Text, false, false, None),
            field("region", "Region", FieldKind::Text, false, false, Some("us-east-1")),
            field("access_key", "Access key", FieldKind::Text, false, false, None),
            field("secret_key", "Secret key", FieldKind::Secret, false, true, None),
            field("endpoint", "Endpoint", FieldKind::Text, false, false, None),
            field(
                "path_style",
                "Path-style URLs",
                FieldKind::Bool,
                false,
                false,
                Some("false"),
            ),
        ],
    }
}

fn open(rest: &str, config: &serde_json::Value) -> Result<Arc<dyn Storage>, Error> {
    let get = |key: &str| {
        config
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .filter(|v| !v.is_empty())
    };

    let bucket = get("bucket").unwrap_or_default();
    let prefix = get("prefix").unwrap_or_default();

    let target = match (bucket.is_empty(), rest.is_empty()) {
        (true, _) => rest.to_string(),
        (false, true) => bucket,
        (false, false) => format!("{bucket}/{prefix}"),
    };

    Ok(Arc::new(s3::S3Storage::from_uri(
        &target,
        s3::S3Config {
            region: get("region"),
            access_key: get("access_key"),
            secret_key: get("secret_key"),
            endpoint: get("endpoint"),
            path_style: get("path_style").map(|v| v == "true"),
        },
    )?))
}

/// Registers the backend with the core registry.
pub fn register() {
    register_backend(SCHEME, manifest(), open);
}
