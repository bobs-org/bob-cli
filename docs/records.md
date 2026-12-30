---
title: Albums and record notes
description: Vault album notes, record schemas, capture creation, and how Bob plans record-note files.
---

# Albums and record notes

A record note represents one durable thing, such as a restaurant, podcast, show,
or movie. Canonical records use `type: "[[record]]"` with
`parent: "[[<album>]]"`; `record.noun` names the kind and the legacy type
spelling (`[[restaurant]]`) warns as `record_type_legacy`. An **album** is a
vault-root file that owns one kind: its stem is the folder and capture route
(`eat.md` owns `eat/` and `@eat/`). Album schemas route every record consumer
through the effective vault (`--bob-dir`/`-b` wins over `BOB_DIR`). A leftover
`records:` key in host configuration is ignored; albums are the only source of
record schemas. The hidden `bob records init` command always exits 2 and
points to `bob albums create`.

This contract covers album reports, schema loading, value validation, filename
planning, and the Markdown Bob writes. Capture creates notes through the same
planner; exact token forms live in [Capture syntax](reference/capture-syntax.md#record-notes)
and the workflow in [Capture](capture.md#record-notes). Record types are
collections defined in an album's `record:` block. They are not Task Types
(`#fix`, `bob types`).

## Albums

An album is a vault-root Markdown file with `type: "[[album]]"` (any form
`frontmatter_type_names` accepts). Identity is the file stem; that stem is the
record folder (`eat.md` owns `eat/`). Albums must live at the vault root.

```markdown
---
parent: "[[body]]"
type: "[[album]]"
title: Eat
summary: Places to eat around here.
emoji: 🍽️
index_by: location
record:
  noun: restaurant
  label: Restaurant
  plural: restaurants
  fields:
    status:
      required: true
      values:
        to_try:
          label: 🔖 To try
          description: Saved for a first visit; no verdict yet.
        liked:
          label: 💚 Liked
          description: Tried and worth visiting again.
        not_liked:
          label: 🚫 Not liked
          description: Tried and not worth another visit.
    category: {required: true, suggest: true}
    location: {required: true, suggest: true}
---
```

- **Parent:** exactly one quoted `"[[stem]]"` that resolves to an area, a
  project, or the [vault root](reference/vault-format.md#vault-root). The chain must reach a Root Parent
  or the vault root and must not cycle. Folder and parent on the record
  schema are derived (`dir` = stem, `parent` = `"[[stem]]"`); they are not
  album schema keys. An album whose parent is the vault root is a [root
  album](#root-albums).
- **Stem / noun:** the stem is a lower-case capture route and cannot be
  `done`, `ref`, a dot folder, or `.bob`. `record.noun` is required
  `[a-z][a-z0-9_]*`. Reserved nouns include today's record ids plus `album`
  and `record`.
- **`record.fields`:** optional. Field kinds, defaults, lists, choices, and
  legacy patterns follow [Schema](#schema) below. `label` defaults to the
  noun in title case; the display `singular` is that lowered label
  (acronym labels stay as-is), and `plural` is the singular plus `s`.
- **Title:** frontmatter `title` (one nonblank line) wins, else the first H1
  before the first bullet or `##` (wikilinks to display text), the first
  alias, then the humanized stem; an unusable `title` warns
  `album_title_invalid`.
- **Summary:** one plain line; more than 140 characters produces a warning.
- **Grouping:** `status` choices when present, otherwise the first choices
  field, otherwise the [`root` field](#root-fields) in root order, otherwise
  none. Empty groups are omitted. Missing, unknown, or
  list-mismatched values, and roots that cannot be found, count as
  `needs_status`. This auto rule picks the
  title tally, the report's `groups`, and the index headings, unless
  `index_group_by` overrides the headings.
- **`index_group_by`:** an optional top-level key beside `walk_by`,
  `index_by`, and `index_facets` that names the field heading the `[!records]`
  index. The field must be declared `Choices` with `list: false`, the same
  test as `walk_by`. A flat field keeps declared choice order. A field with a
  valid choice outline uses pre-order: roots and each parent's children follow
  their YAML order. Empty subtrees are omitted, and missing, blank,
  malformed, list-shaped, or undeclared values go last under `⚠️ Needs
  <field>`. Each outline heading count includes its own records and every
  descendant's records. A choice's own records come first, followed by its
  child headings; `index_by` subgroups, when present for more than 12 direct
  records with at least two distinct normalized values, stay inside that
  choice's own-record block before its children.
  Only the index headings (and the default facets below) change: the title
  tally, `groups`, `needs_status`, peeks, the owner catalog chip, record
  `group` JSON, and the `group_before`/`group_after` of `bob albums update`
  stay on the Grouping field. Naming the Grouping field itself uses the same
  grouping and order as the title tally; flat fields and albums without the
  key keep today's bytes. A blank, multi-line, or
  non-string value warns `album_index_group_by_invalid`, an undeclared field
  `album_index_group_field_unknown`, and a field that is not single-value
  choices `album_index_group_by_not_choices`; each falls back to the
  Grouping field and leaves the index intact. With `walk_by` naming the same
  field, the index order is exactly the `]n` walk order. A
  [prose album](#story-order-on-generated-pages) is the exception: each group
  lists its records in story order.
- **`index_by`:** a declared field name. Groups larger than 12 with at least
  two distinct normalized values render `index_by` subgroup headings (and
  peeks follow that order). Values fold by case and wikilink display text.
  The heading is the most frequent displayed spelling, preferring a
  plain-text spelling on ties. Missing values sort last under `**—**`.
  Smaller groups stay flat. Peeks are the first three rendered titles.
- **`index_facets`:** an explicit list of at most three field names, or the
  default of other choice fields then `suggest` fields, excluding the heading
  field (the `index_group_by` field when it is in effect, otherwise the
  Grouping field, so `status` becomes an eligible default facet under
  `index_group_by`), capped at three. An explicit list is honored exactly as
  written. Flat rows keep `index_by` as a facet; subgrouped
  rows omit that repeated field unless `index_facets` is explicit. Choices
  show labels, links show display text, lists join with `, `, numbers stay
  plain, and empty values disappear. A value that only repeats the record's
  title is skipped, even when `index_facets` names its field.
- **Records index:** a bob-owned `[!records]` callout whose title is the
  tally (`N <plural>`, `1 <singular>` for a single record, plus nonzero
  group counts, then `⚠️ k need a status`, `needs` when k is 1; an index
  grouped by root says `a root`).
  Rows are `[[<album>/<stem>|<title>]]`; alias text drops `|[]#^`, then
  alias and facets escape active Markdown.
  Empty albums keep a teaching index (`No restaurants yet` / `Name @eat/`).
  First write inserts `## Records` before the first real H2 (or at EOF);
  an authored `## Records` heading with no owned region is adopted, so only
  the callout is added at the end of its section. Later writes patch only
  the callout. `list` and `check` report
  `index.state` as `current`, `missing`, `stale`, or `damaged` and never
  write. Missing and stale indexes warn `album_index_stale` with
  `bob albums sync`; region damage or incomplete inputs error
  `album_index_damaged` and leave the authored region intact. Album-backed
  record writes rebuild this index inside their own transaction (see
  [`bob records`](#bob-records)).
- **Owner catalogs:** each area or project that owns albums, or that already
  has a `## Albums` region, carries a bob-owned `[!albums]` callout of
  stable rows. Direct albums come first, then descendant owners as
  `> - 🧩 [[project]]` groups. A row is
  `> - <emoji> **[[stem|Title]]** — <summary>`; missing emoji or summary is
  omitted. Counts, dates, freshness, peeks, and colors are never written.
  First insertion lands at the end of an existing `## Notebooks` section,
  otherwise before the first real `## Tasks`, otherwise at EOF; an authored
  `## Albums` heading with no owned region is adopted instead of duplicated.
  Later edits stay at the existing callout. Empty subtrees delete the callout and remove
  the heading only when its section is then blank. `list` and `check` report
  `catalogs[].state` as `current`, `missing`, `stale`, or `damaged`. Missing
  and stale warn `album_catalog_stale` with `bob albums sync`; damage errors
  `album_catalog_damaged` and leave the authored region intact. Record
  capture and `records new|update` never rewrite owner notes. The vault root
  never gets a stored `## Albums` callout. A [root album](#root-albums)
  never writes record-dependent rows into area notes; Area Cards paint those
  slices at render time from `slices[]`.
- **`last_record`:** the latest valid `created` date (`YYYY-MM-DD`) among
  folder members, or null. A missing folder is an empty album. Immediate
  Markdown members still count when the schema is broken.

The Obsidian presentation of these cards is [Album cards](reference/plugins/albums.md).

`bob albums` lives in the Vault section of `bob --help`. Bare `bob albums`
defaults to the read-only `list`.

```text
bob albums [list] [-a AREA] [-b DIR] [-f human|json] [-r ROOT]
bob albums check [-b DIR] [-f human|json]
bob albums sync [-b DIR] [-d] [-f human|json]
bob albums tidy [STEM] [-a] [-b DIR] [-f human|json]
bob albums create PARENT STEM -n NOUN -s SUMMARY [-b DIR] [-d] [-e EMOJI] [-f human|json] [-l LABEL] [-o] [-t TITLE]
bob albums update STEM [-b DIR] [-d] [-f human|json] [-i FILE]
```

- Every long option has a short alias; options stay alphabetical.
- Root filtering uses the computed root identity (trim, optional `.md`),
  never ownership or directory location, and recomputes `counts`. `-r /
  --root` stays structural. `-a / --area` shows that area's owned albums
  plus [root-album slices](#root-albums) for the same area.
- Findings do not make `list` nonzero. `check` exits 1 on any error, 0 for
  warning-only or clean reports, and 2 on usage errors.
- Real I/O failures are reported on stderr and exit 1; they never look like
  an empty successful scan.
- `list` and `check` are read-only: vault bytes, index, and HEAD are
  unchanged.

### Syncing records indexes

`bob albums sync` plans every album index, every record walk line, and every
owner catalog from one coherent snapshot and album inventory. `-d` prints the
unified diffs without taking the maintenance lock, writing files, running Git,
or syncing the vault. A real run takes the shared maintenance lock, pre-syncs
the vault, guards album preimages, record frontmatter, folder membership, and
the owner/ancestor/declaration inputs catalog rows use, writes all healthy
indexes, walk lines, and catalogs, then makes one scoped
`albums: sync (N notes)` commit. It runs a post-sync only when it made that
commit. A current run writes and commits nothing and skips post-sync.

Damaged or invalid albums and damaged owner catalogs remain unchanged. Sync
continues with healthy regions, reports each skipped damaged region, and
exits 1 if an album or catalog is damaged or a runtime operation fails. An
unreadable or incomplete source is never treated as an empty folder. In
`bob nightly`, album sync runs directly after `notebooks` and before
`records`; a failed maintenance step does not prevent that final publish.

JSON uses schema version 1. `albums[]` repeats the list/check entry shape;
`catalogs[]` repeats the owner-catalog report. `counts.damaged` counts unsafe
or invalid indexes, and `counts.walk_lines` counts rewritten walk lines.
`findings[]` flattens album and catalog issues, while `changes[]` includes
path, `kind` (`index`, `catalog`, `walk`, `track`), and dry-run diff. `commit`,
`sync`, `warnings[]`, and `io_errors[]` report transaction state; `ok` is
false on damage or runtime failure.

## Album tracks

An album can render every declared value of a `Choices` field as a stored
Markdown page at `<album>/tracks/<field>/<key>.md`. Here `<album>` is the
root album note's filename without `.md`; `<field>` and `<key>` are schema
keys, not display labels. The album's top-level `tracks:` key selects the
Choices fields: absent or `true` includes all of them in schema order.
Each declared choice gets a page, even with no matching records; its label
becomes the page title.

Use `tracks: false` to disable tracks, or `tracks: [status, category]` to
select fields. The list still follows schema order. An unknown or non-Choices
field warns `album_tracks_invalid` and is skipped while valid entries apply;
an invalid `tracks:` shape holds the album's tracks until corrected. Unsafe
choice keys warn `album_track_key_unsafe` and are skipped. Keys must be one
path-safe segment and cannot collide by ASCII case.

`bob albums sync` is the only writer. Track pages are read-only projections:
edit the records in the album, then sync to refresh their tracks. A track has
`parent` linking to the album, `type: "[[track]]"`, an `album` link,
`track_field`, `track_value`, `title`, and one alias made from the album, field,
and choice labels. A described choice also gains `summary:` right after
`title:`, carrying the choice's one-sentence description. Pages written before
this change read as stale, and the next sync adds `parent`. Its walk line
links to the previous and next declared choice and back to the album.
One-value fields link only to the album.

A subtrack lives at `<album>/tracks/<field>/<ancestors…>/<key>.md`, where each
ancestor is a choice key, root first. Its `parent` names the parent track page,
it gains `track_parent` with the parent key, and its alias joins the ancestor
labels with ` › `. Its walk line steps through the sibling ring under the same
parent, and its `↑` climbs to the parent track. Reparenting moves the page and
its descendants in one transaction; directories they empty are pruned. Moving a
page breaks hand-written links to it, so link to records or the album instead.

The `[!track]` callout has three lines: a title containing the record
tally; a sentence describing the selected value (`Every <noun> in <album>
whose <field> is|includes <value>`); and a generated-by sentence directing
edits to the records. When any printed record hides notes, the title line
appends `· N hidden notes` after the tally and before any italic lede
(`> [!track] <tally> · 1 hidden note _<meaning>_`). On an empty track, the membership sentence also teaches
how to assign or capture the value. When the track field is the album's status
grouping field, the tally does not repeat that field's breakdown. Otherwise,
it shows nonempty status groups in declared order. A described choice appends
its definition to the title line in italics (`> [!track] <tally> _<meaning>_`),
followed by a `>` blank line; an empty described track keeps the lede, since
the definition is what helps fill it. Undescribed choices render
byte-identical to today. In Obsidian, Bob Ledger Tools frames the page with
the [Track Card](reference/plugins/track-card.md).

Each matching record appears in album walk order under an H2 with its title;
a [prose album](#story-order-on-generated-pages) uses story order instead.
The meta line links to the source record, then shows non-featured schema
values in schema order and an Added date when available. When the record
hides notes, the meta line appends `· N hidden notes` as plain trailing
text. The track's own
value is omitted; other values in the same list field appear as `also …`.
Choice labels stay plain, links keep aliases, URLs show their host, and
missing required or invalid values carry a warning. The first eligible
featured field appears below as a quote: a scalar Text field without
`suggest`, whose longest value anywhere in the album is at least 80 characters.

The record body follows, with headings nested below the record's H2.
Bob first hides note bullets tagged `#hide` with their indented subtrees
(see [Hidden notes](#hidden-notes)), then removes the record walk line,
redundant title H1, empty `## Notes`, and
legacy `## Source` dump. H1 and H2 headings become H3; H3 through H5 descend
one level; H6 becomes a bold paragraph. Setext headings become ATX headings.
Bob strips block IDs, namespaces footnotes with the record stem, repoints
same-note wikilinks to the record, and changes `[ ]`, `[x]`, and `[X]`
bullets to checkbox symbols. Fenced code stays unchanged. A footnote
referenced only from a hidden note leaves its definition behind in v1.

Track bytes use LF endings, one final newline, and a final
`<!-- bob:track v1 sha256:… -->` trailer. Its SHA-256 is computed over all
preceding bytes after replacing each entire wikilink or embed with `[[]]`.
The render is deterministic and does not include a clock or host name.
Structural `bob records tidy` changes do not make a track's rendered bytes change.
Nesting answer details does, because a track shows the notes of its records; the
next `bob albums sync` writes the new pages.

`bob albums list` and `bob albums check` include a `tracks` object for each
album. Its `state` is `current`, `stale`, `held`, `off`, or `empty`; `selection`
is `default`, `listed`, `off`, or `invalid`. `fields[]` reports each selected
field, its effective `numbered` flag, its track count, its subtrack count, and
whether its outline is held.
`items[]` follows field order, then pre-order within each field, and reports each
page's inclusive member `count`, its direct count, `parent` key or `null`,
`depth`, `ancestors` keys root first, `children` keys in sibling order, the
`current`, `missing`, `stale`, or `edited` state, and `latest` Added date among
its members (or `null` when no member has one). `count`, `latest`, and the
status `breakdown` are inclusive over the page's subtree on scalar outline
fields; list fields keep direct counts. `breakdown` reports the status grouping
field and its nonempty groups, with counts and the number of members needing a
status; it is `null` when no status grouping field applies or the track itself
is for that field. An empty track has a `null` `latest` and an empty
`breakdown.groups` when a status breakdown applies. `counts` summarizes those
states and orphan files. These additive fields are covered by the
`album_subtracks_v1` capability beside `album_tracks_v1`, with numbered pages
and `tracks.fields[].numbered` covered by `album_track_numbers_v1`.

Missing and stale pages, plus obsolete pages whose trailer proves Bob wrote
them, make the album's track state stale and warn `album_tracks_stale`.
Pages classified as `edited` warn `album_track_edited` and are left intact.
To regenerate one, preserve any wanted edits in its source records, delete
the track, then run `bob albums sync`. An unowned Markdown file under `tracks/`
warns `album_track_orphan` and is left alone. Invalid albums and invalid `tracks:`
shapes hold track writes and deletes. Sync plans track creates, updates, and
Bob-owned deletions in the same guarded transaction as indexes, record walks,
and owner catalogs. Each record body and the track-directory membership are
guarded through install, so an intervening edit or new file refuses the plan.
The sync JSON marks these changes with `kind: "track"` and
`action: "create"`, `"update"`, or `"delete"`; `counts.tracks` counts those
changes. Dry-run diffs show an empty side for creates and deletes.

Tracks refresh on nightly sync or a manual `bob albums sync`. Bob Ledger Tools
also requests sync after relevant album or record frontmatter changes and
when opening a track reported as stale or missing in Obsidian. Record body edits
do not trigger immediate refresh. Sync writes only changed projections;
repeating it with unchanged inputs is a no-op. To keep generated pages out of
Obsidian's search and graph, add `/^[^/]+\/tracks\//` under **Settings → Files
and links → Excluded files**.

Print a generated track from its album and source records with `bob ref create`;
see [Track editions](highlights-create.md#track-editions).

### Album subtracks

A choice of a single-value Choices field may name another choice of the same
field as its `parent` (`key: {label, parent}` in block or flow style; a bare
`key: label` stays a root). Records keep their flat key. Declare each child
under its parent. Outlines apply only to single-value fields; a `parent` on a
`list: true` field is invalid. See [Choice outlines](#choice-outlines) for the
schema shape and the `album_choice_parent_invalid` hold.

A subtrack lives at `<album>/tracks/<field>/<ancestor keys…>/<key>.md`. The
parent page keeps today's path and gains a sibling children directory. Identity
is `(album, field, key)`; the path encodes ancestry but never defines it.
Reparenting moves the page and its descendants, which breaks hand-written links
to the old path, so link to records or the album from authored notes, not to a
subtrack.

`bob albums sync` renders every parent track as a chapter, assembled from
source records only — never from child track files. Own records come first,
then each child in sibling order as a section:

```markdown
## 📜 Prompt language (macros)

[[sase_blog_zettel/tracks/section/what/macros|↓ Section]] · 6 zettels · 🌱 6 seed

### Agent Control Flow

[[sase_blog_zettel/agent_control_flow|↗ Zettel]] · 🌱 Seed · Added 2026-11-15
```

The section caption is `↓ <Field label>`. A described child adds its
definition as an italic paragraph directly under the caption:

```markdown
## 📜 Prompt language (macros)

[[sase_blog_zettel/tracks/section/what/macros|↓ Section]] · 6 zettels · 🌱 6 seed

*Prompts as a language: macros, alternations, waits, and deterministic control flow.*
```

An empty child (its whole subtree empty) is a two-line stub: the heading plus
`[[<child path>|↓ <Field>]] · No <plural> yet`, with the lede kept when the
child is described. Own records get no lede. Nested sections recurse the
same way. Undescribed sections render byte-identical to today.

Heading depth `k` is the record's or section's depth below the page (0 = the
page's own records). Past H6, the heading becomes a bold paragraph.

| Element | Level | Number |
| --- | --- | --- |
| Section at depth k ≥ 1 | H(1 + k) | page-local token at its depth (`1.`, `1.1`, `1.1.1`, …) |
| Record heading | H(2 + k) | depth 0 `1.`, `2.`, …; deeper `1.1`, `1.2`, … |
| Record body heading L | H(max(L, 2) + 1 + k) | never numbered |

At k = 0, leaves keep their existing record numbering; parent pages now use
the same top-level sequence for their own records before child sections. The
track's own scalar field is omitted from every record's meta line on the page.

A leaf's `[!track]` callout is unchanged. A parent's tally is inclusive, with
one split segment: `N here, M in subtracks` when both are greater than zero;
`all in subtracks` when N = 0; omitted when M = 0, so a parent whose subtracks
are all empty reads like a leaf with stubs. Its membership sentence ends
`… is <label> or nested under it.` A parent with occupied descendants never
shows the empty-track teaching sentence; an all-empty parent keeps it plus its
stubs.

`[n` / `]n` walk the sibling ring under one parent. `↑`, frontmatter `parent:`,
and `open-parent-note` climb one level (the parent track, or the album for
roots). `[N` / `]N` still jump tracked fields. An invalid outline holds only
that field's tracks. JSON `tracks.items[]` report inclusive `count` plus
`parent`, `depth`, `ancestors`, `children`, and `direct`; `fields[]` report
`numbered`, `subtracks`, and `held`. Upgrade every host so it reports `album_subtracks_v1`
before writing a `parent:` into a vault note.

### Numbered track sections

A Choices field opts its track pages into prose-style section numbers with
`numbered: true` (default off). Flat catalogs stay byte-identical. Upgrade
every host so it reports `album_track_numbers_v1` before writing `numbered:`
into a vault album.

On a numbered page, `bob albums sync` numbers every generated outline
heading: subtrack sections and member records. Record-body headings
(`### Notes`, projected through demotion) are never numbered. Counters are
page-local and restart on every stored page. A parent chapter's own records
take `1.`, `2.`, … first; child sections continue that counter in outline
declaration order, including empty stubs. Under a section, its records and
then its grandchild sections share one document-order counter (`1.1`, `1.2`,
…). A leaf page numbers its own records as depth-1 sections (`1.`, `2.`,
`3.`). Numbers use prose's token grammar (`1.`, `1.1`, `1.1.1`), written
`{hashes} {number} {title}` with the number before any emoji (`## 1. 📜 Prompt
language (macros)`). Past-H6 headings become bold paragraphs, unnumbered and
consuming no number.

Every numbered page emits `section_numbers: true` in frontmatter immediately
before `aliases:`, after `title:` and the optional `summary:`. Pages of other
fields omit it. Titles are never rewritten except for a one-backslash token
escape: any generated outline heading title whose leading text matches the
section-number grammar gets a backslash before the token's first `.`
(`1. Introduction` → `1\. Introduction`, `1.5 million users` → `1\.5 million
users`), so the plugin's strip-once still recovers the exact source title.
Titles such as `9`, `30 Burger`, `787 Coffee`, and `2024 taxes` never match and
are never touched. Unnumbered pages are never escaped.

```markdown
## 1. Breadth and Depth

## 2. 📜 Prompt language (macros)

[[sase_blog_zettel/tracks/section/what/macros|↓ Section]] · 6 zettels · 🌱 6 seed

### 2.1 Agent Control Flow
```

Do not link into generated headings: numbers are page-local and a re-sync can
renumber them. Link to the source record or the album instead.

Enable numbering from the Schema Card after every host upgrades:

1. Confirm the plugin phases are deployed (`bob plugins sync` ran).
2. Confirm athena, apollo, and hypnos each report `album_track_numbers_v1` in
   `bob albums list -f json` capabilities.
3. Open the `sase_blog_zettel` Schema Card (`=`), select the `section` field,
   and press `n` (or tick **Number track sections** in its field stage). The
   card dry-runs the `field.set` op first: review the listed track pages,
   including any pages it reports holding because they were edited by hand,
   then save. Section numbers follow title order unless the field also groups
   the walk. On a [prose album](#story-order-on-generated-pages) they follow
   the story.
4. As a fallback, add `numbered: true` under `record.fields.section` in the
   `sase_blog_zettel` album note in YAML, then preview with
   `bob albums sync -d`. Expect only the `section` field's pages to change,
   all as `stale` rewrites and none `edited`. Then run the guarded
   `bob albums sync`.

### Tidying album titles

`bob albums tidy [STEM]` moves each root album's title into a bob-owned
frontmatter `title` key so the album card can be its only visible title:

```sh
bob albums tidy
bob albums tidy eat
bob albums tidy -a
```

An album without `title` gains `title: <its current title>` after `type`
(else after `parent`, else first): the first H1 before a bullet or `##`,
else the first alias, else the humanized stem. Every reader already shows
that title, so walk lines, `[!records]` indexes, and `[!albums]` catalogs
do not change. Tidy then removes the first body H1 when it is the first
body content outside fenced code and equals the title exactly, with the
blank lines after it. It keeps and reports a differing H1 (including one
with wikilinks or emphasis), an H1 that is not the first body content, a
later H1, and an H1 inside fenced code. An unusable `title`, duplicate
frontmatter keys, or a missing closing `---` leave the album unchanged and
add a warning. A second run plans nothing. `STEM` is an exact root album
stem; an unknown stem exits 2 before any lock.

Without `-a/--apply`, the run is a dry run: it prints unified diffs and
takes no lock, writes nothing, runs no Git, and does no sync. `-a` takes the
shared maintenance lock, pre-syncs, replans, guards each album by its full
preimage, verifies that each rewritten album keeps its planned title and
plans no further change, makes one scoped `albums: tidy (N notes)` commit,
and post-syncs only when it committed. A no-op writes nothing and skips
post-sync. `bob nightly` never runs album tidy.

JSON uses schema version 1 with `command: "tidy"`, `dry_run`,
`counts {scanned, changed, title_added, h1_removed, h1_kept}`, `changes[]`
(`path`, `title`, `title_added`, `h1_removed`, `h1_kept_reason`, plus
`diff` on dry runs), `kept_h1[]` (`path`, `reason`), `commit`, `sync`,
`warnings[]`, `io_errors[]`, and `error` on failure.

An older bob reads album titles only from the H1. If it runs
`bob albums sync` after tidy removes an H1, it rewrites walk lines and
catalog rows to the humanized stem. Apply tidy only once every host that
runs album sync has this bob; albums created by this bob already have no
H1.

### Tidying record Notes

In the album that [`questions.album`](questions.md#the-switch) names, tidy moves
answer details beneath their `Answers [[…]]` bullet, where
[filing](questions.md#the-record) writes them now. An older bob wrote each one
as a first-level bullet beside it.

- Only the unbroken run of bullets right below the `Answers` bullet can move.
  The run ends at the first bullet that is not a detail, or at any other text.
- A bullet moves only when all of it, with its lead and the rows beneath it, is
  exactly what that bob wrote for a detail that is still on the task. Edited
  bullets and your own notes stay where they are.
- The record's `Answers` link must lead to a question, live or in the `done/`
  archive, whose one answer is filed as this very record. Otherwise, or when
  question tasks are off or their config is broken, tidy skips this rule and
  applies the others.
- The answer's time and name move up to the `Answers` bullet, and the details
  drop them, when every moved detail has them, nothing was beneath that bullet
  before, and its old time is the minute in `created`. Otherwise each bullet
  keeps its own lead, so no time and no author is lost.

In albums with `dated_notes: true`, tidy restamps valid date-colon leads on
first-level `- ` bullets inside `## Notes` sections as
`*YYYY-MM-DD HH:MM* — body`. A date without a time gets `00:00`. Invalid dates,
blank bodies, nested bullets, continuation lines, other sections, fenced code,
and albums without `dated_notes: true` stay unchanged. Tidy never invents a
date, and it never signs: a signed lead can move up with its answer, as above,
but it always names the same agent.

An empty `## Notes` section holds only blank lines between its heading and the
next level-1 or level-2 heading (or EOF). Any other content keeps the section:
bullets, prose, a `###` subheading, `%%` or HTML comments, a fence, or a block
id. A redundant H1 is the first non-blank body line outside fenced code when
it is a level-1 heading whose text equals the frontmatter `title` exactly. A
differing H1, an H1 that is not the first body content, and any later H1 are
kept. The H1 probe skips the album's walk line and nav-like `↑` lines, so an
H1 directly below the walk line is still redundant and is stripped, leaving
`---␤␤<walk>␤␤## Notes…`. Tidy never inserts, rewrites, or removes walk
lines, and the blank-body collapse never fires while a walk line exists.
`bob records tidy [TYPE]` nests the details of filed answers, restamps
date-colon notes in dated albums, removes every empty `## Notes` section, and
removes every redundant H1 from record bodies in one pass:

```sh
bob records tidy -d
bob records tidy eat -d
bob records tidy -f json
```

`TYPE` accepts a noun or album stem, as `bob records check` does; an unknown
`TYPE` exits 2. Without `TYPE`, every album is processed. Only direct Markdown
children of album folders count, and only when their frontmatter type is
`record` or the album's legacy noun type. Notes outside album folders, album
declarations, and non-record notes in the folder are never touched. Unreadable
notes are skipped and reported in `io_errors[]`.

`-d/--dry-run` prints unified diffs without taking the maintenance lock,
writing files, running Git, or syncing the vault. A real run takes the shared
maintenance lock, pre-syncs, guards each rewritten note by its full preimage
(and the task note that nested details were matched with), verifies that no
rewritten note keeps a flat answer detail, an empty Notes section, a redundant
H1, or a date-colon note, makes one scoped `records: tidy (N notes)` commit when
any note changed, and post-syncs only when it committed. A no-op writes and
commits nothing and skips post-sync. A preimage race fails the transaction
with nothing written and exits 1.

JSON uses schema version 1 with `command: "tidy"`,
`counts {scanned, changed, answers_nested, notes_restamped, h1_removed,
h1_kept}`, `changes[]` (`path`, `answers_nested`, `notes_removed`,
`notes_restamped`, `h1_removed`, `h1_kept_reason`, plus `diff` on dry runs),
`kept_h1[]` (`path`, `reason` for every H1 left in place),
`commit`, `sync`, `warnings[]`, and `io_errors[]`. `ok` is false on runtime
or guard failure. `answers_nested` counts the direct details that moved. Human
output reports it when it is not zero, reports the number of notes restamped,
names what changed in each note, and lists kept H1s with their reasons. `bob nightly` runs the lock-free tidy core after `albums` and before
the final `vault-sync`; a failure never stops that final publish.

Human `list` groups albums by root with root hues, record and group counts,
freshness (`today` / `Nd` / `Nw`, using `BOB_NOW` when set), and `!N` / `~N`
issue markers. Vault-root albums print under the vault root's display label
(`Root` by default) rather than under `"invalid / unowned"`. With `-a/--area`,
that group shows each matching slice with `🌳 <ROOT>` (`🌳 ROOT` by default)
plus `N in <Area> / M`. Invalid or unowned
albums get a visible group. Human `check`
groups findings by album path and ends with an album, record, error, and
warning summary.

List and check share one JSON envelope (`schema_version: 1`). Albums are
ordered by path. `parent` is the parent stem. `ok` is false when error
findings exist or runtime I/O failed. Each album carries `noun`, `label`,
`plural`, the additive display `singular`, `root_album` (true when
`parent_kind` is `"root"`), authored `walk_by` (the YAML field name, `null`
when absent or `walk_by: false`), `walk_by_effective` (the field the walk
actually uses, or `null`), `walk_by_origin` (`"authored"`, `"root_default"`,
`"disabled"`, or `"none"`), `index_group_by` (the effective heading field or
`null`; always `null` for an index headed by its roots), `needs_area`,
`slices[]`, and the `walk` object (`state`, `total`,
`counts: {current, missing, stale, damaged}`, `order: [stem…]`, `groups`,
and empty order/groups when held). Group entries contain the stored choice
`value` (a root group's is its link, `"[[bob]]"`, and the trailing needs group's
is null), display `label`, `count`, and the
first record as `head: {stem, path, title}`. Flat walks have no groups.
`slices[]` is empty on a non-root album. On a root album each occupied area
is `{area_path, area_stem, area_title, count, last_record, lead, first_record_path}`
with `count > 0`, `lead` scoped to that slice (`{value, label, count, peek}`),
and `first_record_path` in effective walk order. Direct area only: no ancestor
roll-up, and `sum(slice.count) + needs_area == records`. An album with a
[`root` field](#root-fields) counts each record under the nearest area at or
above its root.

When a listed album has a `root` field, the top level carries `roots[]`: every
open root a new record can take, in root order, as
`{link, note, title, kind, area}`. `kind` is `area` or `project`, and `area` is
the title of the root's nearest area, or `null`. The key is absent otherwise. The
top level also carries `capabilities: ["record_values_v1", "record_walk_v1",
  "record_walk_groups_v1", "album_tracks_v1", "album_subtracks_v1",
  "album_choice_descriptions_v1", "album_field_descriptions_v1",
  "album_track_numbers_v1", "record_batch_v1", "album_choice_rules_v1",
  "album_area_field_v1", "root_albums_v1", "album_root_field_v1",
  "prose_albums_v1", "prose_align_v1"]`. Clients use
  `record_walk_groups_v1` for grouped-walk controls,
  `album_choice_descriptions_v1` to author choice descriptions,
  `album_field_descriptions_v1` for field descriptions plus missing-field
  warnings, `album_track_numbers_v1` for numbered track sections,
  `record_batch_v1` to update [several records at once](#updating-several-records-at-once),
  `album_choice_rules_v1` for [choice-field rules](#choice-field-rules),
  `album_area_field_v1` for `values: area`,
  `root_albums_v1` for [root albums](#root-albums) and `slices[]`,
  `album_root_field_v1` for `values: root` and `roots[]`,
  `prose_albums_v1` for the [`prose` object](#the-prose-object), and
  `prose_align_v1` for [`bob prose align`](#aligning-sections-with-headings);
  readers decode a `description` when present. See
[JSON outputs](reference/json-capture.md#album-reports).

Each album's ordered `fields[]` includes its label, kind, flags, typed default
when set, optional numeric `min`/`max`, optional `description`, the 1-based
source `line`, and `filled` record count. Choice entries add `count`, counting
each record once even when its raw value is invalid elsewhere in the schema,
and omit `description` when the choice is undescribed. `dated_notes`, `legacy`, and
`schema_fingerprint` are `null` when the album schema cannot be parsed;
otherwise `legacy` preserves order and the fingerprint is `sha256:` plus 64
lowercase hexadecimal digits. The fingerprint hashes the parsed schema's
semantic content: noun, label, resolved plural, dated-note flag, ordered legacy
patterns, ordered fields and choices with every attribute (including `rules`
and `always_sets` when present), the authored `walk_by` selection, and the
`prose:` block. YAML formatting and source lines do not affect it. An unset
`walk_by` or `prose` retains the original fingerprint. `walk_by: false`
(`Disabled`) binds distinctly from an absent key. `bob records show -f json` uses
the same field shape, with `line: null` when an album schema is unavailable.

### Creating an album

`bob albums create PARENT STEM -n NOUN -s SUMMARY` writes a new album note
at the vault root with its starter `<stem>.base` and every affected owner
catalog row, in one guarded write and one scoped `albums: create <stem>.md`
commit. `PARENT` names an area or project of any status (stem or
path-qualified when ambiguous), or `root` for a [root album](#root-albums);
`STEM` is lower-cased to a vault-root
capture route and names `<stem>.md`, `<stem>.base`, and the future
`<stem>/` record folder. `-n` follows the record noun rule (`album` and
`record` join the reserved built-in note types); `-s` is required and one
line, warning past 140 characters. The title defaults to the humanized stem
and the label to the noun-derived label; `-t`, `-l`, and `-e` take single
lines.

```sh
bob albums create body eat -n restaurant -s 'Places to eat around here.'
bob albums create root podcasts -n podcast -s 'Shows.'
```

The new note carries canonical frontmatter (`parent`, `type`, `title`,
`summary`, optional `emoji`, `created`, then `record:` with `noun` and
`label`), no H1, an intro teaching `Name @<stem>/` and linking
`<stem>.base`, and the empty-state records index. `-d` prints the new-file and catalog diffs
without locks, writes, Git, or sync. Validation and refusals exit 2
(unknown or cyclic parents, existing destinations, claimed stems or nouns,
an existing record folder even when empty, or a damaged affected catalog).
Runtime failures exit 1. A damaged catalog refuses the whole creation. `-o`
opens the album in Obsidian only after a committed creation; an opener
failure warns without rolling back. Human success ends with a paste-ready nested
`fields:` example and a `bob albums check` hint; JSON follows the
notebook-style envelope with the created `album` identity, `changed`,
`changes`, `catalogs`, and `findings`. The created album is ready for record
creation; its index and affected owner catalogs are already synchronized.
Passing the configured vault root stem (for example `bob albums create root <stem>`
with the default setting) resolves strictly to the top-level vault root file,
scaffolds a required scalar `area: { values: area }` field whose description
is `The life area this record belongs to.`, writes `parent: "[[<root_file>]]"`, and
writes no catalog rows on the vault root.

Destination checks for `<stem>.md` and `<stem>.base` ignore case and include
directories and dangling symlinks.

A broken album refuses only its own route and stays visible; other albums and
notebook catalogs keep working. Each album's failure is isolated per route:
`album_schema_invalid` names the file, 1-based line, and key path, and
discovery failures surface as explicit `record_discovery_incomplete`
diagnostics.
Membership is structural in the immediate album-folder scope: direct children
count even when invalid or when the schema is broken, nested descendants
report `record_outside_album`, and `record_parent_mismatch`,
`record_checkbox`, and `record_outside_album` join the existing field errors.
`bob records list` and `check` report `source: "album"` and album identity;
human success output names the album and owner. A partial vault scan keeps
readable partial results but fails inventory checks; a healthy selected album
is never blocked solely on unrelated failures.

### Root albums

A **root album** hangs from the [vault root](reference/vault-format.md#vault-root):
its `parent` resolves strictly to the exact top-level vault root file (never a
nested namesake). That parent is
allowed if and only if the schema files its records by exactly one field: `area`
with `values: area`, or [`root`](#root-fields) with `values: root`. The field is
scalar, `required: true`, and `list: false`, with no `default:`. An album with
neither is `album_root_needs_area`. Declaring `values: area` on a non-root album
is `album_area_needs_root`. The `area` field is locked while the parent is
the vault root: `field.remove`, making it optional, or `list: true` refuses
`root_album_area_locked`.

`area` values are canonical quoted wikilinks (`"[[dev]]"`). They must
resolve to a live Area note that is not an inbox (`inbox`, `mac_inbox`,
`gkeep_inbox`, and other `*_inbox` notes). Inbox targets refuse
`record_area_inbox_forbidden`; a project or other non-area refuses with
`<stem> is a <kind> — pick an area`. `default:` on an area field is invalid.

The vault root stores no `## Albums` callout and no separate Albums cabinet. The
Root Card's derived Branches cabinet lists the album automatically. Area
notes keep only structurally owned albums in stored `[!albums]` callouts.
`bob albums list -f json` emits per-area `slices[]`; Area Cards paint
`🌳 <ROOT>` slice rows at render time whenever `slice.count > 0`, including
areas with zero owned albums, without writing to those notes. See
[Areas](areas.md#root-album-slices).

An omitted `walk_by` on a root album walks by its `area` or `root` field
(`walk_by_origin: "root_default"`) without writing `walk_by` to YAML.
`walk_by: false` opts out to flat title order (`walk_by_origin: "disabled"`). `tracks:` stays
Choices-only: root albums do not mint `<album>/tracks/area/<area>.md` pages.

#### Root fields

A root album whose records come from tasks can file them by **root** instead of
`area`. The value is the area or project that groups the work: the task's
[root parent](pomodoro-homes.md#r2-root-parent).

```yaml
root:
  label: Root
  description: The area or root project this question belongs to.
  values: root
  required: true
```

| Rule | Behavior |
| --- | --- |
| Shape | The key is `root`. It holds one required link and has no default. |
| Accepted | An area that is not an inbox, or a project that is its own root parent, open or closed. |
| Refused | Inboxes (`record_root_inbox_forbidden`), missing or ambiguous notes (`record_root_missing`), and the vault root and every other note (`record_root_invalid`). |
| A sub-project | Refused when written (`record_root_not_root`); the message names the root to use. On a stored record it is only a warning, because a project can move later. Sending the stored value back unchanged is not a new write. |
| Offered in menus | Open roots only, in root order. |
| Neither `area` nor `root` | `album_root_needs_area`, with a message that names both choices. |
| Both, or a second root field | `album_root_field_conflict`, also from `field.add`. Only the kind counts: `root: {values: link}` is an ordinary link. |
| `values: root` on another album | `album_root_field_needs_root`. |
| Removing or loosening it | `field.remove`, making it optional, `list: true`, or a `default` refuses `root_album_root_locked`. |

**Root order** lists areas in [outline order](areas.md), each followed by the root
projects whose nearest area it is, by title. Projects with no area come last.

That order drives everything Bob generates for the album. Nothing extra is
stored, so moving or renaming a project changes these the next time
`bob albums sync` runs:

- **Walk.** Records go by root, then by title. `walk_by: root` says the same
  thing in YAML, and `walk_by: false` walks by title alone.
- **Index.** When no choices field heads the index, the roots do, and the tally
  counts them. A closed project keeps its group. `index_group_by` still takes
  choices fields only.
- **Area Cards.** Each record counts in the slice of the nearest area at or above
  its root.
- **Printed albums.** An [album edition](highlights-create.md#album-editions) uses
  the same groups.

A record filed under a project that has since moved below another one counts for
the root above it. When no root can be found, for example because the note was
deleted, the record goes last under `⚠️ Needs root`.

`bob albums create root <stem>` still scaffolds `area`. An older bob rejects
`values: root` and holds the album, so upgrade every host before writing it into a
vault album.

### Updating an album schema

`bob albums update STEM [-i FILE]` applies one ordered JSON envelope to one
root album: it validates ordered schema edits, preserves unrelated bytes,
rebuilds the generated `[!records]` index, replans affected walk lines in the
same transaction, and returns
safe inverse operations for Undo. `STEM` selects one root album note, never a
record noun fallback or an arbitrary path; confinement and symlink safety are
enforced. `-i -` reads stdin, and omitted `-i` has the same meaning. Options
stay alphabetical (`-b`, `-d`, `-f`, `-i`). The Schema Card owns this command;
the command catalog excludes it.

```sh
bob albums update eat -i envelope.json
cat envelope.json | bob albums update eat
bob albums update eat -d -i envelope.json
```

The envelope is one JSON document with `schema_version: 1`, the semantic
`expect` fingerprint (`sha256:…` from `bob albums list`), and the ordered
`ops` array. Unknown versions, keys, operations, duplicate keys, and wrong
types refuse with structured diagnostics. Parsing happens once; labels, JSON,
and YAML are never interpolated into shell commands. An empty `ops` array is
a valid no-op.

```json
{
  "schema_version": 1,
  "expect": "sha256:…",
  "ops": [
    { "op": "choice.add", "field": "status", "label": "Regular", "emoji": "🔁", "description": "Used for an ordinary repeat.", "position": 2 },
    { "op": "choice.add", "field": "section", "label": "Macros", "parent": "what", "description": null },
    { "op": "choice.set", "field": "section", "value": "macros", "set": { "parent": "how", "description": "A section for reusable code." } },
    { "op": "field.set", "field": "section", "set": { "numbered": true } }
  ]
}
```

To group record walks by a single-value choices field, or by the scalar
`area` or `root` field of a [root album](#root-albums), use
`{ "op": "walk_by.set", "field": "section" }`. Unset the selection with
`{ "op": "walk_by.set", "field": null }` (absent: ordinary albums walk
flat; root albums regain the automatic `area` or `root` walk). Disable grouping with
`{ "op": "walk_by.set", "field": false }` (`walk_by: false` in YAML).
`walk_by: true` is invalid (`album_walk_by_invalid`). The field must already
be declared and eligible. Changing the selection or the selected field's outline
pre-order replans only walk lines that differ; an outline-neutral declared
move (a tidy) replans nothing. The preview lists these file changes and
the returned inverse restores the previous choice and top-level YAML span.

To bind a [prose album](#binding-an-album), use
`{ "op": "prose.set", "note": "[[why_i_built_it]]" }`, and unbind it with
`{ "op": "prose.set", "note": null }`.

Positions are zero-based. For moves, the selected entry is removed before
indexing the remaining list; 0 prepends and the length appends. Adds default
to append. Out-of-range positions refuse. Stable keys identify targets
throughout a multi-op envelope, so an op can target a key an earlier op
created. Failure at any point refuses the whole envelope. Field keys derive
from labels with `normalize_stem` and enforce the schema identifier rules;
empty, invalid, reserved, or colliding derived keys refuse with a helpful
diagnostic instead of silent suffixing. Choices keep the schema's existing
choice-key rules. Every derived key returns indexed by op position.
`set`/`unset` cannot name the same attribute; absent means unchanged and
`unset` removes its YAML key. False, zero, empty strings, and empty lists stay
distinct from absent and are accepted only when the validator accepts them.
Null is not an implicit unset for ordinary `field.set` properties; `parent:
null` clears a choice parent, `choice.set` `description: null` removes a
choice description, and `field.add` `description: null` adds an undescribed
field. Display label and emoji split/combine with the albums output
convention, preserving unchanged combined labels.

| Operation | Inputs and behavior |
| --------- | ------------------- |
| `album.set` | `set` object with label, plural, dated_notes; optional `unset` array restoring the parser's absent/default state. Noun and legacy are not editable here. |
| `walk_by.set` | Required `field`: a declared single-value choices field, the scalar `area` or `root` field of a root album, `false` to disable grouping, or `null` to unset. Changes walk grouping and replans differing walk lines in the same transaction; the inverse restores the prior selection and authored top-level YAML span. |
| `prose.set` | Required `note`: a quoted link to one prose note, or `null` to unbind. Optional `section_field` (a field key) and `sections` (choice to `preamble` or heading words): omitted keeps the current value, and `null` goes back to the default. Neither is allowed with `note: null`. [Binding](#binding-an-album) also adds missing beat fields and choices in the same write; the inverse removes the ones still unused. |
| `field.add` | label; optional kind (default text), list, suggest, and position; required field `description` (one sentence or explicit `null`). A missing `description` key refuses with `field_description_required`: one sentence saying what belongs in a `{noun}`'s `{label}` and how to decide it, or `null` to add it undescribed. Kind `area` is valid only on a root album (`album_area_needs_root` otherwise) that has no [root field](#root-fields) (`album_root_field_conflict`). Kind `root` always refuses: a root album already has its one `area` or `root` field, and other albums refuse with `album_root_field_needs_root`. Choices-kind additions supply a nonempty ordered `choices` array of label/emoji objects with a required `description` (string or explicit `null`); each may name `parent` and optional `rules`. Optional `always_sets` names target fields that every choice must `set`. A missing choice description refuses with `choice_description_required`. Field description is checked before the field's choices. A new field is optional; a later `field.set` may make it required. |
| `field.set` | field key plus `set` for label, required, suggest, default, min, max, description, numbered, and `always_sets`, with optional `unset` property-name array (including `description`, `numbered`, and `always_sets`). Description strings are trimmed, must be nonblank and one line, and may exceed 140 characters with a report warning. `numbered` is a bool and is valid only on Choices fields. `always_sets: null` or an empty list clears the key. Key, kind, list, and choices are not mutable through this op. `field.add` does not take `numbered`. Turning an outlined field into a list refuses `choice_parent_list_field`. Other list-shape changes refuse `list_change_prohibited`. |
| `field.move` | field key and position. |
| `field.remove` | field key; allowed only when the complete scan proves filled = 0 and no retained explicit index reference names it. Its inverse `field.add` restores the field description directly, using `description: null` when the field was undescribed. |
| `choice.add` | field key, label, optional emoji, required description (string or explicit `null`), optional `parent` choice key, optional `rules`, and position. The field must already be choices-kind. A missing `description` key refuses with `choice_description_required`: one sentence saying what makes the choice and how it differs from its neighbours, or `null` to add it undescribed. A described or parented add writes a block mapping with `label` and each supplied `parent` or `description`. `rules: null` / unset clears rules. |
| `choice.set` | field key, stored choice value, and `set` containing label, emoji, description, parent, and/or `rules`. Omitted components retain their prior value; empty emoji removes the icon; `description: null` removes the description line; `parent: null` clears the parent while keeping every other mapping key; `rules: null` clears rules. An entry compacts to a string only when `label` is its sole remaining key. Setting `parent` keeps the entry's declared slot, so pair it with `choice.move` calls that keep declared order in outline pre-order (children directly under their parents). |
| `choice.move` | field key, stored choice value, and position. Positions index the field's declared YAML list, not the painted outline. Mapping-form entries move as whole YAML values. |
| `choice.remove` | field key and stored choice value; allowed only with count = 0, no children, and a valid remaining schema. A choice with children refuses `choice_has_children` even at zero records; the message names the children. The inverse of a parented leaf restores `parent` at the prior slot. |

Required, bounds, and default changes report newly invalid records without
silently changing them or refusing a valid schema just because existing
records now have findings. Counts include all immediate Markdown members,
including readable invalid records and list values, not only healthy rows;
per-op effects stay distinct from already invalid rows, and multiple edits to
the same field in one ordered envelope count each transition. URL, numeric
bounds, list, and default kinds validate through the shared schema parser. A
scan that cannot prove completeness refuses. Prohibited intent refuses
explicitly with its target and complete-scan usage count plus an
`edit in YAML (y)` hint: field/choice key rename, kind/list-shape change,
merge, noun change, and used removal. Typed errors carry `field`/`choice`,
`key_path` where applicable, and `affected`. Outline refusals use
`choice_has_children` (child count in `affected`, children named in the
message), `choice_parent_invalid` (unknown parent, self, a descendant that
would form a cycle, a list field, or depth greater than 16), and
`choice_parent_list_field`. `prose.set` refuses with the matching
[finding code](#prose-findings), or with `prose_contract_conflict` when the album
already uses a beat field's name for another kind. Removing what a bound album
needs refuses with `prose_contract_locked`. Description edits trim surrounding and
repeated whitespace; blank text refuses with `choice_description_blank`, and any
newline refuses with `choice_description_multiline`. Descriptions over 140
characters still write and surface as album-report warnings. A removed field named by
`index_by`, `index_group_by`, or `index_facets` refuses rather than changing
those top-level bytes (the `index_group_by` refusal carries `key_path`
`index_group_by`). The index chooses its group field independently (preferring
`status` choices, otherwise the first choices field) unless `index_group_by`
overrides its headings; `walk_by` explicitly chooses the walk's field and does
not change index order or grouping. There is no `index_group_by` update op:
edit the key in YAML. A selected walk field
cannot be removed until `walk_by` is unset. Reordering its choices replans the
walk; unrelated schema edits do not. A cross-album storage clash names the
conflicting key and album paths.

Dry run previews the entire intended edit, including index and walk diffs, and
performs no record-file writes. It takes no lock, performs no Git or sync
commands, and writes no vault or cache files. A net semantic no-op — an empty
envelope or a batch restoring exactly its initial schema and order — returns
original bytes and no edit before any canonical emission or index repair,
comparing ordered raw schema and presence state rather than emitted bytes;
explicit absent-versus-false/unset stays distinct. Real no-op apply takes no
lock, invokes no sync, and makes no commit, even under a held lock with an
unavailable remote and even for nonempty cancelling batches, and never repairs
a stale or damaged index. Atomic batches may temporarily empty a choices
mapping when later ops make the final schema valid; usage safety still refuses
at the removal, and final schema validation stays mandatory. A changed apply takes the shared vault lock,
pre-syncs, replans fresh with the original `expect` (preflight bytes are never
applied after pre-sync), then installs one album-note edit and makes one
scoped `albums: update <stem>.md (<short op summary>)` commit — a count
summary for multi-op envelopes. One envelope is one gesture and one commit.
The album and each changed walk line are included; owner catalogs and Base
files stay byte-identical. The post-install verifier checks the actual schema,
regenerated index, and any replanned walk; verification or commit failure
rolls back safely. Typed semantic
failure details survive the transaction path.

JSON uses schema version 1 for dry run, apply, no-op, and refusals alike:
`ok`, `command: "update"`, `dry_run`, album `stem`/`path`, `changed`,
before/after fingerprints, ordered per-op results, derived keys, the complete
scan consequence, `group_before`/`group_after`, changed-file diffs,
`inverse_ops`, `commit`, `sync`, `warnings`, a nullable typed `error`, and
`tracks`. `tracks` is `null` when the envelope does not change any tracked
field's choice outline; otherwise it is an array of per-field objects. Each
object names `field`, `choices[]` (`key`, `before`, `after` breadcrumb label
arrays; a created choice keeps an empty `before`), `moves[]` (`key`, `from`,
`to` vault-relative paths for the choice and every descendant), and `rewrites`
(the other track pages whose bytes change: the leaf's own ancestors, the
walk-line neighbours whose arms move, the subtree pages that embed the
change, and every page of a tracked nested field when its `numbered` flag
changes). A page is listed exactly when its planned bytes differ; sibling and
branch pages whose bytes are identical stay out. Fields the album's `tracks:`
selection omits mint no entry, and keys sync would skip as path-unsafe mint
no page. Paths use the nested `<stem>/tracks/<field>/<ancestors…>/<key>.md`
shape. This preview is the Schema Card's confirmation text. Track pages
themselves stay Bob-owned projections written only by `bob albums sync`.
Per-op entries carry `index`, `op`, `summary`, `derived_key`, `filled`/`count`,
and `newly_invalid`. A `prose.set` entry also carries `scaffolded[]`: one
`{field, choice, label}` per addition, in the order added, with `choice: null` for
a whole field. Error codes stay stable and carry `op_index`, `field` /
`choice`, `path` / `line` / `key_path`, `affected`, and a source-mode hint
where applicable. Exit 0 for success and no-op (including saved-local sync
warnings), 2 for invalid requests or semantic refusals, 1 for runtime, lock,
or transaction failures. JSON stdout stays one parseable document.

Undo of a removed unused field or choice retains its original stored key even
when it differs from its current label, along with ordering, absent keys,
explicit false, typed defaults and bounds, comments, quoting, BOM, and
LF/CRLF. Optional restoration metadata on inverse add operations carries that
identity: `field.add` accepts `restore_key` and `restore_values` (stored
choice keys in declaration order when they differ from their labels),
`choice.add` accepts `restore_value`. Each only creates an absent key, goes
through collision and schema validation, and cannot rename an existing key.
Required, default, bounds, absent label, explicit suggest-false, and authored
`numbered` return through ordinary inverse `field.set` operations after the
optional field has been re-added. Normal inverse ops restore semantics and order; narrowly
scoped `restore.spans` entries preserve original quoting, comments, or absent
keys with exact current (`expected`) and prior bytes (or null for an absent
key) under schema key paths below `record`. Restoration of an absent entry is
checked against its server-resolved path, indentation, and expected absence.
`walk_by` and `prose` restorations may also name the original top-level slot with
optional `after`/`before` neighbor keys (a string or null); omitted locators insert
at the frontmatter close, matching earlier envelopes. A `prose.set` restoration may
also cover `record` or `record.fields` whole, when scaffolding had to rewrite inline
YAML as a block. Its `restore_absent` names the additions to take back, such as
`["status.to_write", "role"]`. It is for Undo only: it adds nothing, and it keeps
any named entry that is in use by then and says why in `summary`.
The final restored model agrees with the independently validated semantic
inverse, including meaningful order. Paths resolve on the server; no offsets
are trusted. Tampered or stale restoration cannot change noun, kind,
unrelated fields, or invalid schemas. Undo rechecks usage, collisions,
fingerprint, and schema rules. The exact Undo
request replays the returned `inverse_ops` with the returned `after`
fingerprint as its new `expect`:

```json
{ "schema_version": 1, "expect": "<after_fingerprint>", "ops": "<inverse_ops>" }
```

A post-sync failure keeps success and local-commit evidence with
`saved locally; sync failed` guidance; the recovery action is
`bob vault-sync`, never replaying the ops.

## Record walk

Every record note carries one bob-maintained walk line as its first body
line. It links the record to the previous and next records in its album, so
`[n` / `]n` can follow the album ring with no key changes:

An album may declare `walk_by: section` at the frontmatter top level, beside
`index_by` and `index_facets`. The value must name a declared `Choices` field
with `list: false`, or the scalar `area` or `root` field of a
[root album](#root-albums).
`walk_by: false` disables grouping (flat title order). An omitted `walk_by`
on a root album walks by that field without writing the key. Invalid or
ineligible values produce a finding and use flat title order. A field with a
valid outline uses pre-order for both the walk and any `[!records]` grouping
that names it. The generated index keeps its independent group field and
ordering unless `index_group_by` names its heading field. For an outline
album, pair `walk_by: section` with `index_group_by: section` so index
records follow the same outline pre-order as `]n`. `index_group_by` still
requires a single-value `Choices` field.

```markdown
---
parent: "[[eat]]"
type: "[[record]]"
title: "Ramen Nagi"
---

[[eat/pho|‹ Pho House]] · [[eat|↑ Eat]] · [[eat/ramen_ya|Ramen Ya ›]]

## Notes
```

A single-record album carries only `[[eat|↑ Eat]]`, with no arms. No count
is ever written into Markdown: `N of M` is painted live by the plugin rail
and the `n` links footer, never stored.

In Obsidian, the [Record Card reference](reference/plugins/record-card.md#record-walk-rail)
shows the rendered rail, and the [navigation hotkeys reference](reference/plugins/bob-navigation-hotkeys.md#bracket-repeat)
documents `[n` / `]n` and the missing-record guard.

- **Order and membership.** Members are the immediate Markdown children of
  the album folder, including readable members whose YAML is invalid. Nested
  files, non-Markdown files, `.base` files, and the album note are excluded.
  Without `walk_by` (and without a root album's default walk), order is the
  album-wide `title_order` the `[!records]` index uses (lowercase title, then
  vault-relative slash path, Unicode scalar order). With `walk_by: <field>`,
  records are grouped by that field's declared choice order when flat, or
  outline pre-order when it has a valid nested outline, then ordered by the
  same title/path rule within each choice. A scalar `area` walk groups by
  canonical AreaGraph outline pre-order, omitting empty areas, placing
  unresolved or missing links last under `⚠️ Needs area`, and sorting by
  title then path inside each area. A scalar `root` walk does the same in
  [root order](#root-fields), with `⚠️ Needs root` last. Empty choice groups are skipped. Missing,
  blank, malformed, list-shaped, or undeclared values form one trailing
  `⚠️ Needs <field>` group (`⚠️ Needs a status` for `status`). An invalid or
  ineligible declaration reports a finding and falls back to flat title
  order; an invalid outline holds only that field's tracks and keeps its walk
  in today's flat declared order. These fallbacks do not damage walk lines.
  Walk grouping is independent of the generated index's grouping and order,
  except that `index_group_by` naming the same field gives the index that
  group and member order. A [prose album](#prose-albums) keeps this walk:
  its index and tracks follow the story, its walk lines don't.
  Every member appears once. The ring wraps at both ends; `M = 1` has no arms
  and `M = 2` points both arms at the other record.
- **Bytes.** The canonical line for `M >= 2` is
  `[[<album>/<prev>|‹ <Prev>]] · [[<album>|↑ <Album>]] · [[<album>/<next>|<Next> ›]]`.
  Separators are `·` (U+00B7 with one space on each side). Labels drop
  `|[]#^«»`, trim leading `‹`/`<` and trailing `›`/`>` from both ends, then
  escape active Markdown; an empty result falls back to the humanized stem,
  then the bare stem. Nothing is written for `M = 0`.
- **Placement.** The line is inserted as the first body line: closing `---`,
  one blank line, the walk line, then (only when the body has non-blank
  content) one blank line and the original body. After insertion the position
  belongs to Bryan: a recognized line he moved is rewritten where it sits.
- **States.** `current` (exactly one walk line, no nav-like line, content
  equals the canonical line), `stale` (one walk line, content differs,
  rewritten in place), `missing` (no walk line, inserted per placement), and
  `damaged` (reported, never written: `extra_text`, `duplicate_lines`, or
  `no_frontmatter`). A walk line may carry a foreign target immediately
  before the album hub with a `‹` label prefix (for example,
  `[[the_prompt_composer|‹ The Prompt Input Widget]]`), or immediately after
  it with a `›` label suffix. An Obsidian rename or move therefore leaves
  those neighbours `stale`; the next sync, including the plugin's automatic
  rename sync, rewrites their lines in place. Deleting the offending line
  heals a damaged record on the next sync.
- **Owners and radius.** `bob albums sync` is the full repair owner. Capture
  creates and `bob records new` stage only the lines their batch changes (the
  new records plus neighbours whose canonical line differs). A record update
  that changes its effective `walk_by` value stages the field edit and changed
  walk lines in one guarded transaction; unrelated, same-value, and notes-only
  updates do not repair walks. `bob records tidy` never touches walk lines.
  Tidy learns to see past walk lines instead.
- **Churn.** One create rewrites 3 record files, a delete rewrites 2, a
  retitle that keeps its position rewrites 2, a retitle that reorders
  rewrites at most 5, a single membership move between `walk_by` groups
  rewrites at most 5 walk lines, a status or unrelated field edit rewrites 0,
  and an album retitle or whole-album regroup rewrites as many lines as differ
  (up to M).
- **Backfill.** The first real sync after this release backfills every
  record in one scoped commit, from nightly or the plugin watcher. After
  that the steady state is quiet: a second sync is a byte-identical no-op.

`bob albums list|check` report each album's authored `walk_by`,
`walk_by_effective`, `walk_by_origin`, `walk` object (`state`,
`total`, `counts`, `order`, `groups`) and the `record_walk_groups_v1`
capability, with warnings
`album_walk_stale` (missing or stale lines, hint `bob albums sync`) and
`album_walk_damaged` (damaged lines, count and first path). `bob albums sync`
tags walk changes with `kind: "walk"` and counts
`walk_lines`. Human sync output summarizes walk repairs as one line per
album (`eat — 104 walk lines`).

## Prose albums

An album can feed one piece of writing. A top-level `prose:` block names the
[prose note](prose.md), and the album becomes a **prose album**: its records are
the note's **beats**, and Bob works out their story order. The records stay
ordinary record notes, and Bob never writes to the bound note.

```yaml
prose:
  note: "[[why_i_built_it]]"
  section_field: section # optional; this is the default
  sections: # optional; only for choices whose heading can't be matched
    intro: preamble # the opening, before the first heading
```

- **`note`** is one quoted link that resolves to exactly one `[[prose]]` (or
  legacy `[[article]]`) note. A note has one album: two albums that name the
  same note are both held.
- **`section_field`** names a declared `Choices` field with `list: false`. Its
  [outline](#choice-outlines) is the story's outline. `status` and `role` can't
  be the section field.
- **`sections`** maps a section choice to `preamble` or to the words of one
  heading. An unknown choice warns and is ignored.

A block that can't be used is **held**: the album works exactly like an unbound
one, and a warning names the fix. Binding puts the generated pages in
[story order](#story-order-on-generated-pages), adds the report and the findings
below, and [locks](#what-binding-locks) the fields the plan reads.
[Typed writes](#writing-beats) then keep the draft whole. An album without the key
keeps its `schema_fingerprint`, its JSON, and its pages.

### Binding an album

Bind with the `prose.set` op of
[`bob albums update`](#updating-an-album-schema). Run it with `-d` first: the
preview shows every line Bob would add.

```json
{
  "schema_version": 1,
  "expect": "sha256:…",
  "ops": [
    { "op": "prose.set", "note": "[[why_i_built_it]]", "sections": { "intro": "preamble" } }
  ]
}
```

The note must already be a prose note, and no other album may name it. The album
needs a section field before you bind it. To add both at once, put a `field.add`
for the section field ahead of `prose.set` in one envelope.

Binding adds whatever [beat fields](#beat-fields) and choices the album lacks, in
the same write:

- A missing `status` goes first and is required, because every beat needs one.
  Existing records then need a value, and the preview counts them. The
  `[!records]` index prefers `status` groups, so it regroups unless
  `index_group_by` names another field.
- The other missing fields follow the section field, in the order `role`, `host`,
  `placement`, `order`.
- A missing `status` or `role` choice goes after the nearest required choice before
  it, so your own choices keep their places.

| Added | Description Bob writes |
| --- | --- |
| `status` Status | Where this stands: triage each seed once, then mark it Placed when the piece covers it. |
| `status.seed` 🌱 Seed | Not yet triaged for this piece. |
| `status.to_write` ✍️ To write | Triaged and wanted; its prose isn't in the piece yet. |
| `status.placed` 📌 Placed | Covered by prose in the piece, not just linked; edit the piece from now on. |
| `status.later` ⏭️ Later | Kept for a future piece, not this one. |
| `status.cut` ✂️ Cut | Dropped from this piece, but kept on record. |
| `role` Role | Whether this earns its own beat or lives inside another; choose Fold when torn. |
| `role.anchor` ⚓ Anchor | Earns its own 100–300 word beat because the piece or its folds lean on it. |
| `role.fold` 📎 Fold | Earns 1–3 sentences inside its host anchor's beat. |
| `host` Host | The anchor, in the same section, whose beat this fold lives in. |
| `placement` Placement | One line saying the job this beat does where it lands. |
| `order` Order | Story position among its siblings; bob manages it, so move beats instead of typing it. |

The records index moves to [story order](#story-order-on-generated-pages) in the same
write; track pages follow at the next `bob albums sync`. New choices get
[track pages](#album-tracks) then too, unless the album's `tracks:` key leaves their
field out. Fields and choices you already have are
never reworded. A field that uses one of
these names for something else, such as a text `host`, refuses with
`prose_contract_conflict`.

- **Rebind** by sending another `note`. The section field and exceptions stay unless
  you send new ones. Changing only `section_field` drops the exceptions, because they
  name the old field's choices.
- **Fill gaps** by sending the same `note` again.
- **Unbind** with `note: null`. It removes the `prose:` block and nothing else: every
  field, choice, and record value stays.
- **Undo** a bind with its `inverse_ops`. That also removes what the bind added,
  except anything in use by then.

### What binding locks

While an album is bound, these removals refuse with `prose_contract_locked` and name
the note:

- a beat field, or the section field
- one of the `status` or `role` choices in the table above

Renaming a label, editing a description, reordering, and adding your own choices all
still work. Removing a section choice that has an exception removes the exception
too. A held block locks nothing.

### Beat fields

| Field | Kind | Meaning |
| --- | --- | --- |
| `status` | Choices | `seed`, `to_write`, `placed`, `later`, or `cut`. `to_write` and `placed` are **active**, meaning in this draft. Any other declared choice is parked. |
| `role` | Choices | `anchor` earns its own beat; `fold` is a sentence or three inside a host's beat. Every active beat needs one. |
| `host` | Link | The anchor a fold lives in, from the same album and section. Compared by link target, so an old alias is harmless. |
| `placement` | Text | The cue: one line, at most 140 characters, saying what job the beat does there. |
| `order` | Number | Story position among siblings: anchors in one section, folds under one host, or hostless folds in one section. Unset sorts last, then by title. |

A fold without a host is valid only in a section with no active anchor, such as
an unheaded opening.

### The beat plan

The plan lists every record exactly once:

1. **Sections**, in outline pre-order. Each holds its active anchors with their
   folds, then `loose` beats that have no anchor to sit under.
2. **`unsectioned`**: active records with no usable section.
3. **`parked`**: `seed`, `later`, `cut`, and `other`, each by section, then title.

A record with a problem is never dropped. It falls to `loose`, `unsectioned`, or
`parked.other`, and `attention` says what is wrong and how to fix it. Counts are
`placed` out of `active`, per section and overall; a section counts its own beats,
not its subsections'.

[`bob prose cues NOTE`](prose.md#beats-from-an-album) prints the plan of the
album bound to a note.

### Story order on generated pages

The [records index](#albums), the [track pages](#album-tracks), and the
[printed editions](highlights-create.md#album-editions) list records in the plan's
order, not by title:

- **Within a group**, each anchor comes first, then its folds, then loose beats,
  then parked records. The index stays flat, so its rows keep their grammar.
- **On the section field's tracks**, each fold sits one heading level below its
  anchor. Numbers and the past-H6 rule
  [stay the same](#numbered-track-sections). Every other track lists its records
  flat.
- **The cue** gets its own line, so `placement` never takes the featured quote from
  the claim. `order` never prints. `host` prints unless the fold sits under it.
- **Parked records** close their section after a quiet _Not in this draft_ line.
  They take no number, so parking a beat never leaves a gap.

```markdown
## 1. SASE Is a Meta-Harness

[[sase_blog_zettel/sase_is_a_meta_harness|↗ Zettel]] · ✍️ To write · ⚓ Anchor

_Cue — open on what a meta-harness is not._

### 1.1 Auto-Retry Agent Failure

[[sase_blog_zettel/auto_retry_agent_failure|↗ Zettel]] · 📌 Placed · 📎 Fold

_Cue — one clause: routing around an exhausted allowance._
```

Every command that rewrites the index uses this order, so the next sync has nothing
to undo. The [record walk](#record-walk) keeps its own order: `[n` and `]n` don't
follow the story.

### Writing beats

`bob records update`, `bob records new`, and record capture won't break the
draft. They check the result of the whole write, so an anchor and its folds can
change together. A refusal writes nothing, exits 2, and gives a fix that works.

| Code | Refuses when |
| --- | --- |
| `prose_role_required` | A record would be in this draft with no role. |
| `prose_host_required` | A fold would have no host in a section that has an active anchor. |
| `prose_host_invalid` | The host isn't a record of this album, is the fold itself, or isn't an anchor. |
| `prose_host_section` | A fold and its host would be in different sections. |
| `prose_host_on_non_fold` | A record that isn't a fold would have a host. Clear it in the same write. |
| `prose_anchor_has_folds` | An anchor would leave this draft, stop being an anchor, or change section while active folds still name it. `affected` lists those folds. |

- **Only what the write breaks.** Bob checks a record when the write changes its
  role, host, or section, or gives it an active status. A problem that was
  already there never blocks an edit, and neither does a claim or a note. A
  hand-edited problem stays a [finding](#prose-findings).
- **Parking is free.** A record may always leave the draft, unless it is an anchor
  with active folds. It is checked in full when it comes back.
- **Nothing cascades.** Placing an anchor doesn't place its folds. Making a new
  anchor doesn't refuse loose folds already in its section; they become
  findings.

```text
$ bob records update zettel memory_webs -s status=cut
bob records update: “Memory Webs” still hosts 1 fold in this draft: “Audited Reads”
  hint: park it too, or pick it a new host, in the same write
```

Park them together with [one envelope](#updating-several-records-at-once), or put
both records in one capture.

The rules need a `role` field with both choices and a `host` link field. Until the
schema has them, no write is refused.

### Story order

`order` places a beat among its siblings. `bob records reorder TYPE STEM` sets it
for you, with exactly one place:

```sh
bob records reorder zettel audited_reads --after memory_webs_grow
bob records reorder zettel audited_reads --before memory_webs_grow -d
bob records reorder zettel audited_reads --first
bob records reorder zettel audited_reads --last
```

Bob writes a whole number in the gap where there is one. Where there isn't, it
renumbers that sibling group in tens: 10, 20, 30. A parked sibling with an `order`
keeps its place in the line. The neighbour must be a sibling; otherwise the move
is refused with `order_move_not_sibling`. Change the role, host, or section first
when the beat belongs elsewhere.

An `order` only means something among the same siblings. When a write gives a beat
a new host, role, or section and doesn't set `order`, Bob clears the old number, so
the beat sorts last in its new group. A fold that moves with its host keeps its
place. Undo puts the number back.

### Heading alignment

Bob compares each section choice's label with the note's headings by words only:
section numbers, inline markup, emoji, punctuation, and case don't count. So
`🔁 Turn, Session, Clan` matches `### 3.3 Turn < Session < Clan`. Each section is
`matched`, `preamble`, or `missing`. When several headings match one choice, Bob
uses the first. Headings no section claims are listed too, as
`unmatched_headings`, and [`bob prose align`](#aligning-sections-with-headings)
proposes the album edits that line the two up.

### Aligning sections with headings

`bob prose align NOTE` compares the album's section choices with the note's
headings and proposes album edits that make them agree. NOTE is the prose note or
the stem of its album. It previews by default. `-w` applies the chosen actions
through one guarded [`bob albums update`](#updating-an-album-schema) envelope, so the write
is one commit with Undo-ready `inverse_ops`. **The note is never written**: drift
is fixed on the album's side, and a run with nothing to change writes nothing.

Each item has an ID and a list of actions, its default first. `-a ID=ACTION`
chooses another, and `-d ID=TEXT` describes a section an item adds (empty TEXT for
none). Without `-d`, a new section takes the heading's `> [!summary]` text, or no
description.

| Item | When | Default | Also |
| --- | --- | --- | --- |
| `h<line>` heading | A heading no section claims, at a level the album covers | `add`: a new choice labeled with the heading's words, under the section of the nearest enclosing heading, in heading order among its siblings | `skip`, `map:c:<key>` (point an album-only choice at it in `prose.sections`), `relabel:c:<key>` (that choice takes its label) |
| `h<line>` deep heading | Deeper than the deepest matched heading | `skip` | `add`, `map:c:…`, `relabel:c:…` |
| `h<line>` key collision | The heading's label makes a key another choice has | `skip` | `map:c:…`, `relabel:c:…` |
| `p:<key>` rename pair | The only unclaimed heading and the only album-only choice between the same matched siblings | `relabel`: the choice takes the heading's label; its key, icon, records, and track pages stay | `map`, `split` (add the heading as a new choice; the old one stays) |
| `c:<key>` album-only | A choice no heading matches | `leave`; the item names the line a heading would go before | `preamble` (when no choice stands for the opening), `remove` (only with no records and no subsections) |
| `x:<key>` exception | A `prose.sections` entry that repeats the label or names no heading | `clean` | `leave` |
| `s:structure` | Choice order or nesting differs from the headings' | `skip` | `reorder`: `choice.set parent` and `choice.move` ops that make the choices follow the headings; the preview names every track page that moves |

Duplicate headings and choices that claim one heading are reported in
`disclosures` with a fix; no action changes them. Align never creates records and
never infers that a beat is placed.

`-s SECTION` keeps only the items inside one section's subtree (its number, heading
words, or choice key) and drops `s:structure`. `-e TOKEN` takes the `expect` token
from a preview; it hashes the album's schema fingerprint and the note's bytes, so a
write whose album schema or note changed since that preview refuses with
`align_stale`. Refusals are `align_note_unknown`, `align_unbound`, `align_held`,
`align_section_unknown`, `align_action_unknown`, `align_action_conflict`, and
`align_stale`; a refused write passes through the update's own error code. Exit
codes are 0 when aligned, previewed, or applied; 1 when the album write failed while
running; and 2 for an unbound or held note or a refusal.

`-f json` prints `schema_version: 1`, `command: "prose.align"`, `ok`, `state`
(`aligned`, `plan`, `applied`, `held`, or `refused`), `album: {stem, path, title,
emoji}`, `note: {path, title}`, `section`, `expect`, `pending` (items whose chosen
action writes), `items[]`, `disclosures[]` (`code`, `message`, `fix`, `line`),
`ops` (the envelope's ops for the chosen actions), `update` (the
`bob albums update` report for those ops: a read-only dry run in a preview, with
diffs and the `tracks` pages that move on the next `bob albums sync`, or the write
with its `inverse_ops` after `-w`), and `error` (`code`,
`message`, `hint`, `reasons`). Each item has `id`, `kind` (`heading`,
`deep_heading`, `key_collision`, `rename_pair`, `album_only`, `exception`, or
`structure`), `action` (chosen), `default`, `actions`, `writes`, and `summary`. A
heading item adds `heading: {line, text, level}`, `parent`, and `depth`; an item
about a choice adds `choice: {value, label}`; one that can add a choice adds `key`
and `description`, plus its sibling `position` when it adds one by default; an
album-only item adds `insert_line`.

### Prose findings

`bob albums check` and `bob records check` report the same codes. None is an
error, so exit codes don't change.

| Code | Severity | Meaning |
| --- | --- | --- |
| `album_prose_invalid` | Warning, held | The block or one of its values has the wrong shape. |
| `album_prose_note_missing` / `_ambiguous` / `_not_prose` / `_unreadable` | Warning, held | The link doesn't resolve to one readable prose note. |
| `album_prose_note_duplicate` | Warning, held | Another album names the same note; each finding names the other. |
| `album_prose_section_field_unknown` / `_not_choices` | Warning, held | The section field is undeclared or can't hold sections. |
| `album_prose_key_unknown` / `album_prose_section_unknown` | Warning | The block has an unknown key, or an exception for an undeclared choice. |
| `album_prose_contract_incomplete` | Warning | The schema lacks a beat field or one of its choices; one finding lists them all. Send `prose.set` again to add them. |
| `album_prose_status_unknown` | Warning | The status is missing, undeclared, or a role name such as `anchor`. |
| `album_prose_section_missing` / `album_prose_role_required` | Warning | An active beat has no usable section or role. |
| `album_prose_host_invalid` | Warning | The host isn't a record of this album, is the fold itself, or isn't an anchor. |
| `album_prose_host_parked` / `album_prose_host_section` | Warning | The host isn't in this draft, or is in another section. |
| `album_prose_host_required` / `album_prose_host_on_non_fold` | Warning | A fold needs a host, or a record that isn't a fold has one. |
| `album_prose_placement_long` | Warning | A cue has more than 140 characters. |
| `album_prose_heading_missing` / `album_prose_heading_duplicate` | Info | A section has no heading in the note, or more than one. |
| `album_prose_placement_missing` | Info | One per album, naming active beats with no cue. |

A parked record keeps its role, host, cue, and order. Only a host that could never
be right is reported on it, so bringing it back restores its place.

### The `prose` object

`bob albums list -f json` adds `albums[].prose` to bound albums only, covered by
the `prose_albums_v1` capability:

- `note` (vault-relative path, or `null`), `note_title`, `section_field`, and
  `state` (`ready` or `held`). A held binding has only these four keys.
- `counts: {placed, active}`.
- `sections[]`: `value`, `label`, `depth`, `heading: {state, text, line}`,
  `placed`, `active`, `anchors[]` (each a row with `folds[]`), and `loose[]`.
  `text` is the heading as it reads in the note, and `line` is 1-based. A
  `matched` heading adds its Markdown `level`; a `missing` one adds
  `insert_line`, the line a heading for it would go before (the next matched
  section's heading, or the end of the note). Bob never writes that heading.
- `unsectioned[]`, `parked: {seed, later, cut, other}`, and `attention[]` with
  `code`, `stem`, `field`, `message`, and `fix`. These codes are the finding codes
  without `album_`.
- `unmatched_headings[]`, in note order: headings no section claims, each with
  `line`, `text`, `level`, the `parent` choice key it sits under (`null` at the
  top), its outline `depth`, the default `action` from
  [Align](#aligning-sections-with-headings), and that `item`'s ID (`null` when no
  item can place it).
- `align: {pending, order_drift}`: how many Align items write by default, and
  whether choice order or nesting differs from the headings'.

`bob prose cues NOTE -f json` prints this object alone.

A beat row has `stem`, `path`, `title`, `status`, `role`, `order`, `cue` (the
placement), `lead`, and `fingerprint`. `lead` is the album's featured text: its
first long text field other than `placement`, or its first text field when none is
long. `fingerprint` is the value a [guarded update](#updating-with-an-envelope)
expects. Rows in `loose`, `unsectioned`, and `parked` also carry `section` and
`host`, because their position doesn't say either.

## Schema

Album schemas live under `record:` in each album note, as shown above. Album
stems are the record folders and capture routes; `record.noun` is the kind.
Field names match `[a-z][a-z0-9_]*`. Reserved frontmatter keys `parent`,
`type`, `title`, and `created` cannot be declared as fields. Labels default to
the field name in title case, with underscores changed to spaces. Choice and
field order follow the YAML mappings.

Fields accept these options:

| Option | Meaning |
| --- | --- |
| `required` | The field must have a value. A valid default satisfies this requirement. |
| `values` | Omit for text; use a nonempty mapping for exact choices; or set to `date`, `link`, `url`, `number`, `area`, or `root`. |
| `list` | Accept repeated and comma-separated values in order, and write a YAML block list. Defaults for list fields are sequences. |
| `default` | A typed value applied only when the field is absent. An explicit empty field does not receive a default. `status` fields and `area` and `root` kinds cannot have a default. |
| `suggest` | Allow existing values in the same folder to be offered as suggestions. |
| `label` | Display label; defaults from the field name. |
| `min`, `max` | Inclusive numeric bounds for `number` fields. |
| `description` | One sentence saying what belongs in the field and how to decide it. `field.add` requires it (a sentence, or explicit `null`); missing descriptions on existing fields warn. Choices also carry their own member descriptions beside `label` and `parent`. |
| `numbered` | Choices-only. When `true`, that field's generated track outline headings (subtrack sections and member records) carry page-local numbers (`1.`, `3.4`). An absent key means off; explicit `false` is distinct from absent. Allowed on list and single-value Choices fields. Authored on any other field the album schema is invalid. Upgrade every host before writing `numbered:` into a vault album — an older bob rejects the unknown key and holds the album. |
| `always_sets` | Choices-only, single-value. A list of target field keys that every choice of this field must `rules.set`. Empty or absent is omitted from JSON. |

Property names shared by record types must use the same storage shape: text,
choices, links, and URLs use string properties; dates and numbers have their own
storage kinds. Scalar and list use must also agree. Choice sets may differ
between types.

### Choice outlines

A choice of a single-value `Choices` field may name another choice of the same
field as its `parent`: `key: {label, parent}` in block or flow style (a bare
`key: label` stays a root). Records keep their flat key. An invalid outline
holds only that field's tracks — no creates, updates, or deletes — and emits
`album_choice_parent_invalid` (unknown or self parent, cycle, `parent` on a
`list: true` field, non-string `parent`, depth beyond 16). Declare each child
under its parent. Track keys ending in `.md` are path-unsafe, as is any
descendant of a path-unsafe choice.

### Field and choice descriptions

A field's one-sentence `description` says what belongs there and how to decide
it. It is metadata: it does not change matching, validation, walks, or stored
track pages. Existing fields without a description warn but do not hold an
album. `field.add` requires a `description` key: a one-sentence string, or
explicit `null` to add the field undescribed. Omitting the key refuses with
`field_description_required`.

A choice may also carry a one-sentence `description` beside `label` and
`parent` (`key: {label, parent, description}` in block or flow style; a bare
`key: label` stays undescribed). Children never inherit a parent's
description. The field sentence describes the whole field; choice sentences
describe individual members and their boundaries.

Write one plain-text sentence in the present tense. Aim for 100 characters or
fewer, and never exceed 140. For Choices, say which member wins when two seem
to fit; each choice's own description states its membership test and boundary.
For text, say what to write and the spelling that keeps suggestions grouped.
For date, say which day to use and what happens on a repeat. For number, say
what it counts and its unit. For URL, say which page to use and what falls
back. For link, say which note it points to. For area, say which life area
the record belongs to. For root, say which area or root project it belongs to. Never restate a choice label or
emoji; describe the category rather than its outline position so the copy
survives reparenting.

`bob albums check` warns; these findings never hold the index, catalogs,
walks, or tracks.

| Code | When |
| --- | --- |
| `album_choice_description_missing` | One per Choices field that still has an undescribed choice. |
| `album_field_description_missing` | One per album with undescribed fields; lists field keys in schema order. |
| `album_choice_description_long` | One per choice over 140 characters. |
| `album_choice_description_invalid` | A non-string value, or a literal block with interior newlines. |
| `album_field_description_long` / `album_field_description_invalid` | The same length and plain-text rules on a field description. |

Upgrade every host before writing choice descriptions into a vault album. An
older bob rejects those nested `description:` keys as unknown choice keys and
holds the album. Field descriptions already use the field-level key; older
bob may read it but does not advertise the field-description capability or
warn about missing field descriptions.

### Choice-field rules

A single-value `Choices` entry may declare `rules: { set, require }` beside
`label`, `parent`, and `description`. A single-value `Choices` field may
declare `always_sets: [<field>, ...]`. Rules never inherit across subtrack
`parent` edges. `list: true` fields cannot carry rules.

```yaml
status:
  required: true
  always_sets: [category]
  values:
    liked:
      label: 💚 Liked
      description: Tried and worth visiting again.
      rules:
        set:
          category: Ramen
        require: [location]
```

`set` is a mapping of target field to a literal that the target's validator
accepts (`0` and `false` count as non-empty; relative dates `today` /
`yesterday` refuse). `require` is a list of distinct target field keys.
Either `set` or `require` (or both) must be nonempty. A target must exist in
`record.fields`, differ from the source field, and not appear in both `set`
and `require` on one choice.

Static findings hold the album cleanly without affecting siblings:

| Code | When |
| --- | --- |
| `album_rule_source_invalid` | `rules` or `always_sets` on a non-`Choices` or `list: true` field. |
| `album_rule_invalid` | Empty or malformed `rules:` (needs a nonempty `set` and/or nonempty distinct `require`). |
| `album_rule_target_unknown` | A `set` or `require` target is not a declared field. |
| `album_rule_self_target` | A rule names its own source field. |
| `album_rule_redundant` | The same target appears in both `set` and `require` on one choice. |
| `album_rule_require_already_required` | `require` names a field that is already `required: true` (warning in `albums check`; refusal in `albums update`). |
| `album_rule_writer_conflict` | Two source fields `set` the same target. Multiple `require` rules may converge. |
| `album_rule_cycle` | The `set` graph contains a cycle. |
| `album_rule_value_invalid` | A `set` literal fails the target field's validator, including relative dates. |
| `album_rule_area_missing` | A `set` literal for an `area` target does not resolve to a live non-inbox area. |
| `album_rule_root_invalid` | A `set` literal for a `root` target is not an accepted [root](#root-fields). A sub-project is only a warning: the album stays usable, and a record that picks the choice refuses with `record_root_not_root`. |
| `album_rule_incomplete` | A field declares `always_sets: [target]` and some choice omits `rules.set.<target>`. |

Runtime evaluation is bullet-order independent:

- **Create / capture.** Ordinary `default:` applies only to omitted inputs;
  an active `set` beats the target's `default:`. Omitted `set` targets fill
  before missing-field computation. An explicit target equal to the
  normalized `set` value is accepted. A contradicting explicit value or an
  explicit empty refuses `record_rule_mismatch`. An active `require` marks
  an empty target required and missing. Capture JSON keeps
  `state` in `"set" | "default" | "missing" | "invalid" | "none"` and adds
  `source: "rule"` plus additive `rule_by: {field, field_label, choice,
  choice_label}` (omitted when none).
- **Completion.** `capture-complete -n` / `-F` evaluates the hypothetical
  draft after each choice candidate before computing `continuation`.
  Unresolved controlling choice fields sort ahead of the targets they
  `set` or `always_sets`. Choice candidates carry additive `rule_effects`
  (`effect: "set" | "require"`, `field`, `field_label`, optional `value` /
  `display`).
- **Update.** Changing a controlling choice with the target omitted
  auto-cascades the target in the same write and records the prior value in
  `inverse_ops`. Editing or clearing a locked `set` target while its source
  choice stays active refuses `record_rule_locked`. Clearing an optional
  source choice leaves the persisted target untouched.
- **Check.** `bob records check` evaluates stored YAML without simulating a
  fill, reporting `record_rule_mismatch` and `record_rule_field_required`.
  Unrelated note-only edits pass without rewriting fields.

`bob albums update` accepts `rules` on `choice.add` / `choice.set` (`null`
clears) and `always_sets` on `field.add` / `field.set` (`null` or empty
clears). It refuses `field.remove` of a referenced target
(`field_referenced_by_rule`), `choice.remove` of a choice that still carries
rules another op does not clear (`choice_referenced_by_rule`), numeric
`min`/`max` changes that invalidate a `set` literal, and `list: true` on a
rule source, unless the same envelope updates or clears the referencing
rule. Dry-run preview includes `newly_invalid`, the count of existing
records that would fail `records check` under the proposed rules, without
mutating record files.

Upgrade every host before writing `rules:` or `always_sets:` into a vault
album. An older bob rejects those unknown choice and field keys and holds
the album.

## Field kinds

| Kind | Accepted values | Written representation |
| --- | --- | --- |
| Text (`values` omitted) | Literal text | Safely quoted YAML string |
| Choices (`values` mapping) | An exact choice key | Bare token when YAML-safe; otherwise quoted to preserve its string identity |
| Date | Real `YYYY-MM-DD`, `today`, or `yesterday` | ISO date |
| Link | A complete `[[wikilink]]` or a bare note name | Quoted wikilink |
| URL | An HTTP or HTTPS URL with a host | URL scalar |
| Number | Finite integer or decimal within configured bounds | Numeric scalar |
| Area (`values: area`) | A live non-inbox Area note | Quoted wikilink (`"[[dev]]"`) |
| Root (`values: root`) | A non-inbox area, or a project that is [its own root](#root-fields) | Quoted wikilink (`"[[sase]]"`) |

Text is literal, including numeric-looking strings, `false`, `%`, `#`, `@`, and
block-anchor wikilinks. Scalar fields accept one value. List fields accept
comma-separated and repeated input, preserving order; commas inside a complete
wikilink remain part of that link. An explicitly empty optional field means
“none” and writes no property. An empty required field is incomplete and does
not get its default reinserted.

## The note Bob writes

Bob writes `parent: "[[<album>]]"`, then `type: "[[record]]"`, `title`, schema
fields in order, and `created`. Empty optional values and legacy keys are
omitted. Strings use typed YAML quoting, including
links and values that YAML might otherwise interpret as booleans or null.
For the [album schema above](#albums):

```markdown
---
parent: "[[eat]]"
type: "[[record]]"
title: "Ramen Nagi"
status: liked
category: "Ramen"
location: "Clark"
created: 2026-11-08T12:41:07-0500
---

[[eat/pho_house|‹ Pho House]] · [[eat|↑ Eat]] · [[eat/ramen_ya|Ramen Ya ›]]

## Notes

- Spicy tuna was great; Kelly loved the salmon.
```

Record notes carry no H1: the frontmatter `title` is the title's one home
(the record sheet renders it). Each album-backed record also has one Bob-owned
walk line as its first body line. The `‹` and `›` links follow the album's
title order; `↑` opens the album. A one-record album has only the `↑` link.
The position and album size render live and are never stored. `created` uses Bob's configured timezone and
`BOB_NOW` when set. `## Notes` exists only when the new note holds ordinary
bullets. With `dated_notes: true`, each first-level ordinary note bullet
carries the write minute as an italic lead: `- *YYYY-MM-DD HH:MM* — body`
(local time, seconds truncated; `BOB_NOW` when set). When an agent writes the
note and Bryan's config lists its name (see [Agent-signed
notes](#agent-signed-notes)), the lead names the agent: `- *YYYY-MM-DD HH:MM
· 🤖 HOST.NAME* — body`. A note that already reads `*YYYY-MM-DD HH:MM* — body`
(or the signed form) with a valid minute and nonblank body is kept verbatim;
a `YYYY-MM-DD: body` (or `YYYY-MM-DD HH:MM: body`) lead with
a valid calendar date and nonblank body is rewritten to the italic lead
(`00:00` when no time was typed, so a backdated note keeps its own date,
plus the agent signer on agent runs);
anything else is stamped with the write minute (plus the signer on agent
runs). Nested bullets stay nested
and unstamped; only the details of a [filed answer](questions.md#the-record)
carry a lead there, when their time or author is not the one above them. A
whole-bold first-level container with
nested bullets becomes a `##` group with the authored title preserved. Plain uppercase group bullets remain ordinary content and do not create
groups. A note with no ordinary bullets and
no sections contains only its walk line:

```markdown
---
parent: "[[eat]]"
type: "[[record]]"
title: "Ramen Nagi"
status: liked
category: "Ramen"
location: "Clark"
created: 2026-11-08T12:41:07-0500
---

[[eat|↑ Eat]]
```

## Updating notes

An update validates only the fields it changes. An explicitly empty optional
field removes its key; an empty required field is refused. Repeated values for
a list replace that field's current list in request order. Missing fields are
inserted in schema order, before `created` when there is no earlier schema
field to follow. Notes append under an existing `## Notes` section; otherwise
Bob creates the section at the top of the body, before the first other
`##` section. An empty or whitespace-only body gets a canonical blank line
followed by `## Notes`. Named sections reuse a matching heading instead of creating a
duplicate. When a walk line is present, notes land below it: a walk-only body
becomes walk, blank, `## Notes`, bullets, and updates never stage walk edits.

Bob edits the original YAML spans and preserves every untouched key, comment,
body byte, and line ending. Existing unrelated schema problems are returned as
warnings. Ambiguous or unsupported YAML, including a flow-style root or a
non-mapping root, is refused with the original note unchanged.

## Agent-signed notes

When an agent adds a first-level note to a dated album through `bob records
new`, `bob records update -n`, or a capture `@album/…` create or update, the
note's italic lead names the agent right after the write minute:
`- *2026-12-11 11:22 · 🤖 apollo.research.91.grk* — body`. Bob takes the name
from environment variables listed in the host config (`agent.name_env`), so
bob itself has no SASE coupling — and with the list absent or empty, every
run writes exactly today's bytes. The label records who filed the note; it
does not authenticate them, and direct file edits bypass it. Capture signs
the same way, once per draft (see [Record notes in
capture](capture.md#record-notes)), and it also signs the notes it stamps under
existing tasks: `- *2026-12-11 11:22 · 🤖 apollo.research.91.grk* — body` (see
[Task-note stamps](capture.md#task-note-stamps)).

- `agent.name_env` lists environment variable names
  (`[A-Za-z_][A-Za-z0-9_]*`) in order. The first one that is set and
  non-blank after trimming is selected, with no fall-through past it, and
  its **value is written into the vault** as `HOST.VALUE`.
- HOST is this machine's label, because per-run agent names are unique only
  on one machine. It is vault-sync's hostname slug: `HOSTNAME`, else the
  `hostname` command, lowercased, with characters other than ASCII letters,
  digits, `-`, and `_` turned into `-` (`apollo` above).
- The value and `HOST.VALUE` must each match
  `[A-Za-z0-9][A-Za-z0-9._@+-]{0,63}` with at least one letter. Otherwise
  the run warns `agent_name_invalid`, naming the variable but never its
  value, and writes unattributed. A malformed `agent` block warns
  `agent_config_invalid` and writes unattributed. Unknown `agent` sub-keys
  are ignored.
- On records, only first-level ordinary notes in `dated_notes: true` albums
  sign. Nested children, `- #Section` group children, undated albums, task Work
  Logs, and notebooks keep today's bytes. `records tidy` never signs either; it
  can only move an existing lead [together with the answer it
  signs](#tidying-record-notes).
- On tasks, a note is signed exactly when capture stamps it. A draft that
  stamps no note never reads the agent config.
- A note that already carries a valid italic lead — signed or not — is kept
  verbatim. Agent runs never rewrite an unsigned canonical lead, never sign
  twice, and never backfill history. Any other ` · …` interior inside the
  stamp is not a valid lead.
- To write one unattributed command, unset the listed variables: `env -u
  SASE_AGENT_NAME bob records new …`.
- Agents cannot request agents. When the signature resolves (or its value is
  invalid), `records new` and `records update` refuse, before any write and
  even on `--dry-run`, a note that would add `#agent`, `#agent_plan`, or
  `#agent_research` to a line that lacked it, exiting 2 with "agents cannot
  request agents — ask Bryan to add `#agent`". Removing those tags, or editing
  beside one already present, is allowed. Capture and task edits refuse the
  same way (see [Typing tasks with
  `#<type>`](capture.md#typing-tasks-with-type)).
- Agents cannot change a note's
  [`agent_instructions`](agents.md#agent-instructions) either.
- A signing run prints one dim `🤖 signed as NAME (VAR)` line to stderr.
  `records new -f json` and the `records update` note-path JSON gain an
  additive top-level `agent` field (`{"name", "source"}` when a bullet was
  signed, else `null`); capture JSON omits it when nothing was signed. The
  `agent_config_invalid` / `agent_name_invalid` warnings join the existing
  `warnings` arrays.

## Filename rule

The filename stem comes from the title: normalize Unicode with NFKD, remove
combining marks, turn `&` into the word `and`, drop straight and curly
apostrophes, replace other non-alphanumeric runs with `_`, trim separators,
and lowercase. Unicode letters and digits remain. A title with no
alphanumeric characters needs an explicit stem. Explicit stems use the block
ID alphabet: ASCII letters, digits, and hyphens.

A stem made from a title is at most 80 bytes: a longer one is cut at the last
`_` that fits, or inside the word when it has no `_`. The record keeps its full
title. An explicit stem is never cut; one over 200 characters is refused.

Filename collisions are case-insensitive. Bob refuses duplicates instead of
choosing a suffix. When the title was shortened, the refusal also suggests an
explicit stem, and capture offers **Add to it** only if the existing record has
the same title. A creation plan includes the vault-relative path and rendered
bytes only when required fields are complete and all supplied values validate;
planning never creates a folder or writes a note.

## Failure isolation

Leftover `records:` keys in host configuration are ignored. Album schema
parsing is isolated by route: a malformed album refuses only its own route,
while neighbouring albums and unrelated config settings remain usable.
Runtime folder read failures stay in the I/O channel.

## Capture

`bob capture` creates a record when an album folder appears as `@dir/` or
`@dir/^stem` at either edge of the parent line:

```text
Ramen Nagi @eat/
- status:: liked
- category:: Ramen
- location:: Clark
- visited:: today
- Spicy tuna was great.
```

That writes `eat/ramen_nagi.md` with the same Markdown `bob records new`
would plan. First-level `key:: value` bullets set fields; other first-level
bullets become notes. An omitted field filled by a choice
[rule](#choice-field-rules) is stored as YAML with capture JSON
`source: "rule"` and `rule_by`. A choice that `require`s an empty target
keeps that target in `missing` with effective `required: true`. Notes carry the same italic write-minute stamp as
`bob records new` — one clock read per gesture, so every record a batch
creates or updates shares the minute. `@eat/^ramen-nagi` sets an explicit stem.
`@eat/ramen_nagi` without a caret updates the existing record: parent text
is the first note, only supplied fields change, and unrelated bytes stay
put. `capture-parse` and `bob capture --dry-run` show the same planned
Markdown that commit writes. For a healthy album, `Blaze @eat` refuses with
`album_holds_no_tasks` and teaches `@eat/`.

`@dev+id > @eat/ramen_nagi` writes a task into an existing record's `## Notes`,
and `> @eat/ramen_nagi#section` into another section. See
[Merge tasks into notes](task-merge.md#notes).

First-level `- #section` and `- #"Exact title"` bullets with nested notes
write a `##` group, reusing a normalized matching H2 or creating it when
absent. Quoted titles are preserved verbatim. A childless selector, trailing
text, an unquoted near-match, or duplicate normalized H2s are refused. The
exact `- #hide` remains a hidden-note root; use `- #"hide"` or a bold group
to address an H2 named `hide`. After a bold group, a later plain first-level
bullet is an ordinary note under `## Notes` and receives its dated-note stamp.

On a record note bullet, nested note, or an update's parent-line text, `+stem`
expands to a same-album wikilink `[[<album>/<stem>|<Title>]]` when the stem
matches exactly one existing record. A create title, unknown stem, self stem,
glued continuation (`+beta.v2`), or cross-album `+album/stem` refuses the
whole batch. Numeric `+1` and glued `C++` stay prose. The exact lowercase
`#hide` tag is preserved as note text for hidden-note projections. It is not a
task type; every other task marker outside field values remains refused. See
[Hidden notes](#hidden-notes).

Capture plans created records' walk lines from the final batch overlay. It
stages each created record and only the pre-existing neighbours whose lines
change in the same guarded transaction; capture record updates do not stage
walk edits.
JSON `walk_files[]` lists each changed pre-existing record with its exact
`before` and `after` Markdown. A damaged neighbour is left untouched and
reported as `record_walk_damaged`.

On a [prose album](#writing-beats), capture checks the beats of the whole batch
before it writes, and `--dry-run` refuses the same way. The error text carries the
fix, and the JSON error adds `stem`, `field`, `hint`, and any `affected` rows.

`--dry-run` prints the exact bytes commit writes, including the staged album
index edit (`album_files` in JSON) and neighbour edits (`walk_files`). A later-item failure,
including an incomplete record after a task, writes nothing. Duplicate paths
refuse with `record_exists` and never add a suffix. See
[Capture](capture.md#record-notes) and
[JSON outputs](reference/json-capture.md#record-notes).

## Record links

A **Record Link** is an authored wikilink or embed from one record to another
record in the same album. Bob derives the link index from the vault's resolved
links; it does not add a field or write to either note. Heading and
block links still point to their record.

The record walk line does not count as an authored link. The album note,
records under tracks/ or nested folders, and links back to the same record
are excluded. Frontmatter links count except the record's parent and type,
including properties that have no source position. Only a missing target
written with an explicit album-name/stem path is shown as broken; a bare
unresolved name is not.

Links inside a hidden-note subtree stay in the index as hidden mentions.
Hidden-only links remain represented, while snippets come only from visible
mentions and never include hidden subtree text. In albums whose notes carry
stamps, each row's date is the newest mention stamp on the first-level note
bullet, not the record's `created` or `date`. See [Hidden notes](#hidden-notes).

## Hidden notes

A **hidden note** is a list item, not a checkbox, whose marker line carries
the whole tag `#hide`. Bob keeps it in its note but leaves it, and everything
nested under it, out of every compiled projection of that note, and says how
many it left out. `#hide` keeps a line in its note but out of Bob's derived
views: review and lanes for a task, tracks and reading editions for a note.

v1 covers record bodies only. Album, track, and record editions hide tagged
notes by default. Ordinary, notebook, area, and project snapshots do not.

**Matching.** Exact lowercase whole-token `#hide`. Boundaries follow the
Tasks plugin: start of text, whitespace, `(`, `[`, or `{` on the left; end of
text, whitespace, `]`, `)`, `}`, `:`, `.`, `,`, `;`, `!`, or `?` on the
right. `#hidden`, `#hide/x`, `#hide-x`, and `#Hide` do not match. Matching
skips inline code spans, `\#` escapes, `%%…%%` and `<!-- … -->` comments,
`[[…]]` wikilink and embed interiors, Markdown link destinations, `<…>`
autolinks, and bare URLs.

**Unit and counting.** The root item and its whole indented subtree hide
together, including untagged children. Count one per hidden root. A tagged
child under a hidden parent is not counted again. A tagged child under a
visible parent hides only its own subtree and counts 1. Zero prints nothing.
The phrase is `1 hidden note` / `N hidden notes`.

**Never hidden.** Checkbox items; lines that carry `#task`; anything nested
under a `#task` line; and any tagged root whose subtree contains a `#task`
line, which stays visible and uncounted. Headings and paragraphs are never
touched. When hiding empties a level-2 `## Notes` section, that heading
drops.

**Seeing hidden notes.** Open the record itself (the edition card's `↗`
link). Or print the unhidden edition with
`bob ref create <album|track|record> -U/--show-hidden`. `-U` conflicts with
`-M/--plain`, needs one vault-note TARGET, and is refused for a URL, a
Markdown file, a PDF, or several TARGETs (exit 2). On ordinary vault notes,
`-U` is accepted and changes nothing in v1. Under `-U` the PDF matches the
unhidden render byte for byte: no mark on the revealed notes. When N > 0,
create prints `hidden: N notes shown` instead of an omitted hidden-notes
segment.

Each printed edition card with a count above zero appends `N hidden notes`
on the meta line, next to `↗`. The masthead and dry-run `omitted:` line lead
with `N hidden notes (-U restores)`, summed over the records actually
printed (`-S` can narrow that).

Stored tracks hide the same bullets on every `bob albums sync`: the body
cache hides tagged notes before it strips empty `## Notes` sections, so an
all-hidden record loses its Notes heading. Each record's meta line appends
`N hidden notes` as plain trailing text, and the `[!track]` title line
appends the page total (`· N hidden notes`) over the page's inclusive
membership, so a parent page counts subtrack records too. There is no
`--show-hidden` for sync; read the hidden notes on the record itself or
with `bob ref create <track> -U`. `TRACK_VERSION` stays 1, so existing pages
classify stale once and regenerate on the next sync.

## `bob records`

The `records` command group manages album-backed record kinds. `TYPE` accepts
the noun or folder stem, such as `restaurant` or `eat`. It is separate from
`bob types`, which manages Task Types. Bare
`bob records` runs the read-only `list` command.

| Command | Purpose |
| --- | --- |
| `bob records check [TYPE]` | Lint record folders, album membership, typed records filed outside their folder, walk lines (`record_walk_damaged` per damaged record, `record_walk_stale` per album; warnings only, exit 1 on errors), and a [prose album](#prose-albums)'s beats. Info findings never count as errors or warnings. |
| `bob records init TYPE` | Retired hidden command; always refuses and points to `bob albums create`. |
| `bob records list` | Show kinds, albums, folders, note counts, and required fields. |
| `bob records new TYPE TITLE` | Create one record through the same planner used by capture. |
| `bob records reorder TYPE STEM` | Move one beat of a [prose album](#story-order) among its siblings, with `--after`, `--before`, `--first`, or `--last`. |
| `bob records show TYPE [STEM]` | Show the schema, choice labels, defaults, and common suggested values; with STEM, read one record. |
| `bob records tidy [TYPE]` | Nest the details of filed answers beneath their `Answers` bullet, restamp date-colon notes in dated albums, remove empty `## Notes` sections, and remove redundant H1s from record bodies in one guarded commit. |
| `bob records update TYPE STEM` | Edit one existing record in place through the shared update planner, or apply a guarded JSON envelope with `-i FILE`. An envelope can also update several records of one album, and then `STEM` is optional. |

Every command accepts `-f json`. The human output is intended for a terminal;
JSON output is stable for scripts. `-b/--bob-dir` selects a vault root, defaulting
to `BOB_DIR` or `~/bob`.

Create a note with repeated `-s/--set KEY=VALUE` fields and optional repeated
`-n/--note TEXT` bullets:

```sh
bob records new restaurant 'Ramen Nagi' \
  -s status=to_try -s category=Ramen -s location=Clark \
  -n 'Recommended by Kelly'
```

`-S/--stem STEM` supplies a filename stem for titles that normalize to an empty
stem or need a curated name. Duplicate paths are refused. Missing required fields
and invalid values exit 2; bob prints a ready-to-copy draft for missing fields.
`-d/--dry-run` prints the exact planned Markdown without writing, plus the staged
album index edit and each changed neighbour's new walk line. JSON includes the
new note's final `markdown` and `walk_files[]` (`path`, `before`, `after`) for
pre-existing neighbours. `-o/--open` opens a successfully created note in Obsidian.

The planner applies defaults only to fields that were not supplied, validates all
provided values, and never writes incomplete notes. A completed write goes through
the same staged writer as capture, including its no-replace install guard, plus
the album index edit with its own preimage guard. It plans the final title-order
ring once and installs the new note plus changed neighbours in that transaction;
damaged neighbours remain untouched with a warning.

Update one record with repeated `-s/--set KEY=VALUE` fields and optional repeated
`-n/--note TEXT` bullets. Only supplied fields change; defaults never apply to an
update. An explicitly empty optional field removes its key, while an empty required
field is refused with exit 2. Notes append under the existing `## Notes` section;
otherwise Bob creates the section at the top of the body, before the first
other `##` section. In albums with `dated_notes: true`, every appended note
carries the write minute as an italic lead. Backdate by typing the date
first: `-n '2025-07-03: Lunch'` writes `- *2025-07-03 00:00* — Lunch`, and
`-n '2025-07-03 18:30: Dinner'` writes `- *2025-07-03 18:30* — Dinner`. A
note that already carries a valid italic stamp is kept verbatim:

```sh
bob records update restaurant ninja_sushi \
  -s status=liked -n 'Went back, still great'
```

Clear one optional field without touching anything else, or revisit with only a
note:

```sh
bob records update restaurant ninja_sushi -s url=
bob records update restaurant ninja_sushi -n 'Went back for lunch'
```

`-d/--dry-run` prints the planned Markdown without writing or opening Obsidian, and
`-o/--open` opens the note in Obsidian only after a successful committed update.
Usage, missing targets, and supplied-value refusals exit 2. A no-op update succeeds
without rewriting the note. Human and JSON results report changed fields with
before and effective values, notes, and warnings; warnings name `bob records check`
and never block the update.

`new` and `update` rebuild the album's records index in the same
guarded write. The index renders from each record's final fields, so a create
followed by an update in one capture batch counts every postimage exactly once,
and one album file change is staged per affected album. A current index stages
nothing but still guards the album preimage; a no-op update still repairs a
stale index. An album edit that landed after planning refuses the whole write
with a stale-note error and installs nothing. Dry-run shows the planned album
bytes alongside the record Markdown and writes nothing; JSON adds `album_index`
(`path`, `state`, `before`, `after`) only when the index changes. The owner and
unrelated albums stay byte-identical.

### Updating with an envelope

`bob records update TYPE STEM -i FILE` applies one guarded JSON envelope of
field ops instead of `--set`/`--note` (the flags conflict). `-i -` reads
stdin. The envelope carries the semantic `expect` fingerprint from
`bob records show TYPE STEM -f json` plus the ordered `ops` array. Each
field appears at most once per envelope; an empty `ops` array is a valid
no-op.

```json
{
  "schema_version": 1,
  "expect": "sha256:…",
  "ops": [
    { "op": "field.set", "field": "status", "value": "ready" },
    { "op": "field.set", "field": "match", "value": ["ANTHROPIC* CLAUDE", "CLAUDE.AI SUBSCRIP"] },
    { "op": "field.unset", "field": "url" }
  ]
}
```

| Operation | Inputs and behavior |
| --------- | ------------------- |
| `field.set` | Field key plus the typed JSON `value`: strings for text, choice keys, dates, links, and URLs; a number or numeric string for numbers; a string array for list fields. List members are literal and never comma-split. An empty string refuses and points to `field.unset`. |
| `field.unset` | Field key; removes its YAML key. Required fields refuse with `record_required_empty`. |

Values feed the same planner, span writer, and in-batch index rebuild as
`--set`; no second validator exists and defaults never apply. The `expect`
check runs before planning: a mismatch refuses `stale_record` with the
current `record` object, so the Record Card repaints in one call. Dry run,
apply, no-op, and refusal all return one JSON document: `ok`,
`command: "update"`, `dry_run`, `type`, `stem`, `path`, `changed[]`,
`properties[]` (the update shape), `changes[]` (`key`, `label`,
`before_display`, `after_display`), `fingerprint_before` /
`fingerprint_after`, `inverse_ops` (`field.set` with the typed prior value,
or `field.unset`, in reverse order), `group_before` / `group_after`
(`{field, value, label}` or null), one human `consequence` sentence,
`album_index` when it changes, `warnings[]`, and a nullable typed `error`
(`code`, `message`, `field`, `hint`).

On a ready [prose album](#prose-albums), every update, with or without an
envelope, also returns `prose`: the [beat plan](#the-prose-object) as the write
leaves it, with the fingerprints the next write needs. A
[refused beat](#writing-beats) uses the same `error` keys, and
`prose_anchor_has_folds` adds `error.affected[]`: the beat rows left behind, with
`section`, `host`, and the `fingerprint` each has now.

Error codes are `stale_record`, `record_invalid_value`,
`record_required_empty`, `record_unknown_field`, `envelope_*` (malformed,
duplicate key or field, unknown key/version/op, wrong type, empty-string
value, unreadable input), and the target-resolution codes. Exit 0 for
success or no-op, 2 for refusals, 1 for runtime or guard failures. Human
output reuses the classic printers; refusals print the message plus hint to
stderr.

Undo replays the returned `inverse_ops` with the returned
`fingerprint_after` as its new `expect`:

```json
{ "schema_version": 1, "expect": "<fingerprint_after>", "ops": "<inverse_ops>" }
```

On a prose album these ops are a plain write, so the rules can refuse an undo that
would bring back a problem the write fixed. The `inverse` of an `expect_records`
envelope has no such limit.

### Updating several records at once

An envelope guarded by `expect_records` instead of `expect` updates several
records of one album in one all-or-nothing write. Each op names its record with
`stem`:

```sh
bob records update zettel -i cut.json -d
```

```json
{
  "schema_version": 1,
  "expect_records": {
    "sase_is_a_meta_harness": "sha256:…",
    "auto_retry_agent_failure": "sha256:…"
  },
  "ops": [
    { "op": "field.set", "stem": "sase_is_a_meta_harness", "field": "status", "value": "cut" },
    { "op": "field.set", "stem": "auto_retry_agent_failure", "field": "status", "value": "cut" }
  ]
}
```

- **Targets.** An op without a `stem` targets the command's `STEM`. Leave `STEM`
  out when every op has a `stem`. `--open` still needs it.
- **Fingerprints.** Every edited record needs its fingerprint in
  `expect_records`. A record that is listed but not edited still guards the
  write.
- **Fields.** Each field may appear at most once per record. An `order.move` counts
  as that record's `order`.
- **One write.** bob plans every record together, rebuilds the album index and
  walk once, and installs all the files in one guarded transaction. If any
  record is stale, invalid, or fails to install, no file changes.

On a prose album, `order.move` places a beat among its siblings:

```json
{ "op": "order.move", "stem": "audited_reads", "after": "memory_webs_grow" }
```

It takes exactly one of `before` or `after` with a sibling's stem, `first: true`, or
`last: true`. Moves run in envelope order once the field ops are settled, so one
envelope can give a beat a new host and place it there. The moved record needs its
fingerprint, as any edited record does. Siblings that Bob renumbers don't: Bob
guards them itself, and lists them in `records[]` and `inverse`.
[`bob records reorder`](#story-order) sends one `order.move` and returns this same
response with `command: "reorder"`.

The response keeps the single-record keys for the command's `STEM`; without
`STEM` they are null or empty. It adds:

| Key | Value |
| --- | ----- |
| `records[]` | One entry per edited record, in envelope order, with the same per-record keys: `stem`, `path`, `changed`, `markdown`, `properties`, `changes`, both fingerprints, `inverse_ops`, both groups, `consequence`, and `warnings`. |
| `inverse` | One envelope that undoes the whole write. |
| `consequence` | One sentence for the whole envelope. |

`album_index`, `walk_files`, and walk warnings appear once, at the top level.
Albums reports list the `record_batch_v1` capability when bob accepts this form.

A refusal adds `error.stem`, the record that caused it, with `records: []` and
`inverse: null`. A `stale_record` refusal carries the current state of every
stale record in `stale_records[]`, and the first of them as `record`. These codes
belong to this form:

| Code | Refuses when |
| ---- | ------------ |
| `envelope_missing_stem` | An op names no `stem` and the command has no `STEM`. Also when an `expect` envelope comes without `STEM`. |
| `envelope_missing_expect` | An edited record has no fingerprint in `expect_records`. |
| `envelope_duplicate_record` | Two spellings in `expect_records` or `restore` name one record. |
| `envelope_conflicting_expect` | The envelope has both `expect` and `expect_records`. |
| `envelope_restore_invalid` | A `restore` entry disagrees with the ops. |
| `envelope_order_move_place` | An `order.move` names no place, or more than one. |
| `envelope_order_move_unguarded` | An `order.move` comes in an `expect` envelope, which can't renumber siblings. |
| `order_move_unbound` | The album isn't a ready prose album, or has no number field `order`. |
| `order_move_no_role` / `order_move_not_sibling` | The record has no role, or the neighbour isn't its sibling. |

To undo, send `inverse` back unchanged and without `STEM`:

```sh
bob records update zettel -i cut.json -f json | jq .inverse > undo.json
bob records update zettel -i undo.json
```

Undo returns each record's frontmatter to its exact earlier bytes, including
comments, quoting, and key order. When plain ops can't do that, `inverse` also
carries `restore`, which maps a stem to the `expected` and `prior` frontmatter.
bob writes this block, and clients only pass it along. It applies while the note
still reads `expected`. If the note was reformatted since, the ops apply on their
own and the newer formatting stays. A `restore` entry can't change a field that
no op names. On a prose album, `restore` also covers a record whose problem this
write fixed, and a record restored to its exact bytes isn't judged by the
[beat rules](#writing-beats). The index and walk lines are rebuilt, not restored, so one that was
stale before the write can come back current.

### Reading one record

`bob records show TYPE` prints that kind's schema, choice labels, defaults,
and the top five suggested values. A described field prints its sentence,
dimmed, under its header; a field with `always_sets` adds `always sets:
<targets>` on its header. A field with any described choice or
[rule](#choice-field-rules) lists its choices one per line as
`key · label — description` plus a dim rule gloss, indented by outline
depth. With an optional `STEM` it resolves one
existing note the same way `bob records update` does and prints a read-only
card of that record.

```sh
bob records show restaurant ninja_sushi
bob records show zettel bead_lifecycle -f json
```

JSON keeps today's schema payload and adds `fields[].values` (the full ranked
suggestions; `top_values` stays capped at five) plus a `record` object:

- `stem`, `path`, `title`, `heading` (the first H1, `null` when the note has none), `created`
- `fingerprint` and `schema_fingerprint`
- `frontmatter_end_line`, `group` (`{field, value, label}` or `null`) from the
  index's own group field
- `properties[]`: schema fields in declaration order with `state`, typed
  `value`, `display`, `raw`, and the 1-based YAML `line` (or `null` when the
  key is absent). Rule-filled fields add `source: "rule"` and
  `rule_by: {field, field_label, choice, choice_label}`
- `identity[]`: `parent`, `type`, `title`, and `created` when present
- `other[]`: remaining keys, each with a `legacy` flag from the album's
  `legacy` patterns
- `findings[]`: this note's `bob records check` diagnostics
- `walk`: `{state, reason, position, total, prev, next, group, prev_group,
  next_group}` from the album ring (`prev`/`next` are `{stem, path, title}` or
  `null`, and `group` is `null` when this album is ungrouped). Group metadata
  is `{field, value, label, index, count, position, size}`; index and position
  are one-based, count is the occupied group count, and size is this group's
  membership. Group stops are `null` with fewer than two occupied groups;
  otherwise each is `{value, label, head, wraps}` for the adjacent group's
  first record. `wraps` is true only when crossing the first/last group edge.
  The entire walk is `null` when the album is held. `state` is `current`, `missing`,
  `stale`, or `damaged`; `reason` names the damage (`extra_text`,
  `duplicate_lines`, `no_frontmatter`) or is `null`. The count is rendered
  live and never stored.

`state` is `set`, `missing` (empty required), `none` (empty optional), or
`invalid` (the stored value fails validation; `raw` keeps it). The record
fingerprint is `sha256:` plus 64 lowercase hex digits over the parsed
frontmatter mapping (canonical JSON with sorted keys and typed scalars kept
distinct) together with the album schema fingerprint. Body bytes, YAML
formatting, and key order do not affect it.

The command never writes, repairs, locks, or commits. A missing stem, a
parent mismatch, or a record outside its album folder exits 2 with a typed
JSON `error` (`code`, `message`): `record_not_found`,
`record_parent_mismatch`, or `record_outside_album`. It never impersonates
an empty record. Human output is a colored card: title, album crumb,
`N of M · ‹ prev · next ›` (or `1 of 1` for singleton rings, omitted when
held), a muted `walk line {state} — bob albums sync` hint when the line is
not current, label/value rows, missing marks, findings, and the other-key
count.

## Adding a record kind

Create an album with [`bob albums create`](#creating-an-album), then add
optional fields under `record.fields` in the album note. Capture records with
`<title> @<stem>/` or use `bob records new`. The hidden `bob records init`
command always exits 2 and explains that `bob albums create` is the supported
setup path.

## Related

- [Capture](capture.md#record-notes)
- [Capture syntax](reference/capture-syntax.md#record-notes)
- [Areas](areas.md#root-album-slices)
- [Highlights create: album editions](highlights-create.md#album-editions)
- [JSON outputs](reference/json-capture.md#album-reports)
- [JSON outputs](reference/json-capture.md#record-reports)
- [JSON outputs](reference/json-capture.md#record-notes)
- [Task types](task-types.md)
- [Question tasks](questions.md), which file their answers as records
- [Ask a question and keep the answer](guides/ask-a-question.md)
- [`bob albums` CLI](reference/cli/albums.md)
- [`bob records` CLI](reference/cli/records.md)
