//! Amazon S3 (and S3-compatible: MinIO, R2, Backblaze B2, ...) storage
//! backend, signed with SigV4. Objects map directly onto keys under an
//! optional prefix.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::{
    error::Error,
    storage::{
        Storage,
        sigv4::{SigningParams, amz_date, sign, uri_encode},
    },
};

#[derive(Debug, Clone, Deserialize, Default)]
pub struct S3Config {
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub access_key: Option<String>,
    #[serde(default)]
    pub secret_key: Option<String>,
    /// Custom endpoint (MinIO/R2); switches to path-style addressing.
    #[serde(default)]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub path_style: Option<bool>,
}

pub struct S3Storage {
    bucket: String,
    prefix: String,
    region: String,
    access_key: String,
    secret_key: String,
    endpoint: Option<String>,
    path_style: bool,
}

impl S3Storage {
    /// `rest` is the URI tail: `bucket/prefix`.
    pub fn from_uri(rest: &str, config: S3Config) -> Result<Self, Error> {
        let rest = rest.trim_start_matches('/');

        let (bucket, prefix) = rest
            .split_once('/')
            .map(|(b, p)| (b.to_string(), p.to_string()))
            .unwrap_or_else(|| (rest.to_string(), String::new()));

        if bucket.is_empty() {
            return Err(Error::Config("s3 URI needs a bucket: s3://bucket/prefix".into()));
        }

        let access_key = resolve(config.access_key)
            .ok_or_else(|| Error::Config("s3: access_key is required".into()))?;
        let secret_key = resolve(config.secret_key)
            .ok_or_else(|| Error::Config("s3: secret_key is required".into()))?;

        let region = config.region.unwrap_or_else(|| "us-east-1".to_string());

        let path_style = config.path_style.unwrap_or(config.endpoint.is_some());

        Ok(S3Storage {
            bucket,
            prefix: prefix.trim_matches('/').to_string(),
            region,
            access_key,
            secret_key,
            endpoint: config.endpoint.map(|e| e.trim_end_matches('/').to_string()),
            path_style,
        })
    }

    fn key(&self, path: &Path) -> String {
        let rel = path.to_string_lossy().replace('\\', "/");
        let rel = rel.trim_matches('/');

        match (self.prefix.is_empty(), rel.is_empty()) {
            (true, _) => rel.to_string(),
            (false, true) => self.prefix.clone(),
            (false, false) => format!("{}/{}", self.prefix, rel),
        }
    }

    /// (scheme://host, path) for a key.
    fn target(&self, key: &str) -> (String, String) {
        let encoded = uri_encode(key, true);

        match &self.endpoint {
            Some(endpoint) => {
                let path = if self.path_style {
                    format!("/{}/{}", self.bucket, encoded)
                } else {
                    format!("/{encoded}")
                };
                (endpoint.clone(), path)
            }
            None => {
                if self.path_style {
                    (
                        format!("https://s3.{}.amazonaws.com", self.region),
                        format!("/{}/{}", self.bucket, encoded),
                    )
                } else {
                    (
                        format!("https://{}.s3.{}.amazonaws.com", self.bucket, self.region),
                        format!("/{encoded}"),
                    )
                }
            }
        }
    }

    fn execute(
        &self,
        method: &str,
        key: &str,
        query: Vec<(String, String)>,
        body: Option<&[u8]>,
    ) -> Result<Vec<u8>, Error> {
        let (base, path) = self.target(key);
        let host = base
            .split("://")
            .nth(1)
            .ok_or_else(|| Error::Config(format!("invalid endpoint: {base}")))?;

        let date = amz_date(std::time::SystemTime::now());

        let headers = sign(&SigningParams {
            method,
            host,
            path: &path,
            query: query.clone(),
            amz_date: &date,
            region: &self.region,
            service: "s3",
            access_key: &self.access_key,
            secret_key: &self.secret_key,
            payload_hash: "UNSIGNED-PAYLOAD",
        });

        let mut url = format!("{base}{path}");

        if !query.is_empty() {
            let qs = query
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("&");
            url.push('?');
            url.push_str(&qs);
        }

        let result = match method {
            "GET" => {
                let request = headers.iter().fold(ureq::get(&url), |r, (k, v)| {
                    r.header(k.as_str(), v.as_str())
                });
                request.call()
            }
            "DELETE" => {
                let request = headers.iter().fold(ureq::delete(&url), |r, (k, v)| {
                    r.header(k.as_str(), v.as_str())
                });
                request.call()
            }
            "PUT" => {
                let request = headers.iter().fold(ureq::put(&url), |r, (k, v)| {
                    r.header(k.as_str(), v.as_str())
                });
                request.send(body.unwrap_or_default())
            }
            other => return Err(Error::Config(format!("unsupported method {other}"))),
        };

        let mut response = match result {
            Ok(response) => response,
            Err(ureq::Error::StatusCode(404)) => {
                return Err(not_found(&self.key(Path::new(key))));
            }
            Err(ureq::Error::StatusCode(code)) => {
                return Err(Error::Http(format!("s3 {method} {key}: status {code}")));
            }
            Err(e) => return Err(Error::Http(e.to_string())),
        };

        response
            .body_mut()
            .read_to_vec()
            .map_err(|e| Error::Http(e.to_string()))
    }

