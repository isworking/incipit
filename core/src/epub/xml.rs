//! Small XML helpers shared by the EPUB parsers. Namespace-prefixed names
//! are matched by local part only ("dc:title" matches "title") so we do not
//! need namespace resolution machinery.

use quick_xml::events::BytesStart;

/// True if `name` is `local` or `<prefix>:<local>`.
pub(crate) fn is_named(name: &[u8], local: &str) -> bool {
    let local = local.as_bytes();

    if name == local {
        return true;
    }

    name.rsplit(|&b| b == b':').next() == Some(local)
}

/// First attribute whose key is `key` or `<prefix>:<key>`, decoded.
/// Malformed attributes are skipped rather than failing the parse.
pub(crate) fn attr(e: &BytesStart<'_>, key: &[u8]) -> Option<String> {
    for a in e.attributes() {
        let Ok(a) = a else { continue };

        let matches = a.key.as_ref() == key
            || a.key.as_ref().rsplit(|&b| b == b':').next() == Some(key);

        if matches {
            return a
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .ok()
                .map(|v| v.into_owned());
        }
    }

    None
}
