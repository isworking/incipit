//! GitHub storage backend: a library stored in a GitHub repository through
//! the Contents API. Every write is a commit, so a library gets version
//! history for free — and one HTTP round trip per file (batching lands with
//! the Git Data API later).

use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::json;

use incipit::{error::Error, storage::Storage};

#[derive(Debug, Clone, Deserialize, Default)]
pub struct GitHubConfig {
    /// `env:GITHUB_TOKEN` is the recommended form.
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub api_base: Option<String>,
}

pub struct GitHubStorage {
    owner: String,
    repo: String,
    prefix: String,
    branch: String,
    token: Option<String>,
    api: String,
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

impl GitHubStorage {
    /// `rest` is `owner/repo[/prefix]`.
    pub fn from_uri(rest: &str, config: GitHubConfig) -> Result<Self, Error> {
        let parts: Vec<&str> = rest.trim_matches('/').splitn(3, '/').collect();

        if parts.len() < 2 || parts[0].is_empty() || parts[1].is_empty() {
            return Err(Error::Config(
                "github URI needs owner/repo: gh://owner/repo/dir".into(),
            ));
        }

        let token = match config.token {
            Some(v) if v.starts_with("env:") => std::env::var(&v[4..]).ok(),
            Some(v) if !v.is_empty() => Some(v),
            _ => std::env::var("GITHUB_TOKEN").ok().or_else(|| std::env::var("GH_TOKEN").ok()),
        };

        Ok(GitHubStorage {
            owner: parts[0].to_string(),
            repo: parts[1].to_string(),
            prefix: parts.get(2).copied().unwrap_or("").trim_matches('/').to_string(),
            branch: config.branch.unwrap_or_else(|| "main".to_string()),
            token,
            api: config
                .api_base
                .unwrap_or_else(|| "https://api.github.com".to_string()),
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
            "{}/repos/{}/{}/contents/{}?ref={}",
            self.api, self.owner, self.repo, full, self.branch
        )
    }

    fn request(
        &self,
        method: &str,
        url: &str,
        body: Option<serde_json::Value>,
    ) -> Result<(u16, Vec<u8>), Error> {
        let mut builder = http::Request::builder().method(method).uri(url);

        for (k, v) in self.header_pairs() {
            builder = builder.header(k, v);
        }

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

    fn header_pairs(&self) -> Vec<(String, String)> {
        let mut headers = vec![
            ("accept".to_string(), "application/vnd.github+json".to_string()),
            ("x-github-api-version".to_string(), "2022-11-28".to_string()),
            ("user-agent".to_string(), "incipit".to_string()),
        ];

        if let Some(token) = &self.token {
            headers.push(("authorization".to_string(), format!("Bearer {token}")));
        }

        headers
    }

    fn file_meta(&self, full: &str) -> Result<Option<String>, Error> {
        let (status, body) = self.request("GET", &self.url(full), None)?;

        if status == 404 {
            return Ok(None);
        }

        if !(200..300).contains(&status) {
            return Err(Error::Http(format!("github GET {full}: status {status}")));
        }

        let file: ContentFile = serde_json::from_slice(&body)
            .map_err(|e| Error::Http(format!("github response: {e}")))?;

        Ok(Some(file.sha))
    }
}

fn not_found(path: &str) -> Error {
    Error::IO(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        path.to_string(),
    ))
}

impl Storage for GitHubStorage {
    fn read(&self, path: PathBuf) -> Result<Vec<u8>, Error> {
        let full = self.full_path(&path);

        let (status, body) = self.request("GET", &self.url(&full), None)?;

        if status == 404 {
            return Err(not_found(&full));
        }

        if !(200..300).contains(&status) {
            return Err(Error::Http(format!("github GET {full}: status {status}")));
        }

        let file: ContentFile = serde_json::from_slice(&body)
            .map_err(|e| Error::Http(format!("github response: {e}")))?;

        let encoded = file
            .content
            .ok_or_else(|| Error::Http(format!("'{full}' is a directory, not a file")))?;

        let clean: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();

        STANDARD
            .decode(clean)
            .map_err(|e| Error::Http(format!("github base64: {e}")))
    }

    fn write(&self, path: PathBuf, data: &[u8]) -> Result<(), Error> {
        let full = self.full_path(&path);
        let sha = self.file_meta(&full)?;

        let mut body = json!({
            "message": format!("incipit: write {full}"),
            "content": STANDARD.encode(data),
            "branch": self.branch,
        });

        if let Some(sha) = sha {
            body["sha"] = json!(sha);
        }

        let (status, _) = self.request("PUT", &self.url(&full), Some(body))?;

        if !(200..300).contains(&status) {
            return Err(Error::Http(format!("github PUT {full}: status {status}")));
        }

        Ok(())
    }

    fn delete(&self, path: PathBuf) -> Result<(), Error> {
        let full = self.full_path(&path);

        // Directory delete: remove every key underneath it.
        if let Ok(entries) = self.list(path.clone())
            && !entries.is_empty() {
                for entry in entries {
                    let name = entry.trim_end_matches('/');

                    self.delete(path.join(name))?;
                }

                return Ok(());
            }

        let Some(sha) = self.file_meta(&full)? else {
            return Err(not_found(&full));
        };

        let body = json!({
            "message": format!("incipit: delete {full}"),
            "sha": sha,
            "branch": self.branch,
        });

        let (status, _) = self.request("DELETE", &self.url(&full), Some(body))?;

        if !(200..300).contains(&status) {
            return Err(Error::Http(format!("github DELETE {full}: status {status}")));
        }

        Ok(())
    }

    fn list(&self, path: PathBuf) -> Result<Vec<String>, Error> {
        let full = self.full_path(&path);

        let (status, body) = self.request("GET", &self.url(&full), None)?;

        match status {
            200 => {}
            404 => return Ok(Vec::new()),
            _ => return Err(Error::Http(format!("github LIST {full}: status {status}"))),
        }

        if let Ok(file) = serde_json::from_slice::<ContentFile>(&body) {
            // A file was listed where a directory was expected.
            let _ = file;
            return Ok(Vec::new());
        }

        let entries: Vec<ContentEntry> = serde_json::from_slice(&body)
            .map_err(|e| Error::Http(format!("github listing: {e}")))?;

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
