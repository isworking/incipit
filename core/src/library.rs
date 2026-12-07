use std::io::Cursor;
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    digest::Digest,
    epub::parser::{ImportBundle, Object},
    error::Error,
    lock::LockGuard,
    model::{
        asset::{AssetManifest, Contents},
        book::{BookManifest, VolumeEntry},
        user::UserData,
        volume::VolumeManifest,
    },
    storage::Storage,
};

// ---------------------------------------------------------------------------
// Library root & index
// ---------------------------------------------------------------------------

/// Self-describing metadata for a library root, stored at `library.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LibraryInfo {
    pub version: u8,
    pub name: String,
    pub created_at: u64,
}

/// The quick-listing cache over book manifests, stored at `books/index.json`.
///
/// This is a *derived* file: it can always be regenerated from the manifests
/// with `rebuild_index()`, and every mutating operation rebuilds it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BookIndex {
    pub version: u8,
    pub books: Vec<BookSummary>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BookSummary {
    pub id: Uuid,
    pub title: String,
    pub sort_title: String,
    pub authors: Vec<String>,
    pub series: Option<String>,
    pub tags: Vec<String>,
    pub added_at: u64,
    pub modified_at: u64,
}

impl From<&BookManifest> for BookSummary {
    fn from(m: &BookManifest) -> Self {
        BookSummary {
            id: m.id,
            title: m.title.clone(),
            sort_title: m.sort_title.clone(),
            authors: m.authors.iter().map(|a| a.name.clone()).collect(),
            series: m.series.as_ref().map(|s| s.name.clone()),
            tags: m.tags.clone(),
            added_at: m.added_at,
            modified_at: m.modified_at,
        }
    }
}

// ---------------------------------------------------------------------------
// Query
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct BookQuery {
    /// Substring match (case-insensitive) against any author name.
    pub author: Option<String>,
    /// Exact match (case-insensitive) against the series name.
    pub series: Option<String>,
    /// Exact match (case-insensitive) against one tag.
    pub tag: Option<String>,
    pub sort: Option<SortKey>,
    pub limit: Option<usize>,
    pub offset: usize,
}

#[derive(Clone, Copy, Debug)]
pub enum SortKey {
    Title,
    Author,
    Added,
    Modified,
}

#[derive(Clone, Debug)]
pub struct SearchHit {
    pub book_id: Uuid,
    pub book_title: String,
    pub volume_id: Uuid,
    pub chapter_href: String,
    pub snippet: String,
}

// ---------------------------------------------------------------------------
// Library
// ---------------------------------------------------------------------------

const SEARCH_SNIPPET: usize = 120;
const SEARCH_MAX_HITS: usize = 50;

#[derive(Clone)]
pub struct Library {
    pub storage: Arc<dyn Storage>,
    _lock: Option<Arc<LockGuard>>,
}

impl Library {
    pub fn open(storage: Arc<dyn Storage>) -> Result<Self, Error> {
        let lock = match storage.root() {
            Some(root) => Some(Arc::new(LockGuard::acquire(root)?)),
            None => None,
        };

        let library = Library { storage, _lock: lock };

        library.ensure_root()?;

        Ok(library)
    }

    fn ensure_root(&self) -> Result<(), Error> {
        match self.storage.read(PathBuf::from("library.json")) {
            Ok(_) => Ok(()),
            Err(_) => {
                let info = LibraryInfo {
                    version: 1,
                    name: "My Library".to_string(),
                    created_at: now(),
                };

                self.storage
                    .write(PathBuf::from("library.json"), &serde_json::to_vec(&info)?)
            }
        }
    }

    pub fn info(&self) -> Result<LibraryInfo, Error> {
        let json = self.storage.read(PathBuf::from("library.json"))?;

        Ok(serde_json::from_slice(&json)?)
    }

    fn read_index(&self) -> Result<BookIndex, Error> {
        let index_json = self.storage.read(PathBuf::from("books").join("index.json"));

        match index_json {
            Ok(i) => Ok(serde_json::from_slice(&i)?),
            Err(_) => Ok(BookIndex {
                version: 1,
                books: Vec::new(),
            }),
        }
    }

