//! Installing extensions: from a directory, from a zip bundle, or from an
//! index URL. Bundles are delivered as files and found through an index:
//!
//! - **Develop**: `scaffold()` writes a minimal, valid extension to start from.
//! - **Deliver**: any folder with an `extension.json` zips up to a bundle that
//!   `install_zip()` accepts — atomically, with traversal and size guards.
//! - **Discover**: `fetch_index()` reads a catalog; `install_from_url()`
//!   downloads, verifies a SHA-256 when the index provides one, and installs.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    error::Error,
    extensions::{
        manifest::{API_VERSION, Capability, ConfigField, ExtensionManifest, FieldKind},
        registry::ExtensionRegistry,
    },
};

const MAX_ENTRIES: usize = 4096;
const MAX_TOTAL_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DOWNLOAD_BYTES: u64 = 64 * 1024 * 1024;

/// One entry in a remote extension index.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndexEntry {
    pub id: String,
    pub name: String,
    pub version: String,

    #[serde(default)]
    pub description: String,

    #[serde(default)]
    pub author: String,

    pub download_url: String,

    /// Expected SHA-256 of the bundle; verified when present.
    #[serde(default)]
    pub sha256: Option<String>,

    #[serde(default)]
    pub homepage: Option<String>,
}

/// An available update for an installed extension.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub id: String,
    pub name: String,
    pub installed_version: String,
    pub available_version: String,
    pub download_url: String,
    pub sha256: Option<String>,
}

/// Dotted numeric version comparison (`1.2.10` > `1.2.9`), falling back to
/// plain string ordering for anything non-numeric.
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |v: &str| -> Option<Vec<u64>> {
        v.trim_start_matches('v')
            .split('.')
            .map(|p| p.parse::<u64>().ok())
            .collect::<Option<Vec<u64>>>()
    };

    match (parse(a), parse(b)) {
        (Some(a), Some(b)) => {
            let len = a.len().max(b.len());

            for i in 0..len {
                let x = a.get(i).copied().unwrap_or(0);
                let y = b.get(i).copied().unwrap_or(0);

                match x.cmp(&y) {
                    std::cmp::Ordering::Equal => continue,
                    other => return other,
                }
            }

            std::cmp::Ordering::Equal
        }
        _ => a.trim_start_matches('v').cmp(b.trim_start_matches('v')),
    }
}

#[derive(Debug, Deserialize)]
struct IndexFile {
    #[serde(default)]
    extensions: Vec<IndexEntry>,
}

/// Fetches and parses an extension index (a JSON document with an
/// `extensions` array). Any HTTP source works; the client can point at a
/// community index or a private one.
pub fn fetch_index(url: &str) -> Result<Vec<IndexEntry>, Error> {
    let body = http_get(url, None)?;

    let parsed: IndexFile = serde_json::from_slice(&body)
        .map_err(|e| Error::Extension(format!("invalid extension index: {e}")))?;

    Ok(parsed.extensions)
}

impl ExtensionRegistry {
    /// Installs a zip bundle. Validates every path and the manifest before
    /// anything touches the extensions directory, then renames atomically.
    pub fn install_zip(&mut self, zip_path: &Path) -> Result<ExtensionManifest, Error> {
        let file = std::fs::File::open(zip_path)?;
        let mut zip = zip::ZipArchive::new(file)?;

        let staging = self.extensions_dir().join(format!(".tmp-{}", uuid::Uuid::new_v4()));

        std::fs::create_dir_all(&staging)?;

        let result = self.extract(&mut zip, &staging);

        let manifest = match result {
            Ok(manifest) => manifest,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(e);
            }
        };

        // Signature gate: a host policy can require a trusted publisher.
        let status = crate::extensions::signature_of_dir(&staging, &self.trust);

        if self.require_signature && !status.is_valid() {
            let _ = std::fs::remove_dir_all(&staging);

            return Err(Error::Extension(format!(
                "extension '{}' rejected: {}",
                manifest.id,
                status.describe()
            )));
        }

        // Install next to the staging dir, replacing any previous version.
        let target = self.extensions_dir().join(&manifest.id);

        if target.exists() {
            std::fs::remove_dir_all(&target)?;
        }

        std::fs::rename(&staging, &target)?;

        self.reload()?;

