# Implementation notes

The normative format description lives in [SPEC.md](../SPEC.md). This file
records choices that belong to the reference implementation rather than to
the format, and it changes whenever the code does.

`contents.zst` holds a zstd frame whose payload is the record stream defined
in SPEC.md §6.3. Chapters and assets are keyed by volume-root-relative path,
in the order the importer produced them.

## Integrity

- `verify()` re-hashes every object and returns the mismatched digests.
- `gc()` deletes objects that no asset manifest references. Objects are
  shared between books, so an object survives while any book uses it.
- `save_objects` verifies each digest before writing.
- `books/index.json` is rebuilt after every mutation and can be deleted at
  any time.

## Concurrency

`.inci.lock` is created exclusively at `Library::open` and removed on drop,
so two processes cannot mutate one library at once. It is not crash-proof:
after a hard kill the file can remain and has to be deleted by hand. Storing
a PID and expiry in it is a candidate change.

## Import fault tolerance

`import_epub` does not fail on a recoverable defect. A missing
`container.xml`, an unparseable OPF, an empty spine, a broken TOC or an
unreadable entry is repaired where possible (scan for an OPF, derive
structure from the archive listing, fall back to headings for titles) and
recorded in `ImportBundle::warnings`. An empty warnings list means the
import needed no repairs.

Fonts protected with the IDPF or Adobe obfuscation are deobfuscated at
import. A book whose content is encrypted with anything else is stored with
`drm` set and is not presented as readable.

## Compression

- `contents.zst`: zstd level 3.
- Objects: stored raw. Most objects are already-compressed media, so
  recompressing them costs CPU without shrinking anything, and content
  addressing already removes duplicates. The `.incipit` container compresses
  the whole archive for transfer.

## Naming

The product name is **Incipit**; machine-facing paths use the short form
`.inci` (`~/.inci`, `.inci.lock`). The single-file container carries the
`.incipit` extension where a human sees the filename.
