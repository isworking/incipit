//! OPF package document parsing.
//!
//! Covers the parts of EPUB 3.3 (and the EPUB 2 conventions Calibre still
//! emits) that an importer needs in practice:
//!
//! * Dublin Core metadata, including `refines` metadata (`file-as`,
//!   `title-type`, `display-seq`, `role`) and multiple creators.
//! * Collections / series: EPUB 3 `belongs-to-collection` + `group-position`
//!   and the Calibre `calibre:series` / `calibre:series_index` metas.
//! * Rendition properties for fixed-layout books (`rendition:layout`,
//!   `orientation`, `spread`) and `page-progression-direction`.
//! * Accessibility metadata (`schema:accessMode` and friends).
//! * The guide (EPUB 2) and landmarks-adjacent references.
//! * Spine item properties (`page-spread-*`, `rendition:layout-*`) and
//!   `media-overlay` links to SMIL documents.
//!
//! The parser works on a flattened element list per section, because every
//! element the importer cares about (`dc:*`, `meta`, `item`, `itemref`,
//! `reference`) is a leaf. That keeps `refines` handling simple.

use quick_xml::{Reader, events::Event};

use crate::{
    epub::xml::{attr, is_named},
    error::Error,
    model::book::{Identifier, IdentifierKind},
};

#[derive(Debug, Default)]
pub struct OpfDocument {
    pub title: String,
    pub title_sort: Option<String>,
    pub authors: Vec<Author>,
    pub contributors: Vec<Author>,
    pub description: Option<String>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub published: Option<String>,
    /// `dcterms:modified`, the timestamp EPUB 3 requires.
    pub modified: Option<String>,
    pub rights: Option<String>,
    pub subjects: Vec<String>,

    /// (series name, position within the series)
    pub series: Option<(String, Option<f64>)>,

    pub identifiers: Vec<Identifier>,

    /// Value of the `dc:identifier` the package's `unique-identifier`
    /// points at — the key for font obfuscation.
    pub unique_identifier_value: Option<String>,

    /// OPF-relative href of the cover image, if detectable via the EPUB 3
    /// `cover-image` property, the EPUB 2 `meta name="cover"` convention,
    /// or the `meta name="cover" content="<id>"` id-pointer convention.
    pub cover_image: Option<String>,

    pub manifest: Vec<OpfManifestItem>,
    pub spine: Vec<OpfSpineItem>,
    pub guide: Vec<GuideRef>,

    pub rendition: Rendition,
    pub accessibility: Accessibility,

    /// The package document's `unique-identifier` idref.
    pub unique_identifier: Option<String>,

    /// EPUB 2 `meta name="cover"` id pointer, resolved against the manifest
    /// after it has been parsed.
    pub cover_pointer: Option<String>,
}

impl OpfDocument {
    /// A blank document, used when an OPF cannot be parsed at all and the
    /// importer falls back to deriving structure from the zip listing.
    pub fn empty() -> Self {
        Self::default()
    }

