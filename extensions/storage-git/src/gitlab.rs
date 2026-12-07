//! GitLab storage backend (REST v4). Works with gitlab.com and self-hosted
//! GitLab, mirroring the GitHub backend's file-per-commit model through
//! GitLab's Repository Files API.

use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::json;

use incipit::{error::Error, storage::Storage};

#[derive(Debug, Clone, Deserialize, Default)]
pub struct GitLabConfig {
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    /// e.g. `https://gitlab.com` or a self-hosted instance.
    #[serde(default)]
    pub base_url: Option<String>,
}

pub struct GitLabStorage {
    project: String,
    prefix: String,
    branch: String,
    token: Option<String>,
    base: String,
    agent: ureq::Agent,
}

#[derive(Deserialize)]
struct FileMeta {
    #[allow(dead_code)]
    blob_id: Option<String>,
}

impl GitLabStorage {
    /// `rest` is `owner/repo[/prefix]`.
    pub fn from_uri(rest: &str, config: GitLabConfig) -> Result<Self, Error> {
        let project = rest.trim_matches('/');

        if project.is_empty() {
            return Err(Error::Config(
                "gitlab URI needs a project: gitlab://owner/repo/dir".into(),
            ));
        }

        let (project, prefix) = match project.split_once('/') {
            Some((owner, tail)) => match tail.split_once('/') {
                Some((repo, dir)) => (format!("{owner}/{repo}"), dir.to_string()),
                None => (format!("{owner}/{tail}"), String::new()),
            },
            None => {
                return Err(Error::Config(
                    "gitlab URI needs owner/repo: gitlab://owner/repo/dir".into(),
                ));
            }
        };

        let token = match config.token {
            Some(v) if v.starts_with("env:") => std::env::var(&v[4..]).ok(),
            Some(v) if !v.is_empty() => Some(v),
            _ => std::env::var("GITLAB_TOKEN").ok(),
        };

        Ok(GitLabStorage {
            project,
            prefix: prefix.trim_matches('/').to_string(),
            branch: config.branch.unwrap_or_else(|| "main".to_string()),
            token,
            base: config
                .base_url
                .unwrap_or_else(|| "https://gitlab.com".to_string())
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

    fn api(&self, suffix: &str) -> String {
        format!(
            "{}/api/v4/projects/{}",
            self.base,
            encode_component(&self.project)
        ) + suffix
    }

    fn file_url(&self, full: &str, raw: bool) -> String {
        let encoded = encode_component(full);

        if raw {
            self.api(&format!("/repository/files/{encoded}/raw?ref={}", self.branch))
        } else {
            self.api(&format!("/repository/files/{encoded}?ref={}", self.branch))
        }
    }

    fn send(&self, method: &str, url: &str, body: Option<serde_json::Value>) -> Result<(u16, Vec<u8>), Error> {
        let mut builder = http::Request::builder().method(method).uri(url);

        if let Some(token) = &self.token {
            builder = builder.header("private-token", token);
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

    fn exists(&self, full: &str) -> Result<bool, Error> {
        let (status, _) = self.send("GET", &self.file_url(full, false), None)?;

        match status {
            200 => Ok(true),
            404 => Ok(false),
            other => Err(Error::Http(format!("gitlab HEAD {full}: status {other}"))),
        }
    }
}

fn encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());

    for byte in s.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }

    out
}

fn not_found(path: &str) -> Error {
    Error::IO(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        path.to_string(),
    ))
}

impl Storage for GitLabStorage {
    fn read(&self, path: PathBuf) -> Result<Vec<u8>, Error> {
        let full = self.full_path(&path);

        let (status, body) = self.send("GET", &self.file_url(&full, true), None)?;

        match status {
            200 => Ok(body),
            404 => Err(not_found(&full)),
            other => Err(Error::Http(format!("gitlab GET {full}: status {other}"))),
        }
    }

