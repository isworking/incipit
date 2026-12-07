//! Shared FFI surface for the native clients (SwiftUI on macOS, Kotlin on
//! Android). The `incipit` core crate stays UI-agnostic; everything a
//! client can do lives here, exposed through UniFFI.
//!
//! Conventions:
//! - Ids are strings (UUIDs), digests are hex strings.
//! - Rich manifests (`BookManifest`, `VolumeManifest`) cross the boundary as
//!   JSON — the generated record types cover the hot paths (listing,
//!   search, import results), and JSON keeps full-fidelity metadata cheap.
//! - Errors are flattened into [`FfiError`].

use std::sync::Arc;

use incipit::{
    error::Error,
    export,
    library::{BookQuery, Library, SearchHit},
    model::user::UserData,
};

uniffi::setup_scaffolding!();

// -- Records -----------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug)]
pub struct BookSummaryRecord {
    pub id: String,
    pub title: String,
    pub sort_title: String,
    pub authors: Vec<String>,
    pub series: Option<String>,
    pub tags: Vec<String>,
    pub added_at: u64,
    pub modified_at: u64,
}

impl From<&incipit::library::BookSummary> for BookSummaryRecord {
    fn from(s: &incipit::library::BookSummary) -> Self {
        BookSummaryRecord {
            id: s.id.to_string(),
            title: s.title.clone(),
            sort_title: s.sort_title.clone(),
            authors: s.authors.clone(),
            series: s.series.clone(),
            tags: s.tags.clone(),
            added_at: s.added_at,
            modified_at: s.modified_at,
        }
    }
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct SearchHitRecord {
    pub book_id: String,
    pub book_title: String,
    pub volume_id: String,
    pub chapter_href: String,
    pub snippet: String,
}

impl From<&SearchHit> for SearchHitRecord {
    fn from(h: &SearchHit) -> Self {
        SearchHitRecord {
            book_id: h.book_id.to_string(),
            book_title: h.book_title.clone(),
            volume_id: h.volume_id.to_string(),
            chapter_href: h.chapter_href.clone(),
            snippet: h.snippet.clone(),
        }
    }
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct ImportResult {
    pub book_id: String,
    pub title: String,
    /// Everything the importer had to guess, skip or repair.
    pub warnings: Vec<String>,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct ExportResult {
    /// Absolute paths of the written EPUB files, in volume order.
    pub files: Vec<String>,
}

// -- Errors ------------------------------------------------------------------

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum FfiError {
    #[error("the library is locked by another process")]
    Locked,

    #[error("not found: {0}")]
    NotFound(String),

    #[error("invalid input: {0}")]
    Invalid(String),

    #[error("{0}")]
    Internal(String),
}

impl From<serde_json::Error> for FfiError {
    fn from(e: serde_json::Error) -> Self {
        FfiError::Invalid(format!("JSON: {e}"))
    }
}

impl From<std::io::Error> for FfiError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::NotFound {
            FfiError::NotFound(e.to_string())
        } else {
            FfiError::Internal(e.to_string())
        }
    }
}

impl From<Error> for FfiError {
    fn from(e: Error) -> Self {
        match e {
            Error::Locked => FfiError::Locked,

            Error::MissingEntry(what) => FfiError::NotFound(what),

            Error::InvalidDigest(d) => FfiError::Invalid(format!("invalid digest: {d}")),

            Error::DigestMismatch(d) => FfiError::Invalid(format!("digest mismatch: {d}")),

            Error::IO(io) if io.kind() == std::io::ErrorKind::NotFound => {
                FfiError::NotFound(io.to_string())
            }

            other => FfiError::Internal(other.to_string()),
        }
    }
}

// -- Library object -----------------------------------------------------------

#[derive(uniffi::Object)]
pub struct IncipitLibrary {
    library: Library,
}

#[uniffi::export]
impl IncipitLibrary {
    /// Opens (or initializes) the library at `path`.
    #[uniffi::constructor]
    pub fn open(path: String) -> Result<Arc<Self>, FfiError> {
        let storage = Arc::new(incipit::storage::fs::FsStorage::new(path.into()));

        let library = Library::open(storage)?;

        Ok(Arc::new(IncipitLibrary { library }))
    }

    /// Imports an EPUB file into the library. Fault-tolerant: recoverable
    /// defects are reported in `ImportResult.warnings`, never fatal.
    pub fn import_epub(&self, epub_path: String) -> Result<ImportResult, FfiError> {
        let bundle = incipit::epub::parser::import_epub(&epub_path)?;

        let result = ImportResult {
            book_id: bundle.book.id.to_string(),
            title: bundle.book.title.clone(),
            warnings: bundle.warnings.clone(),
        };

        self.library.import(bundle)?;

        Ok(result)
    }

    /// Lists books, optionally filtered. `None` filters match everything.
    pub fn list_books(
        &self,
        author: Option<String>,
        series: Option<String>,
        tag: Option<String>,
    ) -> Result<Vec<BookSummaryRecord>, FfiError> {
        let query = BookQuery {
            author,
            series,
            tag,
            ..BookQuery::default()
        };

        Ok(self
            .library
            .list_books(&query)?
            .iter()
            .map(BookSummaryRecord::from)
            .collect())
    }

    /// Full book manifest as JSON (schema: FORMAT.md, BookManifest v2).
    pub fn get_book(&self, book_id: String) -> Result<String, FfiError> {
        let book = self.library.get_book(parse_id(&book_id)?)?;

        Ok(serde_json::to_string(&book)?)
    }

    pub fn delete_book(&self, book_id: String) -> Result<(), FfiError> {
        Ok(self.library.delete_book(parse_id(&book_id)?)?)
    }

    /// Case-insensitive full-text search across chapter contents.
    pub fn search(&self, term: String) -> Result<Vec<SearchHitRecord>, FfiError> {
        Ok(self
            .library
            .search(&term)?
            .iter()
            .map(SearchHitRecord::from)
            .collect())
    }

    /// Reader-owned state as JSON (schema: FORMAT.md, UserData v1).
    /// Returns the empty user data document if none was saved yet.
    pub fn get_user_data(&self, book_id: String) -> Result<String, FfiError> {
        let data = self.library.get_user_data(parse_id(&book_id)?)?;

        Ok(serde_json::to_string(&data)?)
    }

    pub fn save_user_data(&self, book_id: String, user_data_json: String) -> Result<(), FfiError> {
        let data: UserData = serde_json::from_str(&user_data_json)
            .map_err(|e| FfiError::Invalid(format!("user data JSON: {e}")))?;

        Ok(self.library.save_user_data(parse_id(&book_id)?, data)?)
    }

    /// Exports every volume of a book as a standards-compliant EPUB 3,
    /// written into `out_dir`. Returns the written file paths.
    pub fn export_book(&self, book_id: String, out_dir: String) -> Result<ExportResult, FfiError> {
        let book_id = parse_id(&book_id)?;
        let exported = export::export_book(&self.library, book_id)?;

        std::fs::create_dir_all(&out_dir)?;

        let mut files = Vec::new();

        for item in exported {
            let path = std::path::Path::new(&out_dir).join(item.filename);

            std::fs::write(&path, item.data)?;

            files.push(path.to_string_lossy().into_owned());
        }

        Ok(ExportResult { files })
    }
}

fn parse_id(s: &str) -> Result<uuid::Uuid, FfiError> {
    uuid::Uuid::parse_str(s).map_err(|e| FfiError::Invalid(format!("invalid id '{s}': {e}")))
}
