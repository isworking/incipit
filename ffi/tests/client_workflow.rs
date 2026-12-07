//! End-to-end smoke test over the FFI surface: everything a client does on
//! first run — import, list, search, read/write user data, export, delete.

use std::io::Write;
use std::path::PathBuf;

use incipit_ffi::{BookSummaryRecord, FfiError, IncipitLibrary};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join(format!("incipit-ffi-{}", uuid::Uuid::new_v4()))
}

fn write_epub(path: &PathBuf, entries: Vec<(&str, Vec<u8>)>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();

    let file = std::fs::File::create(path).unwrap();
    let mut zip = ZipWriter::new(file);

    for (name, data) in entries {
        let options = if name == "mimetype" {
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
        } else {
            SimpleFileOptions::default()
        };

        zip.start_file(name, options).unwrap();
        zip.write_all(&data).unwrap();
    }

    zip.finish().unwrap();
}

fn sample_epub(dir: &PathBuf) -> PathBuf {
    let epub = dir.join("sample.epub");

    write_epub(
        &epub,
        vec![
            ("mimetype", b"application/epub+zip".to_vec()),
            (
                "META-INF/container.xml",
                br#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>"#
                    .to_vec(),
            ),
            (
                "OEBPS/content.opf",
                br#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>The Odyssey</dc:title>
    <dc:creator>Homer</dc:creator>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine><itemref idref="ch1"/></spine>
</package>"#
                    .to_vec(),
            ),
            (
                "OEBPS/nav.xhtml",
                br#"<html xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol><li><a href="text/ch1.xhtml">I. Telemachus</a></li></ol></nav></body></html>"#
                    .to_vec(),
            ),
            (
                "OEBPS/text/ch1.xhtml",
                br#"<html><body><h1>I. Telemachus</h1><p>Tell me, O muse.</p></body></html>"#
                    .to_vec(),
            ),
        ],
    );

    epub
}

#[test]
fn full_client_workflow() {
    let dir = temp_dir();
    let library = IncipitLibrary::open(dir.join("library").to_string_lossy().into_owned()).unwrap();

    // Import.
    let result = library
        .import_epub(sample_epub(&dir).to_string_lossy().into_owned())
        .unwrap();

    assert_eq!(result.title, "The Odyssey");

    // List.
    let books: Vec<BookSummaryRecord> = library.list_books(None, None, None).unwrap();
    assert_eq!(books.len(), 1);
    assert_eq!(books[0].title, "The Odyssey");
    assert_eq!(books[0].authors, vec!["Homer"]);

    // Filtered list finds nothing under a different author.
    assert!(library.list_books(Some("Austen".into()), None, None).unwrap().is_empty());

    // Manifest crosses as JSON.
    let manifest = library.get_book(books[0].id.clone()).unwrap();
    assert!(manifest.contains("\"version\":2"));

    // Search.
    let hits = library.search("muse".to_string()).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].book_id, books[0].id);

    // User data round-trip.
    let fresh = library.get_user_data(books[0].id.clone()).unwrap();
    assert!(fresh.contains("\"version\":1"));

    let updated = r#"{ "version": 1, "rating": 5, "collections": ["to-read"],
        "reading_status": "reading", "progress": null, "last_opened_at": null }"#;
    library
        .save_user_data(books[0].id.clone(), updated.to_string())
        .unwrap();

    assert!(library
        .get_user_data(books[0].id.clone())
        .unwrap()
        .contains("\"rating\":5"));

    // Export.
    let export = library
        .export_book(books[0].id.clone(), dir.join("export").to_string_lossy().into_owned())
        .unwrap();
    assert_eq!(export.files.len(), 1);
    assert!(std::path::Path::new(&export.files[0]).exists());

    // Bad id is a clean error, not a panic.
    match library.get_book("not-a-uuid".to_string()) {
        Err(FfiError::Invalid(_)) => {}
        other => panic!("expected Invalid, got {other:?}"),
    }

    // Delete.
    library.delete_book(books[0].id.clone()).unwrap();
    assert!(library.list_books(None, None, None).unwrap().is_empty());

    std::fs::remove_dir_all(dir).unwrap();
}
