use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::sync::Arc;

use ath_core::digest::Digest;
use ath_core::epub::parser::import_epub;
use ath_core::export::export_book;
use ath_core::library::Library;
use ath_core::model::book::IdentifierKind;
use ath_core::storage::fs::FsStorage;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join(format!("ath-core-epub-{}", uuid::Uuid::new_v4()))
}

fn write_zip(path: &PathBuf, entries: Vec<(&str, Vec<u8>)>) {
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

const CONTAINER: &str = r#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

const OPF: &str = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>The Odyssey</dc:title>
    <dc:creator>Homer</dc:creator>
    <dc:language>en</dc:language>
    <dc:publisher>Athenaeum Press</dc:publisher>
    <dc:date>1900</dc:date>
    <dc:identifier opf:scheme="ISBN">9780140268867</dc:identifier>
    <meta name="calibre:series" content="Classics"/>
    <meta name="calibre:series_index" content="2"/>
    <meta name="cover" content="cover-img"/>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ch1" href="text/ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="text/ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="css" href="style.css" media-type="text/css"/>
    <item id="cover-img" href="images/cover%20art.jpg" media-type="image/jpeg"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>
"#;

const NAV: &str = r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><body>
<nav epub:type="toc"><ol>
<li><a href="text/ch1.xhtml">I. Telemachus</a></li>
<li><a href="text/ch2.xhtml">II. The Suitors</a></li>
</ol></nav>
</body></html>"#;

const CH1: &str = r#"<html><body><h1>I. Telemachus</h1><p>Tell me, O muse, of that ingenious hero.</p></body></html>"#;
const CH2: &str = r#"<html><body><p>No heading in this chapter.</p></body></html>"#;

fn good_epub_entries() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("mimetype", b"application/epub+zip".to_vec()),
        ("META-INF/container.xml", CONTAINER.as_bytes().to_vec()),
        ("OEBPS/content.opf", OPF.as_bytes().to_vec()),
        ("OEBPS/nav.xhtml", NAV.as_bytes().to_vec()),
        ("OEBPS/text/ch1.xhtml", CH1.as_bytes().to_vec()),
        ("OEBPS/text/ch2.xhtml", CH2.as_bytes().to_vec()),
        ("OEBPS/style.css", b"body { margin: 0 }".to_vec()),
        ("OEBPS/images/cover%20art.jpg", vec![0xFF, 0xD8, 0xFF, 0xE0]),
    ]
}

#[test]
fn imports_clean_epub_with_full_metadata() {
    let dir = temp_dir();
    let epub = dir.join("odyssey.epub");
    write_zip(&epub, good_epub_entries());

    let bundle = import_epub(&epub).unwrap();

    // A clean EPUB may still carry the summary warning; filter it out.
    let problems: Vec<&String> = bundle
        .warnings
        .iter()
        .filter(|w| !w.starts_with("import summary"))
        .collect();
    assert!(problems.is_empty(), "unexpected warnings: {problems:?}");

    let book = &bundle.book;
    assert_eq!(book.title, "The Odyssey");
    assert_eq!(book.sort_title, "odyssey");
    assert_eq!(book.authors[0].name, "Homer");
    assert_eq!(book.language.as_deref(), Some("en"));
    assert_eq!(book.publisher.as_deref(), Some("Athenaeum Press"));
    assert_eq!(book.published.as_deref(), Some("1900"));
    assert_eq!(book.series.as_ref().unwrap().name, "Classics");
    assert_eq!(book.series.as_ref().unwrap().position, Some(2.0));
    assert_eq!(book.identifiers[0].kind, IdentifierKind::Isbn13);

    // Chapter titles came from the nav TOC, not the h1 hack.
    let chapters: Vec<&str> = bundle.volume.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(chapters, vec!["I. Telemachus", "II. The Suitors"]);

    // Percent-encoded asset hrefs were decoded and normalized.
    let asset = bundle.assets.get_ref("images/cover art.jpg".into()).unwrap();
    assert_eq!(asset.media_type, "image/jpeg");
    assert_eq!(asset.digest, Digest::of(&[0xFF, 0xD8, 0xFF, 0xE0]));

    // Cover resolved through the meta pointer to the decoded asset.
    assert_eq!(
        bundle.volume.cover_image_ref.as_ref().unwrap().digest,
        asset.digest
    );

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn imports_into_library_and_exports_back() {
    let dir = temp_dir();
    let epub = dir.join("odyssey.epub");
    write_zip(&epub, good_epub_entries());

    let library = Library::open(Arc::new(FsStorage::new(dir.clone()))).unwrap();

    let bundle = import_epub(&epub).unwrap();
    let book_id = bundle.book.id;
    library.import(bundle).unwrap();

    let exported = export_book(&library, book_id).unwrap();
    assert_eq!(exported.len(), 1);
    assert_eq!(exported[0].filename, "The-Odyssey.epub");

    // Round-trip: the exported EPUB imports to the same book.
    let roundtrip_path = dir.join("roundtrip.epub");
    std::fs::write(&roundtrip_path, &exported[0].data).unwrap();

    let again = import_epub(&roundtrip_path).unwrap();
    assert_eq!(again.book.title, "The Odyssey");
    assert_eq!(again.book.authors[0].name, "Homer");

    let titles: Vec<&str> = again.volume.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, vec!["I. Telemachus", "II. The Suitors"]);

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn imports_broken_epubs_with_warnings() {
    let dir = temp_dir();

    // Broken EPUB: no container.xml, OPF at the root, one chapter file
    // missing, one asset unreadable, malformed nav document, no title.
    let broken_opf = r#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:creator>Unknown Author</dc:creator>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="missing" href="gone.css" media-type="text/css"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
    <itemref idref="ghost"/>
  </spine>
</package>
"#;

    let entries = vec![
        ("mimetype", b"application/epub+zip".to_vec()),
        ("book.opf", broken_opf.as_bytes().to_vec()),
        ("nav.xhtml", b"<html><nav><<broken".to_vec()),
        ("ch1.xhtml", b"<html><body><h1>Salvaged Chapter</h1><p>ok</p></body></html>".to_vec()),
    ];

    let epub = dir.join("Broken Book.epub");
    write_zip(&epub, entries);

    let bundle = import_epub(&epub).unwrap();

    // It did not fail — it salvaged.
    assert_eq!(bundle.book.title, "Broken Book"); // fallback from filename
    assert_eq!(bundle.book.authors[0].name, "Unknown Author");

    let titles: Vec<&str> = bundle.volume.chapters.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, vec!["Salvaged Chapter"]);

    // Missing chapter file, unknown spine id, missing asset, broken nav:
    // all reported, none fatal.
    let joined = bundle.warnings.join("\n");
    assert!(joined.contains("container.xml missing"));
    assert!(joined.contains("chapter 'ch2.xhtml' skipped"));
    assert!(joined.contains("unknown manifest id 'ghost'"));
    assert!(joined.contains("asset 'gone.css' skipped"));
    assert!(joined.contains("table of contents yielded no titles"));

    std::fs::remove_dir_all(dir).unwrap();
}
