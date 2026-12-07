//! XHTML chapter content reduced to styled text blocks.
//!
//! Clients render books natively — TextKit on macOS, GPUI's text system on
//! Linux and macOS — so neither of them should parse XHTML. This module does
//! that once, in core, and hands out a small structured form: a list of blocks
//! (paragraph, heading, quote, rule) each holding styled runs.
//!
//! Deliberately not a browser: no CSS cascade, no layout, no scripting. It
//! understands the markup that carries reading meaning and drops the rest.

use quick_xml::{Reader, events::Event};
use serde::{Deserialize, Serialize};

use crate::epub::xml::is_named;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Paragraph,
    Heading1,
    Heading2,
    Heading3,
    Heading4,
    Quote,
    Preformatted,
    Rule,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub monospace: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub kind: BlockKind,
    pub runs: Vec<Run>,
}

impl Block {
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

/// Depth of ignored elements: content inside `<script>` and `<style>` never
/// reaches the reader, nested or not.
struct Skip {
    script: usize,
    style: usize,
    head: usize,
}

impl Skip {
    fn active(&self) -> bool {
        self.script > 0 || self.style > 0 || self.head > 0
    }
}

struct Style {
    bold: usize,
    italic: usize,
    mono: usize,
}

impl Style {
    fn run(&self, text: String) -> Run {
        Run {
            text,
            bold: self.bold > 0,
            italic: self.italic > 0,
            monospace: self.mono > 0,
        }
    }
}

/// Converts a chapter document into blocks.
pub fn to_blocks(xhtml: &[u8]) -> Vec<Block> {
    let mut reader = Reader::from_reader(xhtml);
    reader.config_mut().trim_text(false);

    let mut blocks: Vec<Block> = Vec::new();
    let mut current: Option<(BlockKind, Vec<Run>)> = None;

    let mut skip = Skip {
        script: 0,
        style: 0,
        head: 0,
    };

    let mut style = Style {
        bold: 0,
        italic: 0,
        mono: 0,
    };

    let mut preformatted = 0usize;

    fn flush(blocks: &mut Vec<Block>, current: &mut Option<(BlockKind, Vec<Run>)>) {
        if let Some((kind, runs)) = current.take() {
            let text: String = runs.iter().map(|r| r.text.as_str()).collect();

            if !text.trim().is_empty() {
                blocks.push(Block { kind, runs });
            }
        }
    }

    fn start_block(
        blocks: &mut Vec<Block>,
        current: &mut Option<(BlockKind, Vec<Run>)>,
        kind: BlockKind,
    ) {
        flush(blocks, current);

        *current = Some((kind, Vec::new()));
    }

    fn push_text(style: &Style, current: &mut Option<(BlockKind, Vec<Run>)>, text: &str) {
        if text.is_empty() {
            return;
        }

        let entry = current.get_or_insert_with(|| (BlockKind::Paragraph, Vec::new()));

        let text = if entry.1.is_empty() {
            text.trim_start()
        } else {
            text
        };

        if text.is_empty() {
            return;
        }

        let run = style.run(text.to_string());

        match entry.1.last_mut() {
            // Merge adjacent runs with identical styling so clients render
            // one span instead of dozens.
            Some(last) if last.bold == run.bold && last.italic == run.italic && last.monospace == run.monospace => {
                last.text.push_str(&run.text);
            }
            _ => entry.1.push(run),
        }
    }

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) => {
                let name = is_named_parts(e.name().as_ref());

                match name.as_str() {
                    "script" => skip.script += 1,
                    "style" => skip.style += 1,
                    "head" => skip.head += 1,
                    "h1" => start_block(&mut blocks, &mut current, BlockKind::Heading1),
                    "h2" => start_block(&mut blocks, &mut current, BlockKind::Heading2),
                    "h3" => start_block(&mut blocks, &mut current, BlockKind::Heading3),
                    "h4" | "h5" | "h6" => {
                        start_block(&mut blocks, &mut current, BlockKind::Heading4)
                    }
                    "p" | "div" | "section" | "article" | "li" | "dd" | "dt" | "figcaption"
                    | "td" | "th" => {
                        // A div may contain paragraphs; a nested start keeps
                        // the current block when it is already open.
                        if current.is_none() {
                            start_block(&mut blocks, &mut current, BlockKind::Paragraph);
                        }
                    }
                    "blockquote" => start_block(&mut blocks, &mut current, BlockKind::Quote),
                    "pre" => {
                        start_block(&mut blocks, &mut current, BlockKind::Preformatted);
                        preformatted += 1;
                    }
                    "b" | "strong" => style.bold += 1,
                    "i" | "em" | "cite" => style.italic += 1,
                    "code" | "kbd" | "samp" | "tt" => style.mono += 1,
                    "br" => push_text(&style, &mut current, "\n"),
                    _ => {}
                }
            }