    fn write(&self, path: PathBuf, data: &[u8]) -> Result<(), Error> {
        let full = self.full_path(&path);
        let exists = self.exists(&full)?;

        let body = json!({
            "branch": self.branch,
            "content": STANDARD.encode(data),
            "encoding": "base64",
            "commit_message": format!("incipit: write {full}"),
        });

        let method = if exists { "PUT" } else { "POST" };
        let (status, _) = self.send(method, &self.file_url(&full, false), Some(body))?;

        if !(200..300).contains(&status) {
            return Err(Error::Http(format!("gitlab {method} {full}: status {status}")));
        }

        Ok(())
    }

    fn delete(&self, path: PathBuf) -> Result<(), Error> {
        let full = self.full_path(&path);

        // Directory: delete every file beneath it.
        if let Ok(entries) = self.list(path.clone()) {
            if !entries.is_empty() {
                for entry in entries {
                    self.delete(path.join(entry.trim_end_matches('/')))?;
                }

                return Ok(());
            }
        }

        let body = json!({
            "branch": self.branch,
            "commit_message": format!("incipit: delete {full}"),
        });

        let (status, _) = self.send("DELETE", &self.file_url(&full, false), Some(body))?;

        match status {
            200 | 204 => Ok(()),
            404 => Err(not_found(&full)),
            other => Err(Error::Http(format!("gitlab DELETE {full}: status {other}"))),
        }
    }

    fn list(&self, path: PathBuf) -> Result<Vec<String>, Error> {
        let dir = self.full_path(&path);
        let mut names = Vec::new();
        let mut page = 1;

        loop {
            let url = self.api(&format!(
                "/repository/tree?path={}&ref={}&per_page=100&page={page}",
                encode_component(&dir),
                self.branch
            ));

            let (status, body) = self.send("GET", &url, None)?;

            match status {
                200 => {}
                404 => return Ok(Vec::new()),
                other => return Err(Error::Http(format!("gitlab LIST {dir}: status {other}"))),
            }

            let entries: Vec<serde_json::Value> = serde_json::from_slice(&body)
                .map_err(|e| Error::Http(format!("gitlab tree: {e}")))?;

            let count = entries.len();

            for entry in entries {
                let name = entry["name"].as_str().unwrap_or_default().to_string();
                let kind = entry["type"].as_str().unwrap_or("blob");

                if name.is_empty() {
                    continue;
                }

                names.push(if kind == "tree" {
                    format!("{name}/")
                } else {
                    name
                });
            }

            if count < 100 {
                break;
            }

            page += 1;
        }

        names.sort();

        Ok(names)
    }
}

impl GitLabStorage {
    /// Reads a file's blob metadata (used to confirm a file's existence in
    /// environments where the raw endpoint answers 200 for missing paths).
    #[allow(dead_code)]
    fn meta(&self, full: &str) -> Result<Option<FileMeta>, Error> {
        let (status, body) = self.send("GET", &self.file_url(full, false), None)?;

        match status {
            200 => Ok(serde_json::from_slice(&body).ok()),
            _ => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn storage() -> GitLabStorage {
        GitLabStorage {
            project: "group/book".into(),
            prefix: "shelf".into(),
            branch: "main".into(),
            token: None,
            base: "https://gitlab.com".into(),
            agent: ureq::Agent::config_builder().build().new_agent(),
        }
    }

    #[test]
    fn builds_urls() {
        let s = storage();

        assert_eq!(s.full_path(Path::new("books/index.json")), "shelf/books/index.json");
        assert_eq!(
            s.file_url("shelf/a b.json", true),
            "https://gitlab.com/api/v4/projects/group%2Fbook/repository/files/shelf%2Fa%20b.json/raw?ref=main"
        );
        assert_eq!(
            s.file_url("shelf/x.json", false),
            "https://gitlab.com/api/v4/projects/group%2Fbook/repository/files/shelf%2Fx.json?ref=main"
        );
    }

    #[test]
    fn parses_uri() {
        let s = GitLabStorage::from_uri(
            "group/book/library",
            GitLabConfig {
                token: Some("env:INCIPIT_TEST_MISSING".into()),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(s.project, "group/book");
        assert_eq!(s.prefix, "library");
        assert!(s.token.is_none());

        assert!(GitLabStorage::from_uri("", GitLabConfig::default()).is_err());
        assert!(GitLabStorage::from_uri("onlyowner", GitLabConfig::default()).is_err());
    }
}