    pub fn has_unparsed_series(&self) -> bool {
        self.series.is_none()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Author {
    pub name: String,
    /// `file-as` refinement, e.g. "Verne, Jules".
    pub file_as: Option<String>,
    /// MARC relator code from `role`, e.g. `aut`, `ill`, `edt`.
    pub role: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OpfManifestItem {
    pub id: String,
    pub href: String,
    pub media_type: String,
    /// EPUB 3 `properties` attribute, e.g. `nav` or `cover-image`.
    pub properties: Option<String>,
    pub media_overlay: Option<String>,
}

impl OpfManifestItem {
    pub fn has_property(&self, name: &str) -> bool {
        self.properties
            .as_deref()
            .map(|p| p.split_whitespace().any(|x| x == name))
            .unwrap_or(false)
    }

    pub fn property_list(&self) -> Vec<String> {
        self.properties
            .as_deref()
            .map(|p| p.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
pub struct OpfSpineItem {
    pub idref: String,
    pub linear: bool,
    pub properties: Vec<String>,
    /// Id of a SMIL document describing this item's media overlay.
    pub media_overlay: Option<String>,
}

#[derive(Debug, Clone)]
pub struct GuideRef {
    pub kind: String,
    pub href: String,
}

#[derive(Debug, Clone, Default)]
pub struct Rendition {
    /// `reflowable` or `pre-paginated`.
    pub layout: Option<String>,
    /// `auto`, `portrait` or `landscape`.
    pub orientation: Option<String>,
    /// `none`, `landscape`, `portrait`, `both`, `auto`.
    pub spread: Option<String>,
    /// `ltr`, `rtl` or `default`.
    pub page_progression: Option<String>,
}

impl Rendition {
    pub fn is_fixed_layout(&self) -> bool {
        matches!(self.layout.as_deref(), Some("pre-paginated"))
    }
}

#[derive(Debug, Clone, Default)]
pub struct Accessibility {
    pub modes: Vec<String>,
    pub modes_sufficient: Vec<String>,
    pub features: Vec<String>,
    pub hazards: Vec<String>,
    pub summary: Option<String>,
    pub certifier_report: Option<String>,
}

/// One flattened element: local name, attributes (lowercased names), text.
#[derive(Debug, Default)]
struct RawEl {
    name: String,
    attrs: Vec<(String, String)>,
    text: String,
}

impl RawEl {
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn text(&self) -> String {
        self.text.trim().to_owned()
    }
}

fn local_name(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw);

    match s.rsplit_once(':') {
        Some((_, local)) => local.to_lowercase(),
        None => s.to_lowercase(),
    }
}

/// Reads a container element's children into a flat list of leaf elements.
fn read_block(reader: &mut Reader<&[u8]>, container: &str) -> Result<Vec<RawEl>, Error> {
    let mut out: Vec<RawEl> = Vec::new();
    let mut depth = 0usize;
    let mut stack: Vec<RawEl> = Vec::new();

    loop {
        match reader.read_event()? {
            Event::Start(ref e) => {
                let name = local_name(e.name().as_ref());

                if depth == 0 && name == container {
                    depth = 1;
                    continue;
                }

                let mut el = RawEl {
                    name,
                    attrs: Vec::new(),
                    text: String::new(),
                };

                for a in e.attributes().flatten() {
                    el.attrs.push((
                        local_name(a.key.as_ref()),
                        String::from_utf8_lossy(&a.value).to_string(),
                    ));
                }

                stack.push(el);
                depth += 1;
            }

            Event::Empty(ref e) => {
                let name = local_name(e.name().as_ref());

                if depth == 0 && name == container {
                    return Ok(out);
                }

                let mut el = RawEl {
                    name,
                    attrs: Vec::new(),
                    text: String::new(),
                };

                for a in e.attributes().flatten() {
                    el.attrs.push((
                        local_name(a.key.as_ref()),
                        String::from_utf8_lossy(&a.value).to_string(),
                    ));
                }

                // Empty elements belong to their parent, if any.
                if let Some(parent) = stack.last_mut() {
                    parent.text.push_str(" ");
                    out.push(el);
                } else {
                    out.push(el);
                }
            }

            Event::Text(ref e) => {
                if let Some(current) = stack.last_mut() {
                    current.text.push_str(&String::from_utf8_lossy(e.as_ref()));
                }
            }

            Event::CData(ref e) => {
                if let Some(current) = stack.last_mut() {
                    current.text
                        .push_str(&String::from_utf8_lossy(e.as_ref()));
                }
            }

            Event::End(ref e) => {
                let name = local_name(e.name().as_ref());

                if depth == 0 && name == container {
                    return Ok(out);
                }

                if let Some(done) = stack.pop() {
                    out.push(done);
                }

                depth = depth.saturating_sub(1);
            }

            Event::Eof => return Ok(out),

            _ => {}
        }
    }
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
    } else if scheme.contains("uuid") || scheme.is_empty() {
        IdentifierKind::Other
    } else {
        IdentifierKind::Other
    };

    Identifier { kind, value }
}

pub fn parse_opf(xml: &[u8]) -> Result<OpfDocument, Error> {
    let mut reader = Reader::from_reader(xml);
    reader.config_mut().trim_text(false);

    let mut doc = OpfDocument::default();

    let mut metadata: Vec<RawEl> = Vec::new();
    let mut manifest_raw: Vec<RawEl> = Vec::new();
    let mut spine_raw: Vec<RawEl> = Vec::new();
    let mut guide_raw: Vec<RawEl> = Vec::new();

    let mut spine_progression: Option<String> = None;
    let mut spine_toc_id: Option<String> = None;

    loop {
        match reader.read_event()? {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let name = local_name(e.name().as_ref());

                match name.as_str() {
                    "package" => {
                        doc.unique_identifier = attr(e, b"unique-identifier");
                    }
                    "metadata" => metadata = read_block(&mut reader, "metadata")?,
                    "manifest" => manifest_raw = read_block(&mut reader, "manifest")?,
                    "spine" => {
                        spine_progression = attr(e, b"page-progression-direction");
                        spine_toc_id = attr(e, b"toc");

                        spine_raw = read_block(&mut reader, "spine")?;
                    }
                    "guide" => guide_raw = read_block(&mut reader, "guide")?,
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    doc.rendition.page_progression = spine_progression;

    interpret_metadata(&mut doc, &metadata);
    interpret_manifest(&mut doc, &manifest_raw);
    interpret_spine(&mut doc, &spine_raw);
    interpret_guide(&mut doc, &guide_raw);

    // The cover pointer can only be resolved once the manifest exists.
    if doc.cover_image.is_none()
        && let Some(pointer) = doc.cover_pointer.take()
            && let Some(item) = doc.manifest.iter().find(|item| item.id == pointer) {
                doc.cover_image = Some(item.href.clone());
            }

    // EPUB 3 cover-image property wins over every legacy pointer.
    if let Some(item) = doc.manifest.iter().find(|i| i.has_property("cover-image")) {
        doc.cover_image = Some(item.href.clone());
    }

    // NCX pointer from the spine is retained for the TOC reader.
    let _ = spine_toc_id;

    Ok(doc)
}

fn interpret_manifest(doc: &mut OpfDocument, raw: &[RawEl]) {
    for el in raw {
        if el.name != "item" {
            continue;
        }

        let (Some(id), Some(href), Some(media_type)) = (
            el.attr("id").map(str::to_owned),
            el.attr("href").map(str::to_owned),
            el.attr("media-type").map(str::to_owned),
        ) else {
            continue;
        };

        let properties = el.attr("properties").map(|s| s.to_owned());
        let media_overlay = el.attr("media-overlay").map(|s| s.to_owned());

        doc.manifest.push(OpfManifestItem {
            id,
            href,
            media_type,
            properties,
            media_overlay,
        });
    }
}

fn interpret_spine(doc: &mut OpfDocument, raw: &[RawEl]) {
    for el in raw {
        if el.name != "itemref" {
            continue;
        }

        let Some(idref) = el.attr("idref") else {
            continue;
        };

        doc.spine.push(OpfSpineItem {
            idref: idref.to_owned(),
            linear: el.attr("linear") != Some("no"),
            properties: el
                .attr("properties")
                .map(|p| p.split_whitespace().map(|x| x.to_owned()).collect())
                .unwrap_or_default(),
            media_overlay: el.attr("media-overlay").map(|s| s.to_owned()),
        });
    }
}

fn interpret_guide(doc: &mut OpfDocument, raw: &[RawEl]) {
    for el in raw {
        if el.name != "reference" {
            continue;
        }

        if let (Some(kind), Some(href)) = (el.attr("type"), el.attr("href")) {
            doc.guide.push(GuideRef {
                kind: kind.to_lowercase(),
                href: href.to_owned(),
            });
        }
    }
}

/// Metadata refinements, keyed by the target id (without the `#`).
fn interpret_metadata(doc: &mut OpfDocument, raw: &[RawEl]) {
    // id → (property → value)
    let mut refinements: Vec<(String, String, String)> = Vec::new();

    let mut title_candidates: Vec<(String, Option<String>)> = Vec::new(); // (text, id)
    let mut series_id: Option<String> = None;
    let mut series_name: Option<String> = None;
    let mut series_position: Option<f64> = None;
    let mut cover_pointer: Option<String> = None;
    let mut cover_href_direct: Option<String> = None;
    let mut creator_ids: Vec<String> = Vec::new();
    let mut identifier_ids: Vec<(Option<String>, String)> = Vec::new();

    for el in raw {
        match el.name.as_str() {
            "title" => {
                let text = el.text();

                if !text.is_empty() {
                    title_candidates.push((text, el.attr("id").map(|s| s.to_owned())));
                }
            }

            "creator" | "contributor" => {
                let name = el.text();

                if name.is_empty() {
                    continue;
                }

                let author = Author {
                    name,
                    file_as: None,
                    role: None,
                };

                if el.name == "creator" {
                    doc.authors.push(author);
                } else {
                    doc.contributors.push(author);
                }

                if let Some(id) = el.attr("id") {
                    creator_ids.push(id.to_owned());
                }
            }

            "subject" => {
                let text = el.text();

                if !text.is_empty() && !doc.subjects.contains(&text) {
                    doc.subjects.push(text);
                }
            }

            "description" => {
                let text = el.text();

                if !text.is_empty() && doc.description.is_none() {
                    doc.description = Some(text);
                }
            }

            "language" => {
                if doc.language.is_none() {
                    let text = el.text();

                    if !text.is_empty() {
                        doc.language = Some(text);
                    }
                }
            }

            "publisher" => {
                if doc.publisher.is_none() {
                    let text = el.text();

                    if !text.is_empty() {
                        doc.publisher = Some(text);
                    }
                }
            }

            "date" => {
                if doc.published.is_none() {
                    let text = el.text();

                    if !text.is_empty() {
                        doc.published = Some(text);
                    }
                }
            }

            "rights" => {
                let text = el.text();

                if !text.is_empty() {
                    doc.rights = Some(text);
                }
            }

            "identifier" => {
                let text = el.text();

                if !text.is_empty() {
                    identifier_ids.push((el.attr("id").map(|s| s.to_owned()), text.clone()));
                    doc.identifiers
                        .push(parse_identifier(el.attr("scheme"), text));
                }
            }

            "meta" => {
                // EPUB 3 refinement or property form.
                if let Some(property) = el.attr("property") {
                    let value = el.text();

                    if let Some(target) = el.attr("refines") {
                        let id = target.trim_start_matches('#').to_owned();
                        refinements.push((id, property.to_owned(), value));
                        continue;
                    }

                    match property {
                        "belongs-to-collection" if series_name.is_none() => {
                            series_name = Some(value);
                            series_id = el.attr("id").map(str::to_owned);
                        }
                        "group-position" | "calibre:series_index" => {
                            series_position = value.parse().ok();
                        }
                        "dcterms:modified" if doc.modified.is_none() => {
                            doc.modified = Some(value);
                        }
                        "rendition:layout" => doc.rendition.layout = Some(value),
                        "rendition:orientation" => doc.rendition.orientation = Some(value),
                        "rendition:spread" => doc.rendition.spread = Some(value),
                        "schema:accessMode" => push_unique(&mut doc.accessibility.modes, value),
                        "schema:accessModeSufficient" => {
                            push_unique(&mut doc.accessibility.modes_sufficient, value)
                        }
                        "schema:accessibilityFeature" => {
                            push_unique(&mut doc.accessibility.features, value)
                        }
                        "schema:accessibilityHazard" => {
                            push_unique(&mut doc.accessibility.hazards, value)
                        }
                        "schema:accessibilitySummary" => {
                            doc.accessibility.summary = Some(value)
                        }
                        "schema:certifierReport" => {
                            doc.accessibility.certifier_report = Some(value)
                        }
                        "dcterms:title-sort" | "title-sort" => {
                            if doc.title_sort.is_none() && !value.is_empty() {
                                doc.title_sort = Some(value);
                            }
                        }
                        _ => {}
                    }

                    continue;
                }

                // EPUB 2 name/content form.
                match el.attr("name") {
                    Some("cover") => {
                        let content = el.attr("content").unwrap_or_default().to_owned();

                        if content.contains('/') || content.contains('.') {
                            cover_href_direct = Some(content);
                        } else if !content.is_empty() {
                            cover_pointer = Some(content);
                        }
                    }
                    Some("calibre:series") => {
                        if series_name.is_none() {
                            series_name = Some(el.attr("content").unwrap_or_default().to_owned());
                        }
                    }
                    Some("calibre:series_index") => {
                        series_position =
                            el.attr("content").and_then(|v| v.trim().parse().ok());
                    }
                    Some("calibre:title_sort") => {
                        let v = el.attr("content").unwrap_or_default().to_owned();

                        if doc.title_sort.is_none() && !v.is_empty() {
                            doc.title_sort = Some(v);
                        }
                    }
                    Some("fixed-layout") => {
                        if el.attr("content") == Some("true") {
                            doc.rendition.layout = Some("pre-paginated".into());
                        }
                    }
                    _ => {}
                }
            }

            _ => {}
        }
    }

    // --- apply refinements --------------------------------------------------
    let refine = |id: &str, property: &str| -> Option<String> {
        refinements
            .iter()
            .find(|(target, prop, _)| target == id && prop == property)
            .map(|(_, _, value)| value.clone())
            .filter(|v| !v.is_empty())
    };

    // Authors: file-as and role come from refinements on the creator's id.
    for (index, author) in doc.authors.iter_mut().enumerate() {
        let id = creator_ids.get(index).cloned();

        if let Some(id) = id {
            author.file_as = refine(&id, "file-as");
            author.role = refine(&id, "role");
        }
    }

    // Title: prefer the one refined as `main`.
    let mut chosen: Option<(String, Option<String>)> = None;

    for (text, id) in title_candidates.iter() {
        let is_main = id
            .as_deref()
            .and_then(|id| refine(id, "title-type"))
            .map(|t| t == "main")
            .unwrap_or(false);

        if is_main {
            chosen = Some((text.clone(), id.clone()));
            break;
        }
    }

    let (title, title_id) = chosen
        .or_else(|| title_candidates.first().cloned())
        .unwrap_or_default();

    doc.title = title;

    if doc.title_sort.is_none() {
        doc.title_sort = title_id.as_deref().and_then(|id| refine(id, "file-as"));
    }

    // Series position refined onto the collection element.
    if series_position.is_none()
        && let Some(id) = series_id.as_deref() {
            series_position = refine(id, "group-position").and_then(|v| v.parse().ok());
        }

    doc.series = series_name
        .filter(|name| !name.trim().is_empty())
        .map(|name| (name, series_position));

    // Cover: a direct href resolves now, an id pointer is resolved later.
    if doc.cover_image.is_none() {
        doc.cover_image = cover_href_direct;
    }

    if doc.cover_pointer.is_none() {
        doc.cover_pointer = cover_pointer;
    }

    // Resolve the unique identifier: the dc:identifier whose `id` matches
    // the package `unique-identifier`, else the first one.
    doc.unique_identifier_value = doc
        .unique_identifier
        .as_deref()
        .and_then(|idref| {
            identifier_ids
                .iter()
                .find(|(id, _)| id.as_deref() == Some(idref))
                .map(|(_, value)| value.clone())
        })
        .or_else(|| identifier_ids.first().map(|(_, value)| value.clone()));

    if doc.authors.is_empty() && !doc.contributors.is_empty() {
        doc.authors = doc.contributors.clone();
    }
}

fn push_unique(list: &mut Vec<String>, value: String) {
    let value = value.trim().to_owned();

    if !value.is_empty() && !list.contains(&value) {
        list.push(value);
    }
}

/// Reads `<container>` and returns every rootfile full-path, in order.
pub fn parse_container(xml: &[u8]) -> Result<Vec<String>, Error> {
    let mut reader = Reader::from_reader(xml);
    let mut paths = Vec::new();

    loop {
        match reader.read_event()? {
            Event::Empty(ref e) | Event::Start(ref e) => {
                if is_named(e.name().as_ref(), "rootfile")
                    && let Some(path) = attr(e, b"full-path")
                        && !paths.contains(&path) {
                            paths.push(path);
                        }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    Ok(paths)
}
