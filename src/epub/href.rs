//! Href resolution for EPUB packages.
//!
//! EPUB hrefs are relative to the OPF's directory (or the package root for
//! root-relative forms). Real-world files contain percent-encoding, `..`
//! segments, fragments and occasionally absolute paths; everything is
//! normalized here so the rest of the library deals with plain package paths.

/// Percent-decodes a path component string in place (best effort).
pub(crate) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();

    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = &s[i + 1..i + 3];

            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }

        out.push(bytes[i]);
        i += 1;
    }

    String::from_utf8_lossy(&out).into_owned()
}

/// Resolves `href` (as found in a document rooted at `base_dir`) to a
/// normalized package-relative path. Fragments and queries are stripped;
/// external URLs are returned unchanged.
pub(crate) fn resolve(base_dir: &str, href: &str) -> String {
    resolve_impl(base_dir, href, true)
}

/// Same normalization as [`resolve`], but without percent-decoding — used
/// as a fallback when a zip stores hrefs in their encoded form.
pub(crate) fn resolve_no_decode(base_dir: &str, href: &str) -> String {
    resolve_impl(base_dir, href, false)
}

fn resolve_impl(base_dir: &str, href: &str, decode: bool) -> String {
    let href = href.split('#').next().unwrap_or(href);
    let href = href.split('?').next().unwrap_or(href);

    if href.contains("://") {
        return href.to_string();
    }

    let href = if decode {
        percent_decode(href)
    } else {
        href.to_string()
    };

    let combined = if let Some(stripped) = href.strip_prefix('/') {
        stripped.to_string()
    } else if base_dir.is_empty() {
        href
    } else {
        format!("{}/{}", base_dir.trim_end_matches('/'), href)
    };

    let mut parts: Vec<&str> = Vec::new();

    for component in combined.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }

    parts.join("/")
}

/// Turns a package-relative path into a path relative to the OPF's
/// directory (the "volume root"). This is the canonical key space for
/// chapters and assets in the library.
pub(crate) fn rel_to_opf(base_dir: &str, package_path: &str) -> String {
    if base_dir.is_empty() {
        return package_path.to_string();
    }

    package_path
        .strip_prefix(&format!("{}/", base_dir.trim_end_matches('/')))
        .unwrap_or(package_path)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_relative_hrefs() {
        assert_eq!(resolve("OEBPS", "text/ch1.xhtml"), "OEBPS/text/ch1.xhtml");
        assert_eq!(resolve("OEBPS", "../images/x.png"), "images/x.png");
        assert_eq!(resolve("", "ch1.xhtml"), "ch1.xhtml");
        assert_eq!(resolve("EPUB", "./text/a.xhtml#frag"), "EPUB/text/a.xhtml");
        assert_eq!(resolve("EPUB", "/root/x.html"), "root/x.html");
    }

    #[test]
    fn decodes_percent_escapes() {
        assert_eq!(resolve("OEBPS", "my%20book/ch1.xhtml"), "OEBPS/my book/ch1.xhtml");
    }

    #[test]
    fn keeps_external_urls() {
        assert_eq!(resolve("OEBPS", "https://example.com/x"), "https://example.com/x");
    }

    #[test]
    fn strips_opf_prefix() {
        assert_eq!(rel_to_opf("OEBPS", "OEBPS/text/ch1.xhtml"), "text/ch1.xhtml");
        assert_eq!(rel_to_opf("", "ch1.xhtml"), "ch1.xhtml");
    }
}
