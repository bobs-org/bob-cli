# Books as chaptered projects

A `books` reference is read chapter by chapter. Filing one creates a
**book project**: a `book_<id>.md` project note whose `^prj` line is the
book's only reading task, with one **chapter task** per readable unit.
Each chapter depends on the one before it. The reference note keeps a
bob-owned `## Chapters` catalog that links every chapter in reading order.
Read, current, and blocked state is painted live from the tasks and never
stored as marks in the catalog.

This page is the contract every implementation cites: `bob ref create`,
`bob ref scan`, Highlights sync, `bob ref list` / `show` / `find` /
`today` / `reparent` / `rename` / `doctor`, and the Obsidian and Bob Mac
Capture surfaces. Filing flags and overwrite details live in
[`bob ref create`](highlights-create.md#book-births); intake and scan
details live in [Highlights sync](highlights-ref-sync.md#book-project-births).
Terms follow the glossary's **Book Project** and **Chapter Task** entries.

## Object model

| Part | Where | Owner |
| --- | --- | --- |
| Book project | `book_<id>.md` at the vault root, `type: "[[project]]"` | Bob at birth; Bryan afterwards |
| Reading task | That note's `^prj` line: `Read [[ref/books/<id>\|<Title>]]! #task #prj #ref` | The book's only open reading-task owner |
| Chapter tasks | `#task #chapter` rows in the project's `## Tasks` | One per readable unit, chained by Depends-On |
| Reference note | `ref/books/<id>.md`, `parent: "[[book_<id>]]"` | Highlights sync |
| Chapters catalog | The reference note's `## Chapters` `[!chapters]` callout | Bob only; a stored projection |
| Outline | `.bob/ref-sources/books/<id>--<hash12>/chapters.json` | Write-once; `source_chapters:` points at it |

`<id>` is the reference id, which follows the reference note's stem. The
project stem is always `book_<id>`. It stays stable when the book moves
to another parent, and it is renamed only with the reference itself.

A book is recognized by its shape. Its project holds a `^prj` that
carries `#ref` and whose first wikilink names a `books` reference, plus
`#chapter` residents. No frontmatter flag or filename makes a note a
book. A chapter task never carries `#ref`: the reference index allows one
open reading-task owner per reference, and for a book that owner is
always the `^prj`.

### Born shape

A book `bob ref create` files under `sase` at 12:00, from an authored
outline with a part, page locators, and an index entry:

```markdown
---
parent: "[[sase]]"
template: "[[new_project]]"
type: "[[project]]"
status: wip
task_type: READ
archive_keep: off
created: 2026-11-06T12:00:00-0500
---

- [ ] Read [[ref/books/ideas|Ideas]]! #task #prj #ref [type:: READ] [created_at:: 2026-11-06T12:00] [created::2026-11-06] #hide ^prj

## Tasks
[`⚪ 1 open`](#Tasks) · `🔵 0 next/wip` · [`🔴 3 blocked`](#Tasks#Blocked) · `🟢 0 done/canceled`

- [ ] Introduction: In the Long Run · 12 pp #task #chapter [type:: READ] [created_at:: 2026-11-06T12:00] [created::2026-11-06] [id:: book_ideas__ch-intro] ^ch-intro
	- 🧱 **BLOCKS:** [[#^ch-01]]

### Blocked

- [?] 1. The Limit-Embracing Life · 18 pp #task #chapter [type:: READ] [id:: book_ideas__ch-01] [dependsOn:: book_ideas__ch-intro] ^ch-01
	- ⛓️ **DEPENDS ON:** [[#^ch-intro]]
	- 🧱 **BLOCKS:** [[#^ch-02]]
- [?] 2. The Efficiency Trap · 19 pp #task #chapter [type:: READ] [id:: book_ideas__ch-02] [dependsOn:: book_ideas__ch-01] ^ch-02
	- ⛓️ **DEPENDS ON:** [[#^ch-01]]
	- 🧱 **BLOCKS:** [[#^ch-afterword]]
- [?] Afterword · 10 pp #task #chapter [type:: READ] [dependsOn:: book_ideas__ch-02] ^ch-afterword
	- ⛓️ **DEPENDS ON:** [[#^ch-02]]
```

The matching reference body:

```markdown
# Ideas

![[book_ideas#^prj]]

## Chapters

> [!chapters]+ Chapters
> 4 chapters
> - [[book_ideas#^ch-intro|Introduction: In the Long Run · 12 pp]]
> ###### Part I: Choosing to Choose
> - [[book_ideas#^ch-01|1. The Limit-Embracing Life · 18 pp]]
> - [[book_ideas#^ch-02|2. The Efficiency Trap · 19 pp]]
> - [[book_ideas#^ch-afterword|Afterword · 10 pp]]

## Highlights
```

The born vault is already settled: `bob task reconcile --dry-run` and
`bob projects sync --dry-run` report no change. The parent's
`## Projects` catalog gains `- **[[book_ideas]]** — ideas` in the same
scoped commit.

- **Project frontmatter.** `task_type` is the configured
  `plan.reading_type` (default `READ`); every chapter also carries
  `[type:: READ]`. `archive_keep: off` keeps closed chapters in place as
  the book's reading journal, so catalog links never move.
- **`^prj`.** It wears `#hide` while open chapters exist, so the chapter
  lane, not the project row, does the offering. A zero-chapter book is
  born without `#hide`, so its `^prj` walks in the PROJECTS tier. It
  carries the book title like promotion does
  (`Read [[ref/books/<id>|<Title>]]!`); bare-stem owners keep working
  with no migration.
- **Chapters.** The first chapter is born Ready with `[created::]`. Every
  later chapter is born Blocked `[?]`, unstamped, and depends only on the
  chapter before it.
- **Birth minute.** A book filed by `bob ref create` stamps the two lines
  born with `[created::]`, the `^prj` and the first chapter, with the
  create's minute: `[created_at:: M] [created::D]`, left of `#hide` and
  the ids (see [Task birth and close minutes](task-instants.md#witness-rule)).
  A book born by `bob ref scan` from a kept or queued PDF is not the
  create moment, so both lines stay date-only, as in older books. The task text is the title verbatim plus
  ` · <length>`: whole minutes for audio, `N pp` for pages, and nothing
  when the source gives no length.
- **Block ids.** Numbered chapters get `^ch-NN` (zero-padded). Unnumbered
  units get `^ch-intro`, `^ch-prologue`, `^ch-preface`, `^ch-foreword`,
  `^ch-conclusion`, `^ch-epilogue`, `^ch-afterword`, or
  `^ch-appendix`; other titles get `^ch-<slug>`. A repeat gets `-2`,
  `-3`, and so on. The derived chain ids are `book_<id>__<block>`.
- **Parts.** Parts group chapters in the catalog and in `chapters.json`.
  They never become tasks; `## Tasks` is a flat chain. A top-level
  closing unit (`conclusion`, `epilogue`, `afterword`, `appendix`,
  including the `apendix` spelling) ends the current part: it gets no
  part and level 1. A unit truly nested under a part keeps its part.

### Invariants

- The `^prj` never depends on its own chapters. A `^prj` dependency
  blocks every resident, so that edge would deadlock the book. Book-level
  holds live on the `^prj` and block every chapter through
  `#prj_is_blocked`.
- The reference note never holds an open checkbox. No writer stores
  chapter state glyphs or progress counts in any note.
- Nothing writes at render time. With plugins off, the catalog is still a
  plain linked callout.
- No writer closes the `^prj` because chapters closed, and no writer links
  the next chapter on its own.

## Chapter sources

Filing picks one outline, first match wins:

1. `-c, --chapters FILE`, an authored outline. It always wins.
2. First-party Audible chapters (Audible routes).
3. A confident PDF `/Outlines` tree (local PDF and PDF/arXiv URL routes,
   and the rendered PDF at intake).
4. A confident Markdown or vault-note heading outline.
5. None: the book is filed with zero chapters (see [Fail-open](#fail-open)).

### Classifier

Every source runs the same classifier. Each entry gets a role:

| Role | Becomes a task | Titles |
| --- | --- | --- |
| `chapter` | Yes | Everything not matched below, including the unnumbered units: introduction, prologue, preface, foreword, conclusion, epilogue, afterword, appendix |
| `part` | No; groups the chapters after it | `Part` plus a number, roman numeral, or number word (`Part I`, `Part Two`); a nested Audible container; on Audible, only parts shorter than a minute |
| `front` | No | Opening credits, and skip-list titles in the first half of the outline |
| `back` | No | End credits, and skip-list titles in the second half |

The skip list is title page, copyright, dedication, contents, praise,
credits, notes, endnotes, bibliography, glossary, colophon, index,
acknowledgments, also by, about the author, newsletter, and excerpt,
preview, or sample titles.
Titles are cleaned before classifying: HTML entities decode, NBSP and
invisible spaces fold, whitespace collapses, and a duplicated title half
collapses. A display override fixes Audible's `Apendix` spelling while
`chapters.json` keeps the source text. A chapter is numbered when its
title is `Chapter` plus digits, a number word, or a roman numeral, or
starts with an arabic number (`3.`, `3 Title`).

### Confidence

| Source | Confident when |
| --- | --- |
| Authored `-c` | 1–40 chapter rows. 0 rows or more than 40 refuses with exit 2 before any write |
| Audible | At least one chapter row and no more than 40 |
| PDF outline, Markdown headings | At least 3 numbered chapter rows and no more than 40 |

The PDF walker reads `/Outlines` through `First`/`Next`, `/Dest` arrays
and names, and `/A` GoTo `/D`; duplicate titles stay distinct. It takes
the top-level entries plus the children of part entries, and never
descends into a chapter's children. A PDF chapter's length is the next
start page minus its own; the last chapter runs to the first back-matter
start or the end of the document. Printed contents pages are never
OCR'd.

### Authored outlines

`-c FILE` reads one chapter per line; `-` reads stdin once and cannot be
combined with `-H -`. Blank lines are skipped.

```text
Introduction | p. 1
# Part I: Choosing to Choose
1. The Limit-Embracing Life | p. 13
2. The Efficiency Trap | 18:48
Index | p. 60
```

- `# Title` starts a part. Chapters after it belong to that part until the
  next part line.
- An optional ` | <locator>` names a physical PDF page (`p. 27`,
  `page 27`, or `27`) or a time (`MM:SS` or `H:MM:SS`). A page locator
  gives the chapter a page length up to the next page-located row. A time
  is stored as an `audio_ms` start-offset locator; the chapter's
  whole-minute length derives from consecutive start offsets (the last
  timed chapter, or a non-monotonic offset, gets no length).
- A malformed line refuses with its line number, for example
  `authored outline: line 3: locator must use ` | ` (space, pipe, space)`.

### `chapters.json`

The effective outline is stored write-once at
`.bob/ref-sources/books/<id>--<hash12>/chapters.json` and named by the
reference's derived, read-only `source_chapters:` key. Version 1 holds
`source` (`audible`, `pdf_outline`, or `authored`) and an ordered
`entries[]` list. Each entry has `block_id` (absent for non-task rows),
`title`, `display_title`, `role`, `level`, an optional `part`, an
optional `locator` (`{kind: audio_ms | pdf_page | authored, value}`), and
an optional `length` (`{kind: minutes | pages, value}`). Identical bytes
reuse the same address; different bytes at an existing address refuse.

## Filing

| Flags | Result |
| --- | --- |
| none | Book project from the first confident source above |
| `-c FILE` | Book project from the authored outline |
| `-W, --whole-book` | Classic single reading task (`^ref-<id>` in the parent's `## Tasks`), no project, no catalog |
| `-d, --dry-run` | Previews the project, chapters, and catalogs before `writes: none`, or confirms single-task mode for `-W`. Warnings go to stderr. [Output with `-j`](highlights-create.md#dry-run-output) depends on the source and agent credit. |

`-c` and `-W` conflict. Both refuse, with a teaching message, unless the
final reference type is `books`. Every filing path births the same shape
in one ingest batch: `bob ref create`, scan intake, capture jobs, Keep,
and Bob Mac Capture. Queued creates (`-k`, busy locks) keep an explicit
`-c`/`-W` choice until the later scan files the book.

Birth refuses before any write when `book_<id>.md` already exists and is
not this book's project, when the parent is terminal, or when the parent
is not an area or open project note. An inbox cannot hold a book project.
A dry run reports the same refusals.

### Fail-open

With no confident source, the book is still filed: a project with zero
chapters, an unhidden `^prj`, and a catalog that reads
`No confident chapter source yet.` Bob prints exactly one warning naming
the recovery:

```text
no confident chapter source for `ideas`; retry with `bob ref create … -c FILE -f overwrite` once an outline is available
```

### Rereads and overwrite

`-f reread` files `<id>__v2` with its own `book_<id>__v2` project and a
fresh chapter family; marks are never inherited. `-f overwrite` on a
classic book promotes its `^ref-<id>` reading task into the new `^prj`,
keeping its dates, relations, and inbound links. On a book project with
untouched chapters, it replaces the chapter set; once any chapter has
progress, it keeps every chapter task and reports the outline
differences. The regenerated first chapter keeps the `created_at` it was
born with (an overwrite is not a birth), and the `^prj` keeps its bytes.
Exactly one valid `created_at` on the first chapter, on its `created`
date, is generated; any other `created_at` (on a later chapter,
duplicated, malformed, or on another day) counts as authored work and
keeps the chapters. An explicit `-s` that differs from the chapter-derived
status (`book_chapters:<read>/<total>`) refuses with exit 2
(`book_status_derived`): a chaptered book's status follows its chapters
and `^prj`, so drop `-s` or pass the derived status. See
[`bob ref create`](highlights-create.md#book-births).

## Reading state

A book's reference state derives from its project. The first matching
rule wins:

| Project state | `status` | `reading_state` |
| --- | --- | --- |
| `^prj` done | `read` | `finished` |
| `^prj` canceled | `abandoned` | `dropped` |
| Any chapter done or In Progress, or `^prj` In Progress | `wip` | `started` |
| The current chapter or `^prj` is Next | `next` | `queued` |
| `^prj` Ready with a current chapter | `ready` | `queued` |

`reading_state_source` is `book_chapters:<read>/<total>`. When no row
matches (a Blocked `^prj` with no progress, an open zero-chapter book, or
a fully blocked book) there is no chapter signal and the stored status
stands. Highlights sync writes
the derived value to the reference's frontmatter `status:`. It never flips
the `^prj` checkbox from chapter progress and never writes chapter marks.

A canceled chapter counts as skipped, never as read. All chapters read
does not finish the book: the reference stays `wip` until the `^prj`
closes.

The **current chapter** is the first In Progress or Next chapter in chain
order; otherwise it is the first open chapter whose prerequisites are all
done or canceled. Chain order follows the Depends-On links; chapters
the chain does not reach follow `chapters.json` order, then file order.

### JSON

`bob ref list`, `show`, and `find` add a `book` object to each row of a
settled book, and `null` otherwise:

```json
"book": {
  "project": "book_ideas.md",
  "chapters": {
    "total": 4, "read": 0, "skipped": 0,
    "current": {"block_id": "ch-intro", "title": "Introduction: In the Long Run · 12 pp",
                "link": "[[book_ideas#^ch-intro]]", "status_symbol": " ", "status_name": "Ready"},
    "rows": [
      {"block_id": "ch-intro", "title": "Introduction: In the Long Run · 12 pp",
       "link": "[[book_ideas#^ch-intro]]", "locator": {"kind": "pdf_page", "value": 1},
       "length": {"kind": "pages", "value": 12}, "status_symbol": " ", "status_name": "Ready"}
    ]
  }
}
```

`rows` appears only on `bob ref show`; `list` and `find` omit it, so
queue surfaces keep one row per book. `current` is `null` when no chapter
can proceed. The row's `task` still names the `^prj`.

### `bob ref today`

`bob ref today <book>` plans the current chapter instead of the `^prj`,
so `task.block_id` is the chapter's id (`ch-01`). A zero-chapter book,
or one whose chapters are all done or skipped, plans the `^prj` so it can
be finished. A book whose open chapters are all blocked refuses with
`book_blocked` and names the blocking chapter. See
[`bob ref today`](ref.md#bob-ref-today).

## Gestures

Every gesture is ordinary task or project behavior; books add no new
mechanism.

| Goal | Gesture | Effect |
| --- | --- | --- |
| Start the book | `bob ref today <book>`, or link the first chapter under a Pomodoro | The chapter becomes Next; the reference reads `next` |
| Finish a chapter | Close the chapter task | The next chapter loses its prerequisite and is offered as a successor, never auto-linked |
| Skip a chapter | Cancel the chapter task | Counts as skipped; the next chapter becomes readable |
| Read out of order | Capture-link a later chapter, or delete its Depends-On line | See [Capture link vs Obsidian link](#capture-link-vs-obsidian-link) |
| Defer the book | Schedule the `^prj` | `bob projects sync` copies the date onto every open chapter, and each is Blocked with `#prj_is_blocked` until then |
| Read A before B | Add a Depends-On link on B's `^prj` to A's `^prj` | Every chapter of B is Blocked until A closes |
| Abandon the book | Cancel the `^prj` | Its open chapters cancel with it; reopening the `^prj` restores them |
| Finish the book | Close the `^prj` after the last chapter | The reference reads `read` |
| Reread | `bob ref create … -f reread` | A new `<id>__v2` reference and `book_<id>__v2` project with fresh chapters |
| Read it as one task | File with `-W` | Classic single reading task, no chapters |

A managed close that leaves no open chapter removes `#hide` from the
`^prj` at once and offers it as a project-finished pull-in;
`bob projects sync` reaches the same state. The `^prj` then walks in the
PROJECTS tier until Bryan closes it. Nothing closes it automatically.

### Capture link vs Obsidian link

The two link gestures treat a Blocked chapter differently, on purpose:

- **Capture** (`bob capture '^book_<id>:ch-05'`) drops the chapter's
  own Depends-On prerequisites and then links it. This is the skip-ahead.
- **Obsidian** (Ctrl+Shift+Enter on the chapter, or a Task Link under
  today's Pomodoro) keeps the chain and raises the chapter's open
  prerequisite instead, so the earlier chapter is linked.

## Upkeep and diagnostics

Highlights sync is the single writer of the `## Chapters` catalog. Every
ordinary sync re-renders it from the project's surviving chapter tasks in
reading order: row titles mirror the task text, and parts and lengths come
from `chapters.json` when a task's id and title still match its outline
entry. A task without that match keeps its row and live title but loses
the source part and length.
An edited or deleted catalog is restored, prose outside the callout is
kept byte for byte, and a same-name heading without the `[!chapters]`
callout is left alone. `bob ref scan` runs the same sync as a loud
backstop and never adopts classic, legacy, or finished books.

`bob ref doctor` prints a `book chapters` row for every reference with a
`source_chapters:` pointer. It warns, and never fails, when `chapters.json`
is missing or unreadable, the project is unreadable, a chapter task is
missing, duplicated, unexpected, or has no block id, the chapters are out
of outline order, or a chapter's Depends-On edge is not exactly the
previous chapter:

```text
book chapters: warn (1 damaged · ref/books/ideas.md: chapter ^ch-02 has a damaged Depends-On edge (expected Depends-On ^ch-01) — bob ref scan restores the catalog; repair project Depends-On links)
```

## Moves and renames

- **Reparent.** `bob ref reparent <book> <PARENT>` moves the book
  project, not a task: it rewrites `book_<id>.md`'s `parent:` and both
  parents' `## Projects` catalogs. The reference's `parent:` stays
  `[[book_<id>]]`. JSON reports `ownership: "book_project"`. An inbox
  destination refuses. `bob task move` keeps refusing a `^prj`.
- **Rename.** `bob ref rename <book> <NAME>` renames the pair,
  `ref/books/<old>.md` and `book_<old>.md`, and rewrites inbound links,
  catalog links, and the chain ids (`book_old__ch-03` →
  `book_new__ch-03`).

## Classic and legacy books

A classic book has one `^ref-<id>` reading task in its parent note: a
book filed with `-W` or before book projects existed. It keeps that shape
until `-f overwrite` promotes it. A legacy zorg book derives its state
from `legacy_chapter_statuses` (see [Reading state](ref.md#reading-state)).
Scans never turn either kind, or any finished book, into open work.

## In Obsidian and Bob Mac Capture

- The Ref Card absorbs the stored catalog into its **Chapters** cabinet
  (rung `-1`, above Properties `-0`). Its header reads like
  `Chapters · 4 of 17 read · up next 5. <title> · 17 min · 3 h 41 min left`,
  and a slim spine shows one segment per chapter, proportional to length
  when every length is known in one unit. See the
  [Ref Card](https://bobs-org.github.io/reference/plugins/ref-card/) and
  [Cabinets](https://bobs-org.github.io/reference/plugins/cabinets/).
- Task-link rings paint catalog rows: a done disc, a Next dot, a red `⊖`
  for Blocked, and `⊘` for skipped.
- `#task #chapter` renders as the chapter mark
  ([Task tag marks](task-tag-marks.md#chapter-tasks)). Cmd+Enter on a
  chapter task opens the source at the chapter's physical PDF page, or the
  Listen target for audio.
- The Reading Board and Bob Mac Capture's Refs queue keep one row per book
  with a `4/17 · next <title>` kicker, plus `N skipped` when nonzero.

With plugins off, the catalog is an ordinary Obsidian callout of links,
`#chapter` is an ordinary tag, and the reference still embeds the `^prj`.
