//! Catalogue providers: Google Books, Open Library and Crossref.
//!
//! Each provider is a thin HTTP client plus a pure parser, so the parsing
//! rules are testable without a network. Providers never merge or decide;
//! they return candidate records and a match score.

use serde_json::Value;

use incipit::{
    error::Error,
    model::book::{Identifier, IdentifierKind},
};

use crate::{MetadataProvider, MetadataQuery, MetadataRecord};

const USER_AGENT: &str = "incipit/0.1 (ebook library metadata)";

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(15)))
        .build()
        .new_agent()
}

fn get_json(url: &str) -> Result<Value, Error> {
    let request = http::Request::builder()
        .method("GET")
        .uri(url)
        .header("user-agent", USER_AGENT)
        .header("accept", "application/json")
        .body(())
        .map_err(|e| Error::Http(e.to_string()))?;

    let mut response = agent()
        .run(request)
        .map_err(|e| Error::Http(e.to_string()))?;

    let body = response
        .body_mut()
        .read_to_vec()
        .map_err(|e| Error::Http(e.to_string()))?;

    serde_json::from_slice(&body).map_err(|e| Error::Http(format!("bad JSON from provider: {e}")))
}

fn escape(query: &str) -> String {
    let mut out = String::with_capacity(query.len());

    for byte in query.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }

    out
}

/// Removes JATS/XML markup from abstracts (Crossref returns them inline).
fn strip_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut inside = false;

    for c in input.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            other if !inside => out.push(other),
            _ => {}
        }
    }

    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------------------
// Google Books
// ---------------------------------------------------------------------------

pub struct GoogleBooks {
    api_base: String,
}

impl GoogleBooks {
    pub fn new() -> Self {
        GoogleBooks {
            api_base: "https://www.googleapis.com/books/v1/volumes".into(),
        }
    }

    pub fn with_base(base: impl Into<String>) -> Self {
        GoogleBooks {
            api_base: base.into(),
        }
    }
}

impl Default for GoogleBooks {
    fn default() -> Self {
        Self::new()
    }
}

impl MetadataProvider for GoogleBooks {
    fn id(&self) -> &str {
        "googlebooks"
    }

    fn search(&self, query: &MetadataQuery) -> Result<Vec<MetadataRecord>, Error> {
        // ISBN is the precise form; otherwise title and author combined.
        let q = match (&query.isbn, &query.title) {
            (Some(isbn), _) => format!("isbn:{}", isbn.trim()),
            (None, Some(title)) => {
                let author = query.authors.first().cloned().unwrap_or_default();

                if author.is_empty() {
                    format!("intitle:{title}")
                } else {
                    format!("intitle:{title}+inauthor:{author}")
                }
            }
            (None, None) => return Ok(Vec::new()),
        };

        let url = format!("{}?q={}&maxResults=5", self.api_base, escape(&q));

        get_json(&url).map(|json| parse_google_books(&json))
    }
}

