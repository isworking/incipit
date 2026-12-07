use std::path::PathBuf;

use ath_core::library::{BookIndex, Library};
use ath_core::model::book::BookManifest;
use ath_core::storage::{Storage, fs::FsStorage};

fn temp_library() -> (Library, PathBuf) {
    let path = std::env::temp_dir().join(format!("ath-core-test-{}", uuid::Uuid::new_v4()));

    let library = Library::open(std::sync::Arc::new(FsStorage::new(path.clone())));

    (library, path)
}

#[test]
fn saves_and_lists_books() {
    let (library, path) = temp_library();

    let mut manifest = BookManifest::new("The Odyssey".to_string());

    library.save_book(manifest.clone()).unwrap();

    let books = library.list_books().unwrap();

    assert_eq!(books.len(), 1);
    assert_eq!(books[0].id, manifest.id);
    assert_eq!(books[0].title, "The Odyssey");

    // Saving again updates the existing entry instead of duplicating it.
    library.save_book(manifest).unwrap();

    assert_eq!(library.list_books().unwrap().len(), 1);

    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn deletes_book_and_updates_index() {
    let (library, path) = temp_library();

    let manifest = BookManifest::new("The Odyssey".to_string());

    library.save_book(manifest.clone()).unwrap();
    assert_eq!(library.list_books().unwrap().len(), 1);

    library.delete_book(manifest.id).unwrap();

    assert_eq!(library.list_books().unwrap().len(), 0);

    // The book directory itself is gone.
    let book_dir = path.join("books").join(manifest.id.to_string());
    assert!(!book_dir.exists());

    // Deleting an unknown book is a no-op, not an error.
    library.delete_book(manifest.id).unwrap();

    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn index_roundtrips() {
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

    std::fs::remove_dir_all(path).unwrap();
}
