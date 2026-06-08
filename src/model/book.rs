use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::model::volume::VolumeManifest;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BookManifest {
    pub version: u8,

    pub id: Uuid,

    pub title: String,
    pub authors: Vec<String>,

    pub volumes: Vec<VolumeEntry>,
}

impl BookManifest {
    pub fn new(title: String) -> Self {
        BookManifest {
            version: 1,

            id: Uuid::new_v4(),

            title,
            authors: Vec::new(),

            volumes: Vec::new(),
        }
    }

    pub fn add_volume(&mut self, vol: VolumeEntry) {
        let vol_no = match vol.volume_number {
            Some(n) => n,
            None => self.volumes.len() as u32,
        };

        self.volumes.push(VolumeEntry {
            id: vol.id,

            title: vol.title,

            volume_number: Some(vol_no),
        });
    }

    pub fn add_author(&mut self, author: String) {
        self.authors.push(author);
    }
}

impl From<VolumeManifest> for BookManifest {
    fn from(vol: VolumeManifest) -> Self {
        let mut n = BookManifest::new(vol.title.clone());

        let v = VolumeEntry::new(vol.id, vol.title.clone());
        n.add_volume(v);

        n
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VolumeEntry {
    pub id: Uuid,

    pub title: String,

    pub volume_number: Option<u32>,
}

impl VolumeEntry {
    pub fn new(id: Uuid, title: String) -> Self {
        VolumeEntry {
            id,

            title,

            volume_number: None,
        }
    }
}
