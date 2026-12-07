//! Metadata fetching and merging.
//!
//! A book imported from a file often has thin metadata: a title, maybe an
//! author, no series, no page count, no cover. This crate queries external
//! catalogues, scores each answer against what the library already knows,
//! and merges the results **field by field**, recording which provider
//! supplied each value.
//!
//! It sits outside the core crate on purpose. Fetching is network traffic to
//! third-party services with shifting APIs, rate limits and credentials, and
//! it is driven by a person choosing between candidates. The library only
//! needs to *apply* the outcome, which it does through a plain
//! `BookMetadataPatch` with no HTTP or provider knowledge involved.
//!
//! Field-level provenance matters in practice: one provider is good at
//! series, another at covers, a third at descriptions. Merging whole records
//! loses that, and silently overwriting a user's edits is worse. `apply()`
//! therefore only fills gaps unless the caller asks for overwrites.

pub mod merge;
pub mod providers;

use incipit::{
    error::Error,
    model::{
        book::{Author, BookManifest, Identifier, SeriesRef},
        patch::BookMetadataPatch,
    },
};

pub use merge::{FieldValue, MergePolicy, MergedMetadata};
pub use providers::{Crossref, GoogleBooks, OpenLibrary};

/// What to look for. Any combination is valid; ISBN is the strongest signal.
#[derive(Clone, Debug, Default)]
pub struct MetadataQuery {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub isbn: Option<String>,
    pub language: Option<String>,
}

impl MetadataQuery {
    pub fn from_manifest(book: &BookManifest) -> Self {
        MetadataQuery {
            title: Some(book.title.clone()),
            authors: book.authors.iter().map(|a| a.name.clone()).collect(),
            isbn: book
                .identifiers
                .iter()
                .find(|i| {
                    matches!(
                        i.kind,
                        incipit::model::book::IdentifierKind::Isbn
                            | incipit::model::book::IdentifierKind::Isbn13
                    )
                })
                .map(|i| i.value.clone()),
            language: book.language.clone(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.title.is_none() && self.authors.is_empty() && self.isbn.is_none()
    }
}

/// One provider's answer.
#[derive(Clone, Debug, Default)]
pub struct MetadataRecord {
    pub provider: String,

    pub title: Option<String>,
    pub authors: Vec<String>,
    pub publisher: Option<String>,
    pub published: Option<String>,
    pub description: Option<String>,
    pub language: Option<String>,
    pub subjects: Vec<String>,
    pub series: Option<String>,
    pub series_position: Option<f64>,
    pub page_count: Option<u32>,
    pub cover_url: Option<String>,
    pub identifiers: Vec<Identifier>,

    /// Match quality against the query, 0.0–1.0. Providers set this in
    /// `search`; `merge` may lower it when a field contradicts the query.
    pub score: f32,
}

impl MetadataRecord {
    pub fn new(provider: &str) -> Self {
        MetadataRecord {
            provider: provider.to_string(),
            score: 0.5,
            ..Default::default()
        }
    }

    pub fn isbn(&self) -> Option<&str> {
        self.identifiers
            .iter()
            .find(|i| {
                matches!(
                    i.kind,
                    incipit::model::book::IdentifierKind::Isbn
                        | incipit::model::book::IdentifierKind::Isbn13
                )
            })
            .map(|i| i.value.as_str())
    }
}

/// A source of catalogue records.
pub trait MetadataProvider {
    /// Stable identifier, used in provenance and for provider selection.
    fn id(&self) -> &str;

    /// Returns candidate records, best first. Implementations set `score`.
    fn search(&self, query: &MetadataQuery) -> Result<Vec<MetadataRecord>, Error>;
}

/// Queries every provider and merges what comes back. A provider that fails
/// is skipped: one dead catalogue must not block a lookup.
pub fn fetch(
    query: &MetadataQuery,
    providers: &[&dyn MetadataProvider],
    policy: MergePolicy,
) -> MergedMetadata {
    let mut records = Vec::new();
    let mut errors = Vec::new();

    for provider in providers {
        match provider.search(query) {
            Ok(mut found) => records.append(&mut found),
            Err(e) => errors.push(format!("{}: {e}", provider.id())),
        }
    }

    let mut merged = merge::merge(query, records, policy);
    merged.errors = errors;

    merged
}

/// The providers a default build ships with, in preference order: Google
/// Books answers with the richest records, Open Library is open and has good
/// series data, Crossref is strongest for academic and reference works.
pub fn default_providers() -> Vec<Box<dyn MetadataProvider>> {
    vec![
        Box::new(GoogleBooks::new()),
        Box::new(OpenLibrary::new()),
        Box::new(Crossref::new()),
    ]
}

impl MergedMetadata {
    /// Converts the merge into a patch the library can apply.
    pub fn to_patch(&self) -> BookMetadataPatch {
        BookMetadataPatch {
            title: self.title().cloned(),
            sort_title: self.sort_title().map(str::to_string),
            authors: self
                .authors()
                .map(|list| {
                    list.into_iter()
                        .map(|author| Author {
                            sort: author.sort,
                            name: author.name,
                        })
                        .collect()
                })
                .unwrap_or_default(),
            publisher: self.publisher().cloned(),
            published: self.published().cloned(),
            description: self.description().cloned(),
            language: self.language().cloned(),
            series: self
                .series()
                .map(|name| SeriesRef::new(name.to_string(), self.series_position())),
            subjects: self.subjects(),
            identifiers: self.identifiers(),
        }
    }
}
