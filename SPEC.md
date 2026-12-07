# Incipit Library Format — Specification

**Specification version:** 1.0
**Format version:** 2 (book manifests), 1 (library, volume, userdata)
**Status:** Implemented and tested. Every requirement below is enforced by the
reference implementation in `core/` and covered by tests.

---

## 0. Abstract

The Incipit Library Format defines a directory-shaped, content-addressed
store for ebooks. It specifies where a library lives, how books, volumes and
their binary content are laid out, how metadata is represented, which data is
authoritative and which is derived, and how concurrent writers avoid
corruption.

It does **not** specify how text is rendered. A volume's content is a
sequence of files (XHTML, CSS, images, fonts) in a well-known order.

---

## 1. Conventions and terminology

The key words MUST, MUST NOT, REQUIRED, SHOULD, SHOULD NOT, MAY and OPTIONAL
are to be interpreted as described in **RFC 2119**.

* **Library** — one directory (or one `.incipit` container, §10) holding
  books, objects and metadata.
* **Object** — an immutable blob of bytes identified by the SHA-256 digest of
  its contents.
* **Book** — a bibliographic record: metadata plus one or more volumes.
* **Volume** — one reading unit of a book (a novel; a part of an omnibus),
  with an ordered chapter list and a file map.
* **Reader** — software that reads a library.
* **Writer** — software that creates or mutates a library.
* **Canonical JSON** — JSON as constrained by §4.

A *conforming implementation* is one that satisfies the requirements of at
least one conformance class in §2.

---

## 2. Conformance classes

| Class | Requirements |
|---|---|
| **Reader** | MUST read every document in §5–§8; MUST tolerate unknown members (§4.4); MUST reject unsupported format versions (§4.5); MUST verify object digests before relying on content (SHOULD in trusted local setups, MUST when content arrives over a network). |
| **Writer** | Everything a Reader must do, plus MUST satisfy §4.3 (atomicity), §5.2 (naming), §6.4 (object storage) and §9 (locking). |
| **Syncer** | Everything a Writer must do, plus MUST honour §7 (authority — never overwrite reader-owned state from a content sync), and §9.3 (merge rules). |

An implementation that only reads `library.json` and book manifests, without
touching volumes, is a valid Reader for a *metadata-only* profile.

---

## 3. Container layout

```abnf
library      = lock-file library-root books-dir objects-dir
lock-file    = ".inci.lock"                      ; advisory, transient (§9)
library-root = "library.json"
books-dir    = "books/" book-dir*
book-dir     = index-file / book-id
index-file   = "index.json"                      ; DERIVED (§7.3)
book-id      = 36(HEXDIG / "-")                  ; lowercase UUIDv4 (§5.2)
objects-dir  = "objects/" digest
digest       = 64(HEXDIG)                        ; lowercase SHA-256 (§6.2)
```

Inside a book directory:

```abnf
book-open    = manifest-file userdata-file? volumes-dir
manifest-file = "manifest.json"
userdata-file = "userdata.json"                  ; reader-owned (§8)
volumes-dir  = "volumes/" volume-dir*
volume-dir   = <UUID>"/"
volume-open  = volume-manifest asset-manifest contents-file
volume-manifest = "manifest.json"
asset-manifest  = "assets.json"
contents-file   = "contents.zst"                 ; §6.3
```

**FMT-1.** A library MUST contain `library.json`. It MAY be empty of books.

**FMT-2.** Every file name and directory name in the layout is reserved.
Writers MUST NOT place other entries in `books/` or `objects/`.

**FMT-3.** Lead directories MAY exist for implementation private data, but
their names MUST NOT collide with the reserved names above.

---

## 4. Serialization rules

**FMT-4.** Every document is UTF-8 encoded JSON per RFC 8259.

**FMT-5.** Member order and insignificant whitespace carry no meaning. An
implementation MUST NOT depend on either. (Writers SHOULD emit stable output
to keep diffs and git-backed libraries clean.)

**FMT-6.** Unknown members MUST be preserved when rewriting a document the
implementation does not fully understand, and MUST be ignored when reading.

**FMT-7.** Integers are JSON numbers without fraction or exponent. Timestamps
are Unix seconds in UTC. Fractional values appear only in
`series.position`, which SHOULD be written with at most six fractional digits.

**FMT-8.** Each document carries a `version` member. Readers MUST reject a
document whose `version` is greater than the version they implement. Readers
MUST accept any lower version and MAY migrate it (an in-place upgrade is a
Writer operation, §9).

