use std::{env, path::PathBuf, sync::Arc};

use ath_core::{epub::parser::import_epub, error::Error, library::Library, storage::fs::FsStorage};

fn main() -> Result<(), Error> {
    let path = std::env::args().nth(1).unwrap();

    let storage = FsStorage::new(PathBuf::from(env::var("HOME")?).join(".ath_storage"));
    let library = Library::open(Arc::new(storage));

    let bundle = import_epub(path)?;

    library.import(bundle)?;

    Ok(())
}
