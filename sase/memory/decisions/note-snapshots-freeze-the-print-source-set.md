---
keyword: Note Snapshots Freeze the Print Source Set
summary: Keep the print source set before rendering a reading copy. An album, its tracks and its records share one history.
metadata:
  status: accepted
---

**Applies to.** `bob snapshots`, `bob ref create`, the desktop Snapshot sheet and
the Bob vault. Extends [[decisions:prose-snapshots-are-archive-first]].

**Claim.** A version freezes the Markdown sources of a print, write-once, before
rendering. Prose keeps its original single-file store. Projects, areas, notebooks
and ordinary notes keep their text and content embeds. An album is one subject.
Starting from a track or record keeps the album note, every record and any story
and embed inputs. The chosen page selects what prints. A reading copy adds a
PDF, reference note and task. History and print associations are derived on read.
An explicit keep fails closed. An eligible `bob ref create` attempts the keep
first and warns if it has to continue without one.

**Why.** The blog album's 73-comment edition had no kept text. Copying the live
files after printing can preserve a later edit, and a failed render would leave
nothing to retry. Separate track archives would freeze generated pages and lose
the shared edition identity already recorded by every album print. The album
digest covers its note and records. Comparing the files in each target's scope
lets an unrelated edit create a version without duplicating a track's reading
task. This follows [[decisions:album-tracks-are-stored-projections]]. The
projected input kept under [[decisions:reference-sources-are-preserved-write-once]]
cannot recover omitted source text.

**Cost.** Each album version repeats the bundle. The archive syncs even hidden
text. Attachments have hashes only, and the story and embed files need their
own hashes alongside the edition digest.

**Reopens when.** The store reaches about 50 MB on a host, or readers find the
distinction between an album version and a target's changes confusing.

**Evidence.** `plan:202612/universal_note_snapshots.md` (eligibility, album
identity and keep-first decisions), bob-cli `36c7ed81c`, `9afe5a6ba`, `c8a1ebc92`
and `02f9dc362`, and `docs/snapshots.md`.
