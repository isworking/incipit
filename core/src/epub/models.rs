use crate::epub::{
    encryption::EncryptionIndex,
    opf::{Accessibility, Author, Rendition},
    smil::Overlay,
};

#[derive(Debug)]
pub struct EpubBook {
    /// Full-path of the OPF inside the EPUB, e.g. `OEBPS/content.opf`.
    pub opf_path: String,

    pub title: String,
    /// Sort form, from a `file-as` refinement or `calibre:title_sort`.
    pub title_sort: Option<String>,
    /// First creator, kept for the simple API.
    pub author: Option<String>,
    pub authors: Vec<Author>,
    pub description: Option<String>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub published: Option<String>,
    pub modified: Option<String>,
    pub rights: Option<String>,
    pub subjects: Vec<String>,
    pub series: Option<(String, Option<f64>)>,

    pub identifiers: Vec<crate::model::book::Identifier>,

    /// OPF-relative href of the cover image, if any.
    pub cover_image: Option<String>,

    pub chapters: Vec<EpubChapter>,
    pub assets: Vec<EpubAsset>,

    /// `<guide>` references from EPUB 2 (type, resolved href).
    pub guide: Vec<(String, String)>,

    pub rendition: Rendition,
    pub accessibility: Accessibility,

    /// What `META-INF/encryption.xml` protects.
    pub encryption: EncryptionIndex,
    /// True when the content itself is encrypted (DRM), not just fonts.
    pub drm: bool,
    /// Total media-overlay duration across all chapters, in milliseconds.
    pub media_overlay_ms: Option<u64>,
}

impl EpubBook {
    /// Fixed-layout ("pre-paginated") books cannot be reflowed: the client
    /// must render each spine item at its declared viewport.
    pub fn is_fixed_layout(&self) -> bool {
        self.rendition.is_fixed_layout()
    }

    pub fn is_readable(&self) -> bool {
        !self.drm
    }
}

#[derive(Debug)]
pub struct EpubChapter {
    pub title: String,

    /// Manifest id of the spine item (`idref`).
    pub id: String,

    /// Canonical, decoded, volume-root-relative path (the storage key).
    pub href: String,

    /// The raw href exactly as found in the OPF, for reading from the zip
    /// (which may store entry names in either encoded or decoded form).
    pub source_href: String,

    /// Chapter-level EPUB CFI, stable across re-imports.
    pub cfi: String,

    /// `linear="no"` spine items are auxiliary (footnotes, answers).
    pub linear: bool,

    /// Spine item properties, e.g. `page-spread-left`, `rendition:layout-pre-paginated`.
    pub properties: Vec<String>,

    /// Media overlay (read-aloud) timing for this chapter.
    pub overlay: Option<Overlay>,
}

impl EpubChapter {
    pub fn is_page_spread_left(&self) -> bool {
        self.properties.iter().any(|p| p == "page-spread-left")
    }

    pub fn is_page_spread_right(&self) -> bool {
        self.properties.iter().any(|p| p == "page-spread-right")
    }
}

#[derive(Debug)]
pub struct EpubAsset {
    pub id: String,

    /// Canonical, decoded, volume-root-relative path (the storage key).
    pub href: String,

    /// The raw href exactly as found in the OPF.
    pub source_href: String,

    pub media_type: String,

    pub properties: Vec<String>,
}

pub struct EpubManifestItem {
    pub id: String,
    pub href: String,
    pub media_type: String,
}