        Ok(manifest)
    }

    fn extract(
        &self,
        zip: &mut zip::ZipArchive<std::fs::File>,
        staging: &Path,
    ) -> Result<ExtensionManifest, Error> {
        if zip.len() > MAX_ENTRIES {
            return Err(Error::Extension("bundle has too many entries".into()));
        }

        let mut total: u64 = 0;
        let mut names: Vec<(usize, String)> = Vec::with_capacity(zip.len());

        for i in 0..zip.len() {
            let entry = zip.by_index(i)?;
            let name = entry.name().to_string();

            total += entry.size();

            if total > MAX_TOTAL_BYTES {
                return Err(Error::Extension("bundle exceeds the size limit".into()));
            }

            if !is_safe_entry_name(&name) {
                return Err(Error::Extension(format!(
                    "unsafe path in bundle: '{name}'"
                )));
            }

            names.push((i, name));
        }

        // Bundles may wrap everything in one directory; accept both shapes.
        let prefix = common_root(&names);
        let mut manifest = None;

        for (index, name) in names {
            let relative = match &prefix {
                Some(root) => match name.strip_prefix(root.as_str()) {
                    Some(rest) => rest.trim_start_matches('/').to_string(),
                    None => continue,
                },
                None => name.clone(),
            };

            if relative.is_empty() {
                continue;
            }

            let mut entry = zip.by_index(index)?;
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;

            let dest = staging.join(&relative);

            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }

            std::fs::write(&dest, &data)?;

            if relative == "extension.json" {
                let parsed: ExtensionManifest = serde_json::from_slice(&data)
                    .map_err(|e| Error::Extension(format!("invalid extension.json: {e}")))?;

                parsed.validate()?;

                manifest = Some(parsed);
            }
        }

        manifest.ok_or_else(|| {
            Error::Extension("bundle has no extension.json at its root".into())
        })
    }

    /// Compares the index against what is installed and reports what could
    /// be updated. Built-ins are managed by the app itself, so they are
    /// skipped.
    pub fn updates(&self, index: &[IndexEntry]) -> Vec<UpdateInfo> {
        let mut updates = Vec::new();

        for entry in index {
            let Some(installed) = self.get(&entry.id) else {
                continue;
            };

            if installed.builtin {
                continue;
            }

            if version_cmp(&entry.version, &installed.manifest.version)
                == std::cmp::Ordering::Greater
            {
                updates.push(UpdateInfo {
                    id: entry.id.clone(),
                    name: entry.name.clone(),
                    installed_version: installed.manifest.version.clone(),
                    available_version: entry.version.clone(),
                    download_url: entry.download_url.clone(),
                    sha256: entry.sha256.clone(),
                });
            }
        }

        updates
    }

    /// Updates an installed extension. Refuses to install a bundle whose
    /// manifest id differs from the one being updated — an index entry can
    /// never silently replace a different extension.
    pub fn update_from_url(
        &mut self,
        id: &str,
        url: &str,
        expected_sha256: Option<&str>,
    ) -> Result<ExtensionManifest, Error> {
        let installed = self
            .get(id)
            .ok_or_else(|| Error::Extension(format!("unknown extension '{id}'")))?;

        if installed.builtin {
            return Err(Error::Extension(format!(
                "'{id}' is built in and is updated with the app"
            )));
        }

        let bytes = http_get(url, Some(MAX_DOWNLOAD_BYTES))?;

        if let Some(expected) = expected_sha256 {
            let actual = sha256::digest(&bytes);

            if !actual.eq_ignore_ascii_case(expected.trim()) {
                return Err(Error::Extension(format!(
                    "checksum mismatch for {url}: expected {expected}, got {actual}"
                )));
            }
        }

        let tmp = std::env::temp_dir().join(format!("incipit-ext-{}.zip", uuid::Uuid::new_v4()));
        std::fs::write(&tmp, &bytes)?;

        // Peek at the manifest before committing to the install.
        let peek = peek_manifest(&tmp);

        let result = match peek {
            Ok(manifest_id) if manifest_id == id => self.install_zip(&tmp),
            Ok(other) => Err(Error::Extension(format!(
                "bundle for update of '{id}' declares id '{other}'"
            ))),
            Err(e) => Err(e),
        };

        let _ = std::fs::remove_file(&tmp);

        result
    }

    /// Downloads and installs a bundle, verifying its SHA-256 when provided.
    pub fn install_from_url(
        &mut self,
        url: &str,
        expected_sha256: Option<&str>,
    ) -> Result<ExtensionManifest, Error> {
        let bytes = http_get(url, Some(MAX_DOWNLOAD_BYTES))?;

        if let Some(expected) = expected_sha256 {
            let actual = sha256::digest(&bytes);

            if !actual.eq_ignore_ascii_case(expected.trim()) {
                return Err(Error::Extension(format!(
                    "checksum mismatch for {url}: expected {expected}, got {actual}"
                )));
            }
        }

        let tmp = std::env::temp_dir().join(format!("incipit-ext-{}.zip", uuid::Uuid::new_v4()));

        std::fs::write(&tmp, &bytes)?;

        let result = self.install_zip(&tmp);

        let _ = std::fs::remove_file(&tmp);

        result
    }
}

