use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    error::Error,
    extensions::{
        manifest::{ExtensionManifest, is_safe_id},
        signature_of_dir,
        signing::{SignatureStatus, TrustStore},
    },
    storage::builtin_extensions,
};

/// Schemes this host can actually instantiate. Extensions may *declare* other
/// schemes; those become usable when a host build (or the WASM host) adds the
/// matching factory.
pub const SUPPORTED_STORAGE_SCHEMES: &[&str] =
    &["memory", "fs", "s3", "github", "gh", "gitlab", "codeberg", "forgejo", "gitea"];

#[derive(Clone, Debug)]
pub struct InstalledExtension {
    pub manifest: ExtensionManifest,
    pub path: PathBuf,
    pub builtin: bool,
    pub enabled: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    disabled: BTreeSet<String>,
}

/// A scanned view of the extensions available to this host: bundled built-ins
/// plus everything installed under the extensions directory.
///
/// The registry is cheap to build (one directory scan), so the FFI layer
/// re-scans per call rather than caching — no stale state after an install.
pub struct ExtensionRegistry {
    dir: PathBuf,
    state_file: PathBuf,
    entries: Vec<InstalledExtension>,
    pub trust: TrustStore,
    /// When set, only bundles signed by a trusted publisher install.
    pub require_signature: bool,
}

impl std::fmt::Debug for ExtensionRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExtensionRegistry")
            .field("dir", &self.dir)
            .field("entries", &self.entries.len())
            .field("publishers", &self.trust.publishers.len())
            .finish()
    }
}

impl ExtensionRegistry {
    pub fn load(dir: &Path, state_file: &Path) -> Result<Self, Error> {
        let mut registry = ExtensionRegistry {
            dir: dir.to_path_buf(),
            state_file: state_file.to_path_buf(),
            entries: Vec::new(),
            trust: TrustStore::default(),
            require_signature: false,
        };

        registry.reload()?;

        Ok(registry)
    }

    pub fn load_default() -> Result<Self, Error> {
        Self::load(&crate::paths::extensions_dir(), &crate::paths::extensions_state_file())
    }

    /// Uses a publisher trust store for signature checks.
    pub fn with_trust(mut self, trust: TrustStore) -> Self {
        self.trust = trust;
        self
    }

    /// Hex key ids of trusted publishers.
    pub fn trusted_publishers(&self) -> Vec<crate::extensions::Publisher> {
        self.trust.publishers.clone()
    }

    /// Uses the host's trusted publisher list (`~/.inci/trusted-publishers.json`).
    pub fn with_default_trust(mut self) -> Self {
        self.trust = TrustStore::load_default();
        self
    }

    /// Signature state of an installed extension, or of a directory before
    /// installation (used to gate installs).
    pub fn signature_status(&self, id: &str) -> SignatureStatus {
        match self.entries.iter().find(|e| e.manifest.id == id) {
            Some(entry) => signature_of_dir(&entry.path, &self.trust),
            None => SignatureStatus::Unsigned,
        }
    }

    /// Signature state for every extension this host can see.
    pub fn signature_report(&self) -> Vec<(String, SignatureStatus)> {
        self.entries
            .iter()
            .map(|entry| (entry.manifest.id.clone(), signature_of_dir(&entry.path, &self.trust)))
            .collect()
    }

    /// Re-scans disk. Invalid on-disk manifests are skipped, not fatal.
    pub fn reload(&mut self) -> Result<(), Error> {
        let state = self.read_state();

        let mut entries: Vec<InstalledExtension> = builtin_extensions()
            .into_iter()
            .map(|manifest| InstalledExtension {
                enabled: !state.disabled.contains(&manifest.id),
                path: PathBuf::new(),
                builtin: true,
                manifest,
            })
            .collect();

        if let Ok(read_dir) = std::fs::read_dir(&self.dir) {
            for entry in read_dir.flatten() {
                let path = entry.path();

                if !path.is_dir() {
                    continue;
                }

                let manifest_path = path.join("extension.json");

                let Ok(json) = std::fs::read(&manifest_path) else {
                    continue;
                };

                let Ok(manifest) = serde_json::from_slice::<ExtensionManifest>(&json) else {
                    continue;
                };

                if manifest.validate().is_err() {
                    continue;
                }

                // A built-in id can never be shadowed by an installed copy.
                if entries.iter().any(|e| e.manifest.id == manifest.id) {
                    continue;
                }

                entries.push(InstalledExtension {
                    enabled: !state.disabled.contains(&manifest.id),
                    path,
                    builtin: false,
                    manifest,
                });
            }
        }

        entries.sort_by(|a, b| a.manifest.name.cmp(&b.manifest.name));

        self.entries = entries;

        Ok(())
    }

