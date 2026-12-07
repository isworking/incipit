//! A metadata update a client can apply to a book.
//!
//! Fetching metadata is a client concern: it is network traffic to third-party
//! services with shifting APIs, rate limits and credentials. Applying the
//! result is a library concern, so it lives here as plain data — no HTTP, no
//! scoring, no provider knowledge. A client (or a metadata extension) builds a
//! patch and hands it over; the library decides what to write.

use serde::{Deserialize, Serialize};

use crate::model::book::{Author, BookManifest, Identifier, SeriesRef};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct BookMetadataPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_title: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<Author>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub series: Option<SeriesRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subjects: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub identifiers: Vec<Identifier>,
}

impl BookMetadataPatch {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.authors.is_empty()
            && self.description.is_none()
            && self.series.is_none()
            && self.publisher.is_none()
    }

    /// Applies the patch. With `overwrite` false, only empty fields are
    /// filled; subjects and identifiers are always unioned, never replaced.
    pub fn apply(&self, book: &mut BookManifest, overwrite: bool) {
        let take = |slot: &mut Option<String>, value: &Option<String>| {
            if let Some(value) = value
                && (overwrite || slot.is_none()) {
                    *slot = Some(value.clone());
                }
        };

        if let Some(title) = &self.title
            && (overwrite || book.title.trim().is_empty()) {
                book.title = title.clone();

                book.sort_title = self
                    .sort_title
                    .clone()
                    .unwrap_or_else(|| title.to_lowercase());
            }

        if (overwrite || book.authors.is_empty()) && !self.authors.is_empty() {
            book.authors = self.authors.clone();
        }

        take(&mut book.publisher, &self.publisher);
        take(&mut book.published, &self.published);
        take(&mut book.description, &self.description);
        take(&mut book.language, &self.language);

        if (overwrite || book.series.is_none())
            && let Some(series) = &self.series {
                book.series = Some(series.clone());
            }

        for subject in &self.subjects {
            if !book.subjects.iter().any(|s| s.eq_ignore_ascii_case(subject)) {
                book.subjects.push(subject.clone());
            }
        }

        for identifier in &self.identifiers {
            if !book.identifiers.iter().any(|i| i.value == identifier.value) {
                book.identifiers.push(identifier.clone());
            }
        }

        book.modified_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(book.modified_at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::book::IdentifierKind;

    fn book() -> BookManifest {
        let mut book = BookManifest::new("dune".into());

        book.title = "dune".into();
        book.add_author("Frank Herbert".into());

        book
    }

    #[test]
    fn fills_gaps_without_overwriting_by_default() {
        let mut book = book();

        let patch = BookMetadataPatch {
            title: Some("Dune".into()),
            publisher: Some("Chilton".into()),
            subjects: vec!["Science Fiction".into()],
            ..Default::default()
        };

        patch.apply(&mut book, false);

        // Title was present, so it stays as authored.
        assert_eq!(book.title, "dune");
        assert_eq!(book.publisher.as_deref(), Some("Chilton"));
        assert_eq!(book.subjects, vec!["Science Fiction"]);
    }

    #[test]
    fn overwrite_replaces_empty_and_present_fields() {
        let mut book = book();

        let patch = BookMetadataPatch {
            title: Some("Dune".into()),
            authors: vec![Author::new("Frank Herbert".into())],
            ..Default::default()
        };

        patch.apply(&mut book, true);

        assert_eq!(book.title, "Dune");
        assert_eq!(book.sort_title, "dune");
    }

    #[test]
    fn subjects_and_identifiers_are_unioned() {
        let mut book = book();
        book.subjects = vec!["Classics".into()];

        let patch = BookMetadataPatch {
            subjects: vec!["Classics".into(), "Sci-Fi".into()],
            identifiers: vec![Identifier {
                kind: IdentifierKind::Isbn13,
                value: "9780441013593".into(),
            }],
            ..Default::default()
        };

        patch.apply(&mut book, true);

        assert_eq!(book.subjects, vec!["Classics", "Sci-Fi"]);
        assert_eq!(book.identifiers.len(), 1);
    }

    #[test]
    fn series_only_replaces_when_asked() {
        let mut book = book();
        book.series = Some(SeriesRef::new("Dune".into(), Some(1.0)));

        let patch = BookMetadataPatch {
            series: Some(SeriesRef::new("Dune Chronicles".into(), Some(1.0))),
            ..Default::default()
        };

        patch.apply(&mut book, false);
        assert_eq!(book.series.as_ref().unwrap().name, "Dune");

        patch.apply(&mut book, true);
        assert_eq!(book.series.as_ref().unwrap().name, "Dune Chronicles");
    }
}
