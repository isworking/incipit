pub mod fs;

use std::path::{Path, PathBuf};

pub use crate::error;

pub trait Storage: Send + Sync {
    fn read(&self, path: PathBuf) -> Result<Vec<u8>, error::Error>;
    fn write(&self, path: PathBuf, data: &[u8]) -> Result<(), error::Error>;
    fn delete(&self, path: PathBuf) -> Result<(), error::Error>;

    /// The root directory of this storage, if it has one. Used for the
    /// advisory library lock; `None` means the backend cannot be locked.
    fn root(&self) -> Option<&Path> {
        None
    }

    /// Entries inside `path`. Only needed by maintenance operations
    /// (gc, verify, rebuild); other operations never call this.
    ///
    /// Directories are returned with a trailing `/`, plain files without.
    fn list(&self, path: PathBuf) -> Result<Vec<String>, error::Error> {
        let _ = path;
        Err(error::Error::NotSupported)
    }
}
