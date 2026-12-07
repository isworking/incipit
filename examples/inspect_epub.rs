use std::{env, path::PathBuf, sync::Arc};

use incipit::{epub::parser::import_epub, error::Error, library::Library, storage::fs::FsStorage};

fn main() -> Result<(), Error> {
    let path = std::env::args().nth(1).expect("usage: inspect_epub <file.epub>");

    let storage = FsStorage::new(PathBuf::from(env::var("HOME")?).join(".incipit_storage"));
    let library = Library::open(Arc::new(storage))?;

    let bundle = import_epub(&path)?;

    println!("Imported: {}", bundle.book.title);

    for warning in bundle.warnings.iter() {
        println!("  note: {}", warning);
    }

    library.import(bundle)?;

    Ok(())
}
