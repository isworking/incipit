//! Export: library → EPUB. The format's anti-lock-in guarantee — every
//! book stored in a library can leave again as a standards-compliant
//! EPUB, byte-for-byte rebuildable from stored objects.

use std::io::{Cursor, Write};

use uuid::Uuid;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::{
    error::Error,
    library::Library,
    model::{
        asset::AssetManifest,
        book::BookManifest,
        volume::VolumeManifest,
    },
};

pub struct ExportedEpub {
    pub volume_title: String,
    pub filename: String,
    pub data: Vec<u8>,
}

/// Exports every volume of a book as its own EPUB file (a multi-volume
/// book yields multiple files, in volume order).
pub fn export_book(library: &Library, book_id: Uuid) -> Result<Vec<ExportedEpub>, Error> {
    let book = library.get_book(book_id)?;

    let mut out = Vec::new();

    for entry in book.volumes.iter() {
        let volume = library.get_volume(book_id, entry.id)?;
        let assets = match library.get_assets(book_id, entry.id) {
            Ok(a) => a,
            Err(Error::IO(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                crate::model::asset::AssetManifest::new()
            }
            Err(e) => return Err(e),
        };
        let contents = library.get_contents(book_id, entry.id)?;

        let data = build_epub(library, &book, &volume, &assets, &contents)?;

        let mut filename = sanitize_filename(&book.title);

        if book.volumes.len() > 1
            && let Some(number) = entry.volume_number {
                filename.push_str(&format!(" - Vol {}", number));
            }

        filename.push_str(".epub");

        out.push(ExportedEpub {
            volume_title: volume.title.clone(),
            filename,
            data,
        });
    }

    Ok(out)
}

fn build_epub(
    library: &Library,
    book: &BookManifest,
    volume: &VolumeManifest,
    assets: &AssetManifest,
    contents: &crate::model::asset::Contents,
) -> Result<Vec<u8>, Error> {
    let cursor = Cursor::new(Vec::new());
    let mut zip = ZipWriter::new(cursor);

    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default();

    // mimetype must be the first, uncompressed entry.
    zip.start_file("mimetype", stored)?;
    zip.write_all(b"application/epub+zip")?;

    zip.start_file("META-INF/container.xml", deflated)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#,
    )?;

    zip.start_file("OEBPS/content.opf", deflated)?;
    zip.write_all(build_opf(book, volume, assets)?.as_bytes())?;

    if !volume.chapters.is_empty() {
        zip.start_file("OEBPS/nav.xhtml", deflated)?;
        zip.write_all(build_nav(volume)?.as_bytes())?;
    }

    for (href, content) in contents.iter() {
        zip.start_file(format!("OEBPS/{}", href), deflated)?;
        zip.write_all(content)?;
    }

    for (file, asset_ref) in assets.assets.iter() {
        let object = library.get_object(&asset_ref.digest)?;

        zip.start_file(format!("OEBPS/{}", file), deflated)?;
        zip.write_all(&object)?;
    }

    Ok(zip.finish()?.into_inner())
}

fn build_opf(book: &BookManifest, volume: &VolumeManifest, assets: &AssetManifest) -> Result<String, Error> {
    let mut opf = String::new();

    opf.push_str(r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    opf.push_str("\n<package version=\"3.0\" xmlns=\"http://www.idpf.org/2007/opf\">\n");

    opf.push_str("  <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n");
    opf.push_str(&format!(
        "    <dc:title>{}</dc:title>\n",
        xml_escape(&book.title)
    ));

    for author in book.authors.iter() {
        opf.push_str(&format!(
            "    <dc:creator>{}</dc:creator>\n",
            xml_escape(&author.name)
        ));
    }

    if let Some(language) = &book.language {
        opf.push_str(&format!(
            "    <dc:language>{}</dc:language>\n",
            xml_escape(language)
        ));
    }

    if let Some(publisher) = &book.publisher {
        opf.push_str(&format!(
            "    <dc:publisher>{}</dc:publisher>\n",
            xml_escape(publisher)
        ));
    }

    if let Some(published) = &book.published {
        opf.push_str(&format!(
            "    <dc:date>{}</dc:date>\n",
            xml_escape(published)
        ));
    }

    if let Some(description) = &book.description {
        opf.push_str(&format!(
            "    <dc:description>{}</dc:description>\n",
            xml_escape(description)
        ));
    }

    opf.push_str(&format!(
        "    <dc:identifier>urn:uuid:{}</dc:identifier>\n",
        book.id
    ));

    if let Some(series) = &book.series {
        opf.push_str(&format!(
            "    <meta name=\"calibre:series\" content=\"{}\"/>\n",
            xml_escape(&series.name)
        ));

        if let Some(position) = series.position {
            opf.push_str(&format!(
                "    <meta name=\"calibre:series_index\" content=\"{}\"/>\n",
                position
            ));
        }
    }

    opf.push_str("  </metadata>\n");

    opf.push_str("  <manifest>\n");

    if !volume.chapters.is_empty() {
        opf.push_str(
            "    <item id=\"nav\" href=\"nav.xhtml\" media-type=\"application/xhtml+xml\" properties=\"nav\"/>\n",
        );
    }

    for (i, chapter) in volume.chapters.iter().enumerate() {
        opf.push_str(&format!(
            "    <item id=\"c{}\" href=\"{}\" media-type=\"application/xhtml+xml\"/>\n",
            i,
            xml_attr(&chapter.href)
        ));
    }

    for (i, (file, asset_ref)) in assets.assets.iter().enumerate() {
        opf.push_str(&format!(
            "    <item id=\"a{}\" href=\"{}\" media-type=\"{}\"/>\n",
            i,
            xml_attr(file),
            xml_attr(&asset_ref.media_type)
        ));
    }

    opf.push_str("  </manifest>\n");
    opf.push_str("  <spine>\n");

    for (i, _) in volume.chapters.iter().enumerate() {
        opf.push_str(&format!("    <itemref idref=\"c{}\"/>\n", i));
    }

    opf.push_str("  </spine>\n");
    opf.push_str("</package>\n");

    Ok(opf)
}

fn build_nav(volume: &VolumeManifest) -> Result<String, Error> {
    let mut nav = String::new();

    nav.push_str(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
  <head><title>Contents</title></head>
  <body>
    <nav epub:type="toc">
      <ol>
"#,
    );

    for chapter in volume.chapters.iter() {
        nav.push_str(&format!(
            "        <li><a href=\"{}\">{}</a></li>\n",
            xml_attr(&chapter.href),
            xml_escape(&chapter.title)
        ));
    }

    nav.push_str("      </ol>\n    </nav>\n  </body>\n</html>\n");

    Ok(nav)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn xml_attr(s: &str) -> String {
    xml_escape(s).replace('"', "&quot;")
}

fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();

    cleaned.trim().replace(' ', "-")
}
