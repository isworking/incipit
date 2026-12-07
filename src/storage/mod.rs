pub mod fs;

use std::path::PathBuf;

pub use crate::error;

pub trait Storage {
    fn read(&self, path: PathBuf) -> Result<Vec<u8>, error::Error>;
    fn write(&self, path: PathBuf, data: &[u8]) -> Result<(), error::Error>;
    fn delete(&self, path: PathBuf) -> Result<(), error::Error>;
}
