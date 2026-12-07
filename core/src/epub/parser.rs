use std::{collections::HashMap, fs::File, io::Read, path::Path};
use std::collections::BTreeMap;

use quick_xml::{Reader, events::Event};
use zip::ZipArchive;

use crate::{
    digest::Digest,
    epub::{
        container::find_opf,
        href::{rel_to_opf, resolve, resolve_no_decode},
        models::{EpubAsset, EpubBook, EpubChapter},
        cfi, opf::{OpfDocument, parse_opf},
        encryption, smil::{parse_smil, Overlay},
        toc::{parse_ncx, parse_nav, title_map},
    },
    error::Error,
    model::{
        asset::{AssetManifest, Contents},
        book::{BookManifest, SeriesRef},
        volume::{ChapterEntry, VolumeManifest},
    },
};

pub struct Object {
    pub digest: Digest,
    pub content: Vec<u8>,
}

pub struct ImportBundle {
    pub book: BookManifest,
    pub volume: VolumeManifest,
    pub assets: AssetManifest,
    pub contents: Contents,
    pub objects: Vec<Object>,

    /// Everything the importer had to guess, skip or repair. A successful
    /// import with an empty list means the EPUB was clean; a successful
    /// import with warnings means data was salvaged.
    pub warnings: Vec<String>,
}

/// Reads one zip entry. Missing and unreadable entries become
/// `Error::MissingEntry` / propagated IO errors rather than panics.
fn read_zip_entry(zip: &mut ZipArchive<File>, path: &str) -> Result<Vec<u8>, Error> {
    let mut data = Vec::new();

    match zip.by_name(path) {
        Ok(mut entry) => {
            entry.read_to_end(&mut data)?;
            Ok(data)
        }

        Err(zip::result::ZipError::FileNotFound) => Err(Error::MissingEntry(path.to_string())),

        Err(e) => Err(e.into()),
    }
}

fn is_xhtml(media_type: &str) -> bool {
    media_type.contains("html")
}

/// Reads the zip entry for an href, tolerating the two conventions found in
/// the wild: decoded entry names (the common case) and entry names that
/// keep the percent-encoding of the OPF href.
fn read_href(zip: &mut ZipArchive<File>, opf_dir: &str, href: &str) -> Result<Vec<u8>, Error> {
    let decoded = resolve(opf_dir, href);

    match read_zip_entry(zip, &decoded) {
        Ok(bytes) => Ok(bytes),

        Err(Error::MissingEntry(_)) => {
            let raw = resolve_no_decode(opf_dir, href);

            if raw == decoded {
                Err(Error::MissingEntry(decoded))
            } else {
                read_zip_entry(zip, &raw)
            }
        }

        Err(e) => Err(e),
    }
}

/// Best-effort chapter title: the text of the first `h1`–`h3` element.
/// Any XML error means "no title found", never a hard failure.
pub fn get_chapter_title(content: &[u8]) -> Option<String> {
    let mut reader = Reader::from_reader(content);

    let mut buf = Vec::new();
    let mut depth = 0usize;
    let mut text = String::new();

    loop {
        buf.clear();

        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = e.name().as_ref().to_vec();

                if [b"h1", b"h2", b"h3"].iter().any(|h| name.ends_with(*h)) {
                    depth += 1;
                }
            }

            Ok(Event::Text(ref e)) if depth > 0 => {
                if let Ok(t) = e.decode() {
                    // Keep inner whitespace; nested markup inside a heading
                    // (e.g. <h2>Chapter <em>One</em></h2>) must not fuse words.
                    text.push_str(&t);
                }
            }

            Ok(Event::End(ref e)) => {
                let name = e.name().as_ref().to_vec();

                if [b"h1", b"h2", b"h3"].iter().any(|h| name.ends_with(*h)) {
                    depth = depth.saturating_sub(1);

                    if depth == 0 && !text.trim().is_empty() {
                        return Some(text.trim().to_string());
                    }
                }
            }

            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }

    if text.trim().is_empty() {
        None
    } else {
        Some(text.trim().to_string())
    }
}

