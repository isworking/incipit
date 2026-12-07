# The Incipit Storage Format (v2)

Incipit is an ebook library storage format: the content-addressed,
metadata-rich library layer that EPUB lacks and the clean data model that
Calibre's `metadata.db` never had. This document specifies `incipit`'s
on-disk format. Everything here is implemented and tested; nothing is
aspirational.

A library is a **directory**. A future single-file container (`.incipit`) will
be a zstd-compressed archive of exactly this directory, with identical
semantics.

## Layout

```
<library>/
  .inci.lock                    advisory lock file (transient, see below)
  library.json              library root: { version, name, created_at }
  books/
    index.json              DERIVED cache — always rebuildable
    <book-uuid>/
      manifest.json         BookManifest (schema below)
      userdata.json         reader-owned state (optional)
      volumes/
        <volume-uuid>/
          manifest.json     VolumeManifest
          assets.json       AssetManifest
          contents.zst      zstd-compressed wincode BTreeMap<path, bytes>
  objects/
    <sha256-hex>            raw content-addressed objects
```

## Principles

1. **Content addressing.** All binary content (images, fonts, stylesheets)
   lives in `objects/` keyed by its SHA-256 hex digest. Identical content
   is stored once across the whole library. `AssetRef { digest, media_type }`
   is the only way chapters reference objects.
2. **Derived caches only.** `books/index.json` is a cache. Every mutating
   library operation regenerates it from the manifests (`rebuild_index()`).
   A corrupt index is never fatal — delete it and rebuild.
3. **Atomic writes.** All writes go through a temp file + rename. A crash
   mid-write cannot leave a truncated file at a target path.
4. **User data is separate.** `userdata.json` (rating, collections, reading
   status, progress) is never mixed into book manifests, so library content
   can be re-synced without losing reader state.
5. **Paths are volume-root relative.** Chapter hrefs, content keys and
   asset keys are paths relative to the OPF directory of the source EPUB.
   Fragment/query stripping, percent-decoding and `..` normalization happen
   at import; stored paths are always clean.

## Schemas

### library.json

```json
{ "version": 1, "name": "My Library", "created_at": 1700000000 }
```

### BookManifest (manifest.json, version 2)

```json
{
  "version": 2,
  "id": "<uuid>",
  "title": "Dune", "sort_title": "dune",
  "authors": [{ "name": "Frank Herbert", "sort": "Herbert, Frank" }],
  "series": { "name": "Dune Chronicles", "position": 1.0 },
  "language": "en", "publisher": "Chilton", "published": "1965",
  "identifiers": [{ "kind": "isbn13", "value": "9780441013593" }],
  "tags": ["science fiction"],
  "description": "...",
  "volumes": [{ "id": "<uuid>", "title": "Dune", "volume_number": 1 }],
  "added_at": 1700000000, "modified_at": 1700000000
}
```

Timestamps are Unix seconds (integers) — no calendar dependency. A
`version` bump means: readers must reject or migrate; there is no silent
schema drift.

### UserData (userdata.json, version 1)

```json
{
  "version": 1,
  "rating": 5,
  "collections": ["to-read"],
  "reading_status": "reading",
  "progress": { "volume_id": "<uuid>", "chapter_href": "text/ch3.xhtml", "percent": 42 },
  "last_opened_at": 1700000000
}
```

### AssetManifest (assets.json, version 1)

```json
{ "version": 1, "assets": { "style.css": { "digest": "<hex>", "media_type": "text/css" } } }
```

### contents.zst

zstd-compressed wincode-serialized `BTreeMap<String, Vec<u8>>`: chapter
documents keyed by volume-root-relative path, in spine order as imported.

## Integrity

- `verify()` re-hashes every object; returns mismatched digests.
- `gc()` deletes objects no asset manifest references. Objects are shared,
  so an object lives as long as any book uses it.
- Import verifies digests before storing (`save_objects`).

## Naming

The product word is **Incipit**; machine-facing names use the short form
**`.inci`**: the default library directory is `~/.inci`, the lock file is
`.inci.lock`, and the future single-file container carries the `.incipit`
extension when a human sees the filename.

## Concurrency

`.inci.lock` is an advisory lock created exclusively at `Library::open` and
removed on drop. It prevents two incipit processes from mutating the same
library concurrently. It is **not** crash-proof: after a hard kill the file
may remain and must be deleted by hand. (A future version may embed a PID
and expiry check.)

## Import fault tolerance

`import_epub` never fails on a recoverable defect. Missing container.xml,
unparseable OPFs, empty spines, broken TOCs and unreadable entries are
salvaged (scan for an OPF, derive structure from the zip listing, fall back
to headings for titles) and reported in `ImportBundle::warnings`. An empty
warnings list means a clean import.

## Compression

- `contents.zst`: zstd level 3 — always.
- Objects: stored raw. Most objects are already-compressed media (images,
  fonts); recompressing them wastes CPU for ~0% gain, and content addressing
  already eliminates duplication. The planned `.ath` container compresses
  the whole archive for transfer instead.

## Explicit non-goals (for now)

- No XML manifests. JSON everywhere except opaque chapter documents.
- No backfilling Calibre's legacy columns. Metadata is typed, not freeform.
- No reading-position data inside manifests (that is user data).
