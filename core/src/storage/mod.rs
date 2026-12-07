pub mod forgejo;
pub mod fs;
pub mod github;
pub mod gitlab;
pub mod memory;
pub mod s3;
pub mod sigv4;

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
        ExtensionManifest {
            id: "s3".into(),
            name: "S3 / S3-compatible".into(),
            version: "0.1.0".into(),
            api_version: crate::extensions::API_VERSION,
            description: "Amazon S3, MinIO, Cloudflare R2 and friends.".into(),
            author: "Incipit".into(),
            capabilities: vec![Capability::Storage {
                scheme: "s3".into(),
            }],
            permissions: vec![Permission::Network {
                hosts: vec!["*".into()],
            }],
            config: vec![
                field("bucket", "Bucket", FieldKind::Text, true, false, None),
                field("prefix", "Prefix", FieldKind::Text, false, false, None),
                field("region", "Region", FieldKind::Text, false, false, Some("us-east-1")),
                field("access_key", "Access key", FieldKind::Secret, true, true, None),
                field("secret_key", "Secret key", FieldKind::Secret, true, true, None),
                field("endpoint", "Custom endpoint", FieldKind::Text, false, false, None),
                field("path_style", "Path-style addressing", FieldKind::Bool, false, false, Some("false")),
            ],
        },
        ExtensionManifest {
            id: "github".into(),
            name: "GitHub Repository".into(),
            version: "0.1.0".into(),
            api_version: crate::extensions::API_VERSION,
            description: "A library that lives in a GitHub repository, one commit per write.".into(),
            author: "Incipit".into(),
            capabilities: vec![Capability::Storage {
                scheme: "github".into(),
            }],
            permissions: vec![Permission::Network {
                hosts: vec!["api.github.com".into()],
            }],
            config: vec![
                field("owner", "Owner", FieldKind::Text, true, false, None),
                field("repo", "Repository", FieldKind::Text, true, false, None),
                field("path", "Directory", FieldKind::Text, false, false, None),
                field("branch", "Branch", FieldKind::Text, false, false, Some("main")),
                field("token", "Token", FieldKind::Secret, true, true, Some("env:GITHUB_TOKEN")),
            ],
        },
        ExtensionManifest {
            id: "gitlab".into(),
            name: "GitLab Project".into(),
            version: "0.1.0".into(),
            api_version: crate::extensions::API_VERSION,
            description: "A library in a GitLab project (gitlab.com or self-hosted).".into(),
            author: "Incipit".into(),
            capabilities: vec![Capability::Storage {
                scheme: "gitlab".into(),
            }],
            permissions: vec![Permission::Network {
                hosts: vec!["gitlab.com".into(), "*".into()],
            }],
            config: vec![
                field("owner", "Namespace", FieldKind::Text, true, false, None),
                field("repo", "Project", FieldKind::Text, true, false, None),
                field("path", "Directory", FieldKind::Text, false, false, None),
                field("branch", "Branch", FieldKind::Text, false, false, Some("main")),
                field("base_url", "Instance URL", FieldKind::Text, false, false, Some("https://gitlab.com")),
                field("token", "Token", FieldKind::Secret, true, true, Some("env:GITLAB_TOKEN")),
            ],
        },
        ExtensionManifest {
            id: "codeberg".into(),
            name: "Codeberg / Forgejo".into(),
            version: "0.1.0".into(),
            api_version: crate::extensions::API_VERSION,
            description: "A library on Codeberg — or any self-hosted Forgejo/Gitea forge.".into(),
            author: "Incipit".into(),
            capabilities: vec![Capability::Storage {
                scheme: "codeberg".into(),
            }],
            permissions: vec![Permission::Network {
                hosts: vec!["codeberg.org".into(), "*".into()],
            }],
            config: vec![
                field("owner", "Owner", FieldKind::Text, true, false, None),
                field("repo", "Repository", FieldKind::Text, true, false, None),
                field("path", "Directory", FieldKind::Text, false, false, None),
                field("branch", "Branch", FieldKind::Text, false, false, Some("main")),
                field("base_url", "Instance URL", FieldKind::Text, false, false, Some("https://codeberg.org")),
                field("token", "Token", FieldKind::Secret, true, true, Some("env:CODEBERG_TOKEN")),
            ],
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

        "s3" => {
            let bucket = config_str(&config, "bucket").unwrap_or_default();
            let prefix = config_str(&config, "prefix").unwrap_or_default();

            let target = match (bucket.is_empty(), rest.is_empty()) {
                (true, _) => rest.to_string(),
                (false, true) => bucket,
                (false, false) => format!("{bucket}/{prefix}"),
            };

            let s3_config = s3::S3Config {
                region: config_str(&config, "region"),
                access_key: config_str(&config, "access_key"),
                secret_key: config_str(&config, "secret_key"),
                endpoint: config_str(&config, "endpoint"),
                path_style: config_str(&config, "path_style").map(|v| v == "true"),
            };

            Ok(Arc::new(s3::S3Storage::from_uri(&target, s3_config)?))
        }

        "github" | "gh" => {
            let owner = config_str(&config, "owner");
            let repo = config_str(&config, "repo");
            let dir = config_str(&config, "path").unwrap_or_default();

            let target = match (owner, repo) {
                (Some(o), Some(r)) => {
                    if dir.is_empty() {
                        format!("{o}/{r}")
                    } else {
                        format!("{o}/{r}/{dir}")
                    }
                }
                _ => rest.to_string(),
            };

            Ok(Arc::new(github::GitHubStorage::from_uri(
                &target,
                github::GitHubConfig {
                    token: config_str(&config, "token"),
                    branch: config_str(&config, "branch"),
                    api_base: config_str(&config, "api_base"),
                },
            )?))
        }

        "gitlab" => {
            let owner = config_str(&config, "owner");
            let repo = config_str(&config, "repo");
            let dir = config_str(&config, "path").unwrap_or_default();

            let target = match (owner, repo) {
                (Some(o), Some(r)) => {
                    if dir.is_empty() {
                        format!("{o}/{r}")
                    } else {
                        format!("{o}/{r}/{dir}")
                    }
                }
                _ => rest.to_string(),
            };

            Ok(Arc::new(gitlab::GitLabStorage::from_uri(
                &target,
                gitlab::GitLabConfig {
                    token: config_str(&config, "token"),
                    branch: config_str(&config, "branch"),
                    base_url: config_str(&config, "base_url"),
                },
            )?))
        }

        "codeberg" | "forgejo" | "gitea" => {
            let owner = config_str(&config, "owner");
            let repo = config_str(&config, "repo");
            let dir = config_str(&config, "path").unwrap_or_default();

            let target = match (owner, repo) {
                (Some(o), Some(r)) => {
                    if dir.is_empty() {
                        format!("{o}/{r}")
                    } else {
                        format!("{o}/{r}/{dir}")
                    }
                }
                _ => rest.to_string(),
            };

            Ok(Arc::new(forgejo::ForgejoStorage::from_uri(
                &target,
                forgejo::ForgejoConfig {
                    token: config_str(&config, "token"),
                    branch: config_str(&config, "branch"),
                    base_url: config_str(&config, "base_url"),
                },
            )?))
        }

        other => Err(Error::UnknownBackend(other.to_string())),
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
    fn builtins_declare_storage_capabilities() {
        let schemes: Vec<String> = builtin_extensions()
            .iter()
            .flat_map(|m| m.storage_schemes())
            .collect();

        assert!(schemes.contains(&"fs".to_string()));
        assert!(schemes.contains(&"s3".to_string()));
        assert!(schemes.contains(&"github".to_string()));
        assert!(schemes.contains(&"gitlab".to_string()));
        assert!(schemes.contains(&"codeberg".to_string()));
        assert!(schemes.contains(&"memory".to_string()));
    }
}
