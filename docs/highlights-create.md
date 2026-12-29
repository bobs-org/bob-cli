# `bob ref create` — vault notes, Markdown, PDF, and URL targets

`bob ref create <TARGET>` turns a vault note, Markdown, a local PDF, a PDF URL,
an arXiv paper URL, a Spotify podcast episode, an Audible book, a YouTube
video, or a web article URL into a Highlights-ready reference.
By default, create files the PDF in `lib/`, writes the `ref/` note and reading
task, commits those paths together, and pushes. If intake is kept or cannot
run safely, create leaves the PDF in `xlib/` with a queue reason for
`bob ref scan -i` or the host's local timer to drain later. For eligible vault notes,
Bob first keeps a [snapshot](snapshots.md), then prints a **reading copy**
(the PDF, reference note, and task). Other Markdown uses pandoc. Bob stamps
a PDF as is, prints Spotify episodes, Audible books, and YouTube videos as
dossiers, and runs web article URLs through the web-article engine.

```bash
bob ref create [OPTIONS] <TARGET>...
```

## Examples

```bash
# Markdown through pandoc (default ref type chat)
bob ref create report.md -P sase

# Local PDF, stamped as-is (default ref type papers)
bob ref create paper.pdf -t papers -P sase

# PDF URL with an explicit stem
bob ref create https://example.com/paper.pdf -N my_paper -P sase

# arXiv paper, preview only
bob ref create https://arxiv.org/abs/1706.03762 -d -P bob

# Spotify podcast episode as an episode dossier, preview only (default ref type podcasts)
bob ref create https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC -d -P sase

# YouTube video as a Short Poster or Long-Form Dossier, preview only (default ref type videos)
bob ref create https://www.youtube.com/watch?v=CikQoscoTsQ -d -P bob

# Web article through the web-article engine (default ref type blogs)
bob ref create https://example.com/article/hello -P sase

# Overrides
bob ref create paper.pdf -T "The Real Title" -N my_paper -t docs -P sase
bob ref create report.md --audio episode.mp3 --include-id -P sase

# Keep the PDF queued for a later bob ref scan
bob ref create report.md -k -P sase

# Web article with saved page and metadata overrides
bob ref create https://example.com/essay -H saved.html -P sase
bob ref create https://example.com/essay -A "Jane Doe" -p 2026-01-02 -d -P sase

# Credit the synthesis agent that produced this report
bob ref create report.md -P sase -g research.9n.final
bob ref create report.md -P sase -g research.9n.final -u https://example.com/lead
bob ref create report.md -P sase -g research.9n.final -d -j

# Link the new reading task to the Bob task that asked for the report
bob ref create report.md -P sase -R sase_bob:link-refs

# Merge a reading packet into one reference and PDF (2–20 web articles)
bob ref create https://example.com/2024/01/tokio-internals-part-1 \
  https://example.com/2024/02/tokio-internals-part-2 -L -P sase
bob ref create URL1 URL2 URL3 -N spotify_bg_agents -P sase
```

## Create-time intake

Create-time intake is enabled by default. Use `-k, --keep-intake` to leave a
new PDF in `xlib/` for a later `bob ref scan -i` or local timer. The same
behavior can be selected with
`highlights.ingest_on_create: false`; `BOB_HIGHLIGHTS_INGEST_ON_CREATE` accepts
`0`, `false`, `no`, or `off` to disable intake and `1`, `true`, `yes`, or `on`
to enable it. A nonblank environment value overrides the config value.

Filed `-f overwrite` requires intake to be enabled because overwrite cannot
queue a replacement. With intake disabled, or with a `-b` vault that differs
from `BOB_DIR` (the vault its pre- and post-sync use), it refuses with
`intake_unavailable` before fetching or rendering, including in dry runs.
Enable `highlights.ingest_on_create` or set
`BOB_HIGHLIGHTS_INGEST_ON_CREATE=1` on this host, and point `BOB_DIR` at the
vault you pass with `-b`.

When enabled, create takes `bob_sync.lock` and then `scan.lock`, pulls the
vault, rechecks the library destinations, moves the PDF and its companions,
writes the reference note and reading task, commits only those paths, and
pushes. It skips the pull for a PDF created directly in `lib/`. If the vault
is unreachable, a lock is busy, or a collision or planning refusal occurs,
create exits successfully and reports `queued: ... (<reason>) · next: bob ref
scan`; the PDF stays in `xlib/`. `--dry-run` prints the intended intake line
without taking locks or syncing.

