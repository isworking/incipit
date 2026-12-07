use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::model::asset::AssetRef;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VolumeManifest {
    pub version: u8,

    pub id: Uuid,

    pub title: String,
    pub description: Option<String>,

    pub cover_image_ref: Option<AssetRef>,

    pub chapters: Vec<ChapterEntry>,
}
impl VolumeManifest {
    pub fn new(
        title: String,
        description: Option<String>,
        cover_image_ref: Option<AssetRef>,
    ) -> Self {
        VolumeManifest {
            version: 1,

            id: Uuid::new_v4(),

            title,
            description,

            cover_image_ref,

            chapters: Vec::new(),
        }
    }

    pub fn add_chapter(&mut self, chapter: ChapterEntry) {
        self.chapters.push(chapter);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChapterEntry {
    pub id: Uuid,

    pub title: String,

    /// Path of the chapter document, relative to the volume root
    /// (the OPF's directory in an imported EPUB).
    pub href: String,
}

impl ChapterEntry {
    pub fn new(title: String, href: String) -> Self {
        ChapterEntry {
            id: Uuid::new_v4(),

            title,

            href,
        }
    }
}