    /// Like `storage.list`, but a missing directory is an empty result.
    /// Maintenance sweeps must tolerate fresh/partial libraries.
    fn list_or_empty(&self, path: PathBuf) -> Result<Vec<String>, Error> {
        match self.storage.list(path) {
            Ok(entries) => Ok(entries),
            Err(Error::IO(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// Regenerates `books/index.json` from the book manifests on disk.
    /// Call this after out-of-band edits or if the index is ever suspect.
    pub fn rebuild_index(&self) -> Result<usize, Error> {
        let mut books = Vec::new();

        for entry in self.list_or_empty(PathBuf::from("books"))?.iter() {
            // `list` marks directories with a trailing slash.
            if !entry.ends_with('/') {
                continue;
            }

            let manifest_file = PathBuf::from("books")
                .join(entry.trim_end_matches('/'))
                .join("manifest.json");

            if let Ok(json) = self.storage.read(manifest_file)
                && let Ok(manifest) = serde_json::from_slice::<BookManifest>(&json) {
                    books.push(BookSummary::from(&manifest));
                }
        }

        books.sort_by(|a, b| a.sort_title.cmp(&b.sort_title));

        let count = books.len();

        let index = BookIndex { version: 1, books };

        self.storage.write(
            PathBuf::from("books").join("index.json"),
            &serde_json::to_vec(&index)?,
        )?;

        Ok(count)
    }

    // -- Books ---------------------------------------------------------------

    pub fn save_book(&self, mut manifest: BookManifest) -> Result<(), Error> {
        manifest.touch();

        let file = PathBuf::from("books")
            .join(manifest.id.to_string())
            .join("manifest.json");

        let json = serde_json::to_vec(&manifest)?;

        self.storage.write(file, &json)?;

        self.rebuild_index()?;

        Ok(())
    }

    pub fn get_book(&self, book_id: Uuid) -> Result<BookManifest, Error> {
        let file = PathBuf::from("books")
            .join(book_id.to_string())
            .join("manifest.json");

        let json = self.storage.read(file)?;

        Ok(serde_json::from_slice(&json)?)
    }

    /// Applies an edit to a book's manifest in place.
    pub fn update_book(
        &self,
        book_id: Uuid,
        edit: impl FnOnce(&mut BookManifest),
    ) -> Result<(), Error> {
        let mut manifest = self.get_book(book_id)?;

        edit(&mut manifest);

        self.save_book(manifest)
    }

    /// Applies a metadata patch to a book. Fetching metadata is a client or
    /// extension concern; the library only writes the result it is handed.
    pub fn apply_metadata_patch(
        &self,
        book_id: Uuid,
        patch: crate::model::patch::BookMetadataPatch,
        overwrite: bool,
    ) -> Result<BookManifest, Error> {
        let mut book = self.get_book(book_id)?;

        patch.apply(&mut book, overwrite);

        self.save_book(book.clone())?;

        Ok(book)
    }

    pub fn delete_book(&self, book_id: Uuid) -> Result<(), Error> {
        let book_dir = PathBuf::from("books").join(book_id.to_string());

        // A missing book is treated as already deleted.
        if let Err(err) = self.storage.delete(book_dir)
            && !matches!(
                &err,
                Error::IO(io_err) if io_err.kind() == std::io::ErrorKind::NotFound
            ) {
                return Err(err);
            }

        self.rebuild_index()?;

        Ok(())
    }

    pub fn list_books(&self, query: &BookQuery) -> Result<Vec<BookSummary>, Error> {
        let index = self.read_index()?;

        let mut books: Vec<BookSummary> = index
            .books
            .into_iter()
            .filter(|b| match &query.author {
                Some(n) => b
                    .authors
                    .iter()
                    .any(|a| a.to_lowercase().contains(&n.to_lowercase())),
                None => true,
            })
            .filter(|b| match &query.series {
                Some(s) => b.series.as_deref().is_some_and(|x| {
                    x.eq_ignore_ascii_case(s)
                }),
                None => true,
            })
            .filter(|b| match &query.tag {
                Some(t) => b.tags.iter().any(|x| x.eq_ignore_ascii_case(t)),
                None => true,
            })
            .collect();

        match query.sort.unwrap_or(SortKey::Title) {
            SortKey::Title => books.sort_by(|a, b| a.sort_title.cmp(&b.sort_title)),
            SortKey::Author => books.sort_by(|a, b| {
                let first = |v: &BookSummary| {
                    v.authors
                        .first()
                        .map(|s| s.to_lowercase())
                        .unwrap_or_default()
                };
                first(a).cmp(&first(b)).then_with(|| a.sort_title.cmp(&b.sort_title))
            }),
            SortKey::Added => books.sort_by_key(|b| b.added_at),
            SortKey::Modified => books.sort_by_key(|b| b.modified_at),
        }

        Ok(books
            .into_iter()
            .skip(query.offset)
            .take(query.limit.unwrap_or(usize::MAX))
            .collect())
    }

    // -- Volumes -------------------------------------------------------------

    pub fn save_volume(&self, book_id: Uuid, manifest: VolumeManifest) -> Result<(), Error> {
        let file = PathBuf::from("books")
            .join(book_id.to_string())
            .join("volumes")
            .join(manifest.id.to_string())
            .join("manifest.json");

        let json = serde_json::to_vec(&manifest)?;

        self.storage.write(file, &json)?;

        // Keep the book manifest in sync with the volume set.
        if !self.get_book(book_id)?.volumes.iter().any(|v| v.id == manifest.id) {
            self.update_book(book_id, |b| {
                b.add_volume(VolumeEntry::new(manifest.id, manifest.title.clone()))
            })?;
        }

        Ok(())
    }

    pub fn get_volume(&self, book_id: Uuid, volume_id: Uuid) -> Result<VolumeManifest, Error> {
        let file = PathBuf::from("books")
            .join(book_id.to_string())
            .join("volumes")
            .join(volume_id.to_string())
            .join("manifest.json");

        let json = self.storage.read(file)?;

        Ok(serde_json::from_slice(&json)?)
    }

    pub fn list_volumes(&self, book_id: Uuid) -> Result<Vec<VolumeEntry>, Error> {
        Ok(self.get_book(book_id)?.volumes)
    }

    pub fn delete_volume(&self, book_id: Uuid, volume_id: Uuid) -> Result<(), Error> {
        let dir = PathBuf::from("books")
            .join(book_id.to_string())
            .join("volumes")
            .join(volume_id.to_string());

        // A missing volume is treated as already deleted.
        if let Err(err) = self.storage.delete(dir)
            && !matches!(
                &err,
                Error::IO(io_err) if io_err.kind() == std::io::ErrorKind::NotFound
            ) {
                return Err(err);
            }

        self.update_book(book_id, |b| b.volumes.retain(|v| v.id != volume_id))
    }

    // -- Assets & contents ---------------------------------------------------

    pub fn save_assets(
        &self,
        book_id: Uuid,
        volume_id: Uuid,
        manifest: AssetManifest,
    ) -> Result<(), Error> {
        let file = PathBuf::from("books")
            .join(book_id.to_string())
            .join("volumes")
            .join(volume_id.to_string())
            .join("assets.json");

        let json = serde_json::to_vec(&manifest)?;

        self.storage.write(file, &json)
    }

    pub fn get_assets(&self, book_id: Uuid, volume_id: Uuid) -> Result<AssetManifest, Error> {
        let file = PathBuf::from("books")
            .join(book_id.to_string())
            .join("volumes")
            .join(volume_id.to_string())
            .join("assets.json");

        let json = self.storage.read(file)?;

        Ok(serde_json::from_slice(&json)?)
    }

    pub fn save_contents(
        &self,
        book_id: Uuid,
        volume_id: Uuid,
        contents: Contents,
    ) -> Result<(), Error> {
        let file = PathBuf::from("books")
            .join(book_id.to_string())
            .join("volumes")
            .join(volume_id.to_string())
            .join("contents.zst");

        let serialized = crate::model::contents::encode(&contents)?;
        let compressed = zstd::stream::encode_all(Cursor::new(serialized), 3)?;

        self.storage.write(file, &compressed)?;

        Ok(())
    }

    pub fn get_contents(&self, book_id: Uuid, volume_id: Uuid) -> Result<Contents, Error> {
        let file = PathBuf::from("books")
            .join(book_id.to_string())
            .join("volumes")
            .join(volume_id.to_string())
            .join("contents.zst");

        let compressed = self.storage.read(file)?;
        let serialized = zstd::stream::decode_all(Cursor::new(compressed))?;

        let contents = crate::model::contents::decode(&serialized)?;

        Ok(contents)
    }

    // -- User data -----------------------------------------------------------

    pub fn get_user_data(&self, book_id: Uuid) -> Result<UserData, Error> {
        let file = PathBuf::from("books")
            .join(book_id.to_string())
            .join("userdata.json");

        match self.storage.read(file) {
            Ok(json) => Ok(serde_json::from_slice(&json)?),
            Err(_) => Ok(UserData::new()),
        }
    }

    pub fn save_user_data(&self, book_id: Uuid, user_data: UserData) -> Result<(), Error> {
        let file = PathBuf::from("books")
            .join(book_id.to_string())
            .join("userdata.json");

        let json = serde_json::to_vec(&user_data)?;

        self.storage.write(file, &json)
    }

    // -- Objects -------------------------------------------------------------

    pub fn save_object(&self, digest: Digest, content: &[u8]) -> Result<(), Error> {
        let file = PathBuf::from("objects").join(digest.as_str());

        self.storage.write(file, content)
    }

    /// Writes each object once, deduplicating by digest, and verifies every
    /// digest against its content before storing it.
    pub fn save_objects(&self, objects: Vec<Object>) -> Result<(), Error> {
        let mut seen = std::collections::BTreeSet::new();

        for obj in objects {
            if !seen.insert(obj.digest.clone()) {
                continue;
            }

            let actual = Digest::of(&obj.content);
            if actual != obj.digest {
                return Err(Error::DigestMismatch(obj.digest.to_string()));
            }

            if !self.has_object(&obj.digest)? {
                self.save_object(obj.digest, &obj.content)?;
            }
        }

        Ok(())
    }

    pub fn get_object(&self, digest: &Digest) -> Result<Vec<u8>, Error> {
        let file = PathBuf::from("objects").join(digest.as_str());

        self.storage.read(file)
    }

    pub fn has_object(&self, digest: &Digest) -> Result<bool, Error> {
        match self.get_object(digest) {
            Ok(_) => Ok(true),
            Err(Error::IO(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Re-hashes every stored object and returns the digests whose content
    /// does not match their key. An empty result means the store is sound.
    pub fn verify(&self) -> Result<Vec<Digest>, Error> {
        let mut corrupt = Vec::new();

        for name in self.list_or_empty(PathBuf::from("objects"))? {
            let digest = match Digest::from_str(&name) {
                Ok(d) => d,
                Err(_) => continue,
            };

            let content = self.get_object(&digest)?;

            if Digest::of(&content) != digest {
                corrupt.push(digest);
            }
        }

        Ok(corrupt)
    }

    /// Deletes stored objects that no book references. Objects are
    /// content-addressed and shared between books, so an object survives as
    /// long as any asset manifest still points at it.
    pub fn gc(&self) -> Result<usize, Error> {
        let mut referenced = std::collections::BTreeSet::new();

        for entry in self.list_or_empty(PathBuf::from("books"))? {
            if !entry.ends_with('/') {
                continue;
            }

            let book_dir = entry.trim_end_matches('/').to_string();
            let volumes_dir = PathBuf::from("books").join(&book_dir).join("volumes");

            for vol_entry in self.list_or_empty(volumes_dir.clone())?.iter() {
                if !vol_entry.ends_with('/') {
                    continue;
                }

                let assets_file = volumes_dir
                    .join(vol_entry.trim_end_matches('/'))
                    .join("assets.json");

                if let Ok(json) = self.storage.read(assets_file)
                    && let Ok(assets) = serde_json::from_slice::<AssetManifest>(&json) {
                        referenced.extend(assets.digests());
                    }
            }
        }

        let mut removed = 0;

        for name in self.list_or_empty(PathBuf::from("objects"))? {
            if let Ok(digest) = Digest::from_str(&name)
                && !referenced.contains(&digest) {
                    self.storage
                        .delete(PathBuf::from("objects").join(digest.as_str()))?;
                    removed += 1;
                }
        }

        Ok(removed)
    }

    // -- Import & search -----------------------------------------------------

    pub fn import(&self, bundle: ImportBundle) -> Result<(), Error> {
        self.save_objects(bundle.objects)?;

        self.save_book(bundle.book.clone())?;
        self.save_volume(bundle.book.id, bundle.volume.clone())?;
        self.save_assets(bundle.book.id, bundle.volume.id, bundle.assets)?;
        self.save_contents(bundle.book.id, bundle.volume.id, bundle.contents)?;

        Ok(())
    }

    /// Case-insensitive substring search across all chapter contents.
    pub fn search(&self, term: &str) -> Result<Vec<SearchHit>, Error> {
        let needle = term.to_lowercase();

        if needle.is_empty() {
            return Ok(Vec::new());
        }

        let mut hits = Vec::new();

        'books: for summary in self.list_books(&BookQuery::default())? {
            for entry in self.list_volumes(summary.id)?.iter() {
                let contents = self.get_contents(summary.id, entry.id)?;

                for (href, content) in contents.iter() {
                    let text = String::from_utf8_lossy(content).to_lowercase();

                    let Some(idx) = text.find(&needle) else {
                        continue;
                    };

                    let start = idx.saturating_sub(SEARCH_SNIPPET / 2);
                    let end = (idx + needle.len() + SEARCH_SNIPPET / 2).min(text.len());

                    hits.push(SearchHit {
                        book_id: summary.id,
                        book_title: summary.title.clone(),
                        volume_id: entry.id,
                        chapter_href: href.clone(),
                        snippet: text[start..end].trim().to_string(),
                    });

                    if hits.len() >= SEARCH_MAX_HITS {
                        break 'books;
                    }
                }
            }
        }

        Ok(hits)
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
