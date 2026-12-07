//! EPUB Canonical Fragment Identifiers.
//!
//! A CFI names a location inside an EPUB: `/6/4[chap03]!/4/2/1:0` is
//! "chapter 3 in the spine, body's second child, first child, character
//! offset 0". Incipit stores chapter-level CFIs so a bookmark or reading
//! position still resolves after the book is re-imported or repacked, which
//! byte offsets and array indices cannot promise.

/// The spine step index: the package document is step 6 of the container,
/// spine is its 4th element, itemrefs start at 2.
const SPINE_STEP: usize = 6;
const SPINE_ITEM_STEP: usize = 4;

/// Chapter-level CFI: `/6/4[idref]!` — the `!` marks the indirection into
/// the referenced content document.
pub fn chapter_cfi(spine_index: usize, idref: &str) -> String {
    let idref = sanitize_idref(idref);

    format!(
        "/{SPINE_STEP}/{SPINE_ITEM_STEP}[{}]!",
        if idref.is_empty() {
            (spine_index + 2).to_string()
        } else {
            idref
        }
    )
}

/// Extends a chapter CFI to an element: `/…!/4/2/1`.
pub fn element_cfi(chapter: &str, path: &[usize]) -> String {
    let mut out = chapter.trim_end_matches('!').to_string();
    out.push('!');

    for step in path {
        out.push('/');
        out.push_str(&step.to_string());
    }

    out
}

/// Adds a character offset to an element CFI: `/…!/4/2/1:0`.
pub fn with_offset(cfi: &str, offset: usize) -> String {
    format!("{}:{offset}", cfi.split(':').next().unwrap_or(cfi))
}

/// Parses a CFI back into its spine element, returning the index encoded in
/// the spine step (2 for the first itemref) and the optional id assertion.
pub fn parse_chapter_cfi(cfi: &str) -> Option<(usize, Option<String>)> {
    let mut parts = cfi.trim().trim_start_matches('/').split('/');

    let container = parts.next()?.parse::<usize>().ok()?;

    if container != SPINE_STEP {
        return None;
    }

    let spine = parts.next()?.split('!').next()?;

    let (step, bracket) = match spine.split_once('[') {
        Some((number, rest)) => (number.parse::<usize>().ok()?, Some(rest.trim_end_matches(']'))),
        None => (spine.parse::<usize>().ok()?, None),
    };

    // A bracketed value that is all digits is an index assertion, not an id.
    let (index, id) = match bracket {
        Some(content) if !content.is_empty() => match content.parse::<usize>() {
            Ok(child) => (child, None),
            Err(_) => (step, Some(content.to_string())),
        },
        _ => (step, None),
    };

    Some((index, id))
}

/// CFIs only allow a restricted id charset; anything else is stripped so a
/// hostile OPF cannot inject steps into the identifier.
fn sanitize_idref(idref: &str) -> String {
    idref
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '.')
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_chapter_cfi() {
        assert_eq!(chapter_cfi(0, "chap01"), "/6/4[chap01]!");
        assert_eq!(chapter_cfi(3, ""), "/6/4[5]!");
    }

    #[test]
    fn round_trips() {
        // With an id assertion the step number is the constant spine step,
        // so the spine position is recovered from the id, not the number.
        let cfi = chapter_cfi(2, "c2");

        assert_eq!(parse_chapter_cfi(&cfi), Some((4, Some("c2".into()))));

        // Without an id the numeric step carries the position.
        assert_eq!(
            parse_chapter_cfi(&chapter_cfi(3, "")),
            Some((5, None))
        );
    }

    #[test]
    fn strips_injection() {
        let cfi = chapter_cfi(0, "a/../../etc");

        assert_eq!(cfi, "/6/4[a....etc]!");
        assert_eq!(parse_chapter_cfi(&cfi), Some((4, Some("a....etc".into()))));
    }

    #[test]
    fn extends_to_elements_and_offsets() {
        let chapter = chapter_cfi(1, "x");

        assert_eq!(element_cfi(&chapter, &[4, 2]), "/6/4[x]!/4/2");
        assert_eq!(
            with_offset(&element_cfi(&chapter, &[4, 2, 1]), 37),
            "/6/4[x]!/4/2/1:37"
        );
    }

    #[test]
    fn rejects_foreign_cfi() {
        assert_eq!(parse_chapter_cfi("/2/4[x]!"), None);
        assert_eq!(parse_chapter_cfi("garbage"), None);
    }
}
