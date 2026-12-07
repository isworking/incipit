use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Reader-owned data for a book, stored separately from the book manifest
/// so that library content can be synced/replaced without losing the
/// reader's state.
///
/// Stored at `books/<id>/userdata.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UserData {
    pub version: u8,

    pub rating: Option<u8>,

    /// Named shelves/collections this book belongs to (e.g. "to-read").
    pub collections: Vec<String>,

    pub reading_status: Option<ReadingStatus>,

    pub progress: Option<Progress>,

    /// Unix timestamp (seconds) of the last time the book was opened.
    pub last_opened_at: Option<u64>,
}

impl UserData {
    pub fn new() -> Self {
        UserData {
            version: 1,
            rating: None,
            collections: Vec::new(),
            reading_status: None,
            progress: None,
            last_opened_at: None,
        }
    }
}

impl Default for UserData {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ReadingStatus {
    Unread,
    Reading,
    Finished,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Progress {
    pub volume_id: Uuid,
    pub chapter_href: String,
    /// 0..=100
    pub percent: u8,
}