A filed create is the reading task's birth, so the new line carries its
minute: create samples one clock per run, dates the task from it, and
writes `[created_at:: YYYY-MM-DDTHH:MM]` directly left of `[created::]`
(`- [ ] #task #ref [[ref/<type>/<stem>|<Title>]] [created_at:: 2026-12-14T19:15]
[created::2026-12-14] ^ref-<stem>`). A born-closed reading (`-s read` or
`abandoned`) keeps the companion beside its date-only close field and
never gets `closed_at`. The same clock stamps a book birth's `^prj` owner
and first chapter (see [Book births](#book-births)), a reread's new
reading, a collection, a meeting filing, and reading copies from `bob snapshots keep`
or `bob prose snapshot`. A kept or queued PDF filed later by `bob ref scan`, a
`--listen` attach that files an earlier capture, a capture ref job or
Keep import, an overwrite, and a reopen are not the birth moment and stay
date-only. See [Task birth and close minutes](task-instants.md#witness-rule).

## Link to the task that asked {#relate-to}

`-R, --relate-to TASK` links the new reading task to another task, usually the one that asked
for the report. `TASK` is `note:block-id` or `[[note#^block-id]]`. The reading task arrives
with the link, on a server through the
[note queue](highlights-ref-sync.md#queued-reading-tasks) too:

```markdown
- [ ] #task #ref [[ref/chat/report|Report]] [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^ref-report
  - 🪢 **LINKS:** [[sase_bob#^link-refs]]
```

By default this is a plain [task relation](task-relations.md). Bob writes it once and
leaves it out if you remove it. The asking task may be closed or archived. Its
**LINKED FROM** line follows with the next reconcile.

To finish a report's reading task when you finish the work that asked for it, set
both keys in Bob's config.

```yaml
relations:
  close_after_labels: [closed after]
highlights:
  report_task_relation: closed after
```

`highlights.report_task_relation` chooses the label. Create prints
`linked: closed after [[sase_bob#^link-refs]]` below `ingested:` and writes that same
entry on the **LINKS** line. The server includes the label in the queued task.
`relations.close_after_labels` gives it the
[close-after effect](task-relations.md#25-close-after-labels). Finishing the reading
task this way marks the reference read. If the asking task is already Done, or
finishes while the report is still queued, the reading task arrives open and stays open.

A [question](questions.md) report gets the label too, so it finishes with the
question; reopen it if you have not read it yet. Leaving the setting unset or
blank keeps every link plain. If the label is invalid or would immediately
cancel, complete, or merge the reading task, Bob warns once and files the report
with a plain link.

`-R` never holds a reference back. If there is no link, create files the reference as usual,
exits 0, and says why on stderr, as in `warning: -R sase_bob:link-refs adds no link: <reason>`.
There is no link when:

- the task is not found, or its note or block ID matches more than one
- the reading task is there already, as with `-f overwrite` or a `-L` that
  [only attaches audio](#attach)
- the PDF waits in `xlib/`, as with `-k` or a busy vault. The later scan does not know the link,
  so add it with `bob task relate`
- `-o` writes the PDF outside the library, where it gets no reading task
- the reference is a book with a project, or a meeting. They write their own links

A value that is not a task locator exits 2 before anything is written.

## Vault note targets

A target may be an exact vault-relative route, a unique case-insensitive note
basename, a simple `[[route|alias]]` wikilink, or an existing in-vault Markdown
path. Existing filesystem paths keep precedence. Dot-directories, `_conflicts/`,
`xlib/`, `lib/`, `lit_review/`, and other excluded directories are outside
the vault-note route. An excluded Markdown path keeps the regular Markdown route.

For a vault note, the default parent is the note itself if it is an eligible
root area or non-terminal project. Otherwise create follows its `parent:` links
for up to eight hops and chooses the nearest eligible area or project. If that
walk finds none, pass `-P/--parent`. Other target types still require `-P`.
Explicit parents use the existing `bob capture-targets` eligibility and
resolution rules (see [`highlights-ref-sync.md`](highlights-ref-sync.md)).

The default filename is `<note-stem>_<YYMMDD>.pdf`; `BOB_NOW` controls the date
in tests. `-N/--name` overrides the dated stem, while `-o/--output` chooses the
complete PDF path. The identity title comes from `-T`, frontmatter `title`, the
first H1 outside fences and comments, then a humanized filename stem. The
selected H1 is removed from the projected body only when it supplied the title.
Without `-T`, the print date is appended to the identity title. `-T` is the
exact identity title.

Prose notes (`type: [[prose]]`, plus the legacy `[[article]]` alias) print with
a `PROSE` kicker and the note's `summary:` as the dek. The opening runs from
the masthead with no generated Content heading. Markdown footnotes print as
real footnotes: named labels, repeated references, a reference with no
definition, inline `^[…]` notes, and labels that stay literal inside code.

Before it prints an eligible vault note, `bob ref create` keeps the exact text
the print reads as a reading-mode [snapshot version](snapshots.md#keeping-from-bob-ref-create)
and prints `snapshot: kept vN (<version folder>)`. A prose note keeps its source
bytes in `.bob/prose-snapshots/`. A project, area, notebook, or ordinary note
keeps the files this print read for content in `.bob/snapshots/`: the note and
the notes it embeds. An album, track page, or record keeps its album: the album
note, every record, the bound story note, and the embeds of the records the page
prints. The version comes from the same read as the PDF, so the two agree. When
the latest version already holds that text, nothing is kept and the line reads
`already kept vN`. A dry run reports `would keep vN` and writes nothing. If
keeping fails, create warns and continues with the PDF. `-o` exports, a same-day
`-f overwrite`, and `-M` (except on a prose note) keep nothing. Reference,
daily, period, bank, vault-root, and mail notes keep nothing and print no line.

By default, closed tasks are summarized as omitted and managed schedule/work
logs are condensed. `-C/--closed` restores closed tasks in an appendix and full
logs. Blocked `[?]` tasks with open dependencies, a `#prj_is_blocked` project,
or no future date stay in a Waiting on lane; tasks blocked only by a
`scheduled` date after the print day become compact Scheduled rows grouped
This week, This month, and Later. `-M/--plain` uses the existing plain
Markdown renderer, while keeping the vault-note parent, naming, title, and
`source_note` provenance. `-C` and `-M` only accept one vault-note target
and conflict with each other.
Repeat `-S/--section HEADING` to keep only named projected sections; names match
case-insensitively, and the dry-run section summary reflects the selection.
Dry run lists earlier reading copies of the same note newest-first as
`earlier: <stem> (<status>, N highlights)`. Both dry run and a real create print
`hint: earlier snapshot <stem> is still unread (0 highlights)` for each earlier
copy that is still `ready` with 0 highlights. Here the CLI's older wording
refers to the reading copy. Create never changes, closes, or abandons it.

Status glyphs are open ○, next ◉, in progress ◐, blocked ⊘, done ✓, and
canceled ⊗. Chips show priority, `sched`, `repeats`, `ref`, and `moved N×`
metadata, along with `Keep` and `quote` links where available.

Area and project reading copies carry the `AREA` or `PROJECT` kicker.
Generated `## Projects` catalogs retain links to open child projects
and their completion criteria. Scheduled,
blocked, and warning rows show `scheduled`, `blocked`, and `needs ^prj`
chips; the warning means the child has no valid project task. Done and
canceled catalog rows are omitted even with `-C/--closed`, which restores
closed tasks, not catalog rows. A catalog with no open rows is omitted from
the PDF. `-M/--plain` bypasses this catalog filtering and chip conversion.

Vault-note PDFs print callouts with the same tinted, iconed, page-breakable
style as the generic Markdown route. Embedded notes keep their left rule and
can continue across page breaks. Images, including tall images, are scaled to
fit the page. If TeX reports a page box clipped by more than 2 pt, Bob stops before
installing the PDF and suggests `-M/--plain` as an escape hatch. `bob-bank`
fences print as live-query placeholders; Bob does not run the query.

Vault-note and research-report PDFs use a clean text layer: ragged
right, no hyphenation, `Ligatures=NoCommon` for serif, sans, and mono fonts,
and no Type 3 body fonts. Bob prints vault notes through pandoc and XeLaTeX because
the PDFKit measurements found that Chromium/Skia with variable fonts damages
some extracted words.

A second print of the same note on the same day fails with `already
queued` (use `-f` to replace it) or `already captured` (`-f` rereads it as
`<dated-root>__vN`). A `-f` that replaces the waiting PDF says so with
`replaced queued <path>` (`would replace queued <path>` in a dry run). Pass
`-N` for a second reading copy under a different name that day. On a new
day, a dated print needs no force. Older plain-Markdown renders of the note
stay where they are.

[`bob snapshots keep`](snapshots.md#reading-copies) and
[`bob prose snapshot`](prose.md#snapshots) never replace a queued PDF.
While the day's first reading copy still waits in `xlib/`, the
next one takes the next free `<dated-root>__vN`, as if the first were already
filed, and stamps that name as its `id`. `bob ref scan` files the queue in
reading order, so each `__vN` copy files after the one before it and lists it
under `earlier:`. Choosing the name and installing the PDF happen under a
per-name lock on this host, so two prints of one note at once take two
names; a print that waits five minutes for another one fails with
`name_busy`.

Embedded PNG and JPEG images are copied into the private render scratch as-is
when their long edge is at most 1600 pixels; larger images are downscaled with
a high-quality filter. GIF embeds use the first frame, and WebP embeds are
converted to PNG. SVG and unreadable images become an “Image not printable”
placeholder with a warning. Dry runs report the image count, downscaled paths,
and unprintable paths.

Dry runs show the selected title, parent, destination, projection summary, and
warnings without running xelatex or listen (pandoc may run once to collect
local links); they end with `writes:
none`. Set `BOB_HIGHLIGHTS_KEEP_WORKDIR=1` to retain projected Markdown, TeX,
logs, fonts, and staged assets for debugging. `-L/--listen` passes the rendered
`projected.md` as `{target}` and the rendered PDF as `{pdf}`. In `-M` mode,
`{target}` is the original Markdown.

```bash
bob ref create harbor_cranes
bob ref create '[[harbor_cranes]]' -d
bob ref create zk/some_idea -N idea_261016
bob ref create harbor_cranes -C
bob ref create harbor_cranes -S Requirements -S Outline
bob ref create harbor_cranes -M
bob ref create harbor_cranes -L
```

### Album editions

A vault note with `type: "[[album]]"` frontmatter creates a dated album
edition: one `ref_type: notes` reference whose PDF prints every folder member
once as a card or row, in the album's own `[!records]` index order, with PDF
bookmarks and a Contents list when at least six records are selected.
A note with `type: "[[record]]"` whose parent
album resolves creates a record edition: the same card for that one record,
without Contents or groups. Album, track, and record editions hide `#hide`
note bullets by default; see [Hidden notes](records.md#hidden-notes).

Cards show the record title, meta strip, featured fields, and projected body.
Records with no featured prose and no body print as compact rows; records with
no displayable fields print as bare title rows. Field display follows schema
order: choices become chips, the grouping field is hidden on cards, dates
print as `Mon D, YYYY`, and links to members of the same album jump inside
the PDF. Record bodies project through the ordinary Obsidian pipeline with
walk lines, frontmatter, and legacy `## Source` dumps removed. Legacy album
intros also omit an empty `## Records` heading, the recognized `Schema:` line
for the album's record noun, and recognized capture or `.base` teaching
sentences for that album. Other prose remains.

Ordering equals the index: its effective grouping field, parent-before-children
choice order (declaration order for flat fields), `index_by` subgroups,
title order, and the trailing needs group. A parent chapter prints its own
records before its child chapters; Contents and bookmarks follow that
hierarchy. Empty subtrees are omitted. A
[prose album](records.md#story-order-on-generated-pages) prints each group in
story order with its cue as the first field, so `-S <section>` is that
section's cue booklet. Group headings depend on the full album
before `-S` filtering: they are omitted for no grouping field, or one occupied
group without child groups. Nested choices print as nested chapters: a group
at depth `d` is heading level `1 + d` (clamped at 4) with a `depth="d"`
attribute, and its records are level `2 + d` (clamped at 5). Form follows
class, so a record looks the same at every depth (hairlines and row/full
switching included). A described choice prints its definition as a quiet
serif-italic lede under its group heading, flat or nested; undescribed
groups render byte-identical to today. When the grouping field itself is
described, its rule prints above Contents, and each described section
prints its definition as a muted one-line abstract under its Contents
title. A Key legend follows Contents: one entry per Choices field, in
schema order. An entry requires that the field is shown as chips on at
least one printed card, or is a record edition's group field, and that it
has a field rule or a described value on a printed card. The album
edition's group field and the track edition's track field are excluded.
Rows are only the described values that appear on printed cards, in
outline pre-order, each as its card chip with crumbs. Undescribed editions
print no Key.

Group kickers name printed-sibling position plus the inclusive subtree
count. A flat edition keeps `Section i of n · k <plural>`. An outlined
nested group reads `<ancestor labels joined by " › "> › i of n · k <plural>`.
Contents indent each depth by `1.2em`, and album mode sets PDF
`bookmarksdepth=5` so every group and record is nested in the outline.
Nested-choice chips carry ancestor breadcrumbs as
`[ancestor › ancestor › ]{.bob-crumb}` before the leaf label. Empty groups
on the Contents line use the same breadcrumb. A record edition kicker is
`RECORD · <ALBUM> · <group path>` when the record has a group value.

`-S/--section` keeps the named album group and its whole subtree (match by
label or value at any depth, case-insensitive, ignoring a leading emoji).
Ancestors of a kept group print as context openers without their own
records unless they were themselves selected. Repeats union. An unknown
name exits 2 and lists available groups in outline pre-order. The filtered
masthead reads `Showing N of M <record plural>`. `-C/--closed` also restores
legacy `## Source` sections. `-U/--show-hidden` restores notes tagged `#hide`
(see [Hidden notes](records.md#hidden-notes)); it conflicts with `-M`. `-M/--plain`
prints the album note as written.
A dry run prints `source: <note> (album · sha256 <8> · N records)`,
`album: N <plural> · <occupied> of <declared> <groups> · <full> full ·
<rows> rows · <bare> bare · <needs> need a section`, and
`omitted: N hidden notes (-U restores) · N legacy Source sections (-C restores) · N hidden keys · N walk lines removed` (segments
only when non-zero). Under `-U`, the omitted line drops the hidden-notes
segment and a `hidden: N notes shown` line prints when N > 0. The PDF masthead
carries only restorable segments, summed over the printed records:
`N hidden notes (-U restores)` then `N legacy Source sections (-C restores)`.
Hidden keys and walk-line removals stay on the dry-run line. Each printed card
with hidden notes appends `N hidden notes` beside its `↗`. Track and record
editions print the same dry-run `omitted:` line.

Creation fails closed: an invalid album, an unreadable member, a damaged
Records region, or a clipped page refuses before anything is installed. After
the render, a coverage check requires every record destination in the PDF and
refuses with `album edition lost N records (<first 5>)` when any are missing.
The reading copy's `source_note_sha256` is the composite edition digest over the
album note and every record; track pages never enter it. A prose album's
bound story note decides whether story order applies, but it stays outside
the digest, so an edition can change order under the same digest when that
note stops being prose. A same-day repeat overwrites in place with
`-f overwrite` (see Recapture); a new day mints a fresh dated edition.

```bash
bob ref create sase_blog_zettel -d
bob ref create sase_blog_zettel
bob ref create sase_blog_zettel -S Memory
bob ref create eat -C
bob ref create sase_blog_zettel -U
bob ref create sase_blog_zettel -M
bob ref create sase_blog_zettel/memory
```

### Track editions

A generated album track can be printed directly from its source records:

```bash
bob ref create sase_blog_zettel/tracks/section/what -d
bob ref create sase_blog_zettel/tracks/section/what
```

A page whose `album:` link does not resolve prints as an ordinary note. The
track page must have a resolvable album, an enabled Choices field, a declared
path-safe value, and its canonical path under that album's `tracks/` directory.
The edition reads the album declaration and source records; stale generated page
bytes never supply its contents. A parent track prints its own records first,
then each non-empty subtrack as a nested section. A leaf track prints its records
flat. The TRACK masthead uses the album-qualified track alias as its identity,
the choice label as its display title, the choice description as its dek, and the
same tally text as the stored track page. Cards hide the field that defines the
track; other choice fields remain chips, including the album grouping field.
The Key excludes the track field because its meaning already appears in the
dek, and Contents appears at six or more records with the track field's rule
above subtrack sections.

Track references default to
`<album>_<field>_<key>_<YYMMDD>` (for example,
`sase_blog_zettel_section_what_261205`); `-N` overrides the name and `-T`
overrides the PDF identity title. `-S/--section` selects a subtrack and its
descendants on a parent track; a leaf track has no sections. An invalid track
edition fails with a hint to run `bob albums check` or pass `-M` to print its
stored page as written. Refusals include: the field has no tracks, the field's
outline is held, the value is not a choice of the field, the path is not the
canonical page for the value, and missing track frontmatter (`track_field` /
`track_value`). `-M/--plain` prints the stored page as written even when the
track edition is unavailable, under the ordinary `<note-stem>_<YYMMDD>` name,
with a warning. Track editions retain the album's parent chain,
`source_note` route, and composite album/member digest. A dry run prints the
track tally, section and card-density counts, an `omitted:` line with the same
segments as album editions (including hidden notes; see
[Hidden notes](records.md#hidden-notes)), and `writes: none`. The track and
record PDF mastheads carry the same restorable omitted segment as album
editions. `-U/--show-hidden` restores hidden notes on all three kinds.

## Other single targets

Markdown outside the vault, local PDFs, and URLs continue to require
`-P/--parent`: the area or project note that owns the reading task. A missing
`-P` fails before rendering, fetching, or writing with a hint naming
`bob capture-targets`. Markdown files render ragged-right, with hyphenation
off and `Ligatures=NoCommon` on the DejaVu serif, sans, and mono families, so
Highlights quotes stay free of hyphen splits and common ligatures.
This covers plain Markdown files and `-M` vault-note renders. Sections are
numbered from the file's top section level. A lone H1 prints as an unnumbered
title heading and stays out of the Contents list and the bookmarks, so its H2s
number `1`, `2`, …. A file with no H1 numbers from its shallowest heading.
Files with two or more H1s number those H1s. When any listed heading already
carries its own number (`1. Evidence`, `10) Risks`, `2.3 Details`), the whole
document prints with the author's numbers only: every heading stays listed in
the Contents list and the bookmarks with its author-written text, and pandoc
adds no numbers of its own. A bare year-led heading such as `2026 roadmap` is
not a manual number and keeps today's numbering. A PDF with no listed heading
skips the Contents list.

SVG image embeds in these Markdown renders print in this order: a vector PDF
from the same Chrome diagram renderer that handles Mermaid fences, then a
same-stem sibling PNG, JPG, or JPEG when available, in that order, then an
“Image not printable” placeholder and a warning that names the SVG and suggests
adding a same-stem PNG or using a Mermaid fence. Remote and data URI SVG images
become placeholders. The fallback does not require rsvg-convert.
`BOB_HIGHLIGHTS_DIAGRAMS=off` skips only the vector step; the sibling or
placeholder guard still runs.

See [web article capture](highlights-clip.md) for reader-mode capture, headed
retries, the `--html` escape hatch (never for Spotify links), and environment
variables. `bob ref clip`
is a hidden compatibility alias for `create` with the same targets and options.

## Several URLs

Two to twenty web-article URLs passed to one `create` invocation become one
reference and one PDF. The URLs stay in argument order. The collection has one
reading task when `create` files it, one annotation space, and one optional listen
episode. Use it for material you'll read as one unit; capture an ongoing series
part by part under the same `-P`. A collection's parts are fixed at creation.

```bash
bob ref create URL1 URL2 -P sase
bob ref create URL1 URL2 -N my_reading_packet -P sase
bob ref create URL1 URL2 -o ~/bob/xlib/blogs/my_reading_packet.pdf -P sase
bob ref create URL1 URL2 -T "Tokio Internals" -P sase
```

Options can appear before or after the URLs. One target still uses the existing
single-target route. Several targets must all be live HTTP(S) web articles:
local files, arXiv papers, Spotify links, PDFs, and `-H/--html` replay are not
supported in a collection. A collection accepts at most 20 URLs. Duplicate URLs and any
pre-existing PDF-backed or queued reference that overlaps one of the parts make
the whole command fail. Legacy notes without a Highlights PDF produce a warning
and do not block capture. Captures are staged privately; a failed part leaves
the vault unchanged and reports its `part N/M` position.

### Naming

The collection name is resolved before any network request, in this order:

1. `-N/--name`.
2. The filename stem from `-o/--output` (the option remains an exact PDF path).
3. Shared slug words, then a qualifying shared folder, as described below.
4. `snake_case` of `-T/--title`.
5. Otherwise the command exits 2 with the URLs and a hint to pass `-N` or `-T`.

With several URLs and no `-N`, bob names the reference after the words every
URL's slug starts with, or failing that the folder they all share, ignoring
dates, ids, part numbers, and filler. It needs two meaningful words, or one
when the pages differ only by a part or page number. Otherwise pass `-N` (or
`-T`). The derived name is validated and follows the usual `_2`, `_3` collision
walk. The selected source is shown in normal and dry-run output.

The rule is intentionally strict. URLs must have the same site (host compared
case-insensitively, with `www.` ignored). Each URL must have a usable slug: the
last path segment after skipping short, numeric, date, and known noise
segments. Slugs are split into lowercase words; bob takes the longest shared
word prefix and trims filler, series terms (`part`, `chapter`, `episode`,
`page`, and related forms), numbers, and hex ids from its ends. It accepts at
least two meaningful words when one is specific rather than generic. One
remaining word of at least four letters is accepted only when the URLs differ
by a part/page number. If the slug rule fails, a shared multi-word folder can
qualify by the same two-word rule; a one-word folder never names a collection.
This prevents common paths such as `core` or `configuration` from becoming
misleading names.

Examples: `tokio-internals-part-1` and `tokio-internals-part-2` derive
`tokio_internals`; `/raft-part-1` and `/raft-part-2` derive `raft`; and
`/core/configuration` plus `/core/usage` require an explicit name because
`core` is too generic. A Spotify Engineering blog set
(`engineering.atspotify.com`) whose slugs share no meaningful start also
requires `-N` or `-T`. If every URL has a part/page number and their numeric
order goes backwards, bob warns but keeps the supplied argument order.

### Collection document and metadata

The PDF opens with a collection title, byline/metadata, and linked contents.
Every article starts on a fresh page with its own masthead and part label. The
PDF has one outline bookmark per article, continuous page numbering, and
part-prefixed fragment ids and assets so repeated names do not collide. Relative
links resolve against each article's URL. The `source_url` marker value is an
ordered list; after scanning, the single reference note retains every URL, and
`bob ref find` can locate the collection from any part.

`-T` overrides the collection title. Otherwise bob uses the longest shared
article-title prefix at a word boundary, or the humanized collection name when
there is no useful shared title. An author shared by every part is kept; when
they differ, bob formats the distinct authors together. The published date is
the earliest date available, and `-A` / `-p` override the collection values.
Each part retains its own source and article metadata in the PDF.

`--dry-run` still loads each web page in the browser but skips composition and
installation. `-L/--listen` narrates the staged collection PDF as one episode.
See [the listen contract](#listen) below.

## Prerequisites

Dependencies depend on the target; basic vault capture does not require the
full reference-import toolchain.

| Target | Required tools |
| --- | --- |
| Local PDF | No external renderer; Bob stamps the PDF directly |
| PDF URL or arXiv | `curl` for downloads |
| Spotify episode | `curl` fetches metadata, cover, and optional publisher material; then `uv` runs the web-clip adapter with a supported browser (see Web article below) to print the episode PDF offline. No Spotify login is required |
| Audible book | `curl` fetches the public catalog, chapter metadata, and cover; then `uv` runs the web-clip adapter's offline `render` operation. No browser, Audible login, or DRM audio is involved |
| YouTube video | `curl` fetches oEmbed, `/shorts/<ID>`, `ytInitialData`, optional Data API v3 facts, and thumbnail poster; then `uv` runs the web-clip adapter's offline `render` operation. No `yt-dlp` or YouTube login is required |
| Web article | `curl` for initial URL classification (skipped with `--html`), `uv` for the pinned Python adapter, and a browser: Google Chrome at `/opt/google/chrome/chrome`, `/usr/bin/google-chrome`, `/usr/bin/google-chrome-stable`, or the macOS Google Chrome app, then Playwright's bundled Chromium. Set `BOB_CHROME` for any other executable, including a system Chromium package. Headed retries use Xvfb on Linux and an off-screen window on macOS |
| Markdown | `pandoc`, `xelatex`, the LaTeX packages below, and DejaVu Serif, DejaVu Sans, and DejaVu Sans Mono (`mainfont`, `sansfont`, and `monofont`) |
| Markdown with Mermaid | `uv` and a discovered browser are optional; without them Mermaid blocks print as source with a visible note |
| Any target with `--listen` | A configured `highlights.listen_command` (`sase listen render ...`) that writes the requested MP3. Installing Bob does not install a narration frontend: the SASE plugin (`sase plugin install listen`) provides `sase listen` |

Saving Markdown source and a code/link catalog for a web article, collection,
or episode dossier also uses `pandoc` (`BOB_PANDOC_COMMAND` can override it), without XeLaTeX.
Missing Pandoc skips that source store with a warning; the PDF can still file.

Run `bob ref doctor` to inspect the current host. Its `pandoc`, `xelatex`, and
`latex_packages` rows diagnose Markdown rendering. A missing renderer or
package is a warning rather than a fatal doctor error because other target
types can still work. The package check runs `kpsewhich` from beside
`xelatex` when that copy exists, otherwise `kpsewhich` on `PATH`. The status
row names the missing files (`latex_packages: warn (missing …)`). The
warnings section prints one combined `tlmgr install …` line for every missing
package; run that command with the TeX Live installation that provides your
`xelatex`. A later render failure can also hint at a single missing package.
When `xelatex` is outside `PATH` but found in a well-known TeX directory, the
doctor row says `xelatex: warn (not on PATH; found …)`; add that directory to
the `PATH` bob runs with.

Bob's headers require `fvextra`, `lineno`, `upquote`, `needspace`, `pgf`
(`tikz.sty`), `framed` (`framed.sty`), and `footnotehyper`
(`footnotehyper.sty`). The vault-note print profile additionally requires
`titlesec`, `enumitem`, `fancyhdr`, `lastpage`, `refcount`, and `xurl`.
Doctor also checks the packages used by pandoc's LaTeX template, including
table and image support. Doctor does not check whether the DejaVu fonts are
installed. If XeLaTeX cannot find DejaVu Serif, DejaVu Sans, or DejaVu Sans
Mono, install them for the host's font system before retrying. Vault-note PDFs
bundle their own fonts (`Source Serif 4`, `Inter`, `JetBrains Mono`, Noto
Emoji) and write them to the scratch `fonts/` directory, so no system-font
install is needed for that route.

Page-safe wrapping of [code blocks](#code-blocks) needs `fvextra` 1.5
(2022-11-30) or newer. An older copy still renders, but keeps the old
wrapping: a long line can run off the bottom of a page, and a long token off
its right edge. Doctor checks that the package exists, not its version.

### Mermaid diagrams

`bob ref create` renders explicit Mermaid code blocks as fitted vector figures
on both Markdown routes: ordinary Markdown imports and vault-note PDFs,
including `-M, --plain`. Local SVG image embeds on the generic Markdown route
share that same browser launch and print as vector PDFs; vault-note PDFs
keep their SVG placeholder. A block must be tagged as Mermaid: a backtick fence
labelled `mermaid`, a tilde fence labelled `mermaid`, or a backtick fence with
`{.mermaid}`; fences nested in lists and blockquotes
are supported. Bob does not guess from untagged `flowchart` or `graph` source,
so use a `text` fence when you want Mermaid code to remain visible as source.
PDF, PDF URL, arXiv, and web-article imports are unchanged.

Rendering uses the pinned, vendored Mermaid 12.2.0 bundle and DejaVu Sans
font through one offline browser launch per document. A block-level parse or
render failure keeps the source below an italic note and does not fail the
import. A failed local SVG image falls through to the sibling raster or
placeholder guard. If `uv`, the browser, or the adapter is unavailable, every
Mermaid block remains as source with a note and Bob prints one warning. For
example:

```text
diagrams: rendered 3 of 4 Mermaid diagrams
svg: rendered 1 of 1 SVG images
warning: Mermaid diagram 4 of 4 not rendered: Parse error on line 2: …
```

Figures scale down to fit the text width and at most 80% of the text
height. That leaves room on the same page for the heading, return links, and
opening caption line, so a tall diagram no longer leaves a blank page or runs
into the margin. Figures are still never rearranged or split, and short
figures print at natural size. When a figure would print below 50% of its
natural size, Bob warns that its labels may be small; that estimate uses the
same 80% height budget as the printed scale. The diagrams remain vector text;
no raster images are used.

The renderer does not backfill existing library PDFs. Recreate an individual
reference manually when you want its existing PDF replaced. Set
`BOB_HIGHLIGHTS_DIAGRAMS=off` to skip diagram rendering while debugging; the
dry-run still counts the candidate fences and says rendering is disabled.
Skipped SVG images still use the sibling or placeholder guard.

To bump Mermaid, replace
`crates/bob-obsidian-assets/scripts/web_clip/vendor/mermaid.min.js`, update its
version and SHA-256 in `web_clip_adapter.py` and the crate's `vendor/README.md`,
then run
`just check-web-clip-adapter` and the gated live Mermaid render test. Keep the
bundle self-contained and verify the vector-font and no-raster checks before
updating the pin. Other diagram languages, a listen-skip marker, persistent
caching, landscape pages, and Mermaid accessibility-title metadata are outside
this version's scope.

### macOS BasicTeX: installing a missing package in user mode

BasicTeX ships a small package set, so a render can fail with
`! LaTeX Error: File '<name>.sty' not found` even when pandoc and XeLaTeX
are present (verified 2026-10-10: `needspace.sty` missing from BasicTeX /
TeX Live 2026). Use `kpsewhich`, `xelatex`, and `tlmgr` from the same
installation; on that host all three live under `/Library/TeX/texbin`,
while the system tree (`/usr/local/texlive/2026basic`) is root-owned.

For a missing package such as `needspace`, initialize the
default user tree once and install without administrator access, as the
same user that runs the file hook:

```sh
tex_home=$(/Library/TeX/texbin/kpsewhich -var-value=TEXMFHOME)
if ! test -f "$tex_home/tlpkg/texlive.tlpdb"; then
    /Library/TeX/texbin/tlmgr init-usertree
fi
/Library/TeX/texbin/tlmgr --usermode install needspace
/Library/TeX/texbin/kpsewhich needspace.sty
```

The default user tree (`~/Library/texmf`) is already on kpsewhich's
search path. User-tree packages are maintained separately from the system
installation, so specify `--usermode` on future package operations too.
Verify with the `latex_packages` doctor row (`ok` with all packages checked)
and then a real render: a doctor exit of zero alone does not establish render
readiness, because missing render dependencies are warnings by design,
and Markdown `--dry-run` skips PDF rendering.

The `[WARNING] Deprecated: --highlight-style` line is unrelated noise
from pandoc, not the fatal error; the `! LaTeX Error` line names the
actual missing file. See the official
[TeX Live user-mode documentation](https://tug.org/texlive/doc/tlmgr.html#USER-MODE);
the [CTAN needspace entry](https://ctan.org/pkg/needspace) confirms its
TeX Live package name.

## Dry-run output

`--dry-run` plans the import without installing the final PDF or audio.
`-j, --json` requires `--dry-run`. Before parsing stdout, check the source
and whether the reading [credits an agent](#recapture) (`-g NAME`). `-R TASK` selects the same
output as a credit does.

| First import with `-d -j` | Standard output |
| --- | --- |
| Local PDF, PDF URL, arXiv paper, or Audible book | JSON with `ok`, `dry_run`, and `writes: "none"`. Book plans can include `outline` and `book_birth`. |
| Markdown file or vault note | Without credit, a human-readable preview including the book plan for `-t books`. With credit, a short JSON object without the book plan. |
| Web article, collection of articles, Spotify episode, or YouTube video | Without credit, a human-readable preview. With credit, the short JSON object. |

The short object contains `ok`, `dry_run`, and `writes: "none"`. A credit adds `agent` and
`agent_url` (null without a URL). With [`-R`](#relate-to), every JSON plan has `relate_to` with
`requested`, `link`, and `problem`: `link` is the task as `[[note#^block-id]]`, or null when
`problem` says why there is none. A labeled entry also has a separate `label` string.
The human preview prints `relate_to:` followed by the label, when present, and the link.

For a vault note eligible for
[automatic versioning](snapshots.md#keeping-from-bob-ref-create), a
`snapshot:` line can precede even the JSON object on stdout.
`bob snapshots keep NOTE -f json` previews the version and reading copy
as JSON without writing.

The book `outline` lists classified chapters, block IDs, and lengths.
`book_birth` describes the project, chapter tasks and dependencies, reference
embed and catalog, source pointer, parent catalog change, warnings, and files
to write. To see the chapter plan for a Markdown or vault-note book, use
`-d` without `-j`. The human preview prints the plan before `writes: none`.

The preview can still read files and fetch URLs.

| Target | During `--dry-run` |
| --- | --- |
| Local PDF | Reads the local file and prints the plan. No renderer runs |
| Markdown | May run pandoc to check [local links](#local-file-links). Skips XeLaTeX and the Mermaid adapter. The human preview estimates the number of Mermaid diagrams. |
| PDF URL | Downloads the PDF with `curl`, then prints the plan |
| arXiv | Downloads the API metadata and the PDF, then prints the plan |
| Spotify episode | Downloads the episode metadata and cover, then prints the plan. Nothing renders |
| YouTube video | Runs the metadata ladder and poster fetch, then prints the plan. Nothing renders |
| Web article | Launches the browser and loads the page. Image localization and the PDF write are skipped |
| Web article with `--html` | Skips the `curl` classification fetch, launches the browser in html-file mode, and loads the page. Image localization and the PDF write are skipped |

URL targets still use the network during `--dry-run`. Use
`bob capture --dry-run '<URL> @mac_inbox'` to preview URL routing from local
state only.

## Targets

| Kind | Route | Default `-t` | Title (first hit wins) | Stem (first hit wins) |
| ---- | ----- | ------------ | ---------------------- | --------------------- |
| Markdown (`.md`) | Rendered with pandoc/XeLaTeX | `chat` | `-T`, frontmatter `title`, first H1, file stem | `-N`, file stem |
| Local PDF (`.pdf` or `%PDF-` magic) | Stamped as-is | `papers` | `-T`, plausible Info `/Title`, humanized stem | `-N`, file stem if it passes `--name` validation, else `snake_case` |
| PDF URL (PDF content-type or sniffed `%PDF-`) | Downloaded with `curl`, stamped as-is | `papers` | `-T`, plausible Info `/Title`, humanized stem | `-N`, URL slug, short-title stem, `<host>_<YYYYMMDD>` |
| arXiv (`arxiv.org` abs/html/pdf) | PDF fetched from `arxiv.org/pdf/<id>`, metadata from the API | `papers` | `-T`, arXiv API title, plausible Info `/Title`, `arXiv <id>` (no version) | `-N`, short-title stem, `arxiv_<id>` (no version) |
| Spotify episode (`open.spotify.com/episode/…`, `spotify:episode:…`, short link) | Episode dossier printed from Spotify's public metadata | `podcasts` | `-T`, episode title | `-N`, title stem, `spotify_episode_<lowercased id>` |
| Audible book (`audible.com/pd/…`, any marketplace) | Book Dossier printed from Audible's public catalog and first-party chapters | `books` | `-T`, Audible title | `-N`, title stem |
| YouTube video (`youtube.com/watch?v=…`, `youtu.be/…`, `/shorts/…`, `/live/…`, `/embed/…`, `youtube-nocookie.com/embed/…`) | Short Poster or Long-Form Dossier printed from YouTube's bot-gate-resilient metadata ladder | `videos` | `-T`, clean de-hashtagged oEmbed title | `-N`, clean title stem |
| Web article (HTML 2xx or 403/429/503) | Captured with the web-article engine | `blogs` | web-article rules (`-T` overrides the title) | web-article rules (`-N`) |
| Several web articles (2–20 URLs) | Captured in order and composed into one PDF | `blogs` | Shared title prefix or humanized name (`-T` overrides) | Collection naming waterfall above |

Short-title stem: when the text before the first `:` is 1–4 words, that
prefix is the short name (`EA-Graph: …` becomes `ea_graph`); otherwise the
first 6 words stand in, run through `snake_case` (capped at 80 chars).
A trailing `.md`, `.markdown`, or `.txt` is dropped first (case-insensitive),
and the same rule applies to the title-stem fallback.
`Attention Is All You Need` and `Attention Is All You Need.md` both become
`attention_is_all_you_need`. URL-derived stems discard trailing opaque hex IDs
and UUIDs; if the final meaningful URL path segment is itself an opaque ID,
there is no URL stem and the next configured fallback is used.

Plausible Info title: trimmed and whitespace-collapsed, at least 3 chars
with a letter, not equal to the source file stem or URL stem
(case-insensitive), not a bare filename (`.pdf`, `.doc`, `.docx`, `.tex`,
`.dvi`, `.ps`, `.pages`), not an exporter default (`Microsoft Word - …`,
`Microsoft PowerPoint - …`), and not `untitled`/`title`. The same
normalization applies to `/Author`.

## Local links and return pills

Every same-document link (`[words](#some-heading)`) gets a small raised
letter tag beside its words, and its target grows a row of return pills just
underneath. Each pill reads `↩ p. N` plus the matching tag: tapping it jumps
back to the passage the reader left, about a line and a half above the
original sentence, keeping the current zoom and horizontal position. The
heading text, TOC, and PDF bookmarks never change, and before tapping
anything the row also shows which pages cite that section.

Eligibility:

| Link location or target | Result |
| ----------------------- | ------ |
| Paragraphs, plain blocks, line blocks, definition lists, block quotes, Div content, list items (not nav lists), table body cells, record cells and captions of tables printed as records (ordinary body text), figure content, footnotes | Tagged + paired (when the target is return-capable) |
| Headings, figure captions, table captions, table head rows (including intermediate body heads), table foot rows, hand-written TOC lists | Untagged: rewritten to the canonical id, still a working forward link |
| Target is a CodeBlock, Table, Figure, Image, Code, Link, Span in a skip context, or a duplicated id | Untagged: working forward link |
| Listen cards (already raw LaTeX) and metadata (title, abstract) | Untouched |
| Unresolvable target (`#`, missing, or ambiguous alias) | Dead: plain text (a Span of the link content) plus a report record; applies in every context |
| `http`/`https`/`mailto`/`tel`/`obsidian` URIs | Untouched (byte-exact) |
| Vault files outside dot directories | Rewritten to `obsidian://open` (see Local file links) |
| Other schemes, missing files, directories, and paths outside the source repository | Dead: plain text plus a `warning:` |

Return-capable targets are Headings, Divs, and Spans outside headings,
captions, and table head/foot rows. A table printed as records keeps its
identifier on the records Div, which is a return-capable Div target. Each
tagged link gets its own sequential letter in reading order (`a…z` without
`l`, `o`, `q`, then `aa, ab, …`), and each target carries exactly one pill
row in source reading order.

Targets resolve in this order: the exact pandoc id, then the percent-decoded
id, then a GitHub-style alias computed by pandoc's own `gfm` reader (only
unique aliases count). Real ids always beat aliases; nothing is fuzzed by
case or heading text. Headings that are linked often are safest with an
explicit `{#id}`, which also fixes ambiguous-alias warnings.

On success bob prints a `links:` line after `pages:` (`links: 27 paired
(11 targets)`, plus `· N via GitHub-style slugs`, `· N untagged`, `· N dead`
when nonzero; `links: none` when there are no `#` links; `links: off
(bob-return-links: false)` for the opt-out below). Each dead link and each
duplicated anchor also prints one `warning:` line on stderr: a missing target
renders as plain text, an ambiguous GitHub-style slug names the fix
(`give the heading an explicit {#id}`), and a duplicated anchor keeps working
forward links but gets no return pills. When the document had local file
targets, a `files:` line follows the return-pill `links:` line (see Local
file links).

Frontmatter `bob-return-links: false` turns the whole feature off for that
document. Internal links, URLs, file links, citations, tags, and pills share
one link ink (`#2F5E96`); the TOC stays black. Existing PDFs gain the feature
only when re-rendered. When a render pairs links, bob stamps
`return_links: true` so `bob ref sync` can keep exports clean. Dry runs
preview the planned marker without `return_links`; the flag is added only
after an actual render pairs a link. Album, track, and record editions
that hide notes also stamp `hidden_notes: N` after `return_links` when
N > 0; `-U/--show-hidden` and an overwrite after the tags are gone omit
it, so a later scan cannot leave a stale count on the reference note.

## Local file links

Generic Markdown and `-M/--plain` prints resolve every clickable link
before the code catalog records it. Same-document `#` anchors stay with
return pills. Known URI schemes (`http`, `https`, `mailto`, `tel`,
`obsidian`) stay byte-exact. A path that canonicalizes to a file inside
the vault and outside every dot directory becomes an `obsidian://open`
URI (vault name from the configured vault, fragment encoded inside
`file=`), so a click opens the original file. An unambiguous match to an
existing bob reference becomes an `obsidian://bob-ref` URI. Everything
else prints as plain text.

Eligibility:

| Target | Result |
| ------ | ------ |
| `#heading` or `#^block` | Keep; return pills pair it |
| `http`/`https`/`mailto`/`tel`/`obsidian` | Keep byte-exact |
| Other URI scheme (`ftp:`, bare `create.rs:12`) | Plain text. Warn for an explicit link; a pandoc autolink is silent |
| Vault file outside a dot directory | `obsidian://open` |
| Unambiguous bob reference (source digest, origin/repo path, or unique id plus matching H1; `lib/*.pdf` whose `source_pdf` matches) | `obsidian://bob-ref?src=<hash12>&id=<id>`. `src` is omitted when the reference has no source store. Fragments are dropped |
| Existing carriable file outside the vault but inside the source repository | Copy it into `_generated/ref-files/` and rewrite to `obsidian://open` |
| Directory, missing file, encoded `%2F`/`%5C`, symlink escape, or path outside the source git repository | Plain text plus a `warning:` |
| Vault image or SVG authored as `[label](file.png)` | Open the original file (`obsidian://open`) |

Carried files live at
`_generated/ref-files/<ref_type>/<stem>--<source-hash12>/<source-repository-relative-path>`.
Bob carries `.md`, PNG, JPEG, GIF, WebP, SVG, PDF, MP3, M4A, OGG, OPUS, MP4,
MOV, WebM, and MKV files. A carried Markdown file also carries its directly
embedded local images, one level deep; it does not walk links inside those
images or links inside the carried Markdown. Carried bytes are write-once:
identical copies are reused, and a changed destination stays untouched while
that link prints as text with a warning. Each render carries at most 200
files. The attachment safeguards warn at 50 MiB and demote a file at 95 MiB
or more; destinations Git would ignore are also demoted. Carried files are
installed before the PDF. The saved source is published after the PDF.
Both join the same intake commit.
The PDF and code catalog record each carried path, byte count, and SHA-256.
Dry runs show the same carry plan and write no vault files.

A path is resolved against the source file's directory after splitting
off `?query` and `#fragment`. Percent-encoded separators (`%2F`, `%5C`),
control characters, and symlink targets that leave the source git
toplevel (or the source directory when there is no git toplevel) never
match. There is no fuzzy match. A sibling report that is already a
reference matches only when the file's SHA-256 equals a source store
digest, the path equals a stored `source.origin` or `source.repo`
(remote plus repo-relative path), or exactly one reference id equals the
file stem and the file's first H1 equals that reference's title.

A click on `obsidian://bob-ref` opens the reference PDF in Highlights
([Open a reference URI](reference/plugins/bob-ref-uri.md)).

Frontmatter `bob-local-links: false` skips rewriting: every non-`#` and
non-keep-scheme link prints as plain text, and the summary reads
`files: off (bob-local-links: false)`.

On success, after the return-pill `links:` line, bob prints `files:`
only when the document had local targets, listing the nonzero counts
(`files: 4 in vault · 2 references · 3 carried (412.6 KiB) · 1 unlinked`).
Each distinct unlinked target also prints one
`warning:` on stderr with a short reason (`missing`, `directory`,
`hidden path`, `outside the source repository`, `unsupported file type`,
`unknown scheme <s>`, `too large`, `would not sync`, `cap reached`, or
`carried copy differs (<path>)`) and `(N links)` when the same target appears more
than once. `--dry-run` prints the same `files:` plan without rendering.

Every fresh bob-rendered PDF also passes a post-render link gate before
the code catalog records pages: web collections, URL ingest, and
audiobook or podcast dossiers use the same gate. The gate reads the
PDF's link annotations with lopdf, keeps `http`/`https`/`mailto`/`tel`,
existing-vault `obsidian://open` (path with or without `.md`, a unique
basename, or an in-vault symlink; another vault's `vault=` stays),
resolvable `obsidian://bob-ref` (`src` names a store and a reference, or
`id` resolves), named-destination `#` links, and the listen Play URI
whose companion audio is copied at stamp. It strips anything that cannot
open (scheme-less relative paths, missing destinations, `GoToR`,
`Launch`, unknown schemes). Stripping keeps the text and its ink; the
matching catalog entry is dropped so copy equals click, and each removed
link prints `warning: removed a link that could not open: <uri> (p. N)`.
Direct third-party PDF captures (`kind=pdf`) stay byte-exact. In tests
any gate finding fails instead of stripping.

The write-once `code.json` records an additive `files[]` array on the
markdown route (absent means unrecorded; empty means checked and none)
and optional `source.repo` `{remote, path, commit}` from the source git
toplevel. Snapshot prints leave both unrecorded: they already resolve
vault links in the projected Markdown.

## Tables

On macOS 26, PDFKit recognizes tables visually and takes over drags inside
them: a drag returns a private whole-cell selection with no geometry, or
nothing at all, and Highlights then saves invisible annotations with zero
`/QuadPoints`. No restyled grid escapes this detection, so tables whose
cells hold prose print as single-column row records instead: each former row
becomes a record; a bold lead-in runs into its first field when column 1
holds short keys; each other former column becomes one labeled field; short
fields (three words or fewer) share a line; records are separated by a small
gap, and fields within a record have none, in ordinary body-size text that
selects and annotates normally.

A table prints as records when it is **prose**: some body-row cell in column
2 or later holds at least `highlights.table_prose_words` whitespace-separated
words (default 12). Header and caption words do not count. All other tables
keep a grid, with content-aware column widths and row air only; grids have no
hairline rules between body rows.

Web articles and collections use the same config defaults and classification,
with a print-DOM rewrite and config-only overrides; see
[Web article tables](highlights-clip.md#tables).

Three levels reverse the choice, highest wins:

1. **Per table:** wrap the table in a fenced Div with class `bob-records`
   or `bob-grid`. The nearest enclosing Div wins.
   `::: {.bob-grid}` around a prose table keeps its grid.
2. **Per document:** frontmatter `bob-tables: auto | records | grid`
   (trimmed, case-insensitive; anything else warns and is ignored).
3. **Global:** `highlights.table_layout` (`auto | records | grid`, default
   `auto`) in the managed Bob config.

A Div with both classes is ignored, with a warning.

**Complex** tables always stay grids, even when records were requested: any
cell with a row or column span, more than one head row, an intermediate body
head, a foot row, more than one table body, row header columns, a nested
table, or a header cell containing a link, note, image, or identifier. A
table with no body rows always stays a grid.

On success bob prints a `tables:` line beside `links:` when the document has
at least one table (`tables: 3 records · 2 grids`, singular `1 record` /
`1 grid`). Each table that stayed a grid although records were requested
prints one `warning:` line with its reason, as does each report warning.

Cells and captions of a table printed as records are ordinary body text: a
`#` link inside one gets its raised tag and return pill like any other link,
and its URI links and code blocks land in the code catalog with pages. The
table's identifier moves to the records Div, so `#id` links and return pills
still resolve. Records preserve wording, order, empty cells (shown as `—`),
links, inline code, emphasis, captions, table numbering, and ids; only the
print changes, never the saved `source.md`.

Grids stay unreliable for cell selection on macOS 26. The stopgaps are
Highlights' rectangle selection, or a per-table `::: {.bob-records}`
override. Tables printed as records also lose Highlights'
image-selection table-to-CSV export. Changing the default never touches
existing PDFs or notes: only an explicit create or `-f overwrite` uses the
new layout, and nothing bulk re-renders.

## Code blocks

Markdown-born PDFs (plain `.md`, `-M`/`--plain` vault-note renders, and
vault-note PDFs) keep every code block inside the page's text area.

- **Long lines wrap.** A line breaks at a space when it can. A token longer
  than a row, such as a hash, a URL, or minified JSON, breaks inside the
  token. Each continued row starts with a `↪` marker and a hanging indent.
- **Blocks continue across pages.** A page can end between any two rows, even
  inside one wrapped line, and syntax colors carry over. The first two and the
  last two rows of a wrapped line stay together, so no page starts or ends
  with a single leftover piece of one.
- **Unlabelled blocks print like `text` blocks.** A fence with no language and
  an indented block wrap the same way and get the same grey tint as any other
  block.
- **Containers work too.** A block inside a list item, callout, quote, table
  cell, or footnote wraps to the width it has there.

Only the print changes. The saved `source.md` and the
[code catalog](#code-and-link-catalog) keep the original text, so
`bob ref code` returns each block without wrap markers or added line breaks,
and an unlabelled block still reports no language.

One limit remains: a single line whose highlighted TeX passes 200,000 bytes
(about 25,000 characters of minified code) exceeds a fixed XeTeX buffer and
fails the render.

## Callouts

Markdown-born PDFs (plain `.md`, `-M`/`--plain` vault-note renders, and
vault-note PDFs) print Obsidian and GitHub callouts as tinted, iconed
boxes that break across pages.

A blockquote is a callout when the first thing on its first line is
`[!kind]`:

```markdown
> [!note] Custom _title_ with `code`
>
> Body lines are ordinary Markdown: paragraphs, lists, code, tables,
> images, headings, and nested `> > [!kind]` callouts.
```

`kind` is `[A-Za-z0-9_-]+`, case-insensitive (`[!NOTE]` and `[!note]` match).
The title is the rest of the first line and keeps inline Markdown (code,
emphasis, links). The body starts on the next line, exactly as in Obsidian
and GitHub. A title-only callout (no body) prints as a one-row banner.
Folding never hides content: `+` / `-` fold markers are accepted and ignored,
and both print open. `|metadata` after the kind is accepted and ignored
(`[!quote|Page 11]` keeps `Head piece`). Not a callout: the marker is not
the first inline of the quote's first line, it is inside inline code or
emphasis, or it is a link (`[!x](url)`). Plain blockquotes print unchanged
as LaTeX `quote`.

Default titles use the kind as written, first letter upper-case and the rest
lower-case, with `-` and `_` shown as spaces (`[!NOTE]` → `Note`,
`[!mail-sent]` → `Mail sent`). Two acronyms override this: `tldr` →
`TL;DR`, `faq` → `FAQ`.

| Kinds (aliases) | Tone | Icon |
| --- | --- | --- |
| `note` | Blue | pencil |
| `info` | Blue | circled i |
| `todo` | Blue | circled check |
| `abstract`, `summary`, `tldr` | Teal | clipboard lines |
| `tip`, `hint` | Teal | light bulb |
| `important` | Purple | speech bubble with `!` |
| `success`, `check`, `done` | Green | check mark |
| `question`, `help`, `faq` | Amber | circled `?` |
| `warning`, `attention` | Amber | triangle with `!` |
| `caution` | Red | octagon with `!` |
| `danger`, `error` | Red | octagon with `!` |
| `failure`, `fail`, `missing` | Red | circled x |
| `bug` | Red | bug |
| `example` | Purple | bulleted list |
| `quote`, `cite` | Gray | quotation marks |
| anything else (`agent`, `mail`, …) | Gray | small dot |

`important` prints Purple and `caution` prints Red, as on GitHub. Every
title ink is at least 5.6:1 against its fill (WCAG AA for small bold text).

A box is full text width, with a 2.5pt left rule in the tone's rule color, a
full-height tint in the tone's fill, and square corners. Padding is 7pt top
and bottom, 10pt left of the text (after the rule) and 10pt right. The title
row is a 1em icon in the title ink, a 0.5em gap, then the title in the sans
face, bold, `\small`, in the title ink; the first body line sits about 3pt
below it. The body is the document's own serif face, size, ink, and paragraph
spacing. A box starts only when at least four lines fit on the page, and the
title row never ends a page on its own. The body splits across pages, and
every fragment repeats the rule and tint. Nested callouts sit inside the
parent's padding, separated like a paragraph, with no doubled outer spacing.

Inside a box, [code blocks](#code-blocks) wrap to the box width, continue
across pages with it, and keep their code-catalog anchors; lists, images
(bounded by the box width), tables (a long table splits; its header row does
not repeat), and Mermaid figures all work. Footnotes print at the foot of the page. A heading prints
as a bold sans subhead inside the box at body size: it keeps its id as a
link target and same-document links into the callout keep resolving, but it
is never numbered and never listed in the Contents or bookmarks. Icons are
TikZ paths only, so `pdftotext` shows the title line, then the body, with no
`[!kind]` marker and no icon glyphs.

Known limitations: an escaped `\[!note]` still opens a callout, because the
AST cannot tell it from `[!note]` — wrap the marker in inline code or
emphasis to print it literally. A nested callout taller than a page cannot
split; only the outermost box splits.

## PDF route

Before any write the PDF must load with `lopdf`, have at least one page,
not be encrypted, and be smaller than 95 MiB (files of 50 MiB or more print
a warning). Encrypted PDFs fail with `save an unencrypted copy and pass
that file`.

When page 1 already carries a standalone `/Text` note, a parseable
Highlights marker means already captured (see below); any other note is
kept and bob's marker is prepended ahead of it, so it stays the first
standalone note.

Stamping loads the PDF, embeds the marker, sets Info Title/Author, saves
to a private scratch `stamped.pdf`, verifies the marker round-trips and
the page count is unchanged, and only then atomically installs the target.
A local source file is never modified.

Every route stamps `captured` as the local capture time
(`YYYY-MM-DDTHH:mm±ZZZZ`, minute precision). URL routes also stamp
`source_url` (cleaned URL, `https://arxiv.org/abs/<id>` with version, or
`https://open.spotify.com/episode/<id>`), `author` (the show for a Spotify
episode), `published` (arXiv first-version date, or an episode's local
release date), and always `id` (the stem). Local PDFs stamp `captured` and `id` (`-i` embeds the name; with
`-N`, `-i` embeds the name).

A local PDF inside `lib/` or `xlib/` with a marker is already captured:
`already captured; bob ref sync <PDF> re-syncs it` plus the
`--listen` attach hint. Without a marker it must be moved out first. A PDF
outside the vault, or a downloaded PDF (PDF URL or arXiv), that already
carries a Highlights marker is refused before any write:
`PDF already carries a Highlights marker: <path>` with a
`bob ref sync` / `create <library PDF> --listen` hint.

## Code and link catalog

Markdown, `-M` vault-note renders, and projected vault notes record each code block
from the Markdown AST before Mermaid diagrams are swapped for images. The
catalog keeps the original code text, language and other attributes, section,
and the PDF pages marked by invisible destinations; it does not change the
PDF's visible or selectable text. Mermaid source remains in the catalog when
its rendered block becomes an image.

Web articles record the same `code.json` shape from converted source:
`pandoc -f html -t gfm --wrap=none --preserve-tabs` turns the adapter's
printed article HTML into the saved `source.md`, and the record filters
run over that GFM with the `gfm` reader. A small Lua filter first unwraps
each `<figure>` into its content and caption, because GFM has no figure
syntax and would otherwise keep a figure's code block or image as raw
HTML that the catalog cannot see. Code pages come from Chrome's
print-time named destinations (one `bob-code-N` anchor pair per printed
code block, `page_source: anchor`) instead of TeX destinations; blocks
with no anchor stay pageless but copyable. Link pages come from the
printed PDF's URI annotations (`page_source: annotation`).

The same render records every URI link in document order: written links,
reference-style and titled links, `<…>` autolinks, `mailto:` autolinks, bare
URLs, and linked images (text is the alt text). Internal `#` links, relative
paths, standalone images, URLs inside code, and raw HTML `<a href>` are not
recorded. Each record keeps the exact target pandoc hands to hyperref, the
link text, title, an autolink flag, the lead-in context (last 160 characters
of the enclosing block, cut on a word boundary with a leading `…`), and the
section. An invisible `\BobLinkAnchor{bob-link-N}` sits just before each
anchorable link so copy equals click; links in headings, figure and table
captions, and table header rows are recorded with a null page and no anchor,
since an anchor there would leak into the TOC, bookmarks, or repeated heads.
Footnote links count at their reference position.

Pandoc reads these sources with `--preserve-tabs` plus
`markdown+autolink_bare_uris` for the plain `.md` and `-M` routes and
`commonmark_x-tex_math_dollars-emoji+autolink_bare_uris+alerts` for projected notes, so
bare URLs render as clickable `BobLinkInk` links, breakable at slashes,
instead of unbreakable plain text. A render filter expands tabs
to four-column stops in code blocks and inline code, preserving the current
layout while the catalog retains the original tab characters. A tab at the
start of a blockquote code line therefore expands to four columns, where the
older parser could treat it as two.

## Saved Markdown

Markdown-born, single-URL web-article (including articles that the capture
worker and `bob gkeep pull` ingest), and multi-URL web-collection
captures save source bytes under
`.bob/ref-sources/<ref_type>/<stem>--<hash12>/source.md` plus its
render-time catalog `code.json` (version 1). `hash12` is the first 12 hex
digits of SHA-256(`source.md`); `<stem>` is the final target stem and
`<ref_type>` the library type directory. `source.md` is write-once: a
digest mismatch refuses with a warning and never overwrites. `code.json`
is derived data that a later render of the same bytes may replace
atomically. Writes hold `bob_sync.lock`, and readers treat a missing
`code.json` as `no_catalog`. External `-o` outputs do not create a library
source store. Web source conversion, catalog, or store failures warn and
leave the PDF capture usable without a saved source.

| Route | `code.json` route | `source.md` bytes | `source_note` |
| --- | --- | --- | --- |
| Plain `.md` | `markdown` | Input file bytes | — |
| `-M` vault note | `plain_note` | Original note bytes | Note route + digest |
| Projected vault note | `note_snapshot` | Projected Markdown bytes | Note route + digest |
| Web article | `web_article` | pandoc GFM of the printed article HTML | — |
| Web collection | `web_collection` | pandoc GFM of the composed collection HTML | — |

`code.json` keeps `"version": 1` with `blocks` and an additive `links` array
(`n`, `url`, `text`, `title`, `autolink`, `context`, `section`, `page`,
`page_source`). A missing `links` array means the catalog predates link
recording; an empty array means no links. Older bobs ignore the new field.
A vault-note print (projected or `-M`) records its `source` as
`source_note` (the printed note's route), `source_note_sha256` (the version
digest it printed), and, when it used non-default print options,
`source_note_options`: a sorted list of `closed` (`-C`), `plain` (`-M`), and
`show_hidden` (`-U`), plus one `section:<name>` entry per `-S` selection (names
as passed, sorted and deduped). An absent `source_note_options` means the defaults.
[Note snapshots](snapshots.md#reading-copies) key reading copies on
(version, target, options).

For plain Markdown and `-M`, hidden content such as HTML comments and
frontmatter is preserved verbatim. For projected vault-note PDFs, `note_snapshot`
identifies the Markdown prepared for that PDF. The [kept version](snapshots.md#the-stores)
separately preserves the original Markdown. Web sources contain the converted
article HTML. Sources sync
through vault git (`source.md` via `!*.md`, `code.json` via
`!/.bob/ref-sources/**/*.json`). `rename` never moves a store; a reread
makes a new store and an in-place overwrite makes a new store when the
bytes changed, keeping the old one as history. The note frontmatter
`source_markdown` points at `source.md` (for example
`.bob/ref-sources/chat/ace--5d3be944e47e/source.md`). `create` prints
`source_markdown:`, `code:`, and `links:` lines (`links: 14 (github.com,
...)` or `links: none`), and `bob ref show` carries the
pointer in JSON and in its `markdown` row.

When create successfully saves a source, it carries the verified pointer
through inline ingest and checks the planned and persisted note frontmatter
before reporting a completed ingest. A missing or different pointer refuses
or leaves ingest incomplete; create never reports that ingest as successful.
With `-k`, disabled ingest, or a lock/offline queue, the source store can be
saved before the note is born. A later `bob ref scan` derives the pointer from
the birth PDF digest and keeps it on the new note. The pre-sync can commit the
store before the note, so the store and note are not guaranteed to share one
Git commit.

## arXiv

URL recognition mirrors `sase-listen` (`abs`, `html`, `pdf`, new- and
old-style ids, version kept, query/fragment ignored, `.pdf` only on
`/pdf/`). The fetch always goes to `https://arxiv.org/pdf/<id>` and never
falls back to the abstract page. `arxiv:ID` and bare ids are out of scope.

Metadata comes from `https://export.arxiv.org/api/query?id_list=<id>` (20 s
cap): the first `<entry>` title (whitespace collapsed), every
`<author><name>`, and the `<published>` date part. An `api/errors` entry, a
network failure, or a parse failure prints a `warning:` and falls back to
PDF Info metadata. Authors display as `A`, `A and B`, `A, B, and C`, or
`A et al.`.

## Spotify

A Spotify link is recognized without any fetch: `open.spotify.com` or
`play.spotify.com` with an optional `/intl-<lang>[-<REGION>]` and an
optional `/embed` or `/embed-podcast` before `/<kind>/<id>`, or a
`spotify:<kind>:<id>` URI. Ids are exactly 22 letters and digits, and
their case is kept. A short link on `spotify.link`, `spotify.app.link`, or
`spoti.fi` is resolved first by following its redirects (every hop is
validated like any fetch); one that does not end on an `open.spotify.com`
entity fails with `could not resolve Spotify short link <url> to an
open.spotify.com link` and `hint: open it in Spotify and share the
open.spotify.com link instead`. Other `*.spotify.com` hosts and lookalikes
are ordinary URLs.

Only one episode is a reference. Everything else refuses with exit 2
before any capture work:

| Input | `error:` | `hint:` |
| --- | --- | --- |
| show | `Spotify show links are not references: <url>` | `capture one episode (⋯ → Share → Copy link); follow the show as a record in your podcasts album (docs/records.md)` |
| track, album, playlist, artist | `Spotify music links are not references: <url>` | `bob files Spotify podcast episodes only` |
| audiobook, chapter | `Spotify audiobooks are not references: <url>` | `bob files Spotify podcast episodes only` |
| user page, unknown kind, or any other path | `not a Spotify episode link: <url>` | `share the episode link (open.spotify.com/episode/…)` |
| `-L` with any Spotify link | `--listen does not apply to Spotify episodes: the episode is already audio` | `drop -L; pass --audio FILE to bind audio you already have` |
| `-H` with any Spotify link | `--html does not apply to Spotify links: bob reads episodes from Spotify's public episode metadata` | `drop -H` |
| a Spotify link among several URLs | `Spotify episodes are captured one at a time: <url>` | `run bob ref create once per episode` |

A `spotify:episode:<id>` TARGET is captured as its canonical
`https://open.spotify.com/episode/<id>` URL. `?t=<seconds>` on a shared link
records the shared moment and is never part of identity. `bob ref create`
prints an episode as an episode dossier (see
[Spotify episodes](#spotify-episodes)); its recorded `source_url` is the
canonical URL. Capture jobs and Keep pulls (`ingest_url`) resolve a short
link before dedupe and fail anything but an episode as a permanent
`unsupported_content` error with the same message and hint.

## Spotify episodes

An episode link never reaches the web-article engine. Create reads the
episode from Spotify's public, browserless surfaces and prints a Bob-built
episode dossier through the web-clip adapter's offline `render` op (see
[web article capture](highlights-clip.md)): the cover, show, title, absolute
release date, and duration on page 1, then the full show notes with
clickable chapters where the publisher listed them and sponsor runs moved
to a quiet card at the end. When a public publisher feed matches the
episode, the transcript starts on a new page. Episode audio is never
downloaded; `-a FILE` binds audio you already have exactly as on the arXiv
route.

Metadata comes from, in order: the episode page
(`https://open.spotify.com/episode/<id>`: its embedded episode state, then
its JSON-LD, then its meta tags), the embed player when the title or show
notes are still missing, and oEmbed when the title is still missing. A later
source fills only fields that are still empty, and every source must name
the same episode id. The capture fails closed and writes nothing when no
source yields a title (`Spotify returned no episode metadata for <id>`,
`hint: retry later; if it persists, Spotify changed its page and bob needs
an update`), when the page answers 404
(`Spotify has no public episode <id> (HTTP 404)`), or when it answers 429 or
5xx. A degraded capture still files and prints exactly one `warning:` line
per loss: one when the metadata fell back to the embed player or oEmbed
(naming what is still missing, such as the show notes), and one when the
cover is missing.

| Field | Rule |
| --- | --- |
| `source_url`, dedupe key | `https://open.spotify.com/episode/<id>` |
| Ref type | `podcasts`; `-t` wins |
| Title | `-T`, else the episode title |
| Author | `-A`, else the show name |
| Published | `-p`, else the release date in Bob's day zone (a date-only release keeps its date) |
| Stem | `-N`, else the title stem (80-char cap), else `spotify_episode_<lowercased id>`; never the raw id |
| `id` | The final stem |
| PDF Info author | The show |

A shared link's `?t=<seconds>` adds a Shared at pill when it falls inside the
episode. Bare `-f` reads an episode again as `<stem>__vN`, and `-f overwrite`
replaces the selected reading in place, keeping its note, stem, id, task, and
type, exactly as for arXiv. After install the dossier's source view is saved
as the write-once source store with the canonical URL as its origin, so
`bob ref links` lists the publisher's own links (chapter times are plain
text, not Spotify deep links).

A dry run fetches the metadata and cover, looks the publisher feed up, and
renders and writes nothing:

```text
ok would create Highlights-ready podcast PDF
source: https://open.spotify.com/episode/4UgVFWty2I8hGAgSvT7pjC (Spotify episode)
pdf: ~/bob/xlib/podcasts/software_factories_and_code_reviews_with_harjot_gill.pdf
audio: none
…
title: Software factories and code reviews with Harjot Gill (spotify page)
author: The Pragmatic Engineer (spotify page) · published: 2026-11-18 (spotify page)
duration: 1 h 26 min · chapters: 16 · cover: yes
feed: api.substack.com (matched on title, date, duration)
transcript: publisher VTT (would attach)
…
writes: none
```

A real create prints `created Highlights-ready podcast PDF` with the
arXiv-style block plus `duration:`, a capture line such as
`capture: episode dossier · 16 chapters · publisher show notes · publisher transcript 18,736 words`,
and `pages: N · size: …`, followed by the source store and intake lines. The
report never claims audio or a transcript it did not keep (`audio: none`).

### Publisher feed

After Spotify's metadata, create and ingest look up the show's public RSS
feed when `highlights.podcasts.enrich` is `auto` (the default). iTunes
Search finds candidate feeds; a proven 2-of-3 match on title, date, and
duration attaches the item's notes, Podcasting 2.0 chapters, and a
transcript. The lookup shares a 45 s deadline and a 10 MiB transcript cap,
and it fails open: a miss, a dropped transcript, or a spent deadline files
the dossier with Spotify's notes and exactly one `warning:` line.

Chapter and transcript times deep-link to Spotify `?t=` only when the feed
duration is within 10 s of Spotify's. Otherwise they print as plain times
and the transcript page notes that timestamps follow the publisher's file.

A dry run looks the feed up and does not download the transcript. Setting
`highlights.podcasts.enrich: off` skips iTunes and the feed entirely. The
capture line then reads `episode dossier (publisher feed lookup off)` and
no enrichment warning prints.

## Audible

An Audible link is recognized without any fetch: the eleven marketplace
hosts (`audible.com`, `audible.co.uk`, `audible.ca`, `audible.com.au`,
`audible.de`, `audible.fr`, `audible.co.jp`, `audible.it`, `audible.es`,
`audible.in`, `audible.com.br`), matched exactly after an optional `www.`
or `m.` prefix. `help.audible.com` and other subdomains stay ordinary
articles. A book is `/pd/<slug>/<ASIN>`, `/pd/<ASIN>`, `/ac/…/<ASIN>`, or
`/webplayer?asin=<ASIN>`. An ASIN is 10 ASCII alphanumerics with at least
one digit (both the `B0…` and ISBN-10 shapes) and normalizes to uppercase.

Only one book is a reference. Everything else refuses with exit 2
before any capture work:

| Input | `error:` | `hint:` |
| --- | --- | --- |
| author page | `Audible author pages are not references: <url>` | `share one book's link from the Audible app (⋯ → Share)` |
| series page | `Audible series are not references: <url>` | `capture each book by its own link` |
| search, library, wishlist, podcast, other | `not an Audible book link: <url>` | `share the book's link (audible.com/pd/…), or find it with bob audible search <title>` |
| Amazon product page | `Amazon product pages are not references: <url>` | `for an audiobook, share its link from the Audible app (audible.com/pd/…); for a print book, file your own Markdown with -t books, or find it with bob audible search <title>` |
| `-L` with any Audible link | `--listen does not apply to Audible books: the book is already audio` | `drop -L; listen in the Audible app` |
| `-H` with any Audible link | `--html does not apply to Audible links: bob reads books from Audible's public catalog` | `drop -H` |
| an Audible link among several URLs | `Audible books are captured one at a time: <url>` | `run bob ref create once per book` |

Every spelling of one book (slug or no slug, `www.`/`m.`/bare host,
lowercase ASIN, tracking parameters and fragments dropped) records and
dedupes as `https://www.<host>/pd/<ASIN>`, with `WebUrl.host` as the
marketplace host without `www.`. Marketplace identity is part of the
book: the US and UK editions are different references. `bob ref find`
resolves `audible:<code>:<ASIN>` and bare `audible:<ASIN>` (expanded
across every marketplace) the way `arxiv:` does. `bob audible search
<WORDS>` ranks matching books from Audible's public catalog (`-m`
selects a marketplace, default `us`) and prints a ready-to-run `bob
ref create` line, or `filed: <stem>` when that canonical key is already
in the library. `--json` prints the same rows as objects (`asin`,
`marketplace`, `title`, `subtitle`, `authors`, `narrators`,
`duration_minutes`, `released`, `canonical_url`, `filed_stem`).
No matches exit 1 with `hint: try fewer words or another --marketplace`.

### Metadata ladder

Book facts come from the public catalog API
(`https://api.<host>/1.0/catalog/products/<ASIN>`), which names the
title, subtitle, authors, narrators, publisher, runtime, release date,
cover (preferring 1024 px, then 500 px), series, leaf genres (at most
3), and rating. When the API fails or answers a stub (an HTTP 200
without a title, or with empty `asset_details` and no product fields),
the ladder reads the product page's Schema.org `Audiobook` JSON-LD
instead and prints one `warning:` line naming what the catalog API did.
When neither tier yields a real single-book title, the capture fails
closed: it writes nothing and never falls through to the article
engine. A timeout, a transport error, or an HTTP 408/429/5xx on the
catalog or product page keeps a retryable `timeout`, `network`, or
`http_status` kind. Series parents (`Audible series are not references`)
and podcast parents or episodes (`Audible podcasts are not references`)
refuse with teaching hints and write nothing, and a page without a
title (or a non-retryable 403/404) is a permanent `unsupported_content`
no-metadata result.

First-party chapters come from the content metadata endpoint, fail
open behind `highlights.audible.chapters`, and print the same way the
publisher feed does: any failure files the dossier without chapters
plus exactly one `warning:` line. With
`highlights.audible.chapters: off`, bob makes no chapter request. A
missing cover is one warning; a dossier without art is still a
dossier. The publisher overview drops a leading all-uppercase
paragraph and any review-quote or upsell block.

`bob ref create` prints a Book Dossier offline: cover, title and edition
facts, the publisher overview, a chapter table when Audible returns
one, and a Listen on Audible pill that opens the product page. It files a
`books/<title_stem>` PDF with one reading task and stamps
`narrator` and integer `duration_minutes` on the reference. `-t` can select
another type and `-N` overrides the title stem. A dry run fetches the same
public facts and reports their source without writing; `-f` rereads under
`<stem>__vN`, and `-f overwrite` replaces a matching filed reading in place.
The overwrite route also upgrades a Markdown-born book reference whose
`source_url` is the canonical Audible URL. Capture jobs and Keep
pulls (`ingest_url`) file an admitted book through the same dossier
builder with the same stamped fields. Transient catalog or product-page
failures keep retryable `http_status`, `network`, or `timeout` kinds;
series, podcast, and no-metadata results are permanent
`unsupported_content` errors with the same message and hint;
`%l` on an Audible book is ignored on queued and unchanged items alike
(see Ingest boundary). After the PDF installs, the
write-once source store keeps its Markdown, code catalog, and first trimmed
Audible catalog/chapter snapshot with `fetched_at`.

Audible is only the source for this book edition. Bob does not download,
decrypt, or bind DRM-locked AAX/AAXC files; store Audible or Amazon
credentials, account endpoints, or device registration; sync Audible clips,
bookmarks, or progress; transcribe the book; close reading tasks from
Audible's finished flag; add listening time to the ledger; guess an
Audible book from an Amazon product URL; add a separate LISTEN task type,
chapter checkboxes or progress bars to the reference note (chapters are
tasks in the book project, see [Book births](#book-births)); write an
`audio:` key holding a URL;
call the third-party Audnexus service; or honor `-L`/`--listen` on an
Audible link (that flag is refused). Listening remains reading: use the
ordinary reading task and Pomodoro flow.

## YouTube

Supported single-video links (`youtube.com/watch?v=<ID>`, `youtu.be/<ID>`,
`/shorts/<ID>`, `/live/<ID>`, `/embed/<ID>`, `/v/<ID>`, and
`youtube-nocookie.com/embed/<ID>`) route to `videos` dossiers without
`yt-dlp` or `ytInitialPlayerResponse`. Non-video YouTube links
(channels, playlists, `/results`, `/feed/*`, `/paid_memberships`,
`/clip/*`, `music.youtube.com/*`), `-L`/`--listen`, and multi-URL
collections refuse with exit 2 before network work. Every spelling
canonicalizes and dedupes as `https://www.youtube.com/watch?v=<ID>`
(preserving `?t=` / `&start=` as `shared_at_seconds`), and `bob ref find`
resolves `youtube:<ID>` case-preservingly.

Metadata follows a 4-tier bot-gate-resilient ladder:

1. **Tier 1 (`oEmbed`):** fails closed on missing title or HTTP `401`/
   `403`/`404` (`unsupported_content`); timeouts and `408`/`429`/`5xx`
   remain retryable.
2. **Tier 2 (`/shorts/<ID>` + watch-page `ytInitialData`):** when
   `highlights.youtube.enrich` is `auto` (default), non-redirecting
   `/shorts/<ID>` distinguishes Shorts (`200`, `video_format: short`) from
   standard videos (`303`, `video_format: standard`), and `ytInitialData`
   extracts publish date, channel handle, description, and creator or
   auto-chapters (failing open with one warning).
3. **Tier 3 (optional YouTube Data API v3):** when `highlights.youtube.api_key`
   or `BOB_YOUTUBE_API_KEY` is set and `enrich` is `auto`, upgrades
   duration, publish date, channel title, and description; zero-config
   capture works without any key.
4. **Tier 4 (poster cascade):** `oar2.jpg` first for Shorts and
   `maxresdefault.jpg` first for standard videos, falling back to
   `sddefault.jpg`, `hqdefault.jpg`, oEmbed thumbnail, or a clean
   typographic play plate.

Short videos render as a 1-page Short Poster; standard videos render as a
Long-Form Video Dossier with clickable chapter and description `?t=`
deep links indexed into `code.json`. Trailing `#hashtag` spam is
stripped from display titles and stems while `original_title` and full
facts persist write-once in `.bob/ref-sources/videos/<stem>--<hash12>/video.json`.
Notes stamp `duration_seconds`, `video_format`, and optional
`shared_at_seconds` as derived frontmatter. On duplicate capture carrying a
positive `?t=`, `bob ref create` prints a ready-to-copy `moment: [M:SS](…)`
hint. Bare `-f` rereads as `<stem>__vN` and `-f overwrite` replaces in place.

## Book births

A newly filed `books` reference normally births a settled
`book_<id>.md` project: one `#task #prj #ref` owner ending in `^prj`,
a flat chain of `#task #chapter` tasks (each after the first depending
only on the previous chapter), a `parent: "[[book_<id>]]"` reference
with a `![[book_<id>#^prj]]` embed and a bob-owned `## Chapters`
`[!chapters]` catalog, and an immutable `chapters.json` source bundle.
The project's parent is the selected area or project, `task_type` follows
the configured reading type, and the parent's Projects catalog gains the
new project in the same scoped commit. The object model, chapter sources,
reading state, and gestures are specified in
[Books as chaptered projects](books.md).

`-c, --chapters FILE` files an authored outline (one chapter per line,
1-40 chapters always birth; `-` reads stdin once and cannot share the run
with `-H -`), and
`-W, --whole-book` files the book as one classic reading task instead
(no book project). The two flags conflict. Both ride the local PDF,
Markdown, vault-note, PDF/ArXiv URL, and Audible routes when the final
effective ref type is `books` (`-t books` or the Audible default),
including explicit type overrides; other types refuse, as do the article,
podcast, video, collection, and meeting routes, exact `-o` output, and `--listen`
attach to an already-captured reading. On `-f overwrite`, a classic book
reading promotes to its chapter project using the replacement source's
outline. `-c` supplies the replacement outline explicitly; `-W` keeps a
classic reading classic. A chaptered project refuses `-W`, because overwrite
does not convert a project back to one whole-book task. When a project has
started or authored chapter work, overwrite preserves those tasks and reports
the source-outline differences. It points at the new immutable outline, while
the catalog remains limited to surviving tasks and matching source metadata.
Human and `-j` previews show the owner move,
project and catalog writes, chapter changes, link rewrites, warnings, and
`writes: none`; Audible previews use Audible chapters and PDF previews use the
replacement PDF's outline.
Authored `-c` outlines always win: 1-40 story chapters birth those
chapters, numbered or not; an empty or parts-only file (0 chapters) or
more than 40 refuses with exit 2 before any vault, pending-intent, or
chapter-store write. Unnumbered front and back matter still becomes
chapter tasks once the list is confident.

Without the flags, birth prefers first-party Audible chapters, then a
confident source PDF outline, then a confident Markdown or vault-note
heading outline, and otherwise files an empty project — no placeholder
task, unhidden `^prj` — with exactly one recovery warning naming
`bob ref create … -c FILE -f overwrite`. A filed birth stamps the
`^prj` owner and the first chapter (the two lines born with `[created::]`)
with the create's minute, `[created_at:: M] [created::D]`; a book drained
later by `bob ref scan` stays date-only. An untouched `-f overwrite`
regenerates the first chapter with the minute it was born with, never the
overwrite's clock. A dry run previews the full
birth plan, with the same stamped bytes, and previews the same collision
and parent refusals a write would report; dry runs leave the vault, queue intent, and chapter store
untouched. `-k` and busy-lock retries keep an explicit `-c`/`-W` choice
in a versioned host-local record after the source file or process is
gone, and a later `bob ref scan` drains it under the same identity;
`-f` rereads carry the flags to the new `<stem>__vN` reading.

The effective outline persists write-once at
`.bob/ref-sources/books/<stem>--<hash12>/chapters.json` (schema v1,
serialized deterministically before hashing; `hash12` is the first 12
hex digits of SHA-256 of the file bytes). Identical bytes are reused,
different bytes at the same address refuse, and the address joins the
same scoped ingest commit as the project, reference, parent, and PDF
under the existing JSON allowlist. The reference note carries the
content pointer as derived read-only `source_chapters:` metadata.
Markdown and vault-note dry runs classify headings directly without
running pandoc. At intake, the rendered PDF outline takes priority when
confident; a saved Markdown or vault-note heading outline fills in when
it is not.

## Dedupe

Every URL dedupes before any fetch on its syntactic key. arXiv spellings
(abs/html/pdf, with or without version) share
`https://arxiv.org/abs/<id>`. Every spelling of one Spotify entity (the
`intl-*` and `embed` prefixes, the `play.spotify.com` host, a `spotify:`
URI, or a resolved short link, with any `si`, `sci`, `t`, or other query
and fragment dropped) shares `https://open.spotify.com/<kind>/<id>` as its
recorded URL and key. Every spelling of one Audible book (slug or no slug,
`www.`/`m.`/bare host, lowercase ASIN, any tracking query or fragment
dropped) shares `https://www.<host>/pd/<ASIN>` as its recorded URL and
key. Recorded sources are re-keyed when they are read, so
an older ref whose `source_url` still carries `si`/`sci` share tokens
matches a clean link with no migration. Everything else uses the
web-article key. Ref notes
record `source_url` and legacy `url:`, and queued intake markers record
both, so existing paper refs take part instead of duplicating. A
duplicate refuses before any fetch, before a missing `-P` error, and
lists every copy:

```text
bob ref: error: already captured: Attention Is All You Need
  ref/papers/attention_is_all_you_need.md · read · 41 highlights · captured 2026-03-02
hint: -f            read it again as attention_is_all_you_need__v2
hint: -L            add --listen to narrate it and attach the episode to the existing capture
hint: -f overwrite  replace ref/papers/attention_is_all_you_need.md in place; authored notes move to ref_history/
```

Queued hits render `already queued: <title>` with `hint: -f  replace
the queued PDF`; a create that does replace it prints `replaced queued
<path>`. Title routes add `hint: -N <name>  capture under a
different name`. A filed single-source family refuses with its copies
newest-first (multi-reading copies carrying their `reading vN` number) plus
`hint: -f read it again as <root>__vN`; bare `-f` on that family reads
it again as the named `<root>__vN` beside the earlier readings instead.
The reread defaults to the newest reading's parent and type (explicit
`-P`/`-t` win, and a reread without any resolvable parent still requires
`-P`), stamps `id` to the new stem even where `-i` is otherwise
optional, never inherits earlier audio, and prints
`reread: <old> → <new> (vN <status> · <M> highlights)` where `renamed:`
would print, in real runs and dry runs alike. `-N` must name a reading
of the same family (a free `-N` stays an ordinary capture) and selects the
reading a later overwrite recaptures in place; `-o` on a
captured reread exits 2. A library PDF as TARGET refuses even with `-f`
(copying highlights into the next reading is forbidden): reread from its
recorded `source_url` or the original file instead, while `-L` without
force still attaches to the newest reading. `-f overwrite` replaces an
eligible filed reference in place; authored prose moves to `ref_history/`.
Incompatible options and annotated references refuse before fetching
(annotated overwrite runs on the Mac; see Recapture), and
without a filed match overwrite exits 1. A URL recorded only by legacy notes without a
Highlights PDF warns (`already in the library as <path>, a note without
a Highlights PDF; capturing a fresh copy`) and captures a fresh copy
instead of refusing; with `--listen` it is a normal capture plus listen,
never attach mode. A dry run adds
`legacy: <path> (superseded by this capture)` to its report.

Import deduplication reads every URL from scalar or list-valued
`source_url`/`url` fields in ref notes and queued intake markers, matching
the URLs indexed by `bob ref find`.

For several URLs, each part is checked against recorded sources before capture.
An order-insensitive exact normalized URL-set match selects one family, even
when several readings share that set: without force it refuses naming the
next stem (`hint: -f read it again as <root>__vN`); bare `-f` reads it again
as the allocated `<root>__vN` beside the earlier readings, with the newest
reading's parent and type as defaults (explicit `-P`/`-t` win), `id` stamped
to the new stem, and a `reread:` line where `renamed:` would print. `-N` must
name a reading of the same family (a free `-N` stays an ordinary capture)
and selects the reading a later overwrite recaptures in place;
`-o` on a captured reread exits 2. Any partial overlap, including a single
URL of a larger collection, refuses under every force mode before adapters
or fetch, naming the overlapping members with
`hint: -f recaptures only the exact URL set of <stem>`. Unrelated duplicate
families sharing the set stay ambiguous: pass `-N <stem>` to choose one.
`-f overwrite` on an exact URL-set match replaces the selected reading in
place, in any argument order; `-N` selects a reading or disambiguates
unrelated families. Defaults come from that selected member. Authored prose
moves to `ref_history/`, companion audio stays unless `-a` or `-L` replaces
it, and `-L` narrates the replacement. `-o`, `-k`, a differing explicit
`-P`, or a differing explicit `-t` refuses before fetching. `--force` applies
to the queued collection only when it has exactly the same URL set, in any
order. A legacy PDF-less note is reported as a warning and
the collection may proceed. The collection marker stores the cleaned URLs in
argument order as a YAML list; create writes that list to one ref note (or a
later `bob ref scan -i` does so when intake is queued). A later create of an
individual part is refused as already captured, and `bob ref find <part URL>`
locates the collection. Queued rereads drain through `bob ref scan` with the
same lineage and task semantics as inline intake. Partial collection overlap
continues to refuse under every force mode before fetching or adapter work.

Default targets dedupe by walking `<stem>`, `<stem>_2`, `<stem>_3`, …
(up to `<stem>_999`): a candidate is occupied when its matching PDF, sidecar,
or note exists in any reference-type directory under `xlib/`, `lib/`, or
`ref/`, or when any note under `ref/` already records that id. A free
candidate is chosen, a candidate occupied by a different reference is
skipped, and a candidate occupied by the same reference refuses through
the same renderer (`already captured: <title>` for library or ref-note
occupants, `already queued: <title>` for intake occupants, each with its
copy rows and `hint:` remedies).
For Markdown and local PDFs the identity is the create-time title (the `-T`
override, else frontmatter/H1/stem or Info title/filename): a candidate is
the same reference when its intake or library PDF carries that title as its
page-1 marker `title` or raw Info `Title` (trimmed, whitespace-collapsed,
case-insensitive). A different source with the same filename but a different
title is suffixed; two different sources with the same stem and title still
refuse (pass `-N`). For URL routes the identity is the source URL dedupe
key (arXiv checks both the paper and URL keys): in practice only the
`--force` same-intake overwrite refuses, everything else suffixes. An
explicit `-o/--output` path keeps the exact path. Whenever the route records
an id, it uses that output PDF's basename as the id; if another note already
uses that id, Bob refuses and asks for a different output filename because the
exact path cannot be collision-suffixed. On default targets, the collision walk
also reserves ids case-insensitively across all of `ref/`.
When the walk skips at least one candidate, dry-run and success output print
`renamed: <base>.pdf is taken by <first occupant>; using <final>.pdf` just
before `pdf:`. Bare `--force` only overwrites the same reference's intake PDF,
never a different reference; `-f overwrite` instead replaces an eligible filed
reference in place (see Recapture). If all 999 candidates are taken, the command
fails with `no free default filename for <stem>; pass -N/--name or -o/--output`.

## Ingest boundary

`src/native/highlights_ref/ingest.rs::ingest_url` is the typed,
non-printing URL ingest shared by the capture background worker and
`bob gkeep pull`. It composes the same building blocks as create
(`resolve_url_syntactic`, `fetch_and_route`, `sources` dedupe,
`pdf_target` planning/stamp/install, `ClipAdapterClient`, and the podcast,
audiobook, and YouTube video dossier builders). It takes a vault root, a cleaned URL, the
original captured URL (so a Spotify episode's or YouTube video's `?t=` becomes the dossier's
Shared-at pill), and the resolved parent route, and returns `Created`,
`AlreadyInLibrary`, or `AlreadyQueued`, or an `IngestError` with a
snake-case `kind` and a `retryable()` flag. Fixed defaults: route-default
ref type (`blogs` for articles, `papers` for PDFs and arXiv, `podcasts`
for Spotify episodes, `books` for Audible books, `videos` for YouTube
videos), status `ready`, no force, no title or name override. The created
route is `article`, `pdf`, `arxiv`, `podcast`, `audiobook`, or `video`.
Companion audio is narrated only when the link carries `%l` (see Listen);
Spotify episodes, Audible books, and YouTube videos ignore `%l` so a job
queued before the route still files.
It holds
the machine-wide
`${XDG_STATE_HOME:-~/.local/state}/bob-cli/ref/ingest.lock` (fs2
exclusive, blocking) for the whole call — the lock serializes the
capture worker and Keep pull — and reports
`waiting for another clip…` once through its progress callback while it
waits. `bob ref create` keeps its own printing routes and never calls
`ingest_url`. Ingest uses the same default-target suffixing (`<stem>_2`,
`<stem>_3`, …) with its URL identity and `force = false`. A web article or Spotify episode
saves the same write-once source store as create (see Saved Markdown) and
carries its verified pointer through inline intake; a queued capture's note
adopts the store by PDF digest at scan time. An Audible book files
through the same dossier builder (narrator, `duration_minutes`, and the
trimmed Audible snapshot ride the quiet source store) and stamps the same
fields as create. Podcast ingest failures are
typed directly: HTTP 404 is `http_status` and not retryable, 429 and 5xx
are `http_status` and retryable, transport is `network` or `timeout`, a
missing title is `thin`, and adapter failures are `render` or `browser`.
Audiobook ingest failures are typed the same way: transient catalog or
product-page failures keep retryable `http_status`, `network`, or
`timeout` kinds, while series, podcast, and no-title results are
permanent `unsupported_content` errors carrying the create message and
hint. The dossier's access pill reads Listen on Audible. A YouTube video files
through the video dossier builder (`duration_seconds`, `video_format`,
`shared_at_seconds`, and write-once `video.json`), reusing a pre-fetched
`oEmbed` floor when supplied by Keep pull. Ingest writes nothing to stdout
and prints nothing to stderr itself: it prints no `source_markdown:`,
`code:`, or `links:` lines, and store warnings go through its progress
callback.
Error kinds: `network`, `timeout`, `http_status` (retryable only for 408,
429, and 5xx), `browser`, and `dependency` are retryable; `blocked`,
`thin`, `render`, `unsupported_content`, `collision`, `invalid_url`, and
`internal` are permanent. `IngestError::fallback_note(url)` renders the
shared `⚠️ Clip failed (<kind>): <message> · retry: bob ref create <url>`
bullet used by every fallback path.

## Listen

`-L, --listen` (conflicts with `-a` and `-n`) narrates the target with the
configured `highlights.listen_command` and binds the episode as the PDF's
companion audio. For a multi-URL collection, bob passes the staged composed
PDF as `{target}` and `{pdf}`, with the resolved collection title as `{title}`;
the episode binds to the one installed collection PDF. If the same URL set is
already captured or queued, in any order, `--listen` attaches an episode to the
newest reading of that capture. Partial overlap still refuses. With `-f`,
`--listen` narrates the new reading instead of attaching (earlier audio is
never inherited); when the newest reading already has an episode, a hint of
the form `hint: earlier reading vN keeps its episode at <audio path>; the
new reading is narrated fresh` names its reading number and audio path. A
plain reread (no `-L` or `-a`) of a narrated family instead prints
`hint: vN is narrated (<audio path>); add -L to narrate this reading`.

```bash
bob ref create https://arxiv.org/abs/1706.03762 -L
```

The `URL %l` directive in `bob capture` and `bob gkeep pull` clips like
`bob ref create <URL> -P <parent> -L` (same placeholders, same install
guarantees, same create-time intake). It never adds audio to existing
captures; background ingest runs the command quietly (never stdout) with
progress on stderr.

All or nothing, on every route:

1. The listen command is resolved and validated first: an unconfigured or
   invalid command fails before any fetch or render.
2. The target is resolved, deduped, and planned (see above).
3. The episode destination `<target>.mp3` is planned: an existing mirrored
   library audio refuses.
4. The PDF is produced in private scratch (rendered, downloaded, or
   adapter-captured).
5. A dry run prints the plan with `listen: would-run …` and stops.
6. The `sase listen render` command runs with stdin, stdout, and stderr inherited, so
   the listen plugin's live checklist and its "Published to apollo" summary
   appear unchanged. bob prints `listen: run sase listen render ...` first (shell quoting is display-only).
7. Collisions and the audio plan are re-checked (the vault may have
   changed during a long listen), the audio is installed, then the PDF.
   If the PDF install fails, only an audio file this run created is
   deleted. If this episode or an earlier one is still in the sase-listen
   publish outbox, bob ends with a `warning: podcast feed: …` line and a
   hint.

Placeholder values: `{target}` is the cleaned URL for URL routes (the listen renderer
does its own arXiv rewrite), the absolute source path for a local PDF, and
the staged `<scratch>/<stem>.pdf` render for Markdown (pandoc sets its Info
Title, which the listen renderer reads). `{pdf}` is the unstamped scratch PDF (or
the existing capture in attach mode), `{audio}` is `<scratch>/<stem>.mp3`,
and `{title}` is the resolved title. bob passes every value as a single argument to `sase` itself;
never quote the placeholders. A direct `sase-listen render ...` setting migrates automatically to `sase listen render ...`; wrappers, shell programs, chains, pipelines, redirections, and expansions are rejected. Markdown skips audio discovery under
`--listen`, and the listen card's Play URI targets `<stem>.mp3`.

Success looks like this (arXiv example):

```text
listen: run sase listen render https://arxiv.org/abs/1706.03762 -e full -o /tmp/bob-create-…/attention_is_all_you_need.mp3
  … the listen plugin's live checklist and summary, unchanged …
ok created Highlights-ready PDF
source: https://arxiv.org/abs/1706.03762 (arXiv 1706.03762)
pdf: /home/bryan/bob/xlib/papers/attention_is_all_you_need.pdf
audio: /home/bryan/bob/xlib/papers/attention_is_all_you_need.mp3 (from --listen)
title: Attention Is All You Need
author: Ashish Vaswani et al.
published: 2017-06-12
captured: 2026-10-06T12:00-0400
status: ready
parent: sase
id: attention_is_all_you_need
pages: 15 · size: 2.2 MB
ingested: lib/papers/attention_is_all_you_need.pdf → ref/papers/attention_is_all_you_need.md · task → sase.md ^ref-attention-is-all-you-need
sync: committed <sha7> · pushed
```

A failed listen command writes nothing (`nothing was written to the vault;
rerun the same command once the listen error above is fixed`); rerunning is
cheap because the listen renderer resumes from its caches. An interrupted listen
exits 130. Exit 0 with no MP3 at `{audio}` is an error. A failure after the
episode exists keeps the scratch directory, prints `kept: <audio path>`,
and hints at rebinding it (`bob ref create <TARGET> --audio <path>`
in normal mode, `copy it to <xlib dest> for scan to pair` in attach mode).

## Attach

When `--listen` is given and the target is already captured, the new
episode attaches to the newest reading of the existing capture instead of
refusing:

1. A ref-note dedupe hit: the PDF is the note's `source_pdf` (it must
   resolve inside `lib/` and exist, else `ref note has no resolvable
   source_pdf`).
2. An intake dedupe hit (not a `--force` recapture): the queued intake PDF.
3. A local PDF target inside `lib/` or `xlib/` that carries a marker.

The command refuses when the capture already has audio (any allowed
companion beside `lib/<rel>.pdf` or `xlib/<rel>.<ext>`, or an `audio`
field on the ref note: `already has companion audio: <path>`). Otherwise
it runs the listen command with `{target}` as the cleaned URL (or the PDF
path), `{pdf}` as the existing PDF, `{title}` as the note or marker
title, and `{audio}` as `<scratch>/<stem>.mp3`, then installs the episode
at `xlib/<rel>.mp3`. Intake then files that episode:

- Library capture (`lib/<rel>.pdf`): move the mp3 into `lib/`, re-sync
  the existing note so it gains `audio:` frontmatter and the embed, and
  commit the mp3 plus the note (`bob ref create: attach audio …`).
- Queued capture (`xlib/<rel>.pdf`): file the PDF with the mp3 as a
  companion, the same as a normal create.

`-k` (or a disabled ingest switch) keeps today's attach output, including
`next: bob ref scan`; drain the queue with `bob ref scan -i` or its local
timer. A failed intake prints that same next-step line so the queued files
can still be paired.

```text
ok attached listen episode to existing capture
source: https://arxiv.org/abs/2608.04278 (arXiv 2608.04278)
pdf: /home/bryan/bob/lib/papers/ea_graph.pdf (unchanged)
ref: /home/bryan/bob/ref/papers/ea_graph.md
audio: /home/bryan/bob/xlib/papers/ea_graph.mp3 (from --listen)
title: EA-Graph: Artifact-Anchored Verification Memory for Coding Agents under Upstream Drift
ingested: lib/papers/ea_graph.pdf → ref/papers/ea_graph.md
sync: committed abc1234 · pushed
```

## Recapture

`-f [MODE]` / `--force[=MODE]` changes what a repeated capture does. Bare
`-f` means `--force=reread`; an explicit mode needs `=`: `--force=overwrite`
or `-f=overwrite` (a glued `-foverwrite` is not a mode; it parses as
`-f -o verwrite`). A `reread` or `overwrite` word directly after a bare `-f`
is adopted as the mode (`-f overwrite URL` captures URL with overwrite); an
explicit `=` value never adopts a following word. A bare `TARGET` that equals
a mode, or is within edit distance 2 of one, refuses with exit 2: write
`./overwrite` for a file and `[[overwrite]]` for a vault note.

`-g, --agent NAME` credits the synthesis agent on the new reading. The name
is 1–64 safe ASCII characters and must contain a letter. `-u, --agent-url URL`
adds the agent's hosted page and requires `-g`; a URL alone exits 2. First
capture omits both keys unless you pass them. Bare `-f` inherits the newest
reading's pair onto the new `__vN`. `-f=overwrite` inherits the selected
reading's pair, or replaces name and URL together when you pass `-g` (an
omitted URL clears a stored one). An audio-only attach does not rewrite
provenance. `-d` prints each effective key once; `-d -j` adds top-level
`agent` and `agent_url` on attributed previews and leaves existing
no-producer output unchanged.

Attribution is prospective: pre-existing name-only notes and unattributed PDFs
are left untouched on disk across scans while Obsidian and JSON surfaces continue
to display any safe stored `agent` name without a link. See
[Acceptance kit](highlights-ref-sync.md#acceptance-kit) for the isolated hook
and checkout verification runner (`scripts/dev/ref_agent_acceptance`) and
[Producer attribution rollout and rollback](highlights-ref-sync.md#producer-attribution-rollout-and-rollback)
for deployment and rollback guardrails.

Plain Markdown captures, their rereads and overwrites, and vault-note `-M`
renders place a centered agent badge below the PDF title on page one. A hosted
URL makes the whole badge clickable; a name without a URL renders as a muted
badge. Long names are middle-elided for display while the stored attribution
keeps the full value. The credit is outside the source Markdown, TOC, bookmarks,
and PDF Info title. Projected editions, web articles, dossiers, and imported
PDFs keep attribution in their marker without adding page artwork. The
generated credit link is tagged separately so attach and recatalog do not
mistake it for an authored body link when both use the same URL.

Bare `-f` on an already-captured source reads it again as `<stem>__vN`
beside the earlier readings: the newest reading's parent and type become the
defaults (explicit `-P`/`-t` win, and a reread without any resolvable parent
still requires `-P`), `id` is stamped to the new stem, earlier audio is never
inherited, and a `reread:` line prints where `renamed:` would, in real runs
and dry runs alike:

```text
reread: attention_is_all_you_need → attention_is_all_you_need__v2 (v1 read · 41 highlights)
```

When the newest reading is still `ready` with zero highlights, both the dry
run and the real reread also print
`hint: <stem> is still ready with 0 highlights; -f overwrite would replace it instead`.

Without force the refusal names the next stem
(`hint: -f read it again as <stem>__vN`). Bare `-f` on a fresh source
captures it as usual. `-N` must name a reading of the same family (a free
`-N` stays an ordinary capture) and selects the reading a later overwrite
recaptures in place; `-o` on a captured reread exits 2
(`a reread is named <root>__vN; drop -o`). Every supported single-source
route (Markdown, original local PDF, PDF URL, arXiv, web article with or
without `-H`, same-day vault-note PDFs) creates a complete new
bundle and task on explicit reread, with durable `earlier:` lineage, stable
aliases, and safe naming; old notes, PDFs, sidecars, assets, audio, and
reading task lines keep their bytes. A plain reread (no `-L` or `-a`) of a
narrated family prints `hint: vN is narrated (<audio path>); add -L to
narrate this reading`, naming the newest narrated reading; with `-f -L`
the hint instead names the earlier reading's kept episode. A library PDF
as `TARGET` refuses even
with `-f` (copying highlights into the next reading is forbidden): reread
from its recorded `source_url` or the original file instead, while `-L`
without force still attaches to the newest reading and `-f -L` narrates
the new reading. `-f overwrite` on a filed Markdown file, original local
PDF, same-day vault-note reading copy, or single-URL web capture (article,
saved HTML, PDF URL, arXiv) replaces that reading in place: the note
path, stem, id, and reading task stay, and `captured` refreshes to the
overwrite time. Companion audio is preserved unless `-a` or `-L` (which
narrates the replacement) replaces it, and
`--no-audio` leaves an existing episode in place. Markdown-rendered and
web-article overwrites stage, install, and repoint the write-once source
store inside the same transaction; a PDF URL, arXiv, or local PDF
overwrite clears `source_markdown` on the live note. A web overwrite
whose source view or conversion is unavailable keeps that clearing
fallback and warns.

| Overwrite input | Live `source_markdown` | Store |
| --- | --- | --- |
| Markdown, new bytes | Repoints at the new `source.md` | New directory; old directory stays as history |
| Markdown, same bytes | Keeps the existing pointer | Reuses the directory; refreshes `code.json` if it differs |
| Web article/collection, new bytes | Repoints at the new `source.md` | New directory; old directory stays as history |
| Web article/collection, same bytes | Keeps the existing pointer | Reuses the directory; refreshes `code.json` if it differs |
| PDF URL, arXiv, local PDF | Cleared | Existing directory stays as history |
| Annotated Markdown or web | Live note as above | Frozen note keeps the old pointer |
| Rollback before commit | Restored | New directory removed |

If this host still ignores `code.json`, overwrite commits `source.md`,
keeps the catalog on disk, and warns. See
[Reference sources](vault-git-sync.md#reference-sources). `bob ref doctor`
prints a `ref sources` row for dangling pointers, digest mismatches,
missing catalogs, orphans, and an ignored catalog. Clap's default `-s ready`
is not an explicit reopen; pass `-s` to change the kept task. An explicit
open status cannot reopen a task archived in `done/`; reopen it where it lives
first. An orphan can be historical or still pending; preview adoption with
`bob ref attach-source -d`. Bob adopts only an unreferenced saved source that
matches the reference's PDF; pass `-s` to search for a Markdown fallback.
Doctor never attaches or deletes an orphan. Any status overwrite that cannot
stamp is rejected before rendering. Exact-set collection overwrite follows
the same identity, audio, and task-preservation rules; partial overlaps refuse
under every mode. Without a filed match
overwrite exits 1. Annotated references — text highlights, image-only
sidecars, `.assets`, or inbound `#^h-` links — overwrite only on macOS
with `highlights.coordinate_pdf_writes: true`, enabled after the guided
Highlights acceptance run. Other hosts refuse before fetch or adapter
work with `this reference has N highlights, which Highlights holds on
the Mac; run the overwrite there` and
`hint: -f starts a new reading from any host`. With the key off on the
Mac, the refusal names the key and says to enable it only after that
run. A dry run on any host previews the archive path, highlight and
inbound-link counts, and `annotated PDF retained: <path>`, then
`writes: none`. No force is needed for a URL recorded only by legacy
notes without a Highlights PDF (it warns and captures a fresh copy) or
for a new-day vault-note reading copy (an ordinary dated create).

A filed overwrite reports the same plan on dry runs and real runs, ending
dry runs with `writes: none`. The dry run of a vault-note print without
`-M` also prints `source_markdown:` with the saved source it would point at:

```text
ok replaced Highlights-ready PDF
overwrite: papers/report (ready · 0 highlights)
title: Report
earlier: ref_history/papers/report__2026-10-16.md
task: kept sase.md ^ref-report [ ] ready
audio: kept lib/papers/report.mp3 (narrates the replaced capture; add -L to re-narrate)
sync: committed abc1234
```

An annotated overwrite keeps that shape and expands `earlier:` with the
real highlight count, inbound `#^h-` rewrite count, and retained PDF:

```text
earlier: ref_history/papers/report__2026-10-16.md (3 highlights · 1 highlight link · annotated PDF retained: ref_history/papers/report__2026-10-16__annotated.pdf)
```

The link count covers rewritten links in other vault notes; links inside the
live note are rewritten in its frozen copy and are not reported as inbound
edits. Ambiguous bare targets and dangling highlight anchors stay unchanged
and each produces a `warning:` line naming its file and target.

The old PDF is renamed (not copied) to
`<archive>__annotated.pdf` and assets to `<archive>.assets/` under one
bounded `.forMerging` accessor. The frozen note keeps `^h-`/`^s-` anchors,
records `annotated_pdf` and `annotated_pdf_sha256`, and does not become a
library row, dedupe hit, or reading-task source. Only resolvable inbound
`#^h-` links move onto the frozen note; note links, heading links, `#^s-`
links, and code examples stay on the live note. The reading-task identity,
checkbox, residence, dependencies, relations, freshness, and logs stay
except explicit `-s` and title-alias edits. `[h::]` processed IDs survive
so highlighting the same passage again does not mint a duplicate follow-up.

Coordination holds (`coordination_timeout`, `coordination_failed`, and
`marker_changed`) write nothing and hint to close Highlights and retry. If
Highlights saves new annotations during the grant, overwrite aborts before
intent or apply, keeps those bytes, and asks for `bob ref scan -w` then
retry. A later
scan that sees the archived PDF bytes back at the live path holds with
`replaced_capture` (`Highlights wrote the replaced capture back`).

`overwrite:` names the replaced reading with its final status and highlight
count. `task:` prints the final mark and status (`· pass -s ready to reopen`
is appended for a kept closed, non-archived task). A replacement episode
prints `audio: replaced <path>`; a kept episode keeps the note embed and the
Play link of the replaced capture. With no authored prose and no annotations
there is no archive: `earlier: nothing to archive (0 highlights, no notes); git keeps
the old capture`. The commit prints `sync: committed <sha7>` like an
ordinary create; when the post-sync cannot publish, bob keeps the commit and
prints `overwritten; push pending (run bob vault-sync)`. A verification
failure exits 1 with code `verify_failed` and rolls the bundle back. Other
refusal codes: `legacy_reference`, `intake_reference`, `not_in_sync`,
`dirty_paths`, `open_note_tasks`, `reading_task_queued`,
`intake_unavailable`, `annotated_reference`, the incompatible-flag refusals
(`-o`, `-k`, a differing `-P` or `-t`, an unstampable `-s`, an archived `-s`
reopen, a free `-N`), and `nothing to overwrite` for a fresh source.

An exact-URL-set collection rereads the same way in any URL order. Several
readings sharing one set count as one family; unrelated duplicate families
sharing the set stay ambiguous until `-N <stem>` chooses one. Any partial
overlap, including one URL of a larger collection, refuses under every force
mode before adapters or fetch. Queued-PDF, exact-output (`-o`), and
companion-audio replacement keep working under either mode (replacing a queued
PDF prints `replaced queued <path>`), and automatic producers (capture
workers, `ingest_url`, Keep) never mint a new reading.

```bash
bob ref create https://example.com/essay -f -P sase
bob ref create https://example.com/a https://example.com/b -f -P sase
bob ref create https://example.com/a https://example.com/b -f -L -P sase
```

## Configuration

```yaml
highlights:
  podcasts:
    # Look up the show's public RSS feed (iTunes Search, then the feed)
    # for show notes, chapters, and a transcript. `off` makes no iTunes
    # or feed request.
    enrich: auto
  # `bob ref create --listen` narrates the target
  # with `sase listen render ...`, which must write MP3 audio to {audio}; bob binds it as
  # the PDF's companion audio. bob passes {target} {pdf} {audio} {title} as single
  # arguments to `sase` itself — do not quote them. The plugin's feed.auto_publish publishes the
  # episode. Installing Bob does not install a narration frontend.
  listen_command: sase listen render {target} -e full -o {audio}
```

A direct `sase-listen render {target} -e full -o {audio}` setting migrates automatically
to `sase listen render ...` in memory (the file is never rewritten). Wrappers,
shell programs, chains, pipelines, redirections, and expansions are rejected with
the canonical remediation. The managed setup above is the SASE plugin
(`sase plugin install listen`).

`BOB_HIGHLIGHTS_LISTEN_COMMAND` overrides the configured command. The setting must be
a direct `sase listen render ...` invocation (a direct `sase-listen render ...`
migrates); it must contain `{audio}` plus `{target}` or `{pdf}`; unknown placeholders,
quoted placeholders, wrappers, chains, pipelines, redirections, and shell expansions
are errors. `bob ref doctor` reports the `listen_command` row (`none`, `ok`, or `warn`)
and the `listen_feed` queue row, and checks the fixed `sase` launcher. An unconfigured
`--listen` fails with the config snippet above.

Troubleshooting:

- A missing launcher (`sase: command not found`) or a failing plugin:
  `sase` itself is missing from PATH, or the listen plugin (or its credentials)
  failed. Check with `command -v sase`, `sase listen --help`, and
  `bob ref doctor --no-hooks`. Doctor's `listen_command` row checks the fixed `sase`
  launcher and template validity (an `ok` row is not proof the plugin works).
  There is no fallback to `sase-listen`: a direct `sase-listen render ...` setting
  migrates to `sase listen render ...`, and wrappers/shell programs are rejected
  with the canonical remediation. The failed command left the
  vault untouched and can be rerun after SASE and the setting are corrected.
  Temporary override:

  ```sh
  BOB_HIGHLIGHTS_LISTEN_COMMAND='sase listen render {target} -e full -o {audio}' \
    bob ref create https://interconnected.org/home/2026/01/15/reminders -i -L -P sase
  ```

  Permanent repair: set `highlights.listen_command` in the managed Bob
  config to the canonical plugin template above and apply it.
- A listen-renderer bot-wall 403 on an article that bob captured headed: bob
  captured the PDF fine, but the renderer fetches the URL itself and fails.
  Replay the page another way, or narrate the staged PDF.
- A credential prompt from `pass` (via sase-listen's `api_key_command`):
  it inherits bob's stdin, so answer it in the terminal and the run
  continues.
- A queued publish (remote publish failure): the episode still binds and the
  vault is fine, but it will not reach AntennaPod until the feed host is fixed.
  Check `sase listen doctor` on the feed host, then run
  `sase listen publish --pending`; pull to refresh the feed in AntennaPod.
  For example, a feed host whose `token_command` needs an unlocked gpg-agent
  fails every non-interactive publish.
- A rerun after failure reuses the renderer's source, writer, and chunk
  caches, then re-masters and re-publishes; a kept scratch episode rebinds
  with `--audio`.

## Scratch staging

Renders, downloads, stamped copies, and filter files live in a `0700`
scratch directory (`TMPDIR` when short, else `/tmp`) until the final atomic
installs, because `create`, `scan`, and the per-host intake drain treat every
file in `xlib/` as input.
It is removed on drop, kept with `BOB_HIGHLIGHTS_KEEP_WORKDIR=1` (or the
legacy `BOB_WEB_CLIP_KEEP_WORKDIR=1`). The vault-note renderer keeps the
same ownership: with the keep flag set, the scratch directory retains
`projected.md`, `note-profile.tex`, `note.lua`, `fonts/`, `glyphs.lua`, the
pandoc-generated `note.tex`, `note.log`, and `note.pdf` for debugging.
When Mermaid blocks or local SVG images are present, `diagrams/` holds the
collect manifest, render results, and per-diagram PDFs until XeLaTeX finishes;
the same keep flag retains those files for inspection.

## Environment variables

| Variable | Meaning |
| -------- | ------- |
| `BOB_HIGHLIGHTS_CURL` | Replaces `curl` (test seam, like `BOB_PANDOC_COMMAND`) |
| `BOB_HIGHLIGHTS_RESOLVE` | Replaces DNS for the fetch address check: comma-separated `host=ip` pairs with `*` as a wildcard (test seam) |
| `BOB_HIGHLIGHTS_KEEP_WORKDIR` | `1` keeps the scratch directory for debugging |
| `BOB_HIGHLIGHTS_DIAGRAMS` | `off`, `0`, `false`, or `no` skips Mermaid and SVG vector rendering; skipped Mermaid blocks print as source without a fallback note, and SVG images still use the sibling or placeholder guard |
| `BOB_PANDOC_COMMAND` | Overrides pandoc for the Markdown route |
| `BOB_XELATEX_COMMAND` | Overrides xelatex for the vault-note print profile (test seam, like `BOB_PANDOC_COMMAND`) |
| `BOB_HIGHLIGHTS_AUDIO_LIBRARY` | sase-listen library for Markdown audio discovery |
| `BOB_HIGHLIGHTS_LISTEN_COMMAND` | Overrides `highlights.listen_command` for `--listen` |

Fetching runs `curl -sS --proto =http,https --connect-timeout 15
--max-time 300 --max-filesize 95M`, follows up to 10 redirects manually
through URL validation (a private-host redirect is refused), and reports
`curl` exit codes (6/7/28/35/60/63) with hints. Before every hop the host
is resolved and refused when any address is non-global (`<host> resolves
to a private address (<addr>)`); curl is then pinned to the checked
address with `--resolve host:port:addr`. The article adapter's own browser
navigation is not pinned: only bob's curl fetches go through the
resolved-address check. A missing `curl` hints at
`install curl or set BOB_HIGHLIGHTS_CURL`. On a TTY one
`fetching <host>…` line goes to stderr. `bob ref doctor` reports the
`curl` row.

## Verified on athena and the Mac

The extended vault-note PDF corpus gate ran on athena on 2026-10-17 from this
branch (working-tree parent `860f0be` plus working-tree resolver, visibility,
corpus-gate, and docs changes), with pandoc 3.1.11.1 and XeTeX
3.141592653-2.6-0.999996 (TeX Live 2025/dev/Debian):

- 103 area/project notes rendered successfully; 5,081 Markdown notes dry-ran
  successfully.
- 0 render failures, 0 dry-run failures, 0 missing-glyph warnings, 0 overfull
  warnings, 0 Type 3 fonts, and 0 residue findings (status-chip rows, raw
  block-ID labels, blank lines before task text, false local-heading warnings,
  false unresolved-file warnings). The vault git status was unchanged.
- Dry runs reported 5,543 unresolved-reference warnings and 4,348 parent
  fallbacks through `body` (plus 1 same-day name fallback). The gate treats an
  unresolved target as a failure when a matching vault file exists, including
  unique basename matches for directory-qualified targets; the remaining
  warnings are genuine missing notes, attachments, headings, or block
  fragments, plus cyclic or oversized embed skips. The summary contains no
  vault note contents.

The Mac verification ran on 2026-10-17 at `df4e120`, before these fixes. The
Mac used pandoc 3.11 and BasicTeX TeX Live 2026, with user-mode `titlesec`,
`enumitem`, and `lastpage`. The gate rendered 101 notes and dry-ran 5,062; it
reported 0 failures, 0 missing glyphs, 0 Type 3 fonts, and 0 overfull
warnings, and left the vault unchanged. The PDFKit probe paired 101/101 PDFs;
all 240 unknown tokens were explained (207 “In this note” chrome, 29
return-link tag joins, and 4 wikilink-suffix joins). The research-report probe
found 0 hyphen splits and 0 ligatures. These fixes add no TeX packages or
fonts.

The 2026-10-17 Highlights round trip returned a highlight spanning a task row
and its child bullet with every word byte-identical to the source; the child
row's list-bullet dash was included in the quote. The ref note carries
`source_note: "[[sase_blog]]"`. A live `#task`-comment follow-up and image
highlight were not exercised; CLI annotation-task tests cover that path.

Live verification ran 2026-10-06 into a scratch vault (`-b /tmp/lv-vault`):

- Every non-listen target kind created, and `scan` wrote 5 ref notes
  (markdown, local PDF, arXiv 1706.03762, PDF-URL dummy.pdf, Wikipedia
  article); a pdf-spelling dedupe rerun refused with the `--listen` hint.
- A real unpublished full-edition render
  (`BOB_HIGHLIGHTS_LISTEN_COMMAND='sase listen render {target} -e full -o
  {audio} --no-publish'`) streams the listen plugin's Rich
  live checklist unchanged, and a failed listen writes nothing to the
  vault. Cost estimate for the arXiv paper was ≈$0.15 (10 chunks).
- The full-edition TTS backend stalled on 2026-10-06: the arXiv render sat
  at Synthesize 6/10 for 45+ minutes with zero new cached chunks, and a
  fresh 239-word local-PDF render synthesized 0/6 in 9 minutes. The
  `--listen` → `scan` → player path was therefore proven with a stub
  listen command writing ID3-marker bytes to `{audio}`: `create -L` exited
  0 with `audio: … (from --listen)`, `scan` moved the pair to
  `lib/papers/`, and the ref note carries
  `audio: "[[lib/papers/<stem>.mp3]]"` plus a `![[…mp3]]` player under the
  `^ref` task. Attach mode (`create <in-vault-PDF> -L`) printed `ok
  attached listen episode to existing capture`, left the library PDF bytes
  unchanged, and a rescan paired the episode; re-attaching where audio
  already exists refuses with `already has companion audio`.
- `cargo test highlights`: 152 passed, 1 failed
  (`listen_filter_renders_card_and_encoded_play_link` expects `\&` inside
  `\href`, but athena's pandoc 3.1.11.1 emits a bare `&`; recorded as a
  follow-up on bead bob-cli-4s.6).
