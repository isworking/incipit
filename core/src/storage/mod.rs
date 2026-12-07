pub mod fs;
pub mod memory;
pub mod registry;

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use crate::error;

use crate::{
    error::Error,
    extensions::{
        ExtensionRegistry,
        manifest::{Capability, ConfigField, ExtensionManifest, FieldKind, Permission},
    },
};

pub use registry::{register_backend, registered_schemes};

pub trait Storage: Send + Sync {
    fn read(&self, path: PathBuf) -> Result<Vec<u8>, error::Error>;
    fn write(&self, path: PathBuf, data: &[u8]) -> Result<(), error::Error>;
    fn delete(&self, path: PathBuf) -> Result<(), error::Error>;

    /// The root directory of this storage, if it has one. Used for the
    /// advisory library lock; `None` means the backend cannot be locked.
    fn root(&self) -> Option<&Path> {
        None
    }

    /// Entries inside `path`. Only needed by maintenance operations
    /// (gc, verify, rebuild); other operations never call this.
    ///
    /// Directories are returned with a trailing `/`, plain files without.
    fn list(&self, path: PathBuf) -> Result<Vec<String>, error::Error> {
        let _ = path;
        Err(error::Error::NotSupported)
    }
}

// ---------------------------------------------------------------------------
// Built-in extensions
// ---------------------------------------------------------------------------

fn field(name: &str, label: &str, kind: FieldKind, required: bool, secret: bool, default: Option<&str>) -> ConfigField {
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

/// The extensions this build ships with. They go through exactly the same
/// manifest, registry and permission machinery as anything installed later.
pub fn builtin_extensions() -> Vec<ExtensionManifest> {
    vec![
        ExtensionManifest {
            id: "memory".into(),
            name: "In-Memory".into(),
            version: "0.1.0".into(),
            api_version: crate::extensions::API_VERSION,
            description: "A throwaway library kept in RAM — for previews and tests.".into(),
            author: "Incipit".into(),
            capabilities: vec![Capability::Storage {
                scheme: "memory".into(),
            }],
            permissions: Vec::new(),
            config: Vec::new(),
        },
        ExtensionManifest {
            id: "fs".into(),
            name: "Local Folder".into(),
            version: "0.1.0".into(),
            api_version: crate::extensions::API_VERSION,
            description: "A library in a folder on this computer.".into(),
            author: "Incipit".into(),
            capabilities: vec![Capability::Storage {
                scheme: "fs".into(),
            }],
            permissions: vec![Permission::Filesystem {
                prefixes: vec!["*".into()],
            }],
            config: vec![field(
                "path",
                "Folder",
                FieldKind::Text,
                true,
                false,
                None,
            )],
        },
    ]
}

// ---------------------------------------------------------------------------
// Opening a storage by URI
// ---------------------------------------------------------------------------

fn config_str(config: &serde_json::Value, key: &str) -> Option<String> {
    match config.get(key) {
        Some(serde_json::Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        Some(serde_json::Value::Bool(b)) => Some(b.to_string()),
        _ => None,
    }
}

/// Opens the storage described by `uri` (`scheme://...`) and `config_json`.
///
/// The scheme must be provided by an *enabled* extension; extensions are
/// therefore the gate on what a host can mount at all.
pub fn open_storage(uri: &str, config_json: &str) -> Result<Arc<dyn Storage>, Error> {
    let (scheme, rest) = uri
        .split_once("://")
        .ok_or_else(|| Error::Config(format!("storage URI must look like scheme://…, got '{uri}'")))?;

    let scheme = scheme.to_lowercase();

    let registry = ExtensionRegistry::load_default()?;

    if !registry.scheme_available(&scheme) {
        return Err(Error::UnknownBackend(scheme));
    }

    let config: serde_json::Value = if config_json.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(config_json)
            .map_err(|e| Error::Config(format!("invalid storage config: {e}")))?
    };

    match scheme.as_str() {
        "memory" => Ok(Arc::new(memory::MemoryStorage::new())),

        "fs" => {
            let path = config_str(&config, "path")
                .or_else(|| Some(rest.to_string()).filter(|r| !r.is_empty()))
                .ok_or_else(|| Error::Config("fs storage needs a path".into()))?;

            Ok(Arc::new(fs::FsStorage::new(PathBuf::from(path))))
        }

        other => match registry::factory_for(other) {
            Some(factory) => factory(rest, &config),
            None => Err(Error::UnknownBackend(scheme)),
        },
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_uri_without_scheme() {
        assert!(matches!(
            open_storage("/tmp/nowhere", "{}"),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn unknown_scheme_is_flagged() {
        assert!(matches!(
            open_storage("webdav://x", "{}"),
            Err(Error::UnknownBackend(_))
        ));
    }

    #[test]
    fn unregistered_scheme_is_unknown() {
        assert!(matches!(
            open_storage("s3://bucket/prefix", "{}"),
            Err(Error::UnknownBackend(_))
        ));
    }

    #[test]
    fn builtins_declare_storage_capabilities() {
        let schemes: Vec<String> = builtin_extensions()
            .iter()
            .flat_map(|m| m.storage_schemes())
            .collect();

        assert!(schemes.contains(&"fs".to_string()));
        assert!(schemes.contains(&"memory".to_string()));

        // Remote backends are extensions; core declares none of them.
        assert!(!schemes.contains(&"s3".to_string()));
        assert!(!schemes.contains(&"github".to_string()));
    }
}