pub fn parse_google_books(json: &Value) -> Vec<MetadataRecord> {
    let mut out = Vec::new();

    let Some(items) = json["items"].as_array() else {
        return out;
    };

    for item in items {
        let info = &item["volumeInfo"];
        let mut record = MetadataRecord::new("googlebooks");

        record.title = info["title"].as_str().map(str::to_string);

        record.authors = info["authors"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        record.publisher = info["publisher"].as_str().map(str::to_string);
        record.published = info["publishedDate"].as_str().map(str::to_string);
        record.language = info["language"].as_str().map(str::to_string);
        record.page_count = info["pageCount"].as_u64().map(|p| p as u32);

        record.description = info["description"]
            .as_str()
            .map(|d| strip_tags(d))
            .filter(|d| !d.is_empty());

        record.subjects = info["categories"]
            .as_array()
            .map(|c| {
                c.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        record.cover_url = info["imageLinks"]["thumbnail"]
            .as_str()
            .map(|u| u.replace("http://", "https://"));

        if let Some(ids) = info["industryIdentifiers"].as_array() {
            for id in ids {
                let kind = match id["type"].as_str() {
                    Some("ISBN_10") => IdentifierKind::Isbn,
                    Some("ISBN_13") => IdentifierKind::Isbn13,
                    _ => continue,
                };

                if let Some(value) = id["identifier"].as_str() {
                    record.identifiers.push(Identifier {
                        kind,
                        value: value.to_string(),
                    });
                }
            }
        }

        // Google carries series in the subtitle or title suffix.
        if let Some(subtitle) = info["subtitle"].as_str()
            && let Some((series, position)) = parse_series_hint(subtitle) {
                record.series = Some(series);
                record.series_position = position;
            }

        out.push(record);
    }

    out
}

/// Recognizes "Book 3 of the X Chronicles", "X Chronicles, Book 3" and
/// "X Chronicles Book 3".
fn parse_series_hint(text: &str) -> Option<(String, Option<f64>)> {
    let lowered = text.to_lowercase();

    let first_number = |s: &str| -> Option<f64> {
        s.split(|c: char| !c.is_ascii_digit() && c != '.')
            .find(|part| !part.is_empty() && *part != ".")
            .and_then(|n| n.trim_end_matches('.').parse::<f64>().ok())
    };

    // "X, Book 3"
    if let Some(at) = lowered.find(", book ") {
        let series = text[..at].trim();
        let position = first_number(&text[at + ", book ".len()..]);

        if !series.is_empty() {
            return Some((series.to_string(), position));
        }
    }

    // "Book 3 of the X" / "Book 3 in the X"
    if lowered.starts_with("book ") {
        let position = first_number(&text[5..]);

        for marker in [" of the ", " in the "] {
            if let Some(at) = lowered.find(marker) {
                let series = text[at + marker.len()..].trim();

                if !series.is_empty() {
                    return Some((series.to_string(), position));
                }
            }
        }
    }

    // "X Book 3"
    if let Some(at) = lowered.find(" book ") {
        let series = text[..at].trim();
        let position = first_number(&text[at + " book ".len()..]);

        if !series.is_empty() {
            return Some((series.to_string(), position));
        }
    }

    None
}

// ---------------------------------------------------------------------------
// Open Library
// ---------------------------------------------------------------------------

pub struct OpenLibrary {
    api_base: String,
}

impl OpenLibrary {
    pub fn new() -> Self {
        OpenLibrary {
            api_base: "https://openlibrary.org/search.json".into(),
        }
    }

    pub fn with_base(base: impl Into<String>) -> Self {
        OpenLibrary {
            api_base: base.into(),
        }
    }
}

impl Default for OpenLibrary {
    fn default() -> Self {
        Self::new()
    }
}

impl MetadataProvider for OpenLibrary {
    fn id(&self) -> &str {
        "openlibrary"
    }

    fn search(&self, query: &MetadataQuery) -> Result<Vec<MetadataRecord>, Error> {
        let mut url = format!("{}?limit=5&fields=", self.api_base);

        // Restrict the response: the default payload is far larger than the
        // fields the merge uses.
        url.push_str(
            "key,title,author_name,publisher,first_publish_year,language,subject,isbn,cover_i,number_of_pages_median",
        );

        if let Some(isbn) = &query.isbn {
            url.push_str(&format!("&isbn={}", escape(isbn.trim())));
        } else if let Some(title) = &query.title {
            url.push_str(&format!("&title={}", escape(title)));

            if let Some(author) = query.authors.first() {
                url.push_str(&format!("&author={}", escape(author)));
            }
        } else {
            return Ok(Vec::new());
        }

        get_json(&url).map(|json| parse_openlibrary(&json))
    }
}

pub fn parse_openlibrary(json: &Value) -> Vec<MetadataRecord> {
    let mut out = Vec::new();

    let Some(docs) = json["docs"].as_array() else {
        return out;
    };

    for doc in docs {
        let mut record = MetadataRecord::new("openlibrary");

        record.title = doc["title"].as_str().map(str::to_string);

        record.authors = doc["author_name"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        record.publisher = doc["publisher"]
            .as_array()
            .and_then(|p| p.first())
            .and_then(|v| v.as_str())
            .map(str::to_string);

        record.published = doc["first_publish_year"]
            .as_u64()
            .map(|y| y.to_string());

        record.page_count = doc["number_of_pages_median"]
            .as_u64()
            .map(|p| p as u32);

        record.language = doc["language"]
            .as_array()
            .and_then(|l| l.first())
            .and_then(|v| v.as_str())
            .map(|code| code.split('/').next().unwrap_or(code).to_string());

        record.subjects = doc["subject"]
            .as_array()
            .map(|s| {
                s.iter()
                    .take(12)
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        if let Some(cover) = doc["cover_i"].as_u64() {
            record.cover_url = Some(format!("https://covers.openlibrary.org/b/id/{cover}-L.jpg"));
        }

        if let Some(isbns) = doc["isbn"].as_array() {
            for isbn in isbns.iter().filter_map(|v| v.as_str()) {
                let digits: String = isbn.chars().filter(|c| c.is_ascii_digit()).collect();

                let kind = match digits.len() {
                    10 => IdentifierKind::Isbn,
                    13 => IdentifierKind::Isbn13,
                    _ => continue,
                };

                record.identifiers.push(Identifier {
                    kind,
                    value: digits,
                });
            }
        }

        out.push(record);
    }

    out
}

// ---------------------------------------------------------------------------
// Crossref
// ---------------------------------------------------------------------------

pub struct Crossref {
    api_base: String,
    mailto: Option<String>,
}

impl Crossref {
    pub fn new() -> Self {
        Crossref {
            api_base: "https://api.crossref.org/works".into(),
            mailto: std::env::var("INCIPIT_CROSSREF_MAILTO").ok(),
        }
    }

    pub fn with_base(base: impl Into<String>) -> Self {
        Crossref {
            api_base: base.into(),
            mailto: None,
        }
    }
}

impl Default for Crossref {
    fn default() -> Self {
        Self::new()
    }
}

impl MetadataProvider for Crossref {
    fn id(&self) -> &str {
        "crossref"
    }

    fn search(&self, query: &MetadataQuery) -> Result<Vec<MetadataRecord>, Error> {
        let mut bibliographic = String::new();

        if let Some(title) = &query.title {
            bibliographic.push_str(title);
        }

        if let Some(author) = query.authors.first() {
            if !bibliographic.is_empty() {
                bibliographic.push(' ');
            }

            bibliographic.push_str(author);
        }

        if bibliographic.is_empty() {
            return Ok(Vec::new());
        }

        let mut url = format!(
            "{}?rows=5&query.bibliographic={}",
            self.api_base,
            escape(&bibliographic)
        );

        if let Some(mailto) = &self.mailto {
            url.push_str(&format!("&mailto={}", escape(mailto)));
        }

        get_json(&url).map(|json| parse_crossref(&json))
    }
}

pub fn parse_crossref(json: &Value) -> Vec<MetadataRecord> {
    let mut out = Vec::new();

    let Some(items) = json["message"]["items"].as_array() else {
        return out;
    };

    for item in items {
        let mut record = MetadataRecord::new("crossref");

        record.title = item["title"]
            .as_array()
            .and_then(|t| t.first())
            .and_then(|v| v.as_str())
            .map(|t| strip_tags(t))
            .filter(|t| !t.is_empty());

        if let Some(authors) = item["author"].as_array() {
            record.authors = authors
                .iter()
                .map(|a| match (a["given"].as_str(), a["family"].as_str()) {
                    (Some(given), Some(family)) => format!("{given} {family}"),
                    (None, Some(family)) => family.to_string(),
                    (Some(given), None) => given.to_string(),
                    _ => String::new(),
                })
                .filter(|n| !n.is_empty())
                .collect();
        }

        record.publisher = item["publisher"].as_str().map(str::to_string);

        record.published = item["issued"]["date-parts"]
            .as_array()
            .and_then(|parts| parts.first())
            .and_then(|part| part.as_array())
            .and_then(|part| part.first())
            .and_then(|year| year.as_u64())
            .map(|y| y.to_string());

        record.description = item["abstract"]
            .as_str()
            .map(strip_tags)
            .filter(|d| !d.is_empty());

        record.subjects = item["subject"]
            .as_array()
            .map(|s| {
                s.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        for key in ["ISBN", "issn-type", "DOI"] {
            match key {
                "ISBN" => {
                    if let Some(isbns) = item["ISBN"].as_array() {
                        for isbn in isbns.iter().filter_map(|v| v.as_str()) {
                            let digits: String =
                                isbn.chars().filter(|c| c.is_ascii_alphanumeric()).collect();

                            let kind = match digits.len() {
                                10 => IdentifierKind::Isbn,
                                13 => IdentifierKind::Isbn13,
                                _ => continue,
                            };

                            record.identifiers.push(Identifier { kind, value: digits });
                        }
                    }
                }
                "DOI" => {
                    if let Some(doi) = item["DOI"].as_str() {
                        record.identifiers.push(Identifier {
                            kind: IdentifierKind::Doi,
                            value: doi.to_string(),
                        });
                    }
                }
                _ => {}
            }
        }

        out.push(record);
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_books_record() {
        let json: Value = serde_json::from_str(
            r#"{"items":[{"volumeInfo":{
                "title":"Dune","authors":["Frank Herbert"],
                "publisher":"Chilton","publishedDate":"1965-08-01",
                "description":"<p>Set on the desert planet Arrakis.</p>",
                "language":"en","pageCount":412,
                "categories":["Fiction / Science Fiction"],
                "industryIdentifiers":[
                    {"type":"ISBN_10","identifier":"0441013597"},
                    {"type":"ISBN_13","identifier":"9780441013593"}],
                "imageLinks":{"thumbnail":"http://books.example/dune.jpg"}
            }}]}"#,
        )
        .unwrap();

        let records = parse_google_books(&json);

        assert_eq!(records.len(), 1);

        let record = &records[0];

        assert_eq!(record.title.as_deref(), Some("Dune"));
        assert_eq!(record.authors, vec!["Frank Herbert"]);
        assert_eq!(record.page_count, Some(412));
        assert_eq!(record.description.as_deref(), Some("Set on the desert planet Arrakis."));
        assert_eq!(
            record.cover_url.as_deref(),
            Some("https://books.example/dune.jpg")
        );
        assert_eq!(record.identifiers.len(), 2);
    }

    #[test]
    fn series_hints() {
        assert_eq!(
            parse_series_hint("The Way of Kings, Book 1"),
            Some(("The Way of Kings".to_string(), Some(1.0)))
        );
        assert_eq!(
            parse_series_hint("Book 3 of the Mistborn Saga"),
            Some(("Mistborn Saga".to_string(), Some(3.0)))
        );
        assert_eq!(parse_series_hint("A standalone novel"), None);
    }

    #[test]
    fn openlibrary_record() {
        let json: Value = serde_json::from_str(
            r#"{"docs":[{
                "title":"Dune",
                "author_name":["Frank Herbert"],
                "publisher":["Chilton"],
                "first_publish_year":1965,
                "language":["eng"],
                "subject":["Science fiction","Desert planets"],
                "isbn":["0441013597","9780441013593"],
                "cover_i":12345,
                "number_of_pages_median":412
            }]}"#,
        )
        .unwrap();

        let records = parse_openlibrary(&json);
        let record = &records[0];

        assert_eq!(record.title.as_deref(), Some("Dune"));
        assert_eq!(record.published.as_deref(), Some("1965"));
        assert_eq!(record.language.as_deref(), Some("eng"));
        assert_eq!(record.subjects.len(), 2);
        assert_eq!(
            record.cover_url.as_deref(),
            Some("https://covers.openlibrary.org/b/id/12345-L.jpg")
        );
        assert_eq!(record.identifiers.len(), 2);
    }

    #[test]
    fn crossref_record_strips_markup() {
        let json: Value = serde_json::from_str(
            r#"{"message":{"items":[{
                "title":["Attention Is All You Need"],
                "author":[{"given":"Ashish","family":"Vaswani"}],
                "publisher":"arXiv",
                "issued":{"date-parts":[[2017,6,12]]},
                "abstract":"<jats:p>We propose a new architecture.</jats:p>",
                "subject":["Computer Science"],
                "DOI":"10.48550/arXiv.1706.03762"
            }]}}"#,
        )
        .unwrap();

        let records = parse_crossref(&json);
        let record = &records[0];

        assert_eq!(record.title.as_deref(), Some("Attention Is All You Need"));
        assert_eq!(record.authors, vec!["Ashish Vaswani"]);
        assert_eq!(record.published.as_deref(), Some("2017"));
        assert_eq!(
            record.description.as_deref(),
            Some("We propose a new architecture.")
        );
        assert!(record.identifiers.iter().any(|i| i.kind == IdentifierKind::Doi));
    }

    #[test]
    fn empty_payloads_are_not_errors() {
        assert!(parse_google_books(&serde_json::json!({})).is_empty());
        assert!(parse_openlibrary(&serde_json::json!({"docs":[]})).is_empty());
        assert!(parse_crossref(&serde_json::json!({"message":{}})).is_empty());
    }
}