---

## 5. Library root

```json
{ "version": 1, "name": "Library", "created_at": 1700000000 }
```

| Member | Type | Required | Meaning |
|---|---|---|---|
| `version` | integer | yes | `1` |
| `name` | string | yes | display name; MAY be empty |
| `created_at` | integer | yes | Unix seconds |

**FMT-9.** `book-id` directory names MUST be lowercase hyphenated UUIDs. An
implementation MAY assign any UUIDv4.

---

## 6. Books, volumes and content

### 6.1 Book manifest (`books/<id>/manifest.json`)

```json
{
  "version": 2,
  "id": "6f1c…",
  "title": "Dune",
  "sort_title": "dune",
  "authors": [{ "name": "Frank Herbert", "sort": "Herbert, Frank" }],
  "series": { "name": "Dune Chronicles", "position": 1.0 },
  "language": "en",
  "publisher": "Chilton",
  "published": "1965",
  "identifiers": [{ "kind": "isbn13", "value": "9780441013593" }],
  "tags": ["science fiction"],
  "subjects": ["Fiction"],
  "description": "…",
  "volumes": [{ "id": "…", "title": "Dune", "volume_number": 1 }],
  "added_at": 1700000000,
  "modified_at": 1700000000
}
```

* `authors[].sort` is OPTIONAL; readers MUST fall back to `name`.
* `series.position` is OPTIONAL and MAY be fractional (2.5 = between books 2
  and 3).
* `identifiers[].kind` is one of `isbn`, `isbn13`, `doi`, `url`, `other`.
* `subjects` holds publisher/subject vocabulary terms; `tags` holds
  user-visible labels. Implementations MUST NOT merge them on write.
* `volumes[]` MUST list the volume ids present in `volumes/`.

**FMT-10.** The book id in the manifest MUST equal its directory name.

### 6.2 Objects

**FMT-11.** Object file names are the lowercase hex SHA-256 digest of the
object's bytes. An object's name MUST match its content, verified on write
and on read when content crosses a trust boundary.

**FMT-12.** Objects are immutable. Changing content means writing a new
object, never appending to or truncating an existing one.

**FMT-13.** Writers MUST deduplicate: two references to equal bytes MUST
share one object file.

### 6.3 Volume content

`contents.zst` is a Zstandard frame (RFC 8878) whose decompressed payload is
a record stream:

```abnf
payload = record*
record  = path-len u32be path-utf8 path-size u64be data
```

* `path-len` — length of `path` in bytes, big-endian `u32`.
* `path` — UTF-8, volume-root relative, `/`-separated, percent-decoded,
  with fragment and query stripped and `..` already resolved by the importer.
* `path-size` — length of `data` in bytes, big-endian `u64`.
* Records appear in ascending byte-wise path order; duplicates MUST NOT occur.

**FMT-14.** This framing is normative and language independent. It is the
only binary encoding in the format besides the object files themselves.

**FMT-15.** Decompressors MUST enforce an upper bound on the decompressed
size before allocating, and Readers MUST reject a record whose declared size
exceeds the remaining payload.

### 6.4 Volume and asset manifests

`volumes/<id>/manifest.json`:

```json
{
  "version": 1,
  "id": "…",
  "title": "Dune",
  "description": null,
  "cover_image_ref": { "digest": "…", "media_type": "image/jpeg" },
  "chapters": [{ "title": "Chapter 1", "path": "OEBPS/ch1.xhtml", "cfi": "/6/4[c1]!" }]
}
```

`assets.json`:

```json
{ "version": 1, "assets": { "OEBPS/img/x.jpg": { "digest": "…", "media_type": "image/jpeg" } } }
```

**FMT-16.** `chapters[].path` keys MUST be present in the volume's content
payload. `assets` keys MUST also be present in the payload; their bytes MUST
be identical to the referenced object, which lets a Writer stream content
and still deduplicate across books.

**FMT-17.** `chapters[].cfi`, when present, is an EPUB CFI chapter step
(`/6/4[id]!`). Readers SHOULD use it, not the array index, to resolve saved
positions after re-import.

---

## 7. Authority and derivation

**FMT-18.** `books/index.json` is **derived**. It is a cache of
`{ books: [...] }` and MUST be reproducible from the book manifests alone.
Deleting it MUST NOT lose information; Writers MUST rebuild it after every
mutation and Readers MUST fall back to scanning manifests when it is absent
or unparseable.

