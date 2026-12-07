use serde::{Deserialize, Serialize};

use crate::error::Error;

/// Extension API version this host implements.
pub const API_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExtensionManifest {
    pub id: String,
    pub name: String,
    pub version: String,

    #[serde(default = "default_api_version")]
    pub api_version: u32,

    #[serde(default)]
    pub description: String,

    #[serde(default)]
    pub author: String,

    #[serde(default)]
    pub capabilities: Vec<Capability>,

    #[serde(default)]
    pub permissions: Vec<Permission>,

    #[serde(default)]
    pub config: Vec<ConfigField>,
}

fn default_api_version() -> u32 {
    API_VERSION
}

/// What an extension contributes. Typed on purpose: adding a capability kind
/// is a host change with a defined contract, not a string convention.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Capability {
    /// A storage backend reachable through `scheme://`.
    Storage { scheme: String },
}

impl Capability {
    pub fn describe(&self) -> String {
        match self {
            Capability::Storage { scheme } => format!("storage:{scheme}"),
        }
    }
}

/// What the host may do for this extension. Declared, displayed, and (from
/// the WASM milestone) enforced.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Permission {
    Network { hosts: Vec<String> },
    Filesystem { prefixes: Vec<String> },
}

impl Permission {
    pub fn describe(&self) -> String {
        match self {
            Permission::Network { hosts } => format!("network:{}", hosts.join(",")),
            Permission::Filesystem { prefixes } => {
                format!("filesystem:{}", prefixes.join(","))
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConfigField {
    pub name: String,
    pub label: String,

    #[serde(default)]
    pub description: String,

    #[serde(default)]
    pub kind: FieldKind,

    #[serde(default)]
    pub required: bool,

    /// Secret values may be supplied as `env:VAR` and are never echoed back.
    #[serde(default)]
    pub secret: bool,

    #[serde(default)]
    pub default: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    #[default]
    Text,
    Secret,
    Bool,
}

impl ExtensionManifest {
    /// Strict validation: ids and schemes are constrained so that they are
    /// safe as directory names, URI schemes and config keys.
    pub fn validate(&self) -> Result<(), Error> {
        if self.api_version != API_VERSION {
            return Err(Error::Extension(format!(
                "extension '{}' targets api_version {}, host supports {}",
                self.id, self.api_version, API_VERSION
            )));
        }

        if !is_safe_id(&self.id) {
            return Err(Error::Extension(format!(
                "invalid extension id '{}' (use lowercase letters, digits, '-', '_', '.')",
                self.id
            )));
        }

        if self.name.trim().is_empty() || self.version.trim().is_empty() {
            return Err(Error::Extension(format!(
                "extension '{}' must declare name and version",
                self.id
            )));
        }

        for capability in self.capabilities.iter() {
            match capability {
                Capability::Storage { scheme } => {
                    if !is_safe_id(scheme) {
                        return Err(Error::Extension(format!(
                            "invalid storage scheme '{scheme}'"
                        )));
                    }
                }
            }
        }

        let mut seen = std::collections::BTreeSet::new();

        for capability in self.capabilities.iter() {
            if !seen.insert(capability.describe()) {
                return Err(Error::Extension(format!(
                    "duplicate capability '{}'",
                    capability.describe()
                )));
            }
        }

        for field in self.config.iter() {
            if !is_safe_id(&field.name) {
                return Err(Error::Extension(format!(
                    "invalid config field name '{}'",
                    field.name
                )));
            }
        }

        Ok(())
    }

    pub fn storage_schemes(&self) -> Vec<String> {
        self.capabilities
            .iter()
            .filter_map(|c| match c {
                Capability::Storage { scheme } => Some(scheme.clone()),
            })
            .collect()
    }

    pub fn requires_network(&self) -> bool {
        self.permissions
            .iter()
            .any(|p| matches!(p, Permission::Network { .. }))
    }
}

/// Lowercase alphanumeric plus `-`, `_`, `.`; must start alphanumeric; no
/// path separators, no leading dot.
pub(crate) fn is_safe_id(s: &str) -> bool {
    if s.is_empty() || s.len() > 64 {
        return false;
    }

    let mut chars = s.chars();

    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }

    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(id: &str) -> ExtensionManifest {
        ExtensionManifest {
            id: id.to_string(),
            name: "Test".into(),
            version: "1.0.0".into(),
            api_version: API_VERSION,
            description: String::new(),
            author: String::new(),
            capabilities: vec![Capability::Storage {
                scheme: "test".into(),
            }],
            permissions: Vec::new(),
            config: Vec::new(),
        }
    }

    #[test]
    fn accepts_valid_manifest() {
        assert!(manifest("my-ext_1").validate().is_ok());
    }

    #[test]
    fn rejects_unsafe_ids() {
        for id in ["../evil", "/abs", ".hidden", "UPPER", "a b", ""] {
            assert!(manifest(id).validate().is_err(), "id {id:?} should fail");
        }
    }

    #[test]
    fn rejects_wrong_api_version() {
        let mut m = manifest("x");
        m.api_version = 99;
        assert!(m.validate().is_err());
    }

    #[test]
    fn rejects_duplicate_capabilities() {
        let mut m = manifest("x");
        m.capabilities.push(Capability::Storage {
            scheme: "test".into(),
        });
        assert!(m.validate().is_err());
    }
}
