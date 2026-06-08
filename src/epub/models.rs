#[derive(Debug)]
pub struct EpubBook {
    pub title: String,
    pub author: Option<String>,
    pub description: Option<String>,

    pub cover_image: Option<String>,

    pub chapters: Vec<EpubChapter>,
    pub assets: Vec<EpubAsset>,
}

#[derive(Debug)]
pub struct EpubChapter {
    pub title: String,
    pub href: String,
}

#[derive(Debug)]
pub struct EpubAsset {
    pub href: String,
    pub media_type: String,
}

pub struct EpubManifestItem {
    pub id: String,
    pub href: String,
    pub media_type: String,
}