**FMT-19.** Book manifests are authoritative for bibliographic data. Reader
state in `userdata.json` is authoritative for the reader; a content sync MUST
NOT overwrite it (§9.3).

**FMT-20.** Objects referenced only by deleted books MAY be removed (garbage
collection), and a Writer MUST NOT remove an object that is still referenced
by any manifest.

---

## 8. Reader-owned state (`userdata.json`)

```json
{
  "version": 1,
  "rating": 4,
  "collections": ["to-read"],
  "reading_status": "reading",
  "progress": { "volume_id": "…", "chapter": 3, "fraction": 0.42 },
  "last_opened_at": 1700000500
}
```

**FMT-21.** Reader state MUST live in `userdata.json` and MUST NOT be mixed
into `manifest.json`, so bibliographic content can be replaced wholesale
without losing position, rating or shelves.

**FMT-22.** `rating` is 0–10 or absent; `reading_status` is one of `unread`,
`reading`, `finished`, `abandoned`, or absent.

---

## 9. Concurrency, atomicity and merging

**FMT-23.** Every write MUST be atomic: write to a temporary file in the same
directory, then rename over the target. A crash MUST NOT leave a partially
written file at a target path.

**FMT-24.** Writers SHOULD hold the advisory lock `.inci.lock` for the
duration of a logical mutation. The lock file is transient and MAY be
removed when no writer holds it; its presence alone MUST NOT be read as
"library in use".

**FMT-25.** When two writers merge `userdata.json`, the merge is field-wise:
the more recent `last_opened_at` wins for progress; `collections` is a union;
`rating` and `reading_status` take the value with the greater
`last_opened_at`. Conflicts that cannot be resolved this way MUST be reported,
not silently discarded.

**FMT-26.** A syncer comparing two libraries MUST compute differences from
manifests and object digests, not from file timestamps.

---

## 10. Container form (`.incipit`)

**FMT-27.** A `.incipit` file is a Zstandard frame containing a ZIP archive
of exactly the directory described above (same paths, same names, no extra
levels). Semantics are identical; only storage differs. Files ending in
`.incipit` are the human-visible form; the directory form is the working form.

---

## 11. Security considerations

* **Path traversal.** Store path keys MUST be normalized before writing;
  `..`, absolute paths and NUL bytes MUST be rejected (§6.3).
* **Decompression bombs.** Enforce both a per-record and a per-volume size
  ceiling; reject rather than truncate (§6.3, FMT-15).
* **Digest confusion.** Digests are SHA-256 of raw bytes, lowercase hex, with
  no algorithm prefix in object file names. A future algorithm gets a new
  directory, never a reinterpretation of `objects/`.
* **Untrusted content.** Volumes carry XHTML, CSS, images and fonts. Readers
  MUST NOT execute scripts and SHOULD sandbox stylesheet and image decoding.
* **Extension signatures.** Optional Ed25519/P-256/P-384/ML-DSA signatures
  cover extension bundles, never library content; a signed library is out of
  scope for this specification version.

---

## 12. Versioning policy

* A change that only *adds* OPTIONAL members or documents → same format
  version.
* A change that alters the meaning of existing members, removes members or
  changes an encoding → new MAJOR format version; readers MUST reject it
  (§4.5, FMT-8).
* The record framing of §6.3 and the digest of FMT-11 are permanent: they are
  the two things every third-party implementation hard-codes.

---

## Appendix A — Comparison with EPUB

EPUB answers "how does a reading system present this publication?" Incipit
answers "where does this library live, and is it intact?" The two cover
different layers:

| Concern | EPUB 3.3 | Incipit |
|---|---|---|
| Purpose | publication interchange + rendering | durable library storage |
| Shipped content | one book | whole library |
| Identity | `unique-identifier` string | SHA-256 of every object |
| Deduplication | none | built in, whole library |
| Corruption detection | `signatures.xml` | per-object digests, verifiable |
| Reader state | not modelled | `userdata.json`, field-level merge |
| Multi-writer | out of scope | §9 rules, advisory lock |
| Transport | file | any storage backend (fs, S3, git forge) |
| Rendering | mandated (CSS, layout) | out of scope by design |

A volume's content is EPUB-shaped: XHTML chapters, CFI anchors and manifest
media types. Incipit defines no document model of its own; it stores and
verifies what EPUB readers already render.
