//! Codeberg storage backend, implemented against the Forgejo/Gitea API — so
//! it also works for self-hosted Forgejo and Gitea via `base_url`.
//!
//! Codeberg (codeberg.org) runs Forgejo and is a trusted default provider
//! alongside GitHub and GitLab.

use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::json;

use incipit::{error::Error, storage::Storage};

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ForgejoConfig {
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    /// e.g. `https://codeberg.org` (default) or any Forgejo/Gitea instance.
    #[serde(default)]
    pub base_url: Option<String>,
}

pub struct ForgejoStorage {
    owner: String,
    repo: String,
    prefix: String,
    branch: String,
    token: Option<String>,
    base: String,
    agent: ureq::Agent,
}

#[derive(Deserialize)]
struct ContentFile {
    content: Option<String>,
    sha: String,
}

#[derive(Deserialize)]
struct ContentEntry {
    name: String,
    #[serde(rename = "type")]
    kind: String,
}

impl ForgejoStorage {
    /// `rest` is `owner/repo[/prefix]`.
    pub fn from_uri(rest: &str, config: ForgejoConfig) -> Result<Self, Error> {
        let parts: Vec<&str> = rest.trim_matches('/').splitn(3, '/').collect();

        if parts.len() < 2 || parts[0].is_empty() || parts[1].is_empty() {
            return Err(Error::Config(
                "codeberg URI needs owner/repo: codeberg://owner/repo/dir".into(),
            ));
        }

        let token = match config.token {
            Some(v) if v.starts_with("env:") => std::env::var(&v[4..]).ok(),
            Some(v) if !v.is_empty() => Some(v),
            _ => std::env::var("CODEBERG_TOKEN")
                .ok()
                .or_else(|| std::env::var("FORGEJO_TOKEN").ok()),
        };

        Ok(ForgejoStorage {
            owner: parts[0].to_string(),
            repo: parts[1].to_string(),
            prefix: parts.get(2).copied().unwrap_or("").trim_matches('/').to_string(),
            branch: config.branch.unwrap_or_else(|| "main".to_string()),
            token,
            base: config
                .base_url
                .unwrap_or_else(|| "https://codeberg.org".to_string())
                .trim_end_matches('/')
                .to_string(),
            agent: ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build()
                .new_agent(),
        })
    }

    fn full_path(&self, path: &Path) -> String {
        let rel = path.to_string_lossy().replace('\\', "/");
        let rel = rel.trim_matches('/');

        match (self.prefix.is_empty(), rel.is_empty()) {
            (true, _) => rel.to_string(),
            (false, true) => self.prefix.clone(),
            (false, false) => format!("{}/{}", self.prefix, rel),
        }
    }

    fn url(&self, full: &str) -> String {
        format!(
            "{}/api/v1/repos/{}/{}/contents/{}?ref={}",
            self.base, self.owner, self.repo, full, self.branch
        )
    }

    fn send(
        &self,
        method: &str,
        url: &str,
        body: Option<serde_json::Value>,
    ) -> Result<(u16, Vec<u8>), Error> {
        let mut builder = http::Request::builder().method(method).uri(url);

        if let Some(token) = &self.token {
            builder = builder.header("authorization", format!("token {token}"));
        }

        builder = builder.header("user-agent", "incipit");

        let payload: Vec<u8> = match body {
            Some(json_body) => {
                builder = builder.header("content-type", "application/json");
                serde_json::to_vec(&json_body)?
            }
            None => Vec::new(),
        };

        let request = builder.body(payload).map_err(|e| Error::Http(e.to_string()))?;

        match self.agent.run(request) {
            Ok(mut r) => {
                let status = r.status().as_u16();
                let body = r
                    .body_mut()
                    .read_to_vec()
                    .map_err(|e| Error::Http(e.to_string()))?;
                Ok((status, body))
            }
            Err(ureq::Error::StatusCode(code)) => Ok((code, Vec::new())),
            Err(e) => Err(Error::Http(e.to_string())),
        }
    }

    fn sha_of(&self, full: &str) -> Result<Option<String>, Error> {
        let (status, body) = self.send("GET", &self.url(full), None)?;

        match status {
            200 => {
                let file: ContentFile = serde_json::from_slice(&body)
                    .map_err(|e| Error::Http(format!("forgejo response: {e}")))?;
                Ok(Some(file.sha))
            }
            404 => Ok(None),
            other => Err(Error::Http(format!("forgejo GET {full}: status {other}"))),
        }
    }
}

fn not_found(path: &str) -> Error {
    Error::IO(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        path.to_string(),
    ))
}

