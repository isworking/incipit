use quick_xml::{Reader, events::Event};

use crate::error::Error;

#[derive(Debug)]
pub struct OpfDocument {
    pub title: String,
    pub author: Option<String>,
    pub description: Option<String>,

    pub cover_image: Option<String>,

    pub manifest: Vec<OpfManifestItem>,
    pub spine: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct OpfManifestItem {
    pub id: String,
    pub href: String,
    pub media_type: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Metadata,
    Manifest,
    Spine,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MetadataField {
    None,
    Title,
    Creator,
}

pub fn parse_opf(xml: &[u8]) -> Result<OpfDocument, Error> {
    let mut reader = Reader::from_reader(xml);

    let mut section = Section::None;
    let mut metadata_field = MetadataField::None;

    let mut title = String::new();
    let mut author = None;
    let mut description = None;

    let mut cover_image = None;

    let mut manifest = Vec::new();
    let mut spine = Vec::new();

    loop {
        match reader.read_event()? {
            Event::Start(ref e) => {
                let name = e.name();

                match name.as_ref() {
                    b"metadata" => {
                        section = Section::Metadata;
                    }

                    b"manifest" => {
                        section = Section::Manifest;
                    }

                    b"spine" => {
                        section = Section::Spine;
                    }

                    _ => {
                        if section == Section::Metadata {
                            let tag_name = String::from_utf8_lossy(name.as_ref());

                            if tag_name.ends_with("title") {
                                metadata_field = MetadataField::Title;
                            } else if tag_name.ends_with("creator") {
                                metadata_field = MetadataField::Creator;
                            } else if tag_name.ends_with("description") {
                                let text = reader.read_text(e.name())?;
                                description = Some(text.decode()?.into());
                            }
                        }
                    }
                }
            }

            Event::Empty(ref e) => {
                let name = e.name();

                if section == Section::Metadata && name.as_ref() == b"meta" {
                    let mut name = None;
                    let mut content = None;

                    for attr in e.attributes() {
                        let attr = attr?;

                        let value = attr
                            .decoded_and_normalized_value(
                                quick_xml::XmlVersion::Implicit1_0,
                                reader.decoder(),
                            )?
                            .into_owned();

                        match attr.key.as_ref() {
                            b"name" => name = Some(value),
                            b"content" => content = Some(value),
                            _ => {}
                        }
                    }

                    if name == Some("cover".to_string()) {
                        cover_image = content;
                    }
                }

                if section == Section::Manifest && name.as_ref() == b"item" {
                    let mut id = None;
                    let mut href = None;
                    let mut media_type = None;

                    for attr in e.attributes() {
                        let attr = attr?;

                        let value = attr
                            .decoded_and_normalized_value(
                                quick_xml::XmlVersion::Implicit1_0,
                                reader.decoder(),
                            )?
                            .into_owned();

                        match attr.key.as_ref() {
                            b"id" => id = Some(value),
                            b"href" => href = Some(value),
                            b"media-type" => media_type = Some(value),
                            _ => {}
                        }
                    }

                    if id == cover_image {
                        cover_image = href.clone();
                    }

                    if let (Some(id), Some(href), Some(media_type)) = (id, href, media_type) {
                        manifest.push(OpfManifestItem {
                            id,
                            href,
                            media_type,
                        });
                    }
                }

                if section == Section::Spine && name.as_ref() == b"itemref" {
                    for attr in e.attributes() {
                        let attr = attr?;

                        if attr.key.as_ref() == b"idref" {
                            spine.push(
                                attr.decoded_and_normalized_value(
                                    quick_xml::XmlVersion::Implicit1_0,
                                    reader.decoder(),
                                )?
                                .into_owned(),
                            );
                        }
                    }
                }
            }

            Event::Text(e) => {
                let text = e.decode()?.into_owned();

                match metadata_field {
                    MetadataField::Title => {
                        if title.is_empty() {
                            title = text;
                        }
                    }

                    MetadataField::Creator => {
                        if author.is_none() {
                            author = Some(text);
                        }
                    }

                    MetadataField::None => {}
                }
            }

            Event::End(ref e) => {
                let name = e.name();

                match name.as_ref() {
                    b"metadata" | b"manifest" | b"spine" => {
                        section = Section::None;
                    }

                    _ => {
                        metadata_field = MetadataField::None;
                    }
                }
            }

            Event::Eof => break,

            _ => {}
        }
    }

    Ok(OpfDocument {
        title,
        author,
        description,

        cover_image,

        manifest,
        spine,
    })
}
