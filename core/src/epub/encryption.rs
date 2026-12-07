//! `META-INF/encryption.xml` — what in the archive is encrypted, and why.
//!
//! Three cases matter:
//!
//! * **Font obfuscation** (IDPF and Adobe algorithms) — reversible, so the
//!   importer decrypts and stores normal font files.
//! * **AES encryption of content** — DRM. The importer records it, refuses to
//!   pretend the book is readable, and the library marks it as protected.
//! * Everything else — recorded and surfaced as a warning.

use quick_xml::{Reader, events::Event};

use crate::epub::xml::{attr, is_named};

/// Algorithm ids from the EPUB OCF and Adobe specifications.
pub const IDPF_OBFUSCATION: &str = "http://www.idpf.org/2008/embedding";
pub const ADOBE_OBFUSCATION: &str = "http://ns.adobe.com/pdf/enc#RC";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Protection {
    /// IDPF font obfuscation (SHA-1 of the unique identifier, XOR).
    IdpfObfuscation,
    /// Adobe font obfuscation (SHA-1 of the UUID, XOR).
    AdobeObfuscation,
    /// Anything else, e.g. `http://www.w3.org/2001/04/xmlenc#aes256-cbc`.
    Other(String),
}

#[derive(Debug, Clone)]
pub struct EncryptedResource {
    /// Archive path, decoded (e.g. `OEBPS/fonts/Sabon.ttf`).
    pub path: String,
    pub protection: Protection,
}

impl Protection {
    pub fn from_algorithm(algorithm: &str, path: &str) -> Self {
        match algorithm {
            IDPF_OBFUSCATION => Protection::IdpfObfuscation,
            ADOBE_OBFUSCATION => Protection::AdobeObfuscation,
            // Some producers omit the algorithm but still obfuscate fonts.
            "" if path.ends_with(".ttf")
                || path.ends_with(".otf")
                || path.ends_with(".woff")
                || path.ends_with(".woff2") =>
            {
                Protection::IdpfObfuscation
            }
            other => Protection::Other(other.to_string()),
        }
    }

    pub fn is_obfuscation(&self) -> bool {
        matches!(
            self,
            Protection::IdpfObfuscation | Protection::AdobeObfuscation
        )
    }

    pub fn is_drm(&self) -> bool {
        !self.is_obfuscation()
    }
}

#[derive(Debug, Clone, Default)]
pub struct EncryptionIndex {
    pub resources: Vec<EncryptedResource>,
}

impl EncryptionIndex {
    /// True when the archive carries real DRM (not merely font obfuscation).
    pub fn has_drm(&self) -> bool {
        self.resources.iter().any(|r| r.protection.is_drm())
    }

    pub fn protection_for(&self, path: &str) -> Option<&Protection> {
        self.resources
            .iter()
            .find(|r| r.path == path)
            .map(|r| &r.protection)
    }

    pub fn obfuscated(&self) -> impl Iterator<Item = &EncryptedResource> {
        self.resources
            .iter()
            .filter(|r| r.protection.is_obfuscation())
    }

    pub fn drm_paths(&self) -> Vec<&str> {
        self.resources
            .iter()
            .filter(|r| r.protection.is_drm())
            .map(|r| r.path.as_str())
            .collect()
    }
}

/// Parses `META-INF/encryption.xml`. Returns an empty index when the
/// document is absent or unreadable: encryption metadata must never block an
/// import by itself.
pub fn parse_encryption(xml: &[u8]) -> EncryptionIndex {
    let mut index = EncryptionIndex::default();
    let mut reader = Reader::from_reader(xml);

    let mut algorithm = String::new();
    let mut inside_cipher_reference = false;
    let mut saw_encrypted_data = false;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                let name = e.name();

                if is_named(name.as_ref(), "EncryptionMethod") {
                    algorithm = attr(e, b"Algorithm").unwrap_or_default();
                } else if is_named(name.as_ref(), "EncryptedData") {
                    saw_encrypted_data = true;
                    algorithm.clear();
                } else if is_named(name.as_ref(), "CipherReference") {
                    if let Some(uri) = attr(e, b"URI") {
                        let path = uri.trim_start_matches('/').to_string();

                        index.resources.push(EncryptedResource {
                            protection: Protection::from_algorithm(&algorithm, &path),
                            path,
                        });
                    } else {
                        inside_cipher_reference = true;
                    }
                }
            }

            Ok(Event::Text(ref e)) => {
                if inside_cipher_reference {
                    let path = e.decode().unwrap_or_default().trim().to_string();

                    if !path.is_empty() {
                        index.resources.push(EncryptedResource {
                            protection: Protection::from_algorithm(&algorithm, &path),
                            path,
                        });
                    }

                    inside_cipher_reference = false;
                }
            }

            Ok(Event::End(ref e)) => {
                if is_named(e.name().as_ref(), "CipherReference") {
                    inside_cipher_reference = false;
                }
            }

            Ok(Event::Eof) | Err(_) => break,

            _ => {}
        }
    }

    let _ = saw_encrypted_data;

    index
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_font_obfuscation() {
        let xml = br#"<?xml version="1.0"?>
<encryption xmlns="urn:oasis:names:tc:opendocument:xmlns:container"
            xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
  <enc:EncryptedData>
    <enc:EncryptionMethod Algorithm="http://www.idpf.org/2008/embedding"/>
    <enc:CipherData>
      <enc:CipherReference URI="OEBPS/fonts/Sabon.ttf"/>
    </enc:CipherData>
  </enc:EncryptedData>
</encryption>"#;

        let index = parse_encryption(xml);

        assert_eq!(index.resources.len(), 1);
        assert_eq!(
            index.protection_for("OEBPS/fonts/Sabon.ttf"),
            Some(&Protection::IdpfObfuscation)
        );
        assert!(!index.has_drm());
        assert_eq!(index.obfuscated().count(), 1);
    }

    #[test]
    fn detects_drm() {
        let xml = br#"<encryption xmlns:enc="http://www.w3.org/2001/04/xmlenc#">
  <enc:EncryptedData>
    <enc:EncryptionMethod Algorithm="http://www.w3.org/2001/04/xmlenc#aes256-cbc"/>
    <enc:CipherData><enc:CipherReference URI="OEBPS/ch1.xhtml"/></enc:CipherData>
  </enc:EncryptedData>
</encryption>"#;

        let index = parse_encryption(xml);

        assert!(index.has_drm());
        assert_eq!(index.drm_paths(), vec!["OEBPS/ch1.xhtml"]);
    }

    #[test]
    fn missing_encryption_is_empty() {
        assert!(!parse_encryption(b"").has_drm());
        assert!(parse_encryption(b"not xml at all").resources.is_empty());
    }
}
