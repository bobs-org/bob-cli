# Note snapshots and reading copies

A **snapshot** (or **version**) keeps the exact Markdown you chose to save. A
**reading copy** gives you a PDF to annotate in Highlights, a reference note, and a
reading task. You can keep a version without printing it, or print it later even
after the live note changes.

## Keep and review a version

On desktop, press `gs` in Vim normal mode or choose **Snapshot this note**. The
[Snapshot sheet](reference/plugins/prose-card.md#every-eligible-note) shows what
Bob will keep, what will print, and where the task will go. You can give the
version a one-line label. For example, on the Close track, Bob keeps the whole
album and prints just Close.

| Goal | Desktop Obsidian | Terminal |
| --- | --- | --- |
| Preview | Open the sheet | `bob snapshots keep NOTE` |
| Keep and print | Enter | `bob snapshots keep NOTE -w` |
| Keep Markdown only | Shift+Enter | `bob snapshots keep NOTE -m -w` |
| Print a kept version after a failure | **Retry** | `bob snapshots keep NOTE -s v3 -w` |
| Compare a version with the current note | **Changes since** | `bob snapshots diff NOTE v3` |

Check the button before pressing Enter. When the page already has a reading
copy, **Print again** requests an extra copy (`-a` in the terminal). When only
another track changed, Bob can keep a new album version and point to Close's
existing copy. If a print fails, the version is already safe. Retry uses that
version.

Once the note has history, open the [Snapshots cabinet](reference/plugins/cabinets.md#snapshots)
at the top of the card's stack. Choose a version to read it, or a reading chip to open
its reference. The [Printed from strip](reference/plugins/ref-card.md#printed-from)
on the reference opens **Changes since**. For a note without a card, use
`bob snapshots list NOTE` and `bob snapshots show NOTE v3`. For an older copy
marked `text not kept`, [check vault Git for an exact match](#recovering-old-reading-copies).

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

| Kind                      | Subject → target   | Measure                         | `diff` engine                       |
| ------------------------- | ------------------ | ------------------------------- | ----------------------------------- |
| Prose                     | note → note        | words (the Prose Card's)        | `prose`: the `bob prose diff` engine |
| Album                     | album → album      | records                         | `records`                           |
| Track page                | album → track page | records                         | `records`, filtered to the track    |
| Record                    | album → record     | records                         | `records`, filtered to the record   |
| Project, terminal project | note → note        | open tasks (the Project Card's) | `text`: labelled line diff          |
| Area                      | note → note        | open tasks                      | `text`: labelled line diff          |
| Notebook                  | note → note        | words                           | `words`                             |
| Ordinary untyped note     | note → note        | words                           | `words`                             |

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

In the notes store, `snapshot.json` records the subject, capture time, mode, label
if supplied, measure, digest and digest scheme. Each entry in `files[]` gives its
vault path, byte count, SHA-256 and role (`subject`, `member`, `story`, or `embed`).
The album digest covers the album note and records. The story note and embeds
have their own file hashes, so two versions can share an album digest. Use the
version id to select the exact set.

Bob records attachment paths and hashes in `attachments[]` without copying the
attachments. Link labels and parent breadcrumbs can still come from live notes.
The archive preserves source text. The [reference source store](highlights-create.md#saved-markdown)
separately keeps the Markdown prepared for a particular PDF.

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

## Reading copies

`bob snapshots keep` prints from a verified version. Highlights intake names and
files the PDF, reference note and reading task just as it does for `bob ref create`.
One version can print several **targets**. An album version prints the album,
any of its track pages, or any of its records.

- **Printed from the kept text.** A version in the notes store prints from its kept
  files alone. The album's records come from the version, never from the live album
  folder, so a record added, edited, or deleted after the keep never reaches the print.
  A track page is never kept; it is read live only to name the track, and its records
  still come from the version.
- **The post-render check.** Before anything is named or filed, the print must have
  read exactly the kept text: nothing the version never kept (`outside-kept-set`), every
  file it read with its kept bytes, and a digest equal to the version's
  (`source-mismatch`). An embed the print leaves out may go unread, since a version
  keeps the embeds of every passage and a print without `-C` or `-U` omits some. Either
  failure files nothing.
- **Prose versions** in the legacy store keep only the note's own text, so a prose
  reading copy prints that text and reads its embeds live, as it always has.
- **Options.** `-C/--closed` and `-U/--show-hidden` change what prints. The reference's
  source catalog records them as `source_note_options`, sorted (`["closed",
  "show_hidden"]`); an absent field means the defaults, so a default print's catalog is
  unchanged. A `-M` print records `plain`. Each `-S` selection becomes a
  `section:<name>` entry (names as passed, sorted and deduped), so a sectioned
  print never joins a default copy. History shows them as `readings[].options`.
- **One copy per (version, target, options).** A new copy is printed only when none
  exists. One exists when this version has a reading copy of the same target and
  options (`exists`), when one is waiting in this host's intake queue (`queued`), or
  when another host kept the version for reading and nothing it printed has synced here
  (`elsewhere`). A copy made from an earlier version counts too while the target's own
  content is unchanged since that version: editing an unrelated record makes a new
  album version, but Close's earlier copy still answers, and the outcome names it and
  the version it came from. `-a` prints another copy anyway, under the next free name.
- **One render at a time.** Printing holds a per-(version, target, options) lock on this
  host; a second request reports `busy` instead of printing twice, and the duplicate
  look runs again once the lock is held.
- **Where the task goes.** The default parent is the task home of the newest reading
  copy of the same target, then `bob ref create`'s default parent rules (a track page
  walks its album's parent chain). `-P` names another.
- **`#hide` notes.** Bob does not yet hide `#hide` notes on ordinary, notebook, area, or
  project prints, so a print of one without `-U` warns how many will print.

## Commands

| Command                                  | What it does                                                                 |
| ---------------------------------------- | ---------------------------------------------------------------------------- |
| `bob snapshots`                          | List every subject with history (bare runs `list`).                          |
| `bob snapshots keep NOTE`                | Keep a note's exact text as a version, then print its reading copy; previews until `-w`. |
| `bob snapshots list [NOTE]`              | One subject's history and live drift; without NOTE, every subject.           |
| `bob snapshots show NOTE VERSION [-F PATH]` | Print one kept version's exact bytes.                                      |
| `bob snapshots diff NOTE [FROM] [TO]`    | Compare two versions, or one with the live note, the way the kind reads best. |
| `bob snapshots check`                    | Report damage, unattached versions, interrupted keeps, and missing Git rules. |
| `bob snapshots recover NOTE [-w]`        | Keep old reading copies' text from exact vault Git matches; previews until `-w`. |

Every command except `keep -w` and `recover -w` is read-only.

```bash
bob snapshots                                              # every subject with history
bob snapshots keep sase_blog                               # preview keeping and printing
bob snapshots keep sase_blog -w                            # keep, then print the reading copy
bob snapshots keep sase_blog_zettel/tracks/section/close -w  # keep the album, print Close
bob snapshots keep sase_blog -s v3 -w                      # retry printing v3
bob snapshots list sase_blog_contents                      # one note's history and drift
bob snapshots list sase_blog_zettel/tracks/section/close   # the album's history, drift for Close
bob snapshots list -f json                                 # snapshots_v1 JSON
bob snapshots show sase_blog_contents v2 > draft.md        # exact kept bytes
bob snapshots show sase_blog_zettel v3 -F sase_blog_zettel/monorepo_tools_are_trending.md
bob snapshots diff sase_blog_contents                      # latest version → live note
bob snapshots diff sase_blog_zettel v1 v3                  # record-level album changes
bob snapshots diff sase_blog_zettel/tracks/section/close   # only what Close prints
bob snapshots check -f json
bob snapshots recover sase_blog_zettel                     # preview what vault Git holds
bob snapshots recover sase_blog_zettel -w                  # keep it
```

### Keeping a version

`bob snapshots keep NOTE` keeps the exact bytes NOTE's print reads, then prints a
reading copy from those kept bytes. Without `-w` it previews and writes nothing. A track
page or record keeps its whole album and prints the page NOTE named.

Bob checks the request before publishing. Once published, a version survives a
failed print.

1. **Resolve** NOTE to its subject and print target. Ineligible kinds are refused (see
   [Eligibility](#eligibility)).
2. **Freeze** the source set. A prose note is read once, as `bob prose snapshot` reads it.
   Every other subject runs the print projection once and keeps every file it read for
   content: the note and the notes it embeds one level deep, or the album note, every
   record, the bound story note, and their embeds. A set of more than one file is read
   twice, and when any file moved between the reads the capture starts over, up to three
   times, then refuses with `text-moving`. Every read waits out Obsidian's transient
   empty save. `-e SHA256` refuses with `stale-text` unless NOTE's own bytes have that
   digest.
3. **Compare and publish** under the subject's store lock. The frozen files are compared
   with the latest kept version's whole file list, not just the digest, with the subject
   matched by role, so a renamed note with the same bytes is unchanged. Unchanged text
   keeps nothing and names that version (a label then can't apply, and a warning says
   so). Changed text is published write-once and counts as kept only once every byte
   has been read back. A failure here is `not-kept`: `keep -w` never claims a version it
   did not verify.
4. **Announce and commit.** With `-f json`, a `version_kept` event goes to stderr as soon
   as the version is verified, before Git or the print starts. The version is then
   committed to vault Git as `snapshots: keep <stem> vN`, through the same guard as every
   snapshot commit (see [Vault Git sync](vault-git-sync.md#note-snapshots)).
5. **Print** the reading copy from the kept bytes, unless `-m`, at most one per
   (version, target, options) as [Reading copies](#reading-copies) describes.

| Source set since the latest version                         | Default (keep and print)                                        | `-m` (Markdown only)                  |
| ----------------------------------------------------------- | --------------------------------------------------------------- | ------------------------------------- |
| Changed, or no version yet                                  | Keeps a new version, then prints the target                     | Keeps a new version                   |
| Unchanged, target never printed with these options          | Prints the existing version; nothing new is kept                | Writes nothing and names that version |
| Unchanged, target already printed                           | Writes nothing and names that copy; `-a` prints another         | Writes nothing and names that version |
| Changed, but the target's own content is unchanged since a version that printed it | Keeps the new version and names the earlier copy; no new reading unless `-a` | Keeps a new version |

A prose subject keeps writing the legacy prose store with the manifest
`bob prose snapshot` writes, so `bob prose snapshots` lists the version and a host on an
older bob still sees it. Every other subject writes the notes store.

A single note's version digest is its own SHA-256, so a version made by editing only an
embed has the digest of the version before it. When both are kept in the same minute,
the new version's capture time moves to the next minute so its id stays unique.

**Options.**

| Option                  | Effect                                                                                      |
| ----------------------- | ------------------------------------------------------------------------------------------- |
| `-a`, `--again`         | Print another reading copy even when one exists.                                            |
| `-C`, `--closed`        | Print closed tasks and full task logs, as `bob ref create -C`.                              |
| `-e`, `--expect SHA256` | Refuse with `stale-text` unless NOTE's bytes on disk have this digest.                      |
| `-l`, `--label TEXT`    | One-line label for a new version; it can't be changed later.                                |
| `-m`, `--markdown-only` | Keep the text only: no PDF, reference note, or task. Conflicts with `-a`, `-C`, `-P`, `-s`, `-U`. |
| `-P`, `--parent NOTE`   | The area or project that owns the reading task.                                             |
| `-s`, `--snapshot VERSION` | Print a version already kept (`vN`, `latest`, or its id). Nothing is frozen or kept.     |
| `-U`, `--show-hidden`   | Print `#hide` notes, as `bob ref create -U`.                                                |
| `-w`, `--write`         | Keep and print; without it, preview.                                                        |

**Retrying a print.** When the version is kept but its reading copy fails, the run exits
1 and names the version. `-s vN -w` prints it again from the kept bytes: a record edited
since the keep does not reach the retried print.

**First keep.** The first keep of a subject, and its preview, add one line: "Keeps the
exact text, including #hide notes and closed tasks the PDF omits; kept text syncs with
the vault." It is derived from "no kept version yet", so nothing is stored.

**Refusals** exit 2 and write nothing:

| Code                 | When                                                                   |
| -------------------- | ---------------------------------------------------------------------- |
| `label-multiline`    | The label has a line break.                                            |
| `conflict-copy`      | NOTE is a sync conflict copy under `_conflicts/`.                       |
| `note-not-found`     | NOTE names no vault note.                                              |
| `not-eligible`       | NOTE is a refused kind; the JSON names its `kind`.                     |
| `unreadable`         | The vault or the note could not be read.                               |
| `album-invalid`      | The album's own projection error, with its hint.                       |
| `text-moving`        | The source set kept changing while bob read it.                        |
| `stale-text`         | NOTE's bytes are not the `-e` digest.                                  |
| `store-busy`         | Another keep held the subject's store past the wait.                   |
| `history-unreadable` | The subject's history could not be read.                               |
| `not-kept`           | Publishing failed, or `-s` names a reading copy whose text was never kept. |
| `snapshot-not-found` | `-s` names no version.                                                 |
| `snapshot-damaged`   | `-s` names a damaged version.                                          |

```text
$ bob snapshots keep sase_blog_zettel/tracks/section/close -w
kept      v7 · sase_blog_zettel.md · 76 records · +2 records · 2 new · 5 edited since v6
prints    sase_blog_zettel/tracks/section/close
reading   exists · ref/notes/sase_blog_zettel_section_close_261214.md · from v6 · -a prints another
sync      committed
```

### Keeping from `bob ref create`

[`bob ref create`](highlights-create.md#vault-note-targets) keeps a version before it
prints any eligible vault note, so a PDF made the ordinary way also has the text it was
printed from. Prose keeps its legacy store as it always has. Every other eligible kind
keeps the files the print read for content, taken from that same read rather than a
second one, so the version and the PDF agree by construction:

- A project, area, notebook, or ordinary note keeps the note and the notes it embeds
  that this print showed.
- An album, track page, or record keeps the album: the album note, every record, the
  bound story note, and the embeds of the records this page printed. Track pages are
  never kept.
- The version is a reading-mode version, committed as `snapshots: keep <stem> vN`
  through the same guard and Git rules as `bob snapshots keep`.

When the latest version already holds everything the print read with the same bytes,
and the print read every file a reprint of that version needs (the subject, and for an
album its records and story note), nothing is kept and that version is named. A kept
embed the print left out does not count as a change. So a print without `-C` or `-U`
names a wider version that `bob snapshots keep` made. A version made by a narrower print
holds only what that print read. Printing a wider page from it (`-s vN` with `-C`, or
the whole album from a track's version when other records embed notes) fails with
`outside-kept-set`. `bob snapshots keep` without `-s` keeps the wider text as a new
version.

Create prints one line before it renders: `snapshot: kept v3 (<version folder>)`,
`already kept v3`, or `would keep v3` in a dry run. A failure to keep warns and the
print goes on. `-o` exports and `-M` plain prints keep nothing (a prose note still keeps
under `-M`), and neither does a same-day `-f overwrite`. Refused kinds keep nothing and
print no line.

### `show`

VERSION is `vN`, `latest` (the newest version whose bytes verified), or the stable id.
`show` prints the page NOTE named when the version kept it (a record), and otherwise the
subject note. `-F PATH` names any other kept file, such as an album record or an
embedded note. Bytes come only from the kept version, verified against its manifest;
they are never rebuilt from live files or a PDF.

### Comparing versions

`bob snapshots diff NOTE [FROM] [TO]` compares two texts of NOTE's subject. FROM is a
kept version and defaults to `latest`; TO is another kept version or, by default, the
live note. Both accept `vN`, `latest`, or a stable id. `-s/--stdin` makes TO the text on
stdin instead of the saved note (an editor's unsaved buffer); it works for single-file
subjects only and conflicts with TO.

Each kind has one engine:

- **`prose`** — the `bob prose diff` engine: a word diff grouped by section, where
  section identity uses heading words, so bob's own numbering is never a change, and a
  moved, renamed, or split section stays one section. The human output is byte for
  byte the output of `bob prose diff`.
- **`words`** — ordinary notes, notebooks, and records that print on their own: the
  same section engine with headings left as written (nothing is numbered), and the
  frontmatter as a leading `Properties` section, so a changed field is a change.
- **`text`** — projects and areas: a line diff in unified hunks with three lines of
  context, headed `Text diff · archived tasks appear as removed`. A task that was
  closed and archived out of the note reads as removed even though nothing was lost.
- **`records`** — the album family: a record-level summary in edition order. Records
  pair by path, the way history counts member changes: the same path with new bytes is
  `edited`, the same bytes at a new path `moved`, and anything else `added` or
  `removed`. Rows follow TO's edition order; removed records come last, in FROM's
  order. Each edited record expands into its word diff (the `words` engine), and an
  edited album note is compared first.

A track page or record NOTE compares only its print target's content set — the album
note plus the records in the target's scope, from each side's own track model — so a
`diff` of Close shows exactly what made `list` say Close changed, and nothing an
unrelated record did. Every other file the version kept (an embedded note, an album's
story note) is compared by path; TO's copy of each is read again at its path, and one
that is gone is `removed`. A track or record comparison leaves them out, as its drift
does.

Human output starts with `<subject> <FROM> → <TO>`, then the engine's comparison.
Insertions are `**bold**` and green, deletions `~~struck~~` and red, so the change reads
without color too. Unchanged prose and word sections fold into one `Unchanged:` line,
and unchanged records into the summary line's count. Other kept files that changed
follow under `Other kept files`.

A version without verified text — damaged, or a `text not kept` row — is refused with
`text-unavailable`; its text is never rebuilt from live files or a PDF. The command is
read-only.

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

### Recovering old reading copies

A reading copy printed before its text was kept is a `text not kept` row. It still
records the digest of the text it printed, so `bob snapshots recover NOTE` looks for
bytes in vault Git history that give exactly that digest:

- **A single note** (project, area, notebook, or ordinary note) needs one version of the
  note, following renames, whose SHA-256 is the recorded digest.
- **The album family** needs every file the reading's preserved source records. Each
  album, track, and record print's `.bob/ref-sources/…/source.md` lists the album note
  and every record under `bob-edition.sources[]`, each with its SHA-256. Recover first
  checks that the list adds up to the printed `bob-album-edition-v1` digest. It then
  finds each file in the history of the album note and its folder by its own SHA-256,
  and recomputes the digest from the bytes it found.
- **A prose note** recovers exactly as `bob prose snapshot -r` does (see
  [Recovering old reading copies](prose.md#recovering-old-reading-copies)), into the
  prose store, so a host on an older bob still sees the version.

A miss skips that reading copy and says why. Recover never guesses, never reads live
files, and never rebuilds text from a PDF:

| Code                | Reason                                                                     |
| ------------------- | -------------------------------------------------------------------------- |
| `no-digest`         | The reading predates source catalogs and records no digest.               |
| `not-in-git`        | No vault Git version of the note has the digest.                          |
| `no-sources`        | An album-family reading names no preserved per-record list.               |
| `sources-mismatch`  | The recorded list, or the bytes found, do not give the printed digest.    |
| `members-not-found` | Some files are not in vault Git, for example `2 members not found in vault Git`. |
| `no-vault-git`      | The vault is not its own Git repository, or its history can't be read.    |

NOTE naming an album recovers every reading copy in the family. NOTE naming a track page
or record recovers only that page's reading copies.

Without `-w`, recover previews and writes nothing. With `-w`, each recovered version is
published write-once like any other version. Readings that printed the same text share
one version, captured at the earliest of their capture times, so every one of them joins
it. The manifest records `recovered: <commit>`: the commit that holds the note's bytes,
or for an album the newest commit that supplied one of its files. A recovered version
keeps only the files the reading recorded. A single note keeps the note, and an album
keeps its note and records, because embeds and a story note recorded no digest. All the
new versions go into one vault Git commit, `snapshots: recover <stem> (N versions)`,
through the same guard as every snapshot commit. A vault nested in another repository
reads no history and commits nothing. A missing vault Git rule keeps the versions
locally, names the line, and commits nothing. Running recover again is safe: a recovered
reading is no longer `text not kept`.

```text
Would recover 2 versions · sase_blog_zettel.md
  v1 · 51 records · ref/notes/sase_blog_zettel_261203.md · 8f9acc543
  v5 · 74 records · sase_blog_zettel/tracks/section/close · ref/notes/sase_blog_zettel_section_close_261209.md · 6383f0509
  Preview. Add -w to keep these versions.
Not recoverable
  ref/notes/sase_blog_261016.md · no recorded source digest
```

### Exit codes

| Command   | 0                                                                              | 1                                                    | 2                                                                                                       |
| --------- | ------------------------------------------------------------------------------ | ---------------------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| `keep`    | kept, printed, already complete, or previewed                                  | the version is kept, but its reading copy failed or is busy | any refusal above, a usage error, or an archive failure: nothing was written                     |
| `list`    | history listed                                                                 | —                                                    | unknown or refused NOTE, or a store could not be read                                                   |
| `show`    | bytes written                                                                  | —                                                    | unknown or refused NOTE, unknown VERSION, damaged or unkept text, or a file not kept                    |
| `diff`    | comparison printed                                                             | —                                                    | unknown or refused NOTE, unknown VERSION, damaged or unkept text, `--stdin` on an album, or usage error |
| `check`   | no findings                                                                    | at least one finding                                 | usage error                                                                                             |
| `recover` | previewed, recovered, or nothing to recover; misses are reported, not failures | some versions were kept, then keeping another failed | unknown or refused NOTE, a busy store, unreadable history, or nothing kept before a failure             |

## JSON

`bob snapshots [list] [NOTE] -f json`:

```json
{
  "schema_version": 1,
  "command": "snapshots.list",
  "capabilities": ["snapshots_v1", "snapshot_write_v1", "snapshot_diff_v1"],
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
- `capabilities` lists `snapshots_v1`, `snapshot_write_v1` (`keep`), and
  `snapshot_diff_v1` (`diff`). Clients gate on them.
- `kind` is `prose`, `album`, `project`, `area`, `notebook`, or `note`.
- A version row has `id`, `ordinal`, `captured`, and `text` (`kept`, `damaged`, or
  `not_kept`). `label`, `mode` (`reading` or `markdown_only`), `store` (`prose` or
  `notes`), `measure` (`unit` = `words`, `records`, or `open_tasks`; `value`; `delta`),
  `members` (album family), `pending` (`queued` or `elsewhere`), `reference` (on a
  `not_kept` row), and `recovered` (a vault Git commit) appear only when they apply.
- `readings[]` has `path`, `target`, `options` (print options, sorted; empty is the
  defaults), and `status`, read live from the reference. Album-family readings
  also carry the target-scoped `measure` at that version (track: records in
  scope; record: its words; album: the album measure); other kinds omit it.
- `live` is `null` when the subject is not in the vault. `targets{}` maps each route to
  `changed` and, when the live content matches the latest version, `unchanged_since`.
  Album-family targets also carry `members` (added/edited/removed/moved in that
  target's scope since the latest version) and `measure` (track: records in
  scope; record: its words; album: the album measure); other kinds omit them
  and use the top-level `measure_delta`.
- On failure, `subjects` is empty and `error` has `code` (`note-not-found`,
  `not-eligible`, `unreadable`, or `history-unreadable`), `message`, and, for
  `not-eligible`, `kind`.

`bob snapshots check -f json` prints
`{"schema_version": 1, "command": "snapshots.check", "ok": …, "findings": [{"store", "code", "path", "message"}]}`.

`bob snapshots keep NOTE -f json` (`snapshot_write_v1`) follows the
`bob prose snapshot` shape:

```json
{
  "schema_version": 1,
  "command": "snapshots.keep",
  "written": true,
  "note": "sase_blog_zettel/tracks/section/close.md",
  "subject": "sase_blog_zettel.md",
  "target": "sase_blog_zettel/tracks/section/close",
  "kind": "album",
  "version": {
    "id": "2026-12-15_0940--8c1d0e77a2b4",
    "ordinal": 7,
    "created": true,
    "unchanged": false,
    "captured": "2026-12-15T09:40:12-0500",
    "sha256": "8c1d0e77a2b4…",
    "digest_scheme": "bob-album-edition-v1",
    "store": "notes",
    "mode": "reading",
    "measure": {"unit": "records", "value": 76, "delta": 2},
    "members": {"added": 2, "edited": 5, "removed": 0, "moved": 0},
    "label": "before the Close rewrite",
    "previous": {"id": "2026-12-14_2102--3b9e…", "ordinal": 6, "captured": "2026-12-14T21:02:40-0500"}
  },
  "reading": {
    "state": "exists",
    "target": "sase_blog_zettel/tracks/section/close",
    "options": [],
    "ref": "ref/notes/sase_blog_zettel_section_close_261214.md",
    "task": null,
    "printed_from": "2026-12-14_2102--3b9e…",
    "error": null
  },
  "sync": "committed",
  "warnings": [],
  "error": null
}
```

- `note` is the page NOTE named, `subject` the note that owns the history, and `target`
  the print target's route.
- `version.id` and `version.captured` are `null` in a preview of a new version.
  `created` says this run published it; `unchanged` says the latest version already held
  the text. `sha256` is the version digest under `digest_scheme` (`sha256` or
  `bob-album-edition-v1`), `store` is `prose` or `notes`, and `measure` and `members`
  read as in `list`. `previous` is the kept version before it.
- `reading.state` is `would_file`, `filed`, `queued`, `exists`, `elsewhere`, `busy`,
  `failed`, or `skipped` (`-m`). `ref` is the reference note, or a queued copy's PDF;
  `task` is where the reading task is or would go; `printed_from` names the earlier
  version whose copy still answers. A failed or busy reading has `error`
  (`code`, `message`).
- `disclosure` appears on a subject's first keep and its preview.
- `sync` is `none`, `committed`, `pending` (a missing Git rule, a running vault sync, or a
  Git error; see `warnings`), or `not_git` (no vault Git, or a vault nested in another
  repository).
- `warnings` also carries the `#hide` count of a print that will show hidden notes.
- On a refusal, `version` and `reading` are `null` and `error` has `code`, `message`, and,
  for `not-eligible`, `kind`.

With `-f json`, a kept version is announced on stderr the moment it is verified:
`{"event": "version_kept", "id": …, "ordinal": 7, "subject": …, "target": …}`.

`bob snapshots recover NOTE -f json`:

```json
{
  "schema_version": 1,
  "command": "snapshots.recover",
  "written": true,
  "note": "sase_blog_zettel/tracks/section/close.md",
  "subject": "sase_blog_zettel.md",
  "target": "sase_blog_zettel/tracks/section/close",
  "kind": "album",
  "recover": {
    "matched": [
      {
        "reference": "ref/notes/sase_blog_zettel_section_close_261209.md",
        "target": "sase_blog_zettel/tracks/section/close",
        "digest": "d00d6f115909e58ebb93be4b1e32b0e78617cbf024203666ba7587e244b5a6c6",
        "commit": "6383f0509594f9540eb3d158ec4290c02272c5c8",
        "id": "2026-12-09_1834--d00d6f115909",
        "ordinal": 5,
        "captured": "2026-12-09T18:34:21+0000",
        "created": true,
        "store": "notes",
        "measure": {"unit": "records", "value": 74}
      }
    ],
    "unmatched": []
  },
  "sync": "committed",
  "warnings": [],
  "error": null
}
```

- `matched[]` has one row per recovered reading copy; readings that share a version share
  its `id`. `created` is whether this run published the version, and `store` is `prose`
  for a prose note. `ordinal` is the version's place in the history once recovery
  publishes it.
- `unmatched[]` rows have `reference`, `target`, `digest` (when the reading recorded
  one), `code` (see the table above), and `reason`.
- `sync` is `none` (nothing published), `committed`, `pending` (a missing Git rule, a
  running vault sync, or a Git error; see `warnings`), or `not_git`.
- On a refusal, `recover` is empty and `error` has `code` (`note-not-found`,
  `not-eligible`, `unreadable`, `history-unreadable`, `store-busy`, or `not-kept`),
  `message`, and, for `not-eligible`, `kind`. When keeping fails partway, `error` names
  the failure and the versions already kept stay in `matched` with `created: true`.

### `snapshot_diff_v1`

`bob snapshots diff NOTE [FROM] [TO] -f json` prints one object. Every engine shares the
envelope; `engine` names which fields follow.

```json
{
  "schema_version": 1,
  "command": "snapshots.diff",
  "capabilities": ["snapshots_v1", "snapshot_write_v1", "snapshot_diff_v1"],
  "subject": "sase_blog_zettel.md",
  "kind": "album",
  "note": "sase_blog_zettel/tracks/section/close.md",
  "target": "sase_blog_zettel/tracks/section/close",
  "from": {
    "kind": "version",
    "id": "2026-12-13_2012--1f0c9b2e7d41",
    "ordinal": 6,
    "captured": "2026-12-13T20:12:00-05:00",
    "label": "before the cut"
  },
  "to": {"kind": "live"},
  "changed": true,
  "engine": "records",
  "scope": "track",
  "summary": {"from": 9, "to": 9, "added": 0, "edited": 1, "moved": 0, "removed": 0, "unchanged": 8},
  "album": {"path": "sase_blog_zettel.md", "title": "SASE Blog Zettel", "state": "unchanged"},
  "records": [
    {
      "state": "edited",
      "path": "sase_blog_zettel/close_the_loop.md",
      "title": "Close the loop",
      "group": ["Section", "Close"],
      "words": {"inserted": 4, "deleted": 1},
      "sections": [
        {
          "state": "changed",
          "title": "Opening",
          "words": {"from": 40, "to": 43, "inserted": 4, "deleted": 1, "equal": 39},
          "from_index": 0,
          "to_index": 0,
          "runs": [
            {"tag": "equal", "text": "Every loop "},
            {"tag": "delete", "text": "ends"},
            {"tag": "insert", "text": "closes with one shipped change"},
            {"tag": "equal", "text": ".\n"}
          ]
        }
      ]
    },
    {"state": "unchanged", "path": "sase_blog_zettel/ship_it.md", "title": "Ship it", "group": ["Section", "Close"]}
  ]
}
```

- `subject` is the note that owns the history; `note` and `target` are the page NOTE
  named and its route. `kind` is as in `snapshots_v1`.
- `from` and `to` have `kind` (`version`, `live`, or `stdin`); a version side adds `id`,
  `ordinal`, `captured`, and `label` when it has one.
- `changed` is true when the compared bytes differ: the subject, an in-scope record, or
  another kept file. A whitespace-only edit is a change with no changed words.
- `engine: "prose"` and `engine: "words"` add `sections[]` and `unchanged[]` in the
  `prose_diff_v1` shape (see [Prose](prose.md)): each section has `state` (`unchanged`,
  `changed`, `added`, `deleted`, `moved`, `renamed`, or `split`), `title`, `words`
  (`from`, `to`, `inserted`, `deleted`, `equal`), and `runs[]` of `{tag, text}` with
  `tag` = `equal`, `insert`, or `delete`. The `words` engine's frontmatter section is
  titled `Properties`.
- `engine: "text"` adds `label`, `lines` (`from`, `to`, `inserted`, `deleted`), and
  `hunks[]`: `from_start`, `from_count`, `to_start`, `to_count` (1-based, as `diff -u`
  numbers them) and `lines[]` of `{tag, text}` without line endings.
- `engine: "records"` adds `scope` (`album`, `track`, or `record`), `summary` (record
  counts `from` and `to` in scope, and how many were `added`, `edited`, `moved`,
  `removed`, and `unchanged`), `album` (`path`, `title`, `state` = `edited` or
  `unchanged`, and an edited note's `sections`), and `records[]`. A record has `state`
  (`added`, `edited`, `moved`, `removed`, or `unchanged`), `path` (FROM's for a removed
  record), `from_path` (a moved record's old path), `title`, `group` (its group labels,
  outline root first), and on an edited record `words` (`inserted`, `deleted`) and
  `sections` from the `words` engine.
- `files[]` lists every other kept file when there are any and the comparison is not
  scoped to a track or record: `path`, `role` (`embed` or `story`), `state` (`added`,
  `edited`, `removed`, or `unchanged`), and an edited file's `sections`.
- On failure, exit 2 with `schema_version`, `command`, `capabilities`, and `error`
  (`code`, `message`). `code` is `note-not-found`,
  `not-eligible` (with `kind`), `unreadable`, `history-unreadable`,
  `version-not-found`, `text-unavailable`, `album-invalid` (with the album's own
  `hint`), `not-a-target`, or `stdin-unsupported`.