/// Filename without extension, used for fallback titles.
fn file_stem(path: &str) -> String {
    Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

/// Sort title: lowercase with a leading article removed.
fn compute_sort_title(title: &str) -> String {
    let lower = title.trim().to_lowercase();

    for article in ["the ", "a ", "an "] {
        if let Some(rest) = lower.strip_prefix(article) {
            return rest.to_string();
        }
    }

    lower
}

fn scan_for_opf(zip: &ZipArchive<File>) -> Option<String> {
    let mut names: Vec<String> = zip.file_names().map(|n| n.to_owned()).collect();
    names.sort();

    names
        .into_iter()
        .find(|n| n.to_lowercase().ends_with(".opf"))
}

fn guess_media_type(path: &str) -> String {
    let ext = Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "xhtml" | "html" | "htm" => "application/xhtml+xml",
        "css" => "text/css",
        "js" => "text/javascript",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "webp" => "image/webp",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ncx" => "application/x-dtbncx+xml",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        _ => "application/octet-stream",
    }
    .to_string()
}

/// A (package-relative path, media type) pair.
type ListingEntry = (String, String);

/// Falls back to deriving a book from raw zip entries when no usable OPF
/// exists: XHTML files become chapters (in path order), everything else
/// becomes an asset.
fn derive_from_listing(zip: &mut ZipArchive<File>) -> (Vec<ListingEntry>, Vec<ListingEntry>) {
    let mut names: Vec<String> = zip
        .file_names()
        .map(|n| n.to_owned())
        .filter(|n| n != "mimetype" && !n.starts_with("META-INF/"))
        .collect();

    names.sort();

    let mut chapters = Vec::new();
    let mut assets = Vec::new();

    for name in names {
        let media = guess_media_type(&name);

        if is_xhtml(&media) {
            chapters.push((name, media));
        } else {
            assets.push((name, media));
        }
    }

    (chapters, assets)
}

