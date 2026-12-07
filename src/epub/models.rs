#[derive(Debug)]
pub struct EpubBook {
    /// Full-path of the OPF inside the EPUB, e.g. `OEBPS/content.opf`.
    pub opf_path: String,

    pub title: String,
    pub author: Option<String>,
    pub description: Option<String>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub published: Option<String>,
    pub series: Option<(String, Option<f64>)>,

    pub identifiers: Vec<crate::model::book::Identifier>,

    /// OPF-relative href of the cover image, if any.
    pub cover_image: Option<String>,

    pub chapters: Vec<EpubChapter>,
    pub assets: Vec<EpubAsset>,
}

#[derive(Debug)]
pub struct EpubChapter {
    pub title: String,

    /// Canonical, decoded, volume-root-relative path (the storage key).
    pub href: String,

    /// The raw href exactly as found in the OPF, for reading from the zip
    /// (which may store entry names in either encoded or decoded form).
    pub source_href: String,
}

#[derive(Debug)]
pub struct EpubAsset {
    /// Canonical, decoded, volume-root-relative path (the storage key).
    pub href: String,

    /// The raw href exactly as found in the OPF.
    pub source_href: String,

    pub media_type: String,
}

pub struct EpubManifestItem {
    pub id: String,
    pub href: String,
    pub media_type: String,
}