    fn list_keys(&self, prefix: &str) -> Result<Vec<String>, Error> {
        let mut keys = Vec::new();
        let mut token: Option<String> = None;

        loop {
            let mut query = vec![
                ("list-type".to_string(), "2".to_string()),
                ("prefix".to_string(), uri_encode(prefix, false)),
                ("max-keys".to_string(), "1000".to_string()),
            ];

            if let Some(t) = &token {
                query.push(("continuation-token".to_string(), uri_encode(t, false)));
            }

            let body = self.execute("GET", "", query, None)?;
            let (page_keys, next) = parse_list(&body)?;

            keys.extend(page_keys);

            match next {
                Some(t) => token = Some(t),
                None => break,
            }
        }

        Ok(keys)
    }
}

fn resolve(value: Option<String>) -> Option<String> {
    match value {
        Some(v) if v.starts_with("env:") => std::env::var(&v[4..]).ok(),
        Some(v) if !v.is_empty() => Some(v),
        _ => None,
    }
}

fn not_found(key: &str) -> Error {
    Error::IO(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        key.to_string(),
    ))
}

/// Extracts keys plus the pagination token from a ListObjectsV2 response.
fn parse_list(xml: &[u8]) -> Result<(Vec<String>, Option<String>), Error> {
    use quick_xml::{Reader, events::Event};

    let mut reader = Reader::from_reader(xml);
    let mut keys = Vec::new();
    let mut next_token = None;
    let mut in_key = false;
    let mut in_token = false;
    let mut truncated = false;
    let mut in_truncated = false;
    let mut buf = Vec::new();

    loop {
        buf.clear();

        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => match e.name().as_ref() {
                b"Key" => in_key = true,
                b"NextContinuationToken" => in_token = true,
                b"IsTruncated" => in_truncated = true,
                _ => {}
            },
            Ok(Event::Text(ref e)) => {
                let text = e.decode().unwrap_or_default().to_string();

                if in_key {
                    keys.push(text);
                } else if in_token {
                    next_token = Some(text);
                } else if in_truncated {
                    truncated = text.trim() == "true";
                }
            }
            Ok(Event::End(ref e)) => match e.name().as_ref() {
                b"Key" => in_key = false,
                b"NextContinuationToken" => in_token = false,
                b"IsTruncated" => in_truncated = false,
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => return Err(Error::Xml(e)),
            _ => {}
        }
    }

    Ok((keys, if truncated { next_token } else { None }))
}

impl Storage for S3Storage {
    fn read(&self, path: PathBuf) -> Result<Vec<u8>, Error> {
        self.execute("GET", &self.key(&path), Vec::new(), None)
    }

    fn write(&self, path: PathBuf, data: &[u8]) -> Result<(), Error> {
        self.execute("PUT", &self.key(&path), Vec::new(), Some(data))
            .map(|_| ())
    }

    fn delete(&self, path: PathBuf) -> Result<(), Error> {
        let key = self.key(&path);

        // Deleting a prefix means listing and deleting every key under it.
        let entries = self.list(path.clone())?;

        if entries.is_empty() {
            let existing = self.list_keys(&format!("{key}/"))?;

            if existing.is_empty() {
                return match self.execute("DELETE", &key, Vec::new(), None) {
                    Ok(_) => Ok(()),
                    Err(e) => Err(e),
                };
            }

            for child in existing {
                self.execute("DELETE", &child, Vec::new(), None)?;
            }

            return Ok(());
        }

        self.execute("DELETE", &key, Vec::new(), None).map(|_| ())
    }

    fn list(&self, path: PathBuf) -> Result<Vec<String>, Error> {
        let base = self.key(&path);
        let prefix = if base.is_empty() {
            String::new()
        } else {
            format!("{base}/")
        };

        let mut entries = std::collections::BTreeSet::new();

        for key in self.list_keys(&prefix)? {
            let Some(rest) = key.strip_prefix(&prefix) else {
                continue;
            };

            if rest.is_empty() {
                continue;
            }

            match rest.split_once('/') {
                Some((dir, _)) => {
                    entries.insert(format!("{dir}/"));
                }
                None => {
                    entries.insert(rest.to_string());
                }
            }
        }

        Ok(entries.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_keys_with_prefix() {
        let storage = S3Storage {
            bucket: "b".into(),
            prefix: "shelf".into(),
            region: "us-east-1".into(),
            access_key: "a".into(),
            secret_key: "s".into(),
            endpoint: None,
            path_style: false,
        };

        assert_eq!(storage.key(Path::new("books/index.json")), "shelf/books/index.json");

        let (base, path) = storage.target("shelf/x y.png");
        assert_eq!(base, "https://b.s3.us-east-1.amazonaws.com");
        assert_eq!(path, "/shelf/x%20y.png");
    }

    #[test]
    fn parses_list_responses() {
        let xml = br#"<?xml version="1.0"?><ListBucketResult>
            <IsTruncated>false</IsTruncated>
            <Contents><Key>shelf/books/index.json</Key></Contents>
            <Contents><Key>shelf/books/a/manifest.json</Key></Contents>
        </ListBucketResult>"#;

        let (keys, next) = parse_list(xml).unwrap();

        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0], "shelf/books/index.json");
        assert!(next.is_none());
    }

    #[test]
    fn reads_secrets_from_env() {
        unsafe { std::env::set_var("INCIPIT_TEST_S3_KEY", "sekrit") };

        assert_eq!(
            resolve(Some("env:INCIPIT_TEST_S3_KEY".into())).as_deref(),
            Some("sekrit")
        );
        assert_eq!(resolve(Some("env:MISSING_VAR_X".into())), None);
        assert_eq!(resolve(Some(String::new())), None);
    }
}