/// Reads just the manifest id out of a bundle.
fn peek_manifest(zip_path: &Path) -> Result<String, Error> {
    let file = std::fs::File::open(zip_path)?;
    let mut zip = zip::ZipArchive::new(file)?;

    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let name = entry.name().to_string();

        if name == "extension.json" || name.ends_with("/extension.json") {
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;

            let manifest: ExtensionManifest = serde_json::from_slice(&data)
                .map_err(|e| Error::Extension(format!("invalid extension.json: {e}")))?;

            return Ok(manifest.id);
        }
    }

    Err(Error::Extension("bundle has no extension.json".into()))
}

fn is_safe_entry_name(name: &str) -> bool {
    if name.is_empty() || name.starts_with('/') || name.contains('\\') || name.contains('\0') {
        return false;
    }

    // No path escaping and no drive-ish prefixes.
    !name.split('/').any(|part| part == ".." || part.contains(':'))
}

fn common_root(names: &[(usize, String)]) -> Option<String> {
    let mut roots = names.iter().filter_map(|(_, name)| {
        let mut parts = name.splitn(2, '/');
        let first = parts.next()?;

        if parts.next().is_some() {
            Some(first.to_string())
        } else {
            None // a top-level file means there is no wrapper directory
        }
    });

    let first = roots.next()?;

    if names
        .iter()
        .any(|(_, n)| n == &first || (!n.starts_with(&format!("{first}/")) && !n.contains('/')))
    {
        return None;
    }

    if roots.all(|r| r == first) {
        Some(first)
    } else {
        None
    }
}

/// Writes a ready-to-edit extension skeleton and returns its path.
pub fn scaffold(parent: &Path, id: &str, name: &str) -> Result<PathBuf, Error> {
    let manifest = ExtensionManifest {
        id: id.to_string(),
        name: name.to_string(),
        version: "0.1.0".into(),
        api_version: API_VERSION,
        description: "A new Incipit extension".into(),
        author: String::new(),
        capabilities: vec![Capability::Storage {
            scheme: id.to_string(),
        }],
        permissions: Vec::new(),
        config: vec![ConfigField {
            name: "example".into(),
            label: "Example setting".into(),
            description: "Shown in the client's Add Storage sheet".into(),
            kind: FieldKind::Text,
            required: false,
            secret: false,
            default: None,
        }],
    };

    manifest.validate()?;

    let dir = parent.join(id);

    std::fs::create_dir_all(&dir)?;

    std::fs::write(
        dir.join("extension.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;

    std::fs::write(
        dir.join("README.md"),
        format!(
            "# {name}\n\nAn Incipit extension (\
             id `{id}`).\n\n\
             ## Develop\n\n\
             1. Edit `extension.json` — declare your capabilities, permissions and\n   \
                config fields.\n\
             2. Keep the `api_version` at {API_VERSION}.\n\
             3. Zip this folder into a bundle and install it from the client, or\n   \
                drop the folder into `~/.config/incipit/extensions/` (macOS:\n   \
                `~/Library/Application Support/Incipit/extensions/`) and reload.\n\n\
             Storage schemes contributed by extensions run through the host's\n\
             built-in backend factories until the WASM host lands; see\n\
             EXTENSIONS.md in the incipit repository.\n"
        ),
    )?;

    Ok(dir)
}

fn http_get(url: &str, max_bytes: Option<u64>) -> Result<Vec<u8>, Error> {
    let response = match ureq::get(url).call() {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(404)) => {
            return Err(Error::Http(format!("404 not found: {url}")))
        }
        Err(e) => return Err(Error::Http(e.to_string())),
    };

    if let Some(limit) = max_bytes
        && let Some(len) = response
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            && len > limit {
                return Err(Error::Http(format!("response too large: {len} bytes")));
            }

    let mut response = response;

    response
        .body_mut()
        .read_to_vec()
        .map_err(|e| Error::Http(e.to_string()))
}
