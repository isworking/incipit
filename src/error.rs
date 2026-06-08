use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("OPF file not found in container.xml")]
    OpfNotFound,

    #[error("Chapter Title not found")]
    ChapterTitleNotFound,

    #[error(transparent)]
    Xml(#[from] quick_xml::Error),

    #[error(transparent)]
    Attr(#[from] quick_xml::events::attributes::AttrError),

    #[error(transparent)]
    Encoding(#[from] quick_xml::encoding::EncodingError),

    #[error(transparent)]
    IO(#[from] std::io::Error),

    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),

    #[error(transparent)]
    Json(#[from] serde_json::Error),

    #[error(transparent)]
    Var(#[from] std::env::VarError),

    #[error(transparent)]
    Encode(#[from] wincode::WriteError),

    #[error(transparent)]
    Decode(#[from] wincode::ReadError),
}