    pub fn all(&self) -> &[InstalledExtension] {
        &self.entries
    }

    pub fn get(&self, id: &str) -> Option<&InstalledExtension> {
        self.entries.iter().find(|e| e.manifest.id == id)
    }

    pub fn storage_schemes(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|e| e.enabled)
            .flat_map(|e| e.manifest.storage_schemes())
            .filter(|s| SUPPORTED_STORAGE_SCHEMES.contains(&s.as_str()))
            .collect()
    }

    /// True when an enabled extension declares this scheme and the host has a
    /// factory for it.
    pub fn scheme_available(&self, scheme: &str) -> bool {
        SUPPORTED_STORAGE_SCHEMES.contains(&scheme)
            && self
                .entries
                .iter()
                .any(|e| e.enabled && e.manifest.storage_schemes().iter().any(|s| s == scheme))
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<(), Error> {
        if self.get(id).is_none() {
            return Err(Error::Extension(format!("unknown extension '{id}'")));
        }

        // The filesystem backend is the escape hatch; never let it vanish.
        if id == "fs" && !enabled {
            return Err(Error::Extension(
                "the filesystem extension cannot be disabled".into(),
            ));
        }

        let mut state = self.read_state();

        if enabled {
            state.disabled.remove(id);
        } else {
            state.disabled.insert(id.to_string());
        }

        self.write_state(&state)?;
        self.reload()
    }

    /// Removes an installed extension. Built-ins cannot be removed.
    pub fn uninstall(&mut self, id: &str) -> Result<(), Error> {
        let Some(entry) = self.get(id) else {
            return Err(Error::Extension(format!("unknown extension '{id}'")));
        };

        if entry.builtin {
            return Err(Error::Extension(format!(
                "'{id}' is built in and cannot be uninstalled"
            )));
        }

        if !is_safe_id(id) {
            return Err(Error::Extension(format!("invalid extension id '{id}'")));
        }

        std::fs::remove_dir_all(&entry.path)?;

        self.reload()
    }

    pub(crate) fn extensions_dir(&self) -> &Path {
        &self.dir
    }

    fn read_state(&self) -> State {
        std::fs::read(&self.state_file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn write_state(&self, state: &State) -> Result<(), Error> {
        if let Some(parent) = self.state_file.parent() {
            std::fs::create_dir_all(parent)?;
        }

        Ok(std::fs::write(
            &self.state_file,
            serde_json::to_vec_pretty(state)?,
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_are_present_and_enabled() {
        let dir = std::env::temp_dir().join(format!("incipit-ext-{}", uuid::Uuid::new_v4()));
        let registry = ExtensionRegistry::load(&dir, &dir.join("state.json")).unwrap();

        for id in ["memory", "fs"] {
            let ext = registry.get(id).unwrap_or_else(|| panic!("missing builtin {id}"));
            assert!(ext.builtin);
            assert!(ext.enabled);
        }

        assert!(registry.scheme_available("fs"));
        assert!(registry.scheme_available("memory"));
        assert!(!registry.scheme_available("s3"));
        assert!(!registry.scheme_available("webdav"));
    }

    #[test]
    fn disabling_removes_a_scheme() {
        let dir = std::env::temp_dir().join(format!("incipit-ext-{}", uuid::Uuid::new_v4()));

        let mut registry = ExtensionRegistry::load(&dir, &dir.join("state.json")).unwrap();

        assert!(registry.scheme_available("memory"));

        registry.set_enabled("memory", false).unwrap();

        assert!(!registry.scheme_available("memory"));

        // fs stays available: it is the escape hatch and cannot be disabled.
        assert!(registry.scheme_available("fs"));

        // State survives a reload.
        let again = ExtensionRegistry::load(&dir, &dir.join("state.json")).unwrap();
        assert!(!again.scheme_available("memory"));

        // And cannot be re-enabled if it does not exist.
        assert!(registry.set_enabled("nope", true).is_err());
    }

    #[test]
    fn fs_cannot_be_disabled() {
        let dir = std::env::temp_dir().join(format!("incipit-ext-{}", uuid::Uuid::new_v4()));
        let mut registry = ExtensionRegistry::load(&dir, &dir.join("state.json")).unwrap();

        assert!(registry.set_enabled("fs", false).is_err());
    }

    #[test]
    fn uninstall_refuses_builtins() {
        let dir = std::env::temp_dir().join(format!("incipit-ext-{}", uuid::Uuid::new_v4()));
        let mut registry = ExtensionRegistry::load(&dir, &dir.join("state.json")).unwrap();

        assert!(registry.uninstall("fs").is_err());
    }
}
