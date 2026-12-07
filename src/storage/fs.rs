use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use uuid::Uuid;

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

    /// Writes atomically: content lands in a sibling temp file first, then is
    /// renamed into place. A crash mid-write can never leave a truncated file
    /// at the target path.
    fn write(&self, path: PathBuf, contents: &[u8]) -> Result<(), Error> {
        let file = self.path.join(path);

        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }

        let tmp = file.with_extension(format!("tmp-{}", Uuid::new_v4()));
        {
            let mut f = File::create(&tmp)?;
            f.write_all(contents)?;
            f.sync_all()?;
        }

        match fs::rename(&tmp, &file) {
            Ok(()) => Ok(()),
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                Err(e.into())
            }
        }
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

    fn root(&self) -> Option<&Path> {
        Some(&self.path)
    }

    /// Directories come back with a trailing `/`, files without.
    fn list(&self, path: PathBuf) -> Result<Vec<String>, Error> {
        let dir = self.path.join(path);

        let mut names = Vec::new();

        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();

            if entry.file_type()?.is_dir() {
                names.push(format!("{}/", name));
            } else {
                names.push(name);
            }
        }

        names.sort();

        Ok(names)
    }
}
