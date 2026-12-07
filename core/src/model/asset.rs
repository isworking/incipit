use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::digest::Digest;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AssetManifest {
    pub version: u8,
    pub assets: BTreeMap<String, AssetRef>,
}

impl AssetManifest {
    pub fn new() -> Self {
        AssetManifest {
            version: 1,
            assets: BTreeMap::new(),
        }
    }

    /// Hashes `content`, registers it under `file`, and returns the digest.
    pub fn add_asset(&mut self, file: String, content: &[u8], media_type: String) -> Digest {
        let digest = Digest::of(content);
        let asset = AssetRef::new(digest.clone(), media_type);

        self.assets.insert(file, asset);

        digest
    }

    pub fn get_ref(&self, file: String) -> Option<AssetRef> {
        self.assets.get(&file).map(|a| a.to_owned())
    }

    /// All digests referenced by this manifest, deduplicated.
    pub fn digests(&self) -> Vec<Digest> {
        self.assets
            .values()
            .map(|a| a.digest.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

impl Default for AssetManifest {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct AssetRef {
    pub digest: Digest,
    pub media_type: String,
}

impl AssetRef {
    pub fn new(digest: Digest, media_type: String) -> Self {
        AssetRef { digest, media_type }
    }
}

/// Chapter contents, keyed by their package-relative path inside the source
/// EPUB. Values are the raw chapter documents (XHTML) as imported.
/// Re-exported so `asset::Contents` keeps working.
pub use crate::model::contents::Contents;
