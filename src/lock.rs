use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::Error;

/// An advisory lock on a library root, held for the lifetime of a
/// `Library`. The lock is a `.incipit.lock` file created exclusively at open
/// time and removed on drop.
///
/// It is advisory in the strong sense: it prevents two *incipit* processes
/// from opening the same library simultaneously, and nothing else. It is
/// not a crash-proof journal lock — after a hard kill the file may remain
/// and must be removed by hand (see FORMAT.md).
pub struct LockGuard {
    path: PathBuf,
}

impl LockGuard {
    pub fn acquire(root: &Path) -> Result<Self, Error> {
        std::fs::create_dir_all(root)?;

        let path = root.join(".incipit.lock");

        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                let _ = writeln!(file, "{}", std::process::id());
                Ok(LockGuard { path })
            }

            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(Error::Locked),

            Err(e) => Err(e.into()),
        }
    }
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
