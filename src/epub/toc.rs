//! Table-of-contents extraction from EPUB 3 nav documents and EPUB 2 NCX
//! files. Both parsers are best-effort: malformed regions are skipped and
//! whatever titles could be salvaged are returned.

use std::collections::HashMap;

use quick_xml::{Reader, events::Event};

use crate::epub::xml::{attr, is_named};

#[derive(Debug, Clone)]
pub struct TocEntry {
    pub title: String,
    pub href: String,
}

/// Extracts (title, href) pairs from an EPUB 3 `nav.xhtml` document,
/// preferring the nav marked `epub:type="toc"`.
pub fn parse_nav(xml: &[u8]) -> Vec<TocEntry> {
    let mut reader = Reader::from_reader(xml);

    // Stack of "is this nav a toc?" flags; entries are tagged accordingly.
    let mut nav_stack: Vec<bool> = Vec::new();
    let mut all_entries: Vec<(bool, TocEntry)> = Vec::new();

    let mut in_anchor = false;
    let mut current_href = String::new();
    let mut current_text = String::new();

    let mut buf = Vec::new();

    loop {
        buf.clear();

        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = e.name();

                if is_named(name.as_ref(), "nav") {
                    let typed = attr(e, b"epub:type")
                        .map(|t| t.split_whitespace().any(|x| x == "toc"))
                        .unwrap_or(false);
                    nav_stack.push(typed);
                } else if is_named(name.as_ref(), "a")
                    && nav_stack.last().copied().unwrap_or(false)
                {
                    in_anchor = true;
                    current_href = attr(e, b"href").unwrap_or_default();
                    current_text.clear();
                }
            }

            Ok(Event::Empty(ref e)) => {
                if is_named(e.name().as_ref(), "a")
                    && nav_stack.last().copied().unwrap_or(false)
                {
                    let href = attr(e, b"href").unwrap_or_default();
                    if !href.is_empty() {
                        all_entries.push((
                            true,
                            TocEntry {
                                title: String::new(),
                                href,
                            },
                        ));
                    }
                }
            }

            Ok(Event::Text(ref e)) if in_anchor => {
                if let Ok(text) = e.decode() {
                    current_text.push_str(text.trim());
                }
            }

            Ok(Event::End(ref e)) => {
                let name = e.name();

                if is_named(name.as_ref(), "nav") {
                    nav_stack.pop();
                } else if is_named(name.as_ref(), "a") && in_anchor {
                    in_anchor = false;

                    if !current_href.is_empty() && !current_text.is_empty() {
                        all_entries.push((
                            true,
                            TocEntry {
                                title: current_text.clone(),
                                href: current_href.clone(),
                            },
                        ));
                    }
                }
            }

            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }

    // Prefer entries from the typed toc nav; fall back to everything found.
    let toc_only: Vec<TocEntry> = all_entries
        .iter()
        .filter(|(toc, _)| *toc)
        .map(|(_, e)| e.clone())
        .collect();

    if toc_only.is_empty() {
        all_entries.into_iter().map(|(_, e)| e).collect()
    } else {
        toc_only
    }
}

/// Extracts (title, src) pairs from an EPUB 2 NCX document.
pub fn parse_ncx(xml: &[u8]) -> Vec<TocEntry> {
    let mut reader = Reader::from_reader(xml);

    let mut entries = Vec::new();

    let mut in_nav_label = false;
    let mut current_title = String::new();

    let mut buf = Vec::new();

    loop {
        buf.clear();

        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(ref e)) => {
                let name = e.name();

                if is_named(name.as_ref(), "navLabel") {
                    in_nav_label = true;
                    current_title.clear();
                } else if is_named(name.as_ref(), "content")
                    && let Some(src) = attr(e, b"src") {
                        entries.push(TocEntry {
                            title: current_title.clone(),
                            href: src,
                        });
                    }
            }

            Ok(Event::Text(ref e)) if in_nav_label => {
                if let Ok(text) = e.decode() {
                    current_title.push_str(text.trim());
                }
            }

            Ok(Event::End(ref e)) => {
                if is_named(e.name().as_ref(), "navLabel") {
                    in_nav_label = false;
                }
            }

            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }

    entries
}

/// Maps resolved hrefs to titles.
pub fn title_map(entries: Vec<TocEntry>, resolve: impl Fn(&str) -> String) -> HashMap<String, String> {
    entries
        .into_iter()
        .filter(|e| !e.title.is_empty() && !e.href.is_empty())
        .map(|e| (resolve(&e.href), e.title))
        .collect()
}
