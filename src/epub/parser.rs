use quick_xml::{Reader, events::Event};
use std::{collections::HashMap, fs::File, io::Read, path::Path};
use zip::ZipArchive;

use crate::{
    epub::{
        container::find_opf,
        models::{EpubAsset, EpubBook, EpubChapter},
        opf::{OpfDocument, OpfManifestItem, parse_opf},
    },
    error::Error,
    model::{
        asset::{AssetManifest, Contents},
        book::BookManifest,
        volume::{ChapterEntry, VolumeManifest},
    },
};

pub fn build_book(opf: OpfDocument) -> EpubBook {
    let manifest_by_id: HashMap<String, OpfManifestItem> = opf
        .manifest
        .iter()
        .map(|item| (item.id.clone(), item.clone()))
        .collect();

    let chapters = opf
        .spine
        .iter()
        .filter_map(|idref| {
            manifest_by_id.get(idref).map(|item| EpubChapter {
                title: item.href.clone(),
                href: item.href.clone(),
            })
        })
        .collect();

    let cover_image = opf.cover_image;

    let assets = opf
        .manifest
        .iter()
        .filter(|item| item.media_type != "application/xhtml+xml")
        .map(|item| EpubAsset {
            href: item.href.clone(),
            media_type: item.media_type.clone(),
        })
        .collect();

    EpubBook {
        title: opf.title,
        author: opf.author,
        description: opf.description,

        cover_image,

        chapters,
        assets,
    }
}

pub fn get_chapter_title(content: &[u8]) -> Result<String, Error> {
    let mut reader = Reader::from_reader(content);

    let mut buf = Vec::new();
    let mut in_title = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) if e.name().as_ref() == b"h1" => {
                in_title = true;
            }

            Ok(Event::Text(e)) if in_title => {
                return Ok(e.decode()?.into_owned());
            }

            Ok(Event::End(e)) if e.name().as_ref() == b"h1" => {
                in_title = false;
            }

            Ok(Event::Eof) => break,

            Err(_) => return Err(Error::ChapterTitleNotFound),

            _ => {}
        }

        buf.clear();
    }

    Err(Error::ChapterTitleNotFound)
}

pub fn parse_epub(zip: &mut ZipArchive<File>) -> Result<EpubBook, Error> {
    let mut container_xml = String::new();

    zip.by_name("META-INF/container.xml")?
        .read_to_string(&mut container_xml)?;

    let opf_path = find_opf(container_xml.as_bytes())?;

    let mut opf_xml = String::new();

    zip.by_name(&opf_path)?.read_to_string(&mut opf_xml)?;

    let opf = parse_opf(opf_xml.as_bytes())?;

    Ok(build_book(opf))
}

pub struct Object {
    pub digest: String,
    pub content: Vec<u8>,
}

pub struct ImportBundle {
    pub book: BookManifest,
    pub volume: VolumeManifest,
    pub assets: AssetManifest,
    pub contents: Contents,
    pub objects: Vec<Object>,
}

pub fn import_epub(epub_path: impl AsRef<Path>) -> Result<ImportBundle, Error> {
    let file = File::open(epub_path)?;

    let mut zip = zip::ZipArchive::new(file)?;

    let epub = parse_epub(&mut zip)?;

    let mut assets = AssetManifest::default();

    epub.assets.iter().for_each(|a| {
        let file = a.href.clone();
        let media_type = a.media_type.clone();

        let binding = Path::new("OEBPS").join(file.clone());
        let path = binding.to_str().unwrap();

        let mut data = Vec::new();

        zip.by_name(path).unwrap().read_to_end(&mut data).unwrap();

        let content = &data;

        assets.add_asset(file, content, media_type);
    });

    let cover_image_ref = match epub.cover_image.clone() {
        Some(c) => assets.get_ref(c),
        None => None,
    };

    let mut volume = VolumeManifest::new(
        epub.title.clone(),
        epub.description.clone(),
        cover_image_ref,
    );

    for ch in epub.chapters.iter() {
        let ch_file = ch.href.clone();

        let binding = Path::new("OEBPS").join(ch_file.clone());
        let path = binding.to_str().unwrap();

        let mut data = Vec::new();
        zip.by_name(path).unwrap().read_to_end(&mut data).unwrap();
        let content = &data;

        let title = get_chapter_title(content).unwrap_or(ch.href.clone());

        let chapter = ChapterEntry::new(title, ch.href.clone());
        volume.add_chapter(chapter);
    }

    let mut book = BookManifest::from(volume.clone());

    if let Some(author) = epub.author.clone() {
        book.add_author(author);
    };

    let mut contents = Contents::new();
    for ele in volume.chapters.iter() {
        let file = ele.href.clone();

        let binding = Path::new("OEBPS").join(file.clone());
        let path = binding.to_str().unwrap();

        let mut data = Vec::new();

        zip.by_name(path).unwrap().read_to_end(&mut data).unwrap();

        let content = data;

        contents.insert(file, content);
    }

    let mut objects = Vec::new();
    for ele in assets.assets.iter() {
        let asset = ele.1;
        let file = ele.0;

        let binding = Path::new("OEBPS").join(file.clone());
        let path = binding.to_str().unwrap();

        let mut data = Vec::new();

        zip.by_name(path).unwrap().read_to_end(&mut data).unwrap();

        objects.push(Object {
            digest: asset.digest.clone(),
            content: data,
        });
    }

    Ok(ImportBundle {
        book,
        volume,
        assets,
        contents,
        objects,
    })
}
