//! Git-forge storage extensions for Incipit: GitHub, GitLab and
//! Codeberg/Forgejo/Gitea.
//!
//! The three share one HTTP client shape (read a file, write a file as a
//! commit, list a directory), so they live in one crate, but each registers
//! its own scheme and ships its own manifest.
//!
//! ```ignore
//! incipit_storage_git::register();
//! ```

pub mod forgejo;
pub mod github;
pub mod gitlab;

use std::sync::Arc;

use incipit::{
    error::Error,
    extensions::manifest::{Capability, ConfigField, ExtensionManifest, FieldKind, Permission},
    storage::{Storage, register_backend},
};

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

fn get(config: &serde_json::Value, key: &str) -> Option<String> {
    config
        .get(key)
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .filter(|v| !v.is_empty())
}

/// `owner/repo[/dir]` from the config, or the URI's own target.
fn target(config: &serde_json::Value, rest: &str) -> String {
    match (get(config, "owner"), get(config, "repo")) {
        (Some(owner), Some(repo)) => {
            let dir = get(config, "path").unwrap_or_default();

            if dir.is_empty() {
                format!("{owner}/{repo}")
            } else {
                format!("{owner}/{repo}/{dir}")
            }
        }
        _ => rest.to_string(),
    }
}

fn common_config() -> Vec<ConfigField> {
    vec![
        field("owner", "Owner", FieldKind::Text, true, false, None),
        field("repo", "Repository", FieldKind::Text, true, false, None),
        field("path", "Directory", FieldKind::Text, false, false, None),
        field("branch", "Branch", FieldKind::Text, false, false, Some("main")),
        field("token", "Access token", FieldKind::Secret, false, true, None),
        field("base_url", "API base URL", FieldKind::Text, false, false, None),
    ]
}

pub fn github_manifest() -> ExtensionManifest {
    ExtensionManifest {
        id: "storage-github".into(),
        name: "GitHub".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        api_version: incipit::extensions::API_VERSION,
        description: "A library stored in a GitHub repository, one commit per write.".into(),
        author: "Incipit".into(),
        capabilities: vec![
            Capability::Storage {
                scheme: "github".into(),
            },
            Capability::Storage {
                scheme: "gh".into(),
            },
        ],
        permissions: vec![Permission::Network {
            hosts: vec!["api.github.com".into()],
        }],
        config: common_config(),
    }
}

pub fn gitlab_manifest() -> ExtensionManifest {
    ExtensionManifest {
        id: "storage-gitlab".into(),
        name: "GitLab".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        api_version: incipit::extensions::API_VERSION,
        description: "A library stored in a GitLab project, one commit per write.".into(),
        author: "Incipit".into(),
        capabilities: vec![Capability::Storage {
            scheme: "gitlab".into(),
        }],
        permissions: vec![Permission::Network {
            hosts: vec!["gitlab.com".into()],
        }],
        config: common_config(),
    }
}

pub fn codeberg_manifest() -> ExtensionManifest {
    ExtensionManifest {
        id: "storage-codeberg".into(),
        name: "Codeberg / Forgejo".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        api_version: incipit::extensions::API_VERSION,
        description: "A library on Codeberg or any Forgejo/Gitea instance, one commit per write."
            .into(),
        author: "Incipit".into(),
        capabilities: vec![
            Capability::Storage {
                scheme: "codeberg".into(),
            },
            Capability::Storage {
                scheme: "forgejo".into(),
            },
            Capability::Storage {
                scheme: "gitea".into(),
            },
        ],
        permissions: vec![Permission::Network {
            hosts: vec!["codeberg.org".into()],
        }],
        config: common_config(),
    }
}

/// Every manifest this crate provides.
pub fn manifests() -> Vec<ExtensionManifest> {
    vec![github_manifest(), gitlab_manifest(), codeberg_manifest()]
}

fn open_github(rest: &str, config: &serde_json::Value) -> Result<Arc<dyn Storage>, Error> {
    Ok(Arc::new(github::GitHubStorage::from_uri(
        &target(config, rest),
        github::GitHubConfig {
            token: get(config, "token"),
            branch: get(config, "branch"),
            api_base: get(config, "api_base"),
        },
    )?))
}

fn open_gitlab(rest: &str, config: &serde_json::Value) -> Result<Arc<dyn Storage>, Error> {
    Ok(Arc::new(gitlab::GitLabStorage::from_uri(
        &target(config, rest),
        gitlab::GitLabConfig {
            token: get(config, "token"),
            branch: get(config, "branch"),
            base_url: get(config, "base_url"),
        },
    )?))
}

fn open_forgejo(rest: &str, config: &serde_json::Value) -> Result<Arc<dyn Storage>, Error> {
    Ok(Arc::new(forgejo::ForgejoStorage::from_uri(
        &target(config, rest),
        forgejo::ForgejoConfig {
            token: get(config, "token"),
            branch: get(config, "branch"),
            base_url: get(config, "base_url"),
        },
    )?))
}

/// Registers every scheme this crate provides.
pub fn register() {
    register_backend("github", github_manifest(), open_github);
    register_backend("gh", github_manifest(), open_github);
    register_backend("gitlab", gitlab_manifest(), open_gitlab);
    register_backend("codeberg", codeberg_manifest(), open_forgejo);
    register_backend("forgejo", codeberg_manifest(), open_forgejo);
    register_backend("gitea", codeberg_manifest(), open_forgejo);
}
