use std::path::PathBuf;
use std::sync::Arc;

use ath_core::library::{BookIndex, BookQuery, Library, SortKey};
use ath_core::model::book::BookManifest;
use ath_core::model::user::{ReadingStatus, UserData};
use ath_core::storage::Storage;
use ath_core::storage::fs::FsStorage;

fn temp_library() -> (Library, PathBuf) {
    let path = std::env::temp_dir().join(format!("ath-core-test-{}", uuid::Uuid::new_v4()));

    let library = Library::open(Arc::new(FsStorage::new(path.clone()))).unwrap();

    (library, path)
}

#[test]
fn saves_and_lists_books() {
    let (library, path) = temp_library();

    let manifest = BookManifest::new("The Odyssey".to_string());

    library.save_book(manifest.clone()).unwrap();

    let books = library.list_books(&BookQuery::default()).unwrap();

    assert_eq!(books.len(), 1);
    assert_eq!(books[0].id, manifest.id);
    assert_eq!(books[0].title, "The Odyssey");

    // Saving again updates the existing entry instead of duplicating it.
    library.save_book(manifest).unwrap();

    assert_eq!(library.list_books(&BookQuery::default()).unwrap().len(), 1);

    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn deletes_book_and_updates_index() {
    let (library, path) = temp_library();

    let manifest = BookManifest::new("The Odyssey".to_string());

    library.save_book(manifest.clone()).unwrap();
    assert_eq!(library.list_books(&BookQuery::default()).unwrap().len(), 1);

    library.delete_book(manifest.id).unwrap();

    assert_eq!(library.list_books(&BookQuery::default()).unwrap().len(), 0);

    let book_dir = path.join("books").join(manifest.id.to_string());
    assert!(!book_dir.exists());

    // Deleting an unknown book is a no-op, not an error.
    library.delete_book(manifest.id).unwrap();

    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn index_roundtrips_and_rebuilds() {
    let (library, path) = temp_library();

    library.save_book(BookManifest::new("A".to_string())).unwrap();
    library.save_book(BookManifest::new("B".to_string())).unwrap();

    let raw = library
        .storage
        .read(PathBuf::from("books").join("index.json"))
        .unwrap();

    let index: BookIndex = serde_json::from_slice(&raw).unwrap();

    assert_eq!(index.version, 1);
    assert_eq!(index.books.len(), 2);

    // The index is derived: destroying it is recoverable.
    library
        .storage
        .delete(PathBuf::from("books").join("index.json"))
        .unwrap();

    let count = library.rebuild_index().unwrap();
    assert_eq!(count, 2);

    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn queries_filter_and_sort() {
    let (library, path) = temp_library();

    let mut a = BookManifest::new("Dune".to_string());
    a.series = Some(ath_core::model::book::SeriesRef::new("Dune Chronicles".into(), Some(1.0)));
    a.tags = vec!["sci-fi".into()];
    a.authors = vec![ath_core::model::book::Author::new("Frank Herbert".into())];

    let mut b = BookManifest::new("Hyperion".to_string());
    b.tags = vec!["sci-fi".into()];
    b.authors = vec![ath_core::model::book::Author::new("Dan Simmons".into())];

    library.save_book(a).unwrap();
    library.save_book(b).unwrap();

    let all = library.list_books(&BookQuery::default()).unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].title, "Dune"); // sorted by sort title

    let by_author = library
        .list_books(&BookQuery {
            author: Some("herbert".into()),
            ..BookQuery::default()
        })
        .unwrap();
    assert_eq!(by_author.len(), 1);
    assert_eq!(by_author[0].title, "Dune");

    let by_series = library
        .list_books(&BookQuery {
            series: Some("dune chronicles".into()),
            ..BookQuery::default()
        })
        .unwrap();
    assert_eq!(by_series.len(), 1);

    let by_tag = library
        .list_books(&BookQuery {
            tag: Some("sci-fi".into()),
            sort: Some(SortKey::Title),
            limit: Some(1),
            ..BookQuery::default()
        })
        .unwrap();
    assert_eq!(by_tag.len(), 1);
    assert_eq!(by_tag[0].title, "Dune");

    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn user_data_is_separate_from_manifest() {
    let (library, path) = temp_library();

    let manifest = BookManifest::new("Dune".to_string());
    library.save_book(manifest.clone()).unwrap();

    // Default user data for a fresh book.
    let fresh = library.get_user_data(manifest.id).unwrap();
    assert_eq!(fresh.rating, None);

    let mut data = UserData::new();
    data.rating = Some(5);
    data.collections = vec!["to-read".into()];
    data.reading_status = Some(ReadingStatus::Reading);
    library.save_user_data(manifest.id, data).unwrap();

    let loaded = library.get_user_data(manifest.id).unwrap();
    assert_eq!(loaded.rating, Some(5));
    assert_eq!(loaded.reading_status, Some(ReadingStatus::Reading));

    // The manifest itself is untouched.
    let book = library.get_book(manifest.id).unwrap();
    assert_eq!(book.title, "Dune");

    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn object_store_verifies_and_gcs() {
    let (library, path) = temp_library();

    let digest = ath_core::digest::Digest::of(b"cover bytes");

    library.save_object(digest.clone(), b"cover bytes").unwrap();

    assert!(library.has_object(&digest).unwrap());
    assert_eq!(library.get_object(&digest).unwrap(), b"cover bytes");
    assert!(library.verify().unwrap().is_empty());

    // A book that references the cover digest keeps it alive through gc.
    use ath_core::epub::parser::ImportBundle;
    use ath_core::model::asset::{AssetManifest, Contents};
    use ath_core::model::volume::{ChapterEntry, VolumeManifest};

    let book = BookManifest::new("Dune".to_string());
    let mut volume = VolumeManifest::new("Dune".to_string(), None, None);
    volume.add_chapter(ChapterEntry::new("One".into(), "ch1.xhtml".into()));

    let mut assets = AssetManifest::new();
    let cover_digest = assets.add_asset("cover.jpg".into(), b"cover bytes", "image/jpeg".into());
    assert_eq!(cover_digest, digest);

    let mut contents = Contents::new();
    contents.insert("ch1.xhtml".into(), b"<p>text</p>".to_vec());

    library
        .import(ImportBundle {
            book: book.clone(),
            volume,
            assets,
            contents,
            objects: Vec::new(),
            warnings: Vec::new(),
        })
        .unwrap();

    // Unreferenced objects are collected.
    let orphan = ath_core::digest::Digest::of(b"orphan");
    library.save_object(orphan.clone(), b"orphan").unwrap();

    let removed = library.gc().unwrap();
    assert_eq!(removed, 1);
    assert!(!library.has_object(&orphan).unwrap());
    assert!(library.has_object(&digest).unwrap());

    // Corruption is detected.
    library
        .storage
        .write(PathBuf::from("objects").join(digest.as_str()), b"tampered")
        .unwrap();

    let corrupt = library.verify().unwrap();
    assert_eq!(corrupt, vec![digest.clone()]);

    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn search_finds_chapter_text() {
    let (library, path) = temp_library();

    use ath_core::epub::parser::ImportBundle;
    use ath_core::model::asset::{AssetManifest, Contents};
    use ath_core::model::volume::{ChapterEntry, VolumeManifest};

    let book = BookManifest::new("Dune".to_string());
    let mut volume = VolumeManifest::new("Dune".to_string(), None, None);
    volume.add_chapter(ChapterEntry::new("Chapter One".into(), "ch1.xhtml".into()));

    let mut contents = Contents::new();
    contents.insert("ch1.xhtml".into(), b"<p>the spice must flow</p>".to_vec());

    library.import(ImportBundle {
        book: book.clone(),
        volume,
        assets: AssetManifest::new(),
        contents,
        objects: Vec::new(),
        warnings: Vec::new(),
    }).unwrap();

    let hits = library.search("spice").unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].book_id, book.id);
    assert!(hits[0].snippet.contains("spice"));

    assert!(library.search("").unwrap().is_empty());
    assert!(library.search("no-such-term").unwrap().is_empty());

    std::fs::remove_dir_all(path).unwrap();
}
