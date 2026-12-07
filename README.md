# Athenaeum (`ath_core`)

Athenaeum is an ebook library storage format: the content-addressed,
metadata-rich library layer that EPUB lacks, with none of the decades of
legacy (and no XML manifests).

This is the Rust implementation, `ath_core`. It provides:

- **Content-addressed object store** — SHA-256 keyed, deduplicated, with
  `verify()` and `gc()`
- **Typed metadata model** — authors, series, identifiers, tags, timestamps
  (format v2, specified in [FORMAT.md](FORMAT.md))
- **Separate reader state** — ratings, collections, reading progress live in
  user data, never mixed into book content
- **Atomic writes and an advisory lock** — crash-safe writes, single-writer
  libraries
- **A fault-tolerant EPUB importer** — damaged files are salvaged, not
  rejected; every repair is reported as a warning
- **EPUB export** — every book can leave the library as a spec-compliant
  EPUB 3, byte-rebuildable from stored objects
- **Query and search** — filter/sort/paginate by metadata, full-text search
  across chapter contents

Run the tests with `cargo test`; read the on-disk format in
[FORMAT.md](FORMAT.md). The example CLI imports an EPUB:

```
cargo run --example inspect_epub -- path/to/book.epub
```
