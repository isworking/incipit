use quick_xml::{Reader, events::Event};

use crate::{
    epub::xml::{attr, is_named},
    error::Error,
    model::book::{Identifier, IdentifierKind},
};

#[derive(Debug)]
pub struct OpfDocument {
    pub title: String,
    pub author: Option<String>,
    pub description: Option<String>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub published: Option<String>,

    /// (series name, position within the series)
    pub series: Option<(String, Option<f64>)>,

    pub identifiers: Vec<Identifier>,

    /// OPF-relative href of the cover image, if detectable via the EPUB 3
    /// `cover-image` property, the EPUB 2 `meta name="cover"` convention,
    /// or the `meta name="cover" content="<id>"` id-pointer convention.
    pub cover_image: Option<String>,

    pub manifest: Vec<OpfManifestItem>,
    pub spine: Vec<String>,
}

impl OpfDocument {
    /// A blank document, used when an OPF cannot be parsed at all and the
    /// importer falls back to deriving structure from the zip listing.
    pub fn empty() -> Self {
        OpfDocument {
            title: String::new(),
            author: None,
            description: None,
            language: None,
            publisher: None,
            published: None,
            series: None,
            identifiers: Vec::new(),
            cover_image: None,
            manifest: Vec::new(),
            spine: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct OpfManifestItem {
    pub id: String,
    pub href: String,
    pub media_type: String,
    /// EPUB 3 `properties` attribute, e.g. `nav` or `cover-image`.
    pub properties: Option<String>,
}

impl OpfManifestItem {
    pub fn has_property(&self, name: &str) -> bool {
        self.properties
            .as_deref()
            .map(|p| p.split_whitespace().any(|x| x == name))
            .unwrap_or(false)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    None,
    Metadata,
    Manifest,
    Spine,
}

#[derive(Debug, Clone, PartialEq)]
enum Field {
    None,
    Title,
    Creator,
    Language,
    Publisher,
    Published,
    /// `<meta property="belongs-to-collection">…</meta>` text.
    Collection,
    /// `<meta property="group-position">…</meta>` text.
    GroupPosition,
    /// `<dc:identifier opf:scheme="…">…</dc:identifier>` text.
    Identifier(Option<String>),
}

fn parse_identifier(scheme: Option<&str>, value: String) -> Identifier {
    let scheme = scheme.unwrap_or("").to_lowercase();

    let kind = if scheme.contains("isbn") && value.len() == 10 {
        IdentifierKind::Isbn
    } else if scheme.contains("isbn") {
        IdentifierKind::Isbn13
    } else if scheme.contains("doi") {
        IdentifierKind::Doi
    } else if scheme.contains("url") || value.starts_with("http") {
        IdentifierKind::Url
    } else {
        IdentifierKind::Other
    };

    Identifier { kind, value }
}

pub fn parse_opf(xml: &[u8]) -> Result<OpfDocument, Error> {
    let mut reader = Reader::from_reader(xml);

    let mut section = Section::None;
    let mut field = Field::None;

    let mut title = String::new();
    let mut author = None;
    let mut description = None;
    let mut language = None;
    let mut publisher = None;
    let mut published = None;
    let mut series = None;
    let mut series_position = None;

    let mut identifiers = Vec::new();

    let mut cover_image = None;
    let mut cover_pointer: Option<String> = None;

    let mut manifest: Vec<OpfManifestItem> = Vec::new();
    let mut spine = Vec::new();

    loop {
        match reader.read_event()? {
            Event::Start(ref e) => {
                let name = e.name();

                match name.as_ref() {
                    b"metadata" => section = Section::Metadata,
                    b"manifest" => section = Section::Manifest,
                    b"spine" => section = Section::Spine,

                    _ if section == Section::Metadata => {
                        if is_named(name.as_ref(), "title") {
                            field = Field::Title;
                        } else if is_named(name.as_ref(), "creator") {
                            field = Field::Creator;
                        } else if is_named(name.as_ref(), "description") {
                            // Leaf element: read its full text at once.
                            description = Some(
                                reader.read_text(e.name())?.decode()?.trim().to_owned(),
                            );
                            field = Field::None;
                        } else if is_named(name.as_ref(), "language") {
                            field = Field::Language;
                        } else if is_named(name.as_ref(), "publisher") {
                            field = Field::Publisher;
                        } else if is_named(name.as_ref(), "date") {
                            field = Field::Published;
                        } else if is_named(name.as_ref(), "identifier") {
                            field = Field::Identifier(attr(e, b"opf:scheme"));
                        } else if name.as_ref() == b"meta" {
                            field = match attr(e, b"property").as_deref() {
                                Some("belongs-to-collection") => Field::Collection,
                                Some("group-position") => Field::GroupPosition,
                                _ => Field::None,
                            };
                        }
                    }
                    _ => {}
                }
            }

            Event::Empty(ref e) => {
                let name = e.name();

                if section == Section::Metadata && name.as_ref() == b"meta" {
                    let meta_name = attr(e, b"name");
                    let meta_content = attr(e, b"content");

                    match meta_name.as_deref() {
                        // EPUB 2 cover-pointer convention: content refers to
                        // a manifest item id, resolved against the manifest.
                        Some("cover") => cover_pointer = meta_content,
                        // Calibre-style series metadata.
                        Some("calibre:series") => series = meta_content,
                        Some("calibre:series_index") => {
                            series_position = meta_content.and_then(|v| v.parse().ok());
                        }
                        _ => {}
                    }
                }

                if section == Section::Manifest && name.as_ref() == b"item" {
                    let id = attr(e, b"id");
                    let href = attr(e, b"href");
                    let media_type = attr(e, b"media-type");
                    let properties = attr(e, b"properties");

                    if let (Some(id), Some(href), Some(media_type)) = (id, href, media_type) {
                        if Some(&id) == cover_pointer.as_ref() {
                            cover_image = Some(href.clone());
                        }

                        manifest.push(OpfManifestItem {
                            id,
                            href,
                            media_type,
                            properties,
                        });
                    }
                }

                if section == Section::Spine && name.as_ref() == b"itemref"
                    && let Some(idref) = attr(e, b"idref") {
                        spine.push(idref);
                    }
            }

            Event::Text(e) => {
                let text = e.decode()?.trim().to_owned();

                if text.is_empty() {
                    continue;
                }

                match &field {
                    Field::Title => {
                        if title.is_empty() {
                            title = text;
                        }
                    }
                    Field::Creator => {
                        if author.is_none() {
                            author = Some(text);
                        }
                    }
                    Field::Language => {
                        if language.is_none() {
                            language = Some(text);
                        }
                    }
                    Field::Publisher => {
                        if publisher.is_none() {
                            publisher = Some(text);
                        }
                    }
                    Field::Published => {
                        if published.is_none() {
                            published = Some(text);
                        }
                    }
                    Field::Collection => {
                        if series.is_none() {
                            series = Some(text);
                        }
                    }
                    Field::GroupPosition => {
                        if series_position.is_none() {
                            series_position = text.parse().ok();
                        }
                    }
                    Field::Identifier(scheme) => identifiers.push(parse_identifier(
                        scheme.as_deref(),
                        text,
                    )),
                    Field::None => {}
                }
            }

            Event::End(ref e) => {
                let name = e.name();

                match name.as_ref() {
                    b"metadata" | b"manifest" | b"spine" => {
                        section = Section::None;
                        field = Field::None;
                    }
                    b"meta" => field = Field::None,
                    _ => field = Field::None,
                }
            }

            Event::Eof => break,

            _ => {}
        }
    }

    // EPUB 2 cover pointer, if the manifest item appeared after the meta.
    if cover_image.is_none()
        && let Some(pointer) = &cover_pointer
            && let Some(item) = manifest.iter().find(|i| &i.id == pointer) {
                cover_image = Some(item.href.clone());
            }

    // EPUB 3 cover-image property takes precedence over everything else.
    if let Some(item) = manifest.iter().find(|i| i.has_property("cover-image")) {
        cover_image = Some(item.href.clone());
    }

    Ok(OpfDocument {
        title,
        author,
        description,
        language,
        publisher,
        published,
        series: series.map(|name| (name, series_position)),
        identifiers,
        cover_image,
        manifest,
        spine,
    })
}
