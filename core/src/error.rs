use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("OPF file not found in container.xml")]
    OpfNotFound,

    #[error("missing entry in EPUB container: {0}")]
    MissingEntry(String),

    #[error("corrupt object {0}: digest mismatch")]
    DigestMismatch(String),

    #[error("invalid digest: {0}")]
    InvalidDigest(String),

    #[error("library is locked by another process")]
    Locked,

    #[error("unknown storage backend '{0}'")]
    UnknownBackend(String),

    #[error("configuration error: {0}")]
    Config(String),

    #[error("extension error: {0}")]
    Extension(String),

    #[error("http error: {0}")]
    Http(String),

    #[error("unsupported operation for this storage backend")]
    NotSupported,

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