impl Storage for ForgejoStorage {
    fn read(&self, path: PathBuf) -> Result<Vec<u8>, Error> {
        let full = self.full_path(&path);

        let (status, body) = self.send("GET", &self.url(&full), None)?;

        match status {
            200 => {}
            404 => return Err(not_found(&full)),
            other => return Err(Error::Http(format!("forgejo GET {full}: status {other}"))),
        }

        let file: ContentFile = serde_json::from_slice(&body)
            .map_err(|e| Error::Http(format!("forgejo response: {e}")))?;

        let encoded = file
            .content
            .ok_or_else(|| Error::Http(format!("'{full}' is a directory, not a file")))?;

        let clean: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();

        STANDARD
            .decode(clean)
            .map_err(|e| Error::Http(format!("forgejo base64: {e}")))
    }

    fn write(&self, path: PathBuf, data: &[u8]) -> Result<(), Error> {
        let full = self.full_path(&path);
        let sha = self.sha_of(&full)?;

        let mut body = json!({
            "content": STANDARD.encode(data),
            "message": format!("incipit: write {full}"),
            "branch": self.branch,
        });

        // Create is POST, update is PUT and must name the current blob.
        let method = match &sha {
            Some(sha) => {
                body["sha"] = json!(sha);
                "PUT"
            }
            None => "POST",
        };

        let (status, _) = self.send(method, &self.url(&full), Some(body))?;

        if !(200..300).contains(&status) {
            return Err(Error::Http(format!("forgejo {method} {full}: status {status}")));
        }

        Ok(())
    }

    fn delete(&self, path: PathBuf) -> Result<(), Error> {
        let full = self.full_path(&path);

        if let Ok(entries) = self.list(path.clone()) {
            if !entries.is_empty() {
                for entry in entries {
                    self.delete(path.join(entry.trim_end_matches('/')))?;
                }

                return Ok(());
            }
        }

        let Some(sha) = self.sha_of(&full)? else {
            return Err(not_found(&full));
        };

        let body = json!({
            "sha": sha,
            "message": format!("incipit: delete {full}"),
            "branch": self.branch,
        });

        let (status, _) = self.send("DELETE", &self.url(&full), Some(body))?;

        if !(200..300).contains(&status) {
            return Err(Error::Http(format!("forgejo DELETE {full}: status {status}")));
        }

        Ok(())
    }

    fn list(&self, path: PathBuf) -> Result<Vec<String>, Error> {
        let full = self.full_path(&path);

        let (status, body) = self.send("GET", &self.url(&full), None)?;

        match status {
            200 => {}
            404 => return Ok(Vec::new()),
            other => return Err(Error::Http(format!("forgejo LIST {full}: status {other}"))),
        }

        if serde_json::from_slice::<ContentFile>(&body).is_ok() {
            // A file was listed where a directory was expected.
            return Ok(Vec::new());
        }

        let entries: Vec<ContentEntry> = serde_json::from_slice(&body)
            .map_err(|e| Error::Http(format!("forgejo listing: {e}")))?;

        let mut names: Vec<String> = entries
            .into_iter()
            .map(|e| {
                if e.kind == "dir" {
                    format!("{}/", e.name)
                } else {
                    e.name
                }
            })
            .collect();

        names.sort();

        Ok(names)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storage() -> ForgejoStorage {
        ForgejoStorage {
            owner: "me".into(),
            repo: "books".into(),
            prefix: "shelf".into(),
            branch: "main".into(),
            token: None,
            base: "https://codeberg.org".into(),
            agent: ureq::Agent::config_builder().build().new_agent(),
        }
    }

    #[test]
    fn builds_urls() {
        let s = storage();

        assert_eq!(s.full_path(Path::new("books/index.json")), "shelf/books/index.json");
        assert_eq!(
            s.url("shelf/books/index.json"),
            "https://codeberg.org/api/v1/repos/me/books/contents/shelf/books/index.json?ref=main"
        );
    }

    #[test]
    fn parses_uri_and_defaults() {
        let s = ForgejoStorage::from_uri("me/books/library", ForgejoConfig::default()).unwrap();

        assert_eq!(s.owner, "me");
        assert_eq!(s.repo, "books");
        assert_eq!(s.prefix, "library");
        assert_eq!(s.base, "https://codeberg.org");

        // Self-hosted Forgejo/Gitea works through base_url.
        let self_hosted = ForgejoStorage::from_uri(
            "team/shelf",
            ForgejoConfig {
                base_url: Some("https://git.example.org/".into()),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(self_hosted.base, "https://git.example.org");
        assert!(ForgejoStorage::from_uri("nope", ForgejoConfig::default()).is_err());
    }
}
