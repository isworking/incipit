//! SMIL media overlays (EPUB 3 read-aloud tracks).
//!
//! An overlay maps text ids to audio clips: `<par>` couples `<text src="ch1.xhtml#p3">`
//! with `<audio src="ch1.mp3" clipBegin="0:00:01.200" clipEnd="0:00:04.500">`.
//! The importer only needs the timing (for progress and total duration) and
//! the text anchors (so a highlight survives re-import).

use quick_xml::{Reader, events::Event};

use crate::epub::xml::{attr, is_named};

#[derive(Debug, Clone, Default)]
pub struct Overlay {
    /// Total duration of the overlay in milliseconds.
    pub duration_ms: u64,
    /// `content-document#fragment` targets, in playback order.
    pub text_refs: Vec<String>,
    /// Audio resources referenced by the overlay.
    pub audio: Vec<String>,
    /// Number of `<par>` elements.
    pub parts: usize,
}

impl Overlay {
    pub fn duration_seconds(&self) -> f64 {
        self.duration_ms as f64 / 1000.0
    }
}

/// Parses a SMIL clock value: `12.5s`, `00:01:02.500`, `1:02.5` or plain
/// seconds. Returns milliseconds.
pub fn parse_clock(value: &str) -> Option<u64> {
    let value = value.trim();

    if value.is_empty() {
        return None;
    }

    if let Some(rest) = value.strip_suffix("ms") {
        return rest.trim().parse::<f64>().ok().map(|v| v.max(0.0) as u64);
    }

    if let Some(rest) = value.strip_suffix('s') {
        return rest
            .trim()
            .parse::<f64>()
            .ok()
            .map(|v| (v.max(0.0) * 1000.0) as u64);
    }

    if value.contains(':') {
        let mut parts = value.split(':').rev();
        let seconds: f64 = parts.next()?.parse().ok()?;
        let minutes: f64 = parts.next().and_then(|m| m.parse().ok()).unwrap_or(0.0);
        let hours: f64 = parts.next().and_then(|h| h.parse().ok()).unwrap_or(0.0);

        let total = hours * 3600.0 + minutes * 60.0 + seconds;

        return Some((total.max(0.0) * 1000.0) as u64);
    }

    value.parse::<f64>().ok().map(|v| (v.max(0.0) * 1000.0) as u64)
}

/// Parses a SMIL document. Unparseable input yields an empty overlay rather
/// than an import failure — media overlays are cosmetic for most readers.
pub fn parse_smil(xml: &[u8]) -> Overlay {
    let mut overlay = Overlay::default();
    let mut reader = Reader::from_reader(xml);

    let mut par_begin: Option<u64> = None;
    let mut par_duration: Option<u64> = None;
    let mut max_end: u64 = 0;

    loop {
        match reader.read_event() {
            Ok(Event::Start(ref e)) | Ok(Event::Empty(ref e)) => {
                let name = e.name();

                if is_named(name.as_ref(), "par") {
                    if par_begin.is_some() || par_duration.is_some() {
                        let end = par_begin.unwrap_or(0) + par_duration.unwrap_or(0);
                        max_end = max_end.max(end);
                    }

                    par_begin = attr(e, b"clipBegin")
                        .or_else(|| attr(e, b"begin"))
                        .and_then(|v| parse_clock(&v))
                        .or(par_begin);
                    par_duration = None;

                    overlay.parts += 1;
                } else if is_named(name.as_ref(), "text") {
                    if let Some(src) = attr(e, b"src") {
                        overlay.text_refs.push(src.to_string());
                    }
                } else if is_named(name.as_ref(), "audio") {
                    let src = attr(e, b"src");

                    if let Some(src) = src
                        && !overlay.audio.iter().any(|a| a == &src) {
                            overlay.audio.push(src.to_string());
                        }

                    let begin = attr(e, b"clipBegin").and_then(|v| parse_clock(&v)).unwrap_or(0);
                    let end = attr(e, b"clipEnd").and_then(|v| parse_clock(&v));

                    if let Some(end) = end {
                        max_end = max_end.max(end);
                        par_duration = Some(end.saturating_sub(begin));
                    }
                } else if is_named(name.as_ref(), "seq")
                    && let Some(dur) = attr(e, b"dur").and_then(|v| parse_clock(&v)) {
                        max_end = max_end.max(dur);
                    }
            }

            Ok(Event::Eof) | Err(_) => break,

            _ => {}
        }
    }

    let last = par_begin.unwrap_or(0) + par_duration.unwrap_or(0);

    overlay.duration_ms = max_end.max(last);

    overlay
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_forms() {
        assert_eq!(parse_clock("12.5s"), Some(12_500));
        assert_eq!(parse_clock("00:01:02.500"), Some(62_500));
        assert_eq!(parse_clock("1:02.5"), Some(62_500));
        assert_eq!(parse_clock("3"), Some(3_000));
        assert_eq!(parse_clock("250ms"), Some(250));
        assert_eq!(parse_clock("nonsense"), None);
    }

    #[test]
    fn parses_overlay() {
        let xml = br#"<?xml version="1.0"?>
<smil xmlns="http://www.w3.org/ns/SMIL" version="3.0">
  <body>
    <seq>
      <par><text src="ch1.xhtml#p1"/><audio src="a1.mp3" clipBegin="0:00:00.000" clipEnd="0:00:02.500"/></par>
      <par><text src="ch1.xhtml#p2"/><audio src="a1.mp3" clipBegin="0:00:02.500" clipEnd="0:00:06.000"/></par>
    </seq>
  </body>
</smil>"#;

        let overlay = parse_smil(xml);

        assert_eq!(overlay.parts, 2);
        assert_eq!(overlay.duration_ms, 6_000);
        assert_eq!(overlay.text_refs, vec!["ch1.xhtml#p1", "ch1.xhtml#p2"]);
        assert_eq!(overlay.audio, vec!["a1.mp3"]);
        assert!((overlay.duration_seconds() - 6.0).abs() < f64::EPSILON);
    }

    #[test]
    fn garbage_is_empty() {
        let overlay = parse_smil(b"<not-smil");

        assert_eq!(overlay.parts, 0);
        assert_eq!(overlay.duration_ms, 0);
    }
}
