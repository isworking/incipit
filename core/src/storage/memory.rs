use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::{error::Error, storage::Storage};

/// An in-memory library. Useful for tests, previews, and as the reference
/// implementation of a storage backend.
#[derive(Default)]
pub struct MemoryStorage {
    files: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl MemoryStorage {
    pub fn new() -> Self {
        Self::default()
    }

    fn key(path: &std::path::Path) -> String {
        path.to_string_lossy().replace('\\', "/")
    }
}

impl Storage for MemoryStorage {
    fn read(&self, path: PathBuf) -> Result<Vec<u8>, Error> {
        let files = self.files.lock().unwrap();

        files.get(&Self::key(&path)).cloned().ok_or_else(|| {
            Error::IO(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                Self::key(&path),
            ))
        })
    }

    fn write(&self, path: PathBuf, data: &[u8]) -> Result<(), Error> {
        self.files
            .lock()
            .unwrap()
            .insert(Self::key(&path), data.to_vec());

        Ok(())
    }

    fn delete(&self, path: PathBuf) -> Result<(), Error> {
        let mut files = self.files.lock().unwrap();
        let key = Self::key(&path);

        if files.remove(&key).is_some() {
            return Ok(());
        }

        // Directory delete: drop everything under the prefix.
        let prefix = format!("{key}/");

        let before = files.len();
        files.retain(|k, _| !k.starts_with(&prefix));

        if files.len() == before {
            return Err(Error::IO(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                key,
            )));
        }

        Ok(())
    }

    /// Directories come back with a trailing `/`, files without.
    fn list(&self, path: PathBuf) -> Result<Vec<String>, Error> {
        let files = self.files.lock().unwrap();
        let base = Self::key(&path);
        let prefix = if base.is_empty() {
            String::new()
        } else {
            format!("{base}/")
        };

        let mut entries = std::collections::BTreeSet::new();

        for key in files.keys() {
            let Some(rest) = key.strip_prefix(&prefix) else {
                continue;
            };

            match rest.split_once('/') {
                Some((dir, _)) => {
                    entries.insert(format!("{dir}/"));
                }
                None => {
                    entries.insert(rest.to_string());
                }
            }
        }

        // An empty "directory" that has never been written is not an error.
        Ok(entries.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_listing() {
        let s = MemoryStorage::new();

        s.write(PathBuf::from("books/index.json"), b"{}").unwrap();
        s.write(PathBuf::from("books/a/manifest.json"), b"m").unwrap();

        assert_eq!(s.read(PathBuf::from("books/index.json")).unwrap(), b"{}");

        let entries = s.list(PathBuf::from("books")).unwrap();
        assert_eq!(entries, vec!["a/".to_string(), "index.json".to_string()]);

        s.delete(PathBuf::from("books/a")).unwrap();
        assert!(s.read(PathBuf::from("books/a/manifest.json")).is_err());

        s.write(PathBuf::from("books/a/manifest.json"), b"m").unwrap();
        assert!(s.delete(PathBuf::from("nope")).is_err());
    }
}