/// Parses an EPUB into an `EpubBook`. Tolerant: recovers from missing
/// container.xml, unparseable OPFs and empty spines; `warnings` records
/// every repair. `source_name` backs the title fallback.
pub fn parse_epub_with_warnings(
    zip: &mut ZipArchive<File>,
    source_name: Option<&str>,
) -> Result<(EpubBook, Vec<String>), Error> {
    let mut warnings = Vec::new();

    // --- Locate the OPF ----------------------------------------------------

    let opf_path = match read_zip_entry(zip, "META-INF/container.xml") {
        Ok(xml) => find_opf(&xml).ok().or_else(|| {
            warnings.push(
                "container.xml had no usable rootfile; scanned the archive for an OPF"
                    .to_string(),
            );
            scan_for_opf(zip)
        }),

        Err(_) => {
            warnings.push("META-INF/container.xml missing; scanned the archive for an OPF".to_string());
            scan_for_opf(zip)
        }
    };

    let Some(opf_path) = opf_path else {
        return Err(Error::OpfNotFound);
    };

    let opf_dir = file_dir(&opf_path);

    // --- Parse the OPF -----------------------------------------------------

    let opf: OpfDocument = match read_zip_entry(zip, &opf_path) {
        Ok(xml) => match parse_opf(&xml) {
            Ok(opf) => opf,
            Err(e) => {
                warnings.push(format!("OPF unparseable ({e}); deriving structure from the archive"));
                OpfDocument::empty()
            }
        },

        Err(e) => {
            warnings.push(format!("OPF entry unreadable ({e}); deriving structure from the archive"));
            OpfDocument::empty()
        }
    };

    let structure_derived = opf.manifest.is_empty();

    // --- Table of contents -------------------------------------------------

    // Map of OPF-relative href → chapter title, from nav (EPUB 3) or NCX (EPUB 2).
    let mut toc_map: HashMap<String, String> = HashMap::new();

    let nav_item = opf
        .manifest
        .iter()
        .find(|i| i.has_property("nav") && is_xhtml(&i.media_type))
        .map(|i| i.href.clone());

    let ncx_item = opf
        .manifest
        .iter()
        .find(|i| i.media_type == "application/x-dtbncx+xml")
        .map(|i| i.href.clone());

    let had_toc_source = nav_item.is_some() || ncx_item.is_some();

    for (href, parser_name, parse) in [
        (
            nav_item,
            "nav",
            parse_nav as fn(&[u8]) -> Vec<crate::epub::toc::TocEntry>,
        ),
        (ncx_item, "NCX", parse_ncx),
    ] {
        let Some(href) = href else { continue };

        let package_path = resolve(&opf_dir, &href);
        let toc_base = file_dir(&package_path);

        match read_href(zip, &opf_dir, &href) {
            Ok(xml) => {
                let map = title_map(parse(&xml), |h| rel_to_opf(&opf_dir, &resolve(&toc_base, h)));
                toc_map.extend(map);
            }
            Err(e) => warnings.push(format!("{parser_name} entry unreadable ({e}); falling back to headings")),
        }
    }

    if toc_map.is_empty() && had_toc_source {
        warnings.push("table of contents yielded no titles; falling back to headings".to_string());
    }

    // --- Structure ---------------------------------------------------------

    // --- Media overlays (read-aloud) ---------------------------------------

    let mut overlays: HashMap<String, Overlay> = HashMap::new();
    let mut media_overlay_ms: u64 = 0;

    for item in opf.manifest.iter() {
        if item.media_type != "application/smil+xml" {
            continue;
        }

        if let Ok(bytes) = read_href(zip, &opf_dir, &item.href) {
            let overlay = parse_smil(&bytes);

            if overlay.parts > 0 {
                media_overlay_ms += overlay.duration_ms;
                overlays.insert(item.id.clone(), overlay);
            }
        }
    }

    // --- Encryption / DRM ---------------------------------------------------

    let encryption = match read_zip_entry(zip, "META-INF/encryption.xml") {
        Ok(xml) => encryption::parse_encryption(&xml),
        Err(_) => Default::default(),
    };

    if encryption.has_drm() {
        warnings.push(format!(
            "content is encrypted (DRM): {} resource(s) cannot be read",
            encryption.drm_paths().len()
        ));
    }

    let mut chapters: Vec<EpubChapter> = Vec::new();
    let mut assets: Vec<EpubAsset> = Vec::new();

    if structure_derived {
        let (derived_chapters, derived_assets) = derive_from_listing(zip);

        warnings.push(format!(
            "no usable manifest; derived {} chapter(s) and {} asset(s) from the archive listing",
            derived_chapters.len(),
            derived_assets.len()
        ));

        chapters = derived_chapters
            .iter()
            .enumerate()
            .map(|(index, (path, _))| {
                let id = format!("derived-{index}");

                EpubChapter {
                    title: file_stem(path),
                    id: id.clone(),
                    href: rel_to_opf(&opf_dir, path),
                    source_href: path.clone(),
                    cfi: cfi::chapter_cfi(index, &id),
                    linear: true,
                    properties: Vec::new(),
                    overlay: None,
                }
            })
            .collect();

        assets = derived_assets
            .into_iter()
            .enumerate()
            .map(|(index, (path, media))| EpubAsset {
                id: format!("derived-asset-{index}"),
                href: rel_to_opf(&opf_dir, &path),
                source_href: path.clone(),
                media_type: media,
                properties: Vec::new(),
            })
            .collect();
    } else {
        let by_id: HashMap<&str, &crate::epub::opf::OpfManifestItem> = opf
            .manifest
            .iter()
            .map(|i| (i.id.as_str(), i))
            .collect();

        // Chapters come from the spine so reading order is preserved.
        for (spine_index, spine_item) in opf.spine.iter().enumerate() {
            let idref = &spine_item.idref;

            let Some(item) = by_id.get(idref.as_str()) else {
                warnings.push(format!("spine references unknown manifest id '{idref}'; skipped"));
                continue;
            };

            if !is_xhtml(&item.media_type) || item.has_property("nav") {
                continue;
            }

            let package_path = resolve(&opf_dir, &item.href);
            let href = rel_to_opf(&opf_dir, &package_path);

            let title = toc_map
                .get(&href)
                .cloned()
                .or_else(|| {
                    read_href(zip, &opf_dir, &item.href)
                        .ok()
                        .and_then(|bytes| get_chapter_title(&bytes))
                })
                .unwrap_or_else(|| file_stem(&item.href));

            chapters.push(EpubChapter {
                title,
                id: item.id.clone(),
                href,
                source_href: item.href.clone(),
                cfi: cfi::chapter_cfi(spine_index, idref),
                linear: spine_item.linear,
                properties: spine_item.properties.clone(),
                overlay: spine_item
                    .media_overlay
                    .as_deref()
                    .or(item.media_overlay.as_deref())
                    .or(item.media_overlay.as_deref())
                    .and_then(|id| overlays.get(id))
                    .cloned(),
            });
        }

        // A missing or empty spine is common in damaged files: derive
        // chapters from the remaining XHTML manifest items instead.
        if chapters.is_empty() {
            let mut xhtml_items: Vec<&crate::epub::opf::OpfManifestItem> = opf
                .manifest
                .iter()
                .filter(|i| is_xhtml(&i.media_type) && !i.has_property("nav"))
                .collect();

            xhtml_items.sort_by(|a, b| a.href.cmp(&b.href));

            if !xhtml_items.is_empty() {
                warnings.push("spine empty; deriving chapters from manifest XHTML items".to_string());
            }

            for item in xhtml_items {
                let package_path = resolve(&opf_dir, &item.href);

                let title = toc_map
                    .get(&rel_to_opf(&opf_dir, &package_path))
                    .cloned()
                    .unwrap_or_else(|| file_stem(&item.href));

                chapters.push(EpubChapter {
                    title,
                    id: item.id.clone(),
                    href: rel_to_opf(&opf_dir, &package_path),
                    source_href: item.href.clone(),
                    cfi: cfi::chapter_cfi(chapters.len(), &item.id),
                    linear: true,
                    properties: Vec::new(),
                    overlay: item
                        .media_overlay
                        .as_deref()
                        .and_then(|id| overlays.get(id))
                        .cloned(),
                });
            }
        }

        for item in opf.manifest.iter() {
            if is_xhtml(&item.media_type) || item.has_property("nav") {
                continue;
            }

            let package_path = resolve(&opf_dir, &item.href);

            assets.push(EpubAsset {
                id: item.id.clone(),
                href: rel_to_opf(&opf_dir, &package_path),
                source_href: item.href.clone(),
                media_type: item.media_type.clone(),
                properties: item.property_list(),
            });
        }
    }

    let title = if opf.title.is_empty() {
        let fallback = source_name.map(file_stem).unwrap_or_else(|| "Untitled".to_string());

        warnings.push(format!("no title in metadata; using '{fallback}'"));

        fallback
    } else {
        opf.title.clone()
    };

    let guide = opf
        .guide
        .iter()
        .map(|reference| {
            let package_path = resolve(&opf_dir, &reference.href);

            (reference.kind.clone(), rel_to_opf(&opf_dir, &package_path))
        })
        .collect();

    let author = opf.authors.first().map(|a| a.name.clone());

    Ok((
        EpubBook {
            opf_path,
            title,
            title_sort: opf.title_sort.clone(),
            author,
            authors: opf.authors.clone(),
            description: opf.description.clone(),
            language: opf.language.clone(),
            publisher: opf.publisher.clone(),
            published: opf.published.clone(),
            modified: opf.modified.clone(),
            rights: opf.rights.clone(),
            subjects: opf.subjects.clone(),
            series: opf.series.clone(),
            identifiers: opf.identifiers.clone(),
            cover_image: opf.cover_image.as_ref().map(|h| rel_to_opf(&opf_dir, &resolve(&opf_dir, h))),
            chapters,
            assets,
            guide,
            rendition: opf.rendition.clone(),
            accessibility: opf.accessibility.clone(),
            drm: encryption.has_drm(),
            encryption,
            media_overlay_ms: (media_overlay_ms > 0).then_some(media_overlay_ms),
        },
        warnings,
    ))
}

