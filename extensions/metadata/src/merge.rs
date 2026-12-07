//! Scoring and merging of catalogue records.
//!
//! Two jobs: decide whether a record is about the book we asked for, and pick
//! the best value for each field independently. A record that matches on ISBN
//! is authoritative; otherwise titles are compared token-wise after removing
//! articles and punctuation, and authors by surname.

use incipit::model::book::{Author, Identifier};

use crate::{MetadataQuery, MetadataRecord};

/// How much disagreement to accept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergePolicy {
    /// Only near-exact matches; drops anything uncertain. ISBN matches still
    /// pass, because an ISBN is exact by construction.
    Conservative,
    /// Balanced: accepts a strong title match with one corroborating signal.
    Balanced,
    /// Takes the best available answer; gaps get filled even from weak
    /// matches. Useful for bulk backfill of an existing library.
    Aggressive,
}

impl MergePolicy {
    pub fn threshold(self) -> f32 {
        match self {
            MergePolicy::Conservative => 0.88,
            MergePolicy::Balanced => 0.72,
            MergePolicy::Aggressive => 0.55,
        }
    }
}

impl Default for MergePolicy {
    fn default() -> Self {
        MergePolicy::Balanced
    }
}

/// A value plus the provider that supplied it.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldValue {
    pub value: String,
    pub provider: String,
    pub score: f32,
}

#[derive(Clone, Debug, Default)]
pub struct MergedMetadata {
    pub title: Option<FieldValue>,
    pub sort_title: Option<FieldValue>,
    pub authors: Vec<FieldValue>,
    pub publisher: Option<FieldValue>,
    pub published: Option<FieldValue>,
    pub description: Option<FieldValue>,
    pub language: Option<FieldValue>,
    pub series: Option<FieldValue>,
    pub series_position: Option<f64>,
    pub page_count: Option<(u32, String)>,
    pub cover_url: Option<FieldValue>,
    pub subjects: Vec<String>,
    pub identifiers: Vec<Identifier>,

    /// Records that matched well enough to be considered.
    pub considered: usize,
    /// Fields where providers disagreed and the choice was not obvious.
    pub conflicts: Vec<String>,
    /// Providers that failed or timed out.
    pub errors: Vec<String>,
}

impl MergedMetadata {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.authors.is_empty()
            && self.description.is_none()
            && self.series.is_none()
    }

    pub fn title(&self) -> Option<&String> {
        self.title.as_ref().map(|v| &v.value)
    }

    pub fn sort_title(&self) -> Option<&str> {
        self.sort_title.as_ref().map(|v| v.value.as_str())
    }

    pub fn authors(&self) -> Option<Vec<Author>> {
        if self.authors.is_empty() {
            return None;
        }

        Some(
            self.authors
                .iter()
                .map(|a| Author {
                    name: a.value.clone(),
                    sort: None,
                })
                .collect(),
        )
    }

    pub fn publisher(&self) -> Option<&String> {
        self.publisher.as_ref().map(|v| &v.value)
    }

    pub fn published(&self) -> Option<&String> {
        self.published.as_ref().map(|v| &v.value)
    }

    pub fn description(&self) -> Option<&String> {
        self.description.as_ref().map(|v| &v.value)
    }

    pub fn language(&self) -> Option<&String> {
        self.language.as_ref().map(|v| &v.value)
    }

    pub fn series(&self) -> Option<&str> {
        self.series.as_ref().map(|v| v.value.as_str())
    }

    pub fn series_position(&self) -> Option<f64> {
        self.series_position
    }

    pub fn cover_url(&self) -> Option<&String> {
        self.cover_url.as_ref().map(|v| &v.value)
    }

    pub fn subjects(&self) -> Vec<String> {
        self.subjects.clone()
    }

    pub fn identifiers(&self) -> Vec<Identifier> {
        self.identifiers.clone()
    }
}

/// Provider reliability per field. Values are multiplied into the match
/// score to break ties: a series from Open Library outranks one from
/// Crossref, a description from Google Books outranks one from a short
/// catalogue stub.
fn provider_weight(provider: &str, field: &str) -> f32 {
    let provider = provider.to_ascii_lowercase();

    match (provider.as_str(), field) {
        ("googlebooks", "cover") | ("googlebooks", "description") => 1.00,
        ("googlebooks", "page_count") => 1.00,
        ("openlibrary", "series") => 1.00,
        ("openlibrary", "subjects") => 1.00,
        ("crossref", "published") => 1.00,
        ("crossref", "description") => 0.90,
        ("googlebooks", _) => 0.95,
        ("openlibrary", _) => 0.90,
        ("crossref", _) => 0.80,
        _ => 0.85,
    }
}

