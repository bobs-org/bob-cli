# Note snapshots

A snapshot is the exact bytes a note's print reads, kept write-once so a reading copy
can always be traced back to the text it was printed from. Prose notes have kept
snapshots since `bob prose snapshot`; this page is the contract for every eligible note
kind. `bob snapshots` reads that history: one list per **subject**, its kept
**versions**, and the **reading copies** printed from them.

This page grows with the epic. It covers eligibility, history, live drift, and the
read-only commands `bob snapshots list`, `show`, and `check`. Keeping a version from
the CLI is `bob prose snapshot` for prose notes today; the shared `bob snapshots keep`
writer and version comparison come later.

## Subject, version, reading copy

- **Subject** — the note that owns a history. For the album family (an album, its track
  pages, and its records) it is the album, whichever page you name. For every other
  kind it is the note itself.
- **Version** — the exact bytes of the subject's source set under one digest. A single
  note's digest is the plain SHA-256 of its bytes. The album family uses the
  `bob-album-edition-v1` composite over the album note and every record. A version is
  published write-once, verified by reading it back, and never repaired from live files.
- **Print target** — the page a reading copy prints: the subject, a track page, or a
  record. A version of an album serves every target in the album.
- **Reading copy** — a Highlights reference printed from one version. Its reference
  catalog records the version digest (`source_note_sha256`) and the print target
  (`source_note`). Only prints of vault notes are reading copies: a reference whose
  catalog records a version digest, or a pre-catalog print marked `ref_type: notes`.
  References that merely name a `source_note` hub are not.

## Eligibility

NOTE is a vault-relative path, a route, or a unique stem.

