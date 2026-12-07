use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::model::volume::VolumeManifest;

/// A person credited with a book. `sort` is the sortable form
/// (e.g. "Herbert, Frank" for "Frank Herbert"); it falls back to `name`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Author {
    pub name: String,
    pub sort: Option<String>,
}

impl Author {
    pub fn new(name: String) -> Self {
        Author { name, sort: None }
    }

    pub fn sorted(&self) -> String {
        self.sort.clone().unwrap_or_else(|| self.name.clone())
    }
}

/// A series a book belongs to. `position` is the ordering within the series
/// (1.0 = first book, 2.5 = novella between books 2 and 3).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SeriesRef {
    pub name: String,
    pub position: Option<f64>,
}

impl SeriesRef {
    pub fn new(name: String, position: Option<f64>) -> Self {
        SeriesRef { name, position }
    }
}

/// An external identifier for a book: ISBN, DOI, a source-site id, ...
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Identifier {
    pub kind: IdentifierKind,
    pub value: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IdentifierKind {
    Isbn,
    Isbn13,
    Doi,
    Url,
    Other,
}

/// Format version 2 book manifest.
///
/// `added_at` / `modified_at` are Unix timestamps (seconds). Timestamps are
/// plain integers rather than RFC 3339 strings so the format needs no
/// calendar dependency.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BookManifest {
    pub version: u8,

    pub id: Uuid,

    pub title: String,
    pub sort_title: String,
    pub authors: Vec<Author>,

    pub series: Option<SeriesRef>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub published: Option<String>,

    pub identifiers: Vec<Identifier>,
    pub tags: Vec<String>,
    /// Publisher/subject vocabulary terms, kept distinct from user tags.
    #[serde(default)]
    pub subjects: Vec<String>,
    pub description: Option<String>,

    pub volumes: Vec<VolumeEntry>,

    pub added_at: u64,
    pub modified_at: u64,
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl BookManifest {
    pub fn new(title: String) -> Self {
        let ts = now();

        BookManifest {
            version: 2,

            id: Uuid::new_v4(),

            sort_title: title.to_lowercase(),
            title,
            authors: Vec::new(),

            series: None,
            language: None,
            publisher: None,
            published: None,

            identifiers: Vec::new(),
            tags: Vec::new(),
            subjects: Vec::new(),
            description: None,

            volumes: Vec::new(),

            added_at: ts,
            modified_at: ts,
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
        self.authors.push(Author::new(author));
    }

    pub fn touch(&mut self) {
        self.modified_at = now();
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