            Ok(Event::Empty(ref e)) => {
                let name = is_named_parts(e.name().as_ref());

                match name.as_str() {
                    "br" => push_text(&style, &mut current, "\n"),
                    "hr" => {
                        flush(&mut blocks, &mut current);
                        blocks.push(Block {
                            kind: BlockKind::Rule,
                            runs: Vec::new(),
                        });
                    }
                    "img" | "image" => {
                        // Images are separate assets; a marker keeps their
                        // position without inventing alt text.
                        push_text(&style, &mut current, "\u{FFFC}");
                    }
                    _ => {}
                }
            }

            Ok(Event::Text(ref e)) => {
                if skip.active() {
                    continue;
                }

                let raw = String::from_utf8_lossy(e.as_ref()).to_string();
                let text = if preformatted > 0 {
                    raw
                } else {
                    collapse(&raw)
                };

                if !text.is_empty() {
                    if current.is_none() && !text.trim().is_empty() {
                        start_block(&mut blocks, &mut current, BlockKind::Paragraph);
                    }

                    push_text(&style, &mut current, &text);
                }
            }

            Ok(Event::GeneralRef(ref e)) => {
                if skip.active() {
                    continue;
                }

                let name = String::from_utf8_lossy(e.as_ref()).to_string();

                if let Some(ch) = resolve_entity(&name) {
                    push_text(&style, &mut current, &ch.to_string());
                }
            }

            Ok(Event::CData(ref e)) => {
                if !skip.active() {
                    let text = String::from_utf8_lossy(e.as_ref()).to_string();

                    push_text(&style, &mut current, &text);
                }
            }

            Ok(Event::End(ref e)) => {
                let name = is_named_parts(e.name().as_ref());

                match name.as_str() {
                    "script" => skip.script = skip.script.saturating_sub(1),
                    "style" => skip.style = skip.style.saturating_sub(1),
                    "head" => skip.head = skip.head.saturating_sub(1),
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "li" | "dd" | "dt"
                    | "figcaption" | "td" | "th" => flush(&mut blocks, &mut current),
                    "blockquote" | "pre" => {
                        flush(&mut blocks, &mut current);

                        if name == "pre" {
                            preformatted = preformatted.saturating_sub(1);
                        }
                    }
                    "b" | "strong" => style.bold = style.bold.saturating_sub(1),
                    "i" | "em" | "cite" => style.italic = style.italic.saturating_sub(1),
                    "code" | "kbd" | "samp" | "tt" => style.mono = style.mono.saturating_sub(1),
                    _ => {}
                }
            }

            Ok(Event::Eof) | Err(_) => break,

            _ => {}
        }
    }

    flush(&mut blocks, &mut current);

    blocks
}

fn is_named_parts(raw: &[u8]) -> String {
    let name = String::from_utf8_lossy(raw).to_lowercase();

    match name.rsplit_once(':') {
        Some((_, local)) => local.to_string(),
        None => name,
    }
}

/// Collapses runs of whitespace to single spaces, matching how HTML renders
/// source formatting. Leading/trailing space is preserved so inline runs do
/// not lose word boundaries.
fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_space = false;

    for c in text.chars() {
        let c = if c == '\u{a0}' { ' ' } else { c };

        if c.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(c);
            last_space = false;
        }
    }

    out
}

/// Resolves one entity name (or `#123` / `#x1F`) to a character.
pub fn resolve_entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        "mdash" => Some('\u{2014}'),
        "ndash" => Some('\u{2013}'),
        "hellip" => Some('\u{2026}'),
        "lsquo" => Some('\u{2018}'),
        "rsquo" => Some('\u{2019}'),
        "ldquo" => Some('\u{201C}'),
        "rdquo" => Some('\u{201D}'),
        "copy" => Some('\u{A9}'),
        "reg" => Some('\u{AE}'),
        other => {
            let rest = other.strip_prefix('#')?;

            let code = match rest.strip_prefix('x').or_else(|| rest.strip_prefix('X')) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => rest.parse::<u32>().ok()?,
            };

            char::from_u32(code)
        }
    }
}