| Kind                      | Subject → target   | Measure                     |
| ------------------------- | ------------------ | --------------------------- |
| Prose                     | note → note        | words (the Prose Card's)    |
| Album                     | album → album      | records                     |
| Track page                | album → track page | records                     |
| Record                    | album → record     | records                     |
| Project, terminal project | note → note        | open tasks (the Project Card's) |
| Area                      | note → note        | open tasks                  |
| Notebook                  | note → note        | words                       |
| Ordinary untyped note     | note → note        | words                       |

A version's measure is its subject's: an album version counts its records whichever
page you named. A record or track page whose album does not resolve is an ordinary
note.

Refused kinds exit 2 with `not-eligible`, name the kind, and say what to do instead.
Nothing is written.

| Kind                                                     | JSON `kind` | Message                                                                            |
| -------------------------------------------------------- | ----------- | ---------------------------------------------------------------------------------- |
| Reference note (`type: [[ref]]`, or anywhere under the reference directory) | `reference` | Reference notes are already reading copies; snapshot the note it was printed from. |
| Daily note (`YYYY/YYYYMMDD.md`)                          | `daily`     | Daily and period notes are already dated records; vault Git keeps their history.   |
| Period note (weekly, quarterly, yearly, all-time)        | `period`    | Daily and period notes are already dated records; vault Git keeps their history.   |
| `bank.md` and bank month notes                           | `bank`      | Bank notes are ledgers; vault Git keeps their history.                             |
| `root.md`                                                | `root`      | The vault root is a hub, not a document; snapshot an area or project instead.      |
| Mail note (`type: [[mail]]` or a `gmail_thread_id`)      | `mail`      | Mail notes mirror Gmail; snapshot the note you are writing from it.                |

The refusal message is `<note> is <a kind>. <teaching>`, for example
`ref/notes/sase_blog.md is a reference note. Reference notes are already reading copies;
snapshot the note it was printed from.`

## The stores

Two write-once layouts hold versions, read through one union reader:

```text
.bob/prose-snapshots/<stem>/<id>/                legacy prose layout
    original.md                                  exact bytes
    snapshot.json                                manifest (schema_version 1)
.bob/snapshots/<vault-relative route>.snap/<id>/ every other subject
    snapshot.json                                manifest (schema_version 2)
    files/<vault-relative path>                  exact bytes of each source file
```

A version id is the capture minute plus the first 12 hex digits of the version digest,
for example `2026-12-13_2012--1f0c9b2e7d41`. Prose keeps writing the legacy layout, so
hosts on an older bob still see every prose version. Both stores need their vault Git
rules; see [Vault Git sync](vault-git-sync.md#note-snapshots) and its
[prose snapshots](vault-git-sync.md#prose-snapshots) section.

## History

A subject's history is derived, never stored:

- **Versions** come from both stores, oldest first by capture time.
- **Reading copies** join a version by digest and target. The target must be the subject
  or, for an album, a page under the album's folder. A copy attaches to the latest
  version with its digest captured at or before the print; when none exists it attaches
  to the next one only if no other version or reading copy came between them. This is
  the rule `bob prose snapshots` has always used.
- **Text not kept** — a reading copy no kept version matches is its own row: its text was
  printed but never kept. Its id is `ref:<reference path>`.
- **Renames** follow the note's `created:` stamp. When the path a version recorded no
  longer exists, the one live note with the same stamp owns the history. A copy of a
  note never takes its history: the recorded path wins while it exists. Two notes with
  the same stamp leave the version **ambiguous**, and no note with it leaves the version
  **unattached**; both stay visible under the recorded path and `check` reports them.
- **Ordinals** — `vN` numbers every row, versions and `text not kept` rows alike, in
  capture order. Ids are stable; ordinals shift when a synced version lands between two
  others.
- **Pending** — a kept version with no reading copy yet is `queued` when its PDF is in
  this host's intake queue, or `elsewhere` when another host kept it for reading and its
  reference has not synced here.
- **Reading status** is read live from each reference note's `status:`, including
  `abandoned`.
- **Measures** come from the shared counters: the Prose Card's word count, the album's
  record count, and the Project Card's open-task count. Each version shows its change
  since the version before.
- **Album members** — each album version names how its records changed since the
  version before, by path and digest: `added`, `edited`, `removed`, and `moved` (the same
  bytes at a new path).

`bob snapshots list <prose note>` shows exactly the versions `bob prose snapshots`
shows, with the same ids, ordinals, capture times, and reading copies.

## Live drift

`list` compares the live note with its latest kept version:

- **Changed** compares the whole source set, never the digest alone. Every file the
  latest version kept (the note, its embeds, an album's story note) is read again, and
  an album's records come from its live edition. An embed edited under an unchanged
  note is a change, and so is an added or removed record; a rename with unchanged bytes
  is not. Drift never re-runs the print, so it stays fast enough for a card to ask.
- **Measure delta** is the live measure minus the latest version's.
- **Members** names the album's record changes since the latest version.
- **Targets** — each print target the subject has a reading copy for, plus the subject
  and the page NOTE named, compares only its own content set: the album note plus the
  records in the target's scope, read from each version's own track model. Editing an
  unrelated record leaves a track `unchanged since` the oldest version from which every
  later version, and the live note, hold the same content.

## Commands

| Command                                  | What it does                                                                 |
| ---------------------------------------- | ---------------------------------------------------------------------------- |
| `bob snapshots`                          | List every subject with history (bare runs `list`).                          |
| `bob snapshots list [NOTE]`              | One subject's history and live drift; without NOTE, every subject.           |
| `bob snapshots show NOTE VERSION [-F PATH]` | Print one kept version's exact bytes.                                      |
| `bob snapshots check`                    | Report damage, unattached versions, interrupted keeps, and missing Git rules. |

Every command is read-only.

```bash
bob snapshots                                              # every subject with history
bob snapshots list sase_blog_contents                      # one note's history and drift
bob snapshots list sase_blog_zettel/tracks/section/close   # the album's history, drift for Close
bob snapshots list -f json                                 # snapshots_v1 JSON
bob snapshots show sase_blog_contents v2 > draft.md        # exact kept bytes
bob snapshots show sase_blog_zettel v3 -F sase_blog_zettel/monorepo_tools_are_trending.md
bob snapshots check -f json
```

### `show`

VERSION is `vN`, `latest` (the newest version whose bytes verified), or the stable id.
`show` prints the page NOTE named when the version kept it (a record), and otherwise the
subject note. `-F PATH` names any other kept file, such as an album record or an
embedded note. Bytes come only from the kept version, verified against its manifest;
they are never rebuilt from live files or a PDF.

### `check`

Each finding names its store (`prose snapshots` or `snapshots` in the human output;
`prose` or `notes` in JSON), a code, and a path:

| Code               | Meaning                                                                     |
| ------------------ | --------------------------------------------------------------------------- |
| `damaged`          | A kept file no longer matches its manifest digest.                          |
| `unattached`       | No live note claims the version: its note moved or was deleted.             |
| `ambiguous`        | Several live notes share the version's `created:` stamp.                    |
| `staging`          | An interrupted keep left a half-published `.tmp` folder.                    |
| `missing-git-rule` | A store exists but the vault lacks a `.gitignore` or `.gitattributes` line. |
| `unreadable`       | A store could not be read.                                                  |

Nothing is repaired. `bob ref doctor` reports the same problems as warnings.

### Exit codes

| Command | 0                 | 1                    | 2                                                                                          |
| ------- | ----------------- | -------------------- | ------------------------------------------------------------------------------------------ |
| `list`  | history listed    | —                    | unknown or refused NOTE, or a store could not be read                                      |
| `show`  | bytes written     | —                    | unknown or refused NOTE, unknown VERSION, damaged or unkept text, or a file not kept       |
| `check` | no findings       | at least one finding | usage error                                                                                |

## JSON

`bob snapshots [list] [NOTE] -f json`:

```json
{
  "schema_version": 1,
  "command": "snapshots.list",
  "capabilities": ["snapshots_v1"],
  "note": "sase_blog_zettel/tracks/section/close.md",
  "target": "sase_blog_zettel/tracks/section/close",
  "subjects": [
    {
      "subject": "sase_blog_zettel.md",
      "kind": "album",
      "created": "2026-10-02T08:11-04:00",
      "versions": [
        {
          "id": "2026-12-13_2012--1f0c9b2e7d41",
          "ordinal": 1,
          "captured": "2026-12-13T20:12:00-05:00",
          "label": "before the cut",
          "mode": "reading",
          "text": "kept",
          "store": "notes",
          "measure": {"unit": "records", "value": 76, "delta": 1},
          "members": {"added": 1, "edited": 4, "removed": 0, "moved": 0},
          "readings": [
            {
              "path": "ref/notes/close.md",
              "target": "sase_blog_zettel/tracks/section/close",
              "options": [],
              "status": "read"
            }
          ]
        }
      ],
      "live": {
        "changed": true,
        "measure_delta": 0,
        "members": {"added": 0, "edited": 1, "removed": 0, "moved": 0},
        "targets": {
          "sase_blog_zettel": {"changed": true},
          "sase_blog_zettel/tracks/section/close": {
            "changed": false,
            "unchanged_since": "2026-12-13_2012--1f0c9b2e7d41"
          }
        }
      }
    }
  ]
}
```

- `note` and `target` appear only with NOTE: the page named and its route.
- `capabilities` lists `snapshots_v1` now; `snapshot_write_v1` and `snapshot_diff_v1`
  join it when those commands ship. Clients gate on them.
- `kind` is `prose`, `album`, `project`, `area`, `notebook`, or `note`.
- A version row has `id`, `ordinal`, `captured`, and `text` (`kept`, `damaged`, or
  `not_kept`). `label`, `mode` (`reading` or `markdown_only`), `store` (`prose` or
  `notes`), `measure` (`unit` = `words`, `records`, or `open_tasks`; `value`; `delta`),
  `members` (album family), `pending` (`queued` or `elsewhere`), `reference` (on a
  `not_kept` row), and `recovered` (a vault Git commit) appear only when they apply.
- `readings[]` has `path`, `target`, `options` (print options, sorted; empty is the
  defaults), and `status`, read live from the reference.
- `live` is `null` when the subject is not in the vault. `targets{}` maps each route to
  `changed` and, when the live content matches the latest version, `unchanged_since`.
- On failure, `subjects` is empty and `error` has `code` (`note-not-found`,
  `not-eligible`, `unreadable`, or `history-unreadable`), `message`, and, for
  `not-eligible`, `kind`.

`bob snapshots check -f json` prints
`{"schema_version": 1, "command": "snapshots.check", "ok": …, "findings": [{"store", "code", "path", "message"}]}`.