/// Normalizes a title for comparison: lowercase, punctuation dropped,
/// leading articles removed, whitespace collapsed.
pub fn normalize_title(title: &str) -> String {
    let lowered = title.to_lowercase();

    let mut words: Vec<String> = lowered
        .chars()
        .map(|c| if c.is_alphanumeric() || c.is_whitespace() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .map(str::to_string)
        .collect();

    while let Some(first) = words.first() {
        if matches!(first.as_str(), "the" | "a" | "an" | "le" | "la" | "les" | "der" | "die" | "das") {
            words.remove(0);
        } else {
            break;
        }
    }

    words.join(" ")
}

fn tokens(text: &str) -> Vec<String> {
    normalize_title(text)
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// Jaccard overlap of title tokens, with a bonus when one is a prefix of the
/// other (series titles often carry a subtitle the file name lacks).
pub fn title_similarity(a: &str, b: &str) -> f32 {
    let (left, right) = (tokens(a), tokens(b));

    if left.is_empty() || right.is_empty() {
        return 0.0;
    }

    if left == right {
        return 1.0;
    }

    let common = left.iter().filter(|t| right.contains(t)).count();

    let union = left.len() + right.len() - common;

    let jaccard = common as f32 / union as f32;

    let prefix = if left.starts_with(&right) || right.starts_with(&left) {
        0.15
    } else {
        0.0
    };

    (jaccard + prefix).min(1.0)
}

/// Surname-based author agreement: "Frank Herbert" matches "Herbert, Frank".
pub fn author_similarity(a: &str, b: &str) -> f32 {
    let surname = |name: &str| -> String {
        // "Herbert, Frank" is surname-first; "Frank Herbert" is not.
        if let Some((last, _)) = name.split_once(',') {
            return last.trim().to_lowercase();
        }

        name.split_whitespace()
            .last()
            .unwrap_or("")
            .to_lowercase()
    };

    let (left, right) = (surname(a), surname(b));

    if left.is_empty() || right.is_empty() {
        0.0
    } else if left == right {
        1.0
    } else if left.starts_with(&right) || right.starts_with(&left) {
        0.6
    } else {
        0.0
    }
}

/// Score a record against the query and adjust `record.score`.
pub fn score_record(query: &MetadataQuery, record: &mut MetadataRecord) {
    // An ISBN match is exact and overrides everything else.
    if let (Some(wanted), Some(found)) = (query.isbn.as_deref(), record.isbn()) {
        let normalize = |s: &str| s.chars().filter(|c| c.is_ascii_digit()).collect::<String>();

        if normalize(wanted) == normalize(found) && !normalize(wanted).is_empty() {
            record.score = 1.0;
            return;
        }
    }

    let mut score = 0.0;

    if let (Some(wanted), Some(found)) = (query.title.as_deref(), record.title.as_deref()) {
        score = title_similarity(wanted, found);
    }

    if !query.authors.is_empty() && !record.authors.is_empty() {
        let best = query
            .authors
            .iter()
            .flat_map(|a| record.authors.iter().map(move |r| author_similarity(a, r)))
            .fold(0.0f32, f32::max);

        // A title match with no author agreement is weak; both together are
        // strong. Weighted so a mismatch cannot be compensated by a long
        // subtitle.
        score = (score * 0.75 + best * 0.25).min(1.0);

        if best == 0.0 {
            score *= 0.6;
        }
    }

    record.score = score;
}

/// Merges records into one answer, choosing each field independently.
pub fn merge(
    query: &MetadataQuery,
    mut records: Vec<MetadataRecord>,
    policy: MergePolicy,
) -> MergedMetadata {
    let mut out = MergedMetadata::default();

    for record in records.iter_mut() {
        score_record(query, record);
    }

    // A record claiming a different ISBN than the one we asked for is
    // dropped outright: it is a different book.
    if let Some(wanted) = query.isbn.as_deref() {
        let digits = |s: &str| s.chars().filter(|c| c.is_ascii_digit()).collect::<String>();
        let wanted = digits(wanted);

        records.retain(|r| match r.isbn() {
            Some(found) => digits(found) == wanted,
            None => true,
        });
    }

    records.retain(|r| r.score >= policy.threshold());

    // Best records first; provider weight breaks ties.
    records.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    out.considered = records.len();

    if records.is_empty() {
        return out;
    }

    // --- scalar fields ------------------------------------------------------
    let best = |field: &str, pick: &dyn Fn(&MetadataRecord) -> Option<String>| {
        records
            .iter()
            .filter_map(|r| {
                pick(r).filter(|v| !v.trim().is_empty()).map(|value| FieldValue {
                    value,
                    provider: r.provider.clone(),
                    score: r.score * provider_weight(&r.provider, field),
                })
            })
            .fold(None::<FieldValue>, |acc, candidate| match acc {
                Some(current) if current.score >= candidate.score => Some(current),
                _ => Some(candidate),
            })
    };

    out.title = best("title", &|r| r.title.clone());
    out.publisher = best("publisher", &|r| r.publisher.clone());
    out.published = best("published", &|r| r.published.clone());
    out.description = best("description", &|r| r.description.clone());
    out.language = best("language", &|r| r.language.clone());
    out.series = best("series", &|r| r.series.clone());
    out.cover_url = best("cover", &|r| r.cover_url.clone());

    out.sort_title = out
        .title
        .as_ref()
        .map(|t| FieldValue {
            value: t.value.to_lowercase(),
            provider: t.provider.clone(),
            score: t.score,
        });

    // --- authors -------------------------------------------------------------
    // Every provider may list contributors in a different order; keep the
    // longest list from the best-scoring record.
    if let Some(record) = records
        .iter()
        .filter(|r| !r.authors.is_empty())
        .max_by(|a, b| {
            a.score
                .partial_cmp(&b.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.authors.len().cmp(&b.authors.len()))
        })
    {
        out.authors = record
            .authors
            .iter()
            .map(|name| FieldValue {
                value: name.clone(),
                provider: record.provider.clone(),
                score: record.score,
            })
            .collect();
    }

    // --- series position -----------------------------------------------------
    out.series_position = records
        .iter()
        .filter_map(|r| r.series_position)
        .next();

    // --- page count ----------------------------------------------------------
    out.page_count = records
        .iter()
        .filter_map(|r| r.page_count.map(|p| (p, r.provider.clone())))
        .next();

    // --- subjects ------------------------------------------------------------
    for record in records.iter() {
        for subject in record.subjects.iter() {
            let subject = subject.trim().to_string();

            if !subject.is_empty()
                && !out
                    .subjects
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(&subject))
            {
                out.subjects.push(subject);
            }
        }
    }

    // --- identifiers ---------------------------------------------------------
    for record in records.iter() {
        for identifier in record.identifiers.iter() {
            let normalize = |s: &str| {
                s.chars()
                    .filter(|c| c.is_ascii_alphanumeric())
                    .collect::<String>()
                    .to_lowercase()
            };

            if !out
                .identifiers
                .iter()
                .any(|i| normalize(&i.value) == normalize(&identifier.value))
            {
                out.identifiers.push(identifier.clone());
            }
        }
    }

    // --- conflicts -----------------------------------------------------------
    // Report fields where the top two candidates disagree enough that the
    // choice is not obvious, so a UI can offer a choice instead of guessing.
    let mut note = |field: &str, values: Vec<(&str, &str)>| {
        let distinct: Vec<&str> = {
            let mut v: Vec<&str> = values.iter().map(|(_, value)| *value).collect();
            v.sort_unstable();
            v.dedup();
            v
        };

        if distinct.len() > 1 {
            let shown = values
                .iter()
                .take(3)
                .map(|(provider, value)| format!("{provider}: {value}"))
                .collect::<Vec<_>>()
                .join("; ");

            out.conflicts.push(format!("{field} — {shown}"));
        }
    };

    let titles: Vec<(&str, &str)> = records
        .iter()
        .filter_map(|r| r.title.as_deref().map(|t| (r.provider.as_str(), t)))
        .collect();

    note("title", titles);

    let series: Vec<(&str, &str)> = records
        .iter()
        .filter_map(|r| r.series.as_deref().map(|s| (r.provider.as_str(), s)))
        .collect();

    note("series", series);

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use incipit::model::book::{Identifier, IdentifierKind};

    fn dune(provider: &str) -> MetadataRecord {
        let mut record = MetadataRecord::new(provider);

        record.title = Some("Dune".into());
        record.authors = vec!["Frank Herbert".into()];
        record.publisher = Some("Chilton".into());
        record.series = Some("Dune Chronicles".into());
        record.series_position = Some(1.0);
        record.identifiers = vec![Identifier {
            kind: IdentifierKind::Isbn13,
            value: "9780441013593".into(),
        }];

        record
    }

    fn query() -> MetadataQuery {
        MetadataQuery {
            title: Some("Dune".into()),
            authors: vec!["Frank Herbert".into()],
            isbn: None,
            language: Some("en".into()),
        }
    }

    #[test]
    fn title_normalization() {
        assert_eq!(normalize_title("The Lord of the Rings!"), "lord of the rings");
        assert_eq!(normalize_title("DUNE"), "dune");
    }

    #[test]
    fn similarity_is_symmetric_and_bounded() {
        let a = "The Way of Kings";
        let b = "Way of Kings";

        assert!(title_similarity(a, b) > 0.8);
        assert_eq!(title_similarity(a, b), title_similarity(b, a));
        assert_eq!(title_similarity("Dune", "Dune"), 1.0);
        assert!(title_similarity("Dune", "Emma") < 0.2);
    }

    #[test]
    fn author_surnames_match() {
        assert_eq!(author_similarity("Frank Herbert", "Herbert, Frank"), 1.0);
        assert_eq!(author_similarity("Frank Herbert", "Brian Herbert"), 1.0);
        assert!(author_similarity("Frank Herbert", "Ursula Le Guin") < 0.2);
    }

    #[test]
    fn isbn_match_overrides_title() {
        let mut q = query();
        q.isbn = Some("978-0-441-01359-3".into());

        let mut record = dune("googlebooks");
        record.title = Some("Dune (Dune Chronicles, Book 1)".into());

        score_record(&q, &mut record);

        assert_eq!(record.score, 1.0);
    }

    #[test]
    fn wrong_isbn_record_is_dropped() {
        let mut q = query();
        q.isbn = Some("9780441013593".into());

        let mut other = dune("openlibrary");
        other.identifiers = vec![Identifier {
            kind: IdentifierKind::Isbn13,
            value: "9780000000002".into(),
        }];

        let merged = merge(&q, vec![dune("googlebooks"), other], MergePolicy::Balanced);

        assert_eq!(merged.considered, 1);
    }

    #[test]
    fn unrelated_records_are_filtered() {
        let mut wrong = MetadataRecord::new("openlibrary");
        wrong.title = Some("Emma".into());
        wrong.authors = vec!["Jane Austen".into()];

        let merged = merge(&query(), vec![wrong], MergePolicy::Balanced);

        assert!(merged.is_empty());
        assert_eq!(merged.considered, 0);
    }

    #[test]
    fn fields_merge_independently_with_provenance() {
        let mut google = dune("googlebooks");
        google.description = Some("A desert planet.".into());
        google.page_count = Some(412);

        let mut openlibrary = dune("openlibrary");
        openlibrary.series = Some("Dune Chronicles".into());
        openlibrary.subjects = vec!["Science Fiction".into()];
        openlibrary.cover_url = Some("https://covers.example/dune.jpg".into());

        let merged = merge(&query(), vec![google, openlibrary], MergePolicy::Balanced);

        assert_eq!(merged.title().cloned().unwrap(), "Dune");
        assert_eq!(merged.description().cloned().unwrap(), "A desert planet.");
        assert_eq!(merged.title.as_ref().unwrap().provider, "googlebooks");
        assert_eq!(merged.series().unwrap(), "Dune Chronicles");
        assert_eq!(merged.series_position(), Some(1.0));
        assert_eq!(merged.page_count.as_ref().unwrap().0, 412);
        assert_eq!(merged.subjects().len(), 1);
        assert_eq!(merged.identifiers().len(), 1);
    }

    #[test]
    fn conflicts_are_reported_not_hidden() {
        let mut google = dune("googlebooks");
        google.series = Some("Dune".into());

        let mut openlibrary = dune("openlibrary");
        openlibrary.series = Some("Dune Chronicles".into());

        let merged = merge(&query(), vec![google, openlibrary], MergePolicy::Aggressive);

        assert!(
            merged.conflicts.iter().any(|c| c.starts_with("series")),
            "conflicts: {:?}",
            merged.conflicts
        );
    }

    #[test]
    fn conservative_policy_drops_weak_matches() {
        let mut record = MetadataRecord::new("openlibrary");
        record.title = Some("Dune Messiah".into());
        record.authors = vec!["Frank Herbert".into()];

        let balanced = merge(&query(), vec![record.clone()], MergePolicy::Balanced);
        let conservative = merge(&query(), vec![record], MergePolicy::Conservative);

        assert!(!balanced.is_empty(), "balanced should accept a related title");
        assert!(conservative.is_empty(), "conservative should reject it");
    }
}
