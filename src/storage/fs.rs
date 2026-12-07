use std::{fs, path::PathBuf};

use crate::{error::Error, storage::Storage};

pub struct FsStorage {
    pub path: PathBuf,
}

impl FsStorage {
    pub fn new(path: PathBuf) -> Self {
        FsStorage { path }
    }
}

impl Storage for FsStorage {
    fn read(&self, path: PathBuf) -> Result<Vec<u8>, Error> {
        let file = self.path.join(path);
        Ok(fs::read(file)?)
    }

    fn write(&self, path: PathBuf, contents: &[u8]) -> Result<(), Error> {
        let file = self.path.join(path);

        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }

        Ok(fs::write(file, contents)?)
    }

    fn delete(&self, path: PathBuf) -> Result<(), Error> {
        let file = self.path.join(path);

        let metadata = fs::symlink_metadata(file.clone())?;
        if metadata.is_dir() {
            Ok(fs::remove_dir_all(file)?)
        } else {
            Ok(fs::remove_file(file)?)
        }
    }
}
