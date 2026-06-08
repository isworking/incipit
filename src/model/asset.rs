use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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

    pub fn add_asset(&mut self, file: String, content: &[u8], media_type: String) {
        let digest = sha256::digest(content);
        let asset = AssetRef::new(digest, media_type);

        self.assets.insert(file, asset);
    }

    pub fn get_ref(&self, file: String) -> Option<AssetRef> {
        self.assets.get(&file).map(|a| a.to_owned())
    }
}

impl Default for AssetManifest {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct AssetRef {
    pub digest: String,
    pub media_type: String,
}

impl AssetRef {
    pub fn new(digest: String, media_type: String) -> Self {
        AssetRef { digest, media_type }
    }
}

pub type Contents = BTreeMap<String, Vec<u8>>;
