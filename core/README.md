# Incipit

A storage format for ebook libraries, implemented in Rust as the `incipit`
crate. The format is specified in [SPEC.md](../SPEC.md).

What the crate provides:

- **Content-addressed object store**: SHA-256 keyed, deduplicated, with
  `verify()` and `gc()`.
- **Typed metadata**: authors, series, identifiers, tags, subjects and
  timestamps, in format v2.
- **Reader state kept separate**: ratings, collections and reading progress
  live in `userdata.json`, never in the book manifest.
- **Atomic writes and an advisory lock**: crash-safe writes, one writer per
  library.
- **A fault-tolerant EPUB importer**: damaged files are repaired where
  possible and every repair is reported as a warning.
- **EPUB export**: any book can leave the library as an EPUB 3 built from
  the stored objects.
- **Query and search**: filter, sort and paginate by metadata; full-text
  search across chapter contents.

Run the tests with `cargo test`. Implementation notes that go beyond the
specification are in [FORMAT.md](FORMAT.md). The example CLI imports an
EPUB:

```
cargo run --example inspect_epub -- path/to/book.epub
```