/// Decodes the named entities that appear in practice plus numeric ones.
pub fn decode_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }

    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();

    while let Some((_, c)) = chars.next() {
        if c != '&' {
            out.push(c);
            continue;
        }

        let mut entity = String::new();

        while let Some((_, next)) = chars.peek() {
            if *next == ';' {
                chars.next();
                break;
            }

            if entity.len() > 10 || next.is_whitespace() {
                break;
            }

            entity.push(*next);
            chars.next();
        }

        let decoded = resolve_entity(&entity);

        match decoded {
            Some(ch) => out.push(ch),
            None => {
                out.push('&');
                out.push_str(&entity);
                out.push(';');
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocks(xhtml: &str) -> Vec<Block> {
        to_blocks(xhtml.as_bytes())
    }

    #[test]
    fn paragraphs_and_headings() {
        let out = blocks(
            r#"<html><body>
                 <h1>Chapter One</h1>
                 <p>It was a <em>dark</em> and stormy night.</p>
                 <p>Second paragraph.</p>
               </body></html>"#,
        );

        assert_eq!(out.len(), 3);
        assert_eq!(out[0].kind, BlockKind::Heading1);
        assert_eq!(out[0].text(), "Chapter One");
        assert_eq!(out[1].kind, BlockKind::Paragraph);
        assert_eq!(out[1].text(), "It was a dark and stormy night.");

        let italic: Vec<&Run> = out[1].runs.iter().filter(|r| r.italic).collect();
        assert_eq!(italic.len(), 1);
        assert_eq!(italic[0].text, "dark");
    }

    #[test]
    fn entities_are_decoded() {
        let out = blocks("<p>Tom &amp; Jerry&#8212;and&nbsp;more</p>");

        assert_eq!(out[0].text(), "Tom & Jerry—and more");
    }

    #[test]
    fn scripts_and_styles_are_dropped() {
        let out = blocks(
            "<html><head><style>p { color: red }</style></head><body><p>Real text</p><script>alert(1)</script></body></html>",
        );

        assert_eq!(out.len(), 1);
        assert_eq!(out[0].text(), "Real text");
    }

    #[test]
    fn whitespace_collapses_but_breaks_survive() {
        let out = blocks("<p>one\n\n   two<br/>three</p>");

        assert_eq!(out[0].text(), "one two\nthree");
    }

    #[test]
    fn nested_bold_and_italic_merge_into_runs() {
        let out = blocks("<p><strong>bold <em>both</em></strong> plain</p>");

        let runs = &out[0].runs;

        assert_eq!(runs.len(), 3);
        assert!(runs[0].bold && !runs[0].italic);
        assert!(runs[1].bold && runs[1].italic);
        assert!(!runs[2].bold && !runs[2].italic);
        assert_eq!(out[0].text(), "bold both plain");
    }

    #[test]
    fn preformatted_keeps_whitespace() {
        let out = blocks("<pre>  fn main() {\n    ok();\n  }</pre>");

        assert_eq!(out[0].kind, BlockKind::Preformatted);
        assert!(out[0].text().contains("    ok();"));
    }

    #[test]
    fn rules_and_lists() {
        let out = blocks("<p>a</p><hr/><ul><li>one</li><li>two</li></ul>");

        assert_eq!(out[0].text(), "a");
        assert_eq!(out[1].kind, BlockKind::Rule);
        assert_eq!(out[2].text(), "one");
        assert_eq!(out[3].text(), "two");
    }

    #[test]
    fn malformed_markup_still_yields_text() {
        let out = blocks("<p>unclosed <b>bold <p>next");

        let text: String = out.iter().map(|b| b.text()).collect::<Vec<_>>().join(" ");

        assert!(text.contains("unclosed"));
        assert!(text.contains("next"));
    }

    #[test]
    fn empty_document_has_no_blocks() {
        assert!(blocks("").is_empty());
        assert!(blocks("<html><body></body></html>").is_empty());
    }
}
