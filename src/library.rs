use std::{io::Cursor, path::Path, sync::Arc};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    epub::parser::{ImportBundle, Object},
    error::Error,
    model::{
        asset::{AssetManifest, Contents},
        book::{BookManifest, VolumeEntry},
        volume::VolumeManifest,
    },
    storage::Storage,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BookIndex {
    pub version: u8,
    pub books: Vec<BookEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BookEntry {
    pub id: Uuid,
    pub title: String,
}

#[derive(Clone)]
pub struct Library {
    pub storage: Arc<dyn Storage>,
}

impl Library {
    pub fn open(storage: Arc<dyn Storage>) -> Self {
        Library { storage }
    }

    fn read_index(&self) -> Result<BookIndex, Error> {
        let index_file = Path::new("books").join("index.json");

        let index_json = self.storage.read(index_file.clone());

        match index_json {
            Ok(i) => Ok(serde_json::from_slice(&i)?),
            Err(_) => Ok(BookIndex {
                version: 1,
                books: Vec::new(),
            }),
        }
    }

    pub fn save_book(&self, manifest: BookManifest) -> Result<(), Error> {
        let index_file = Path::new("books").join("index.json");

        let mut index = self.read_index()?;

        if let Some(book) = index.books.iter_mut().find(|b| b.id == manifest.id) {
            *book = BookEntry {
                id: manifest.id,
                title: manifest.title.clone(),
            };
        } else {
            index.books.push(BookEntry {
                id: manifest.id,
                title: manifest.title.clone(),
            });
        }

        let index_json = serde_json::to_vec(&index)?;

        self.storage.write(index_file, &index_json)?;

        let file = Path::new("books")
            .join(manifest.id.to_string())
            .join("manifest.json");

        let json = serde_json::to_vec(&manifest)?;

        self.storage.write(file, &json)
    }

    pub fn get_book(&self, book_id: Uuid) -> Result<BookManifest, Error> {
        let file = Path::new("books")
            .join(book_id.to_string())
            .join("manifest.json");

        let json = self.storage.read(file)?;

        Ok(serde_json::from_slice(&json)?)
    }

    pub fn delete_book(&self, book_id: Uuid) -> Result<(), Error> {
        let book_dir = Path::new("books").join(book_id.to_string());

        // A missing book is treated as already deleted.
        if let Err(err) = self.storage.delete(book_dir) {
            if !matches!(
                &err,
                Error::IO(io_err) if io_err.kind() == std::io::ErrorKind::NotFound
            ) {
                return Err(err);
            }
        }

        let index_file = Path::new("books").join("index.json");

        let index = match self.storage.read(index_file.clone()) {
            Ok(json) => serde_json::from_slice::<BookIndex>(&json)?,
            Err(_) => return Ok(()),
        };

        let index = BookIndex {
            version: index.version,
            books: index.books.into_iter().filter(|b| b.id != book_id).collect(),
        };

        self.storage.write(index_file, &serde_json::to_vec(&index)?)?;

        Ok(())
    }

    pub fn list_books(&self) -> Result<Vec<BookEntry>, Error> {
        let index = self.read_index()?;

        Ok(index.books)
    }

    pub fn save_volume(&self, book_id: Uuid, manifest: VolumeManifest) -> Result<(), Error> {
        let file = Path::new("books")
            .join(book_id.to_string())
            .join("volumes")
            .join(manifest.id.to_string())
            .join("manifest.json");

        let json = serde_json::to_vec(&manifest)?;

        self.storage.write(file, &json)
    }

    pub fn get_volume(&self, book_id: Uuid, volume_id: Uuid) -> Result<VolumeManifest, Error> {
        let file = Path::new("books")
            .join(book_id.to_string())
            .join("volumes")
            .join(volume_id.to_string())
            .join("manifest.json");

        let json = self.storage.read(file)?;

        Ok(serde_json::from_slice(&json)?)
    }

    pub fn list_volumes(&self, book_id: Uuid) -> Result<Vec<VolumeEntry>, Error> {
        let file = Path::new("books")
            .join(book_id.to_string())
            .join("manifest.json");

        let json = self.storage.read(file)?;

        let book: BookManifest = serde_json::from_slice(&json)?;

        Ok(book.volumes)
    }

    pub fn save_assets(
        &self,
        book_id: Uuid,
        volume_id: Uuid,
        manifest: AssetManifest,
    ) -> Result<(), Error> {
        let file = Path::new("books")
            .join(book_id.to_string())
            .join("volumes")
            .join(volume_id.to_string())
            .join("assets.json");

        let json = serde_json::to_vec(&manifest)?;

        self.storage.write(file, &json)
    }

    pub fn get_assets(&self, book_id: Uuid, volume_id: Uuid) -> Result<AssetManifest, Error> {
        let file = Path::new("books")
            .join(book_id.to_string())
            .join("volumes")
            .join(volume_id.to_string())
            .join("assets.json");

        let json = self.storage.read(file)?;

        Ok(serde_json::from_slice(&json)?)
    }

    pub fn save_contents(
        &self,
        book_id: Uuid,
        volume_id: Uuid,
        contents: Contents,
    ) -> Result<(), Error> {
        let file = Path::new("books")
            .join(book_id.to_string())
            .join("volumes")
            .join(volume_id.to_string())
            .join("contents.zst");

        let serialized = wincode::serialize(&contents)?;
        let compressed = zstd::stream::encode_all(Cursor::new(serialized), 3)?;

        self.storage.write(file, &compressed)?;

        Ok(())
    }

    pub fn get_contents(&self, book_id: Uuid, volume_id: Uuid) -> Result<Contents, Error> {
        let file = Path::new("books")
            .join(book_id.to_string())
            .join("volumes")
            .join(volume_id.to_string())
            .join("contents.zst");

        let compressed = self.storage.read(file)?;
        let serialized = zstd::stream::decode_all(Cursor::new(compressed))?;

        let contents = wincode::deserialize(&serialized)?;

        Ok(contents)
    }

    pub fn save_object(&self, digest: String, content: &[u8]) -> Result<(), Error> {
        let file = Path::new("objects").join(digest);

        self.storage.write(file, content)
    }

    pub fn save_objects(&self, objects: Vec<Object>) -> Result<(), Error> {
        for obj in objects.iter() {
            self.save_object(obj.digest.clone(), &obj.content)?;
        }

        Ok(())
    }

    pub fn get_object(&self, digest: String) -> Result<Vec<u8>, Error> {
        let file = Path::new("objects").join(digest);

        self.storage.read(file)
    }

    pub fn import(&self, bundle: ImportBundle) -> Result<(), Error> {
        self.save_book(bundle.book.clone())?;
        self.save_volume(bundle.book.id, bundle.volume.clone())?;
        self.save_assets(bundle.book.id, bundle.volume.id, bundle.assets.clone())?;
        self.save_contents(bundle.book.id, bundle.volume.id, bundle.contents.clone())?;
        self.save_objects(bundle.objects)?;

        Ok(())
    }
}