fn file_dir(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    }
}

/// Backwards-compatible strict-ish entry point (still tolerant, drops the
/// warnings).
pub fn parse_epub(zip: &mut ZipArchive<File>) -> Result<EpubBook, Error> {
    parse_epub_with_warnings(zip, None).map(|(book, _)| book)
}

/// Imports an EPUB file into an `ImportBundle`, ready for `Library::import`.
///
/// Damaged metadata, missing entries and broken navigation are salvaged
/// wherever possible and reported as warnings instead of failing the import.
pub fn import_epub(epub_path: impl AsRef<Path>) -> Result<ImportBundle, Error> {
    let path = epub_path.as_ref();
    let source_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned());

    let file = File::open(path)?;
    let mut zip = ZipArchive::new(file)?;

    let (epub, mut warnings) = parse_epub_with_warnings(&mut zip, source_name.as_deref())?;

    let opf_dir = file_dir(&epub.opf_path);

    // --- Assets (and their objects) ----------------------------------------

    let mut assets = AssetManifest::new();
    let mut object_pool: BTreeMap<Digest, Vec<u8>> = BTreeMap::new();

    for asset in epub.assets.iter() {
        let _package_path = resolve(&opf_dir, &asset.href);

        let bytes = match read_href(&mut zip, &opf_dir, &asset.source_href) {
            Ok(bytes) => bytes,
            Err(e) => {
                warnings.push(format!("asset '{}' skipped: {e}", asset.href));
                continue;
            }
        };

        let digest = assets.add_asset(asset.href.clone(), &bytes, asset.media_type.clone());
        object_pool.insert(digest, bytes);
    }

    let cover_image_ref = epub
        .cover_image
        .as_ref()
        .and_then(|href| assets.get_ref(href.clone()));

    // --- Volume & chapters --------------------------------------------------

    let mut volume = VolumeManifest::new(
        epub.title.clone(),
        epub.description.clone(),
        cover_image_ref,
    );

    let mut contents = Contents::new();

    for chapter in epub.chapters.iter() {
        let _package_path = resolve(&opf_dir, &chapter.href);

        let bytes = match read_href(&mut zip, &opf_dir, &chapter.source_href) {
            Ok(bytes) => bytes,
            Err(e) => {
                warnings.push(format!("chapter '{}' skipped: {e}", chapter.href));
                continue;
            }
        };

        volume.add_chapter(ChapterEntry::new(chapter.title.clone(), chapter.href.clone()));
        contents.insert(chapter.href.clone(), bytes);
    }

    // --- Book ---------------------------------------------------------------

    let mut book = BookManifest::from(volume.clone());

    book.title = epub.title.clone();
    book.sort_title = compute_sort_title(&book.title);

    if let Some(author) = epub.author.clone() {
        book.add_author(author);
    }

    book.description = epub.description.clone();
    book.language = epub.language.clone();
    book.publisher = epub.publisher.clone();
    book.published = epub.published.clone();

    if let Some((name, position)) = epub.series.clone() {
        book.series = Some(SeriesRef::new(name, position));
    }

    book.identifiers = epub.identifiers.clone();

    // --- Objects -------------------------------------------------------------

    let objects: Vec<Object> = object_pool
        .into_iter()
        .map(|(digest, content)| Object { digest, content })
        .collect();

    warnings.push(format!(
        "import summary: {} chapter(s), {} asset(s), {} object(s)",
        volume.chapters.len(),
        assets.assets.len(),
        objects.len()
    ));

    Ok(ImportBundle {
        book,
        volume,
        assets,
        contents,
        objects,
        warnings,
    })
}
