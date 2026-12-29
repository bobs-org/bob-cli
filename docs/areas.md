# Areas

An area is an ongoing sphere of responsibility with no end state. It is a
vault Markdown file with frontmatter `type: "[[area]]"`. Children name their
parent through `parent:`; every area note with sub-areas, and the vault
root, carries a bob-owned nested [`## Areas`](#the-catalog)
catalog that `bob areas list` and `bob areas check` report.

## The root

The root is the snapshot file at the exact top-level path named by
[`vault.root_file`](reference/configuration.md#vault) (`root.md` by default),
the same identity as the vault root. It has no frontmatter requirement.
It is a terminal sentinel: its own `parent:` is never followed
and it is never a catalog row, even when a fixture types it
`type: "[[area]]"`.

- If the vault root file is missing, `bob areas` reports one `area_root_missing`
  warning on its path.
- While the root is missing, parents that target the vault root or
  `area`/`area.md` get no per-area finding: the single root finding
  covers them.
- While the root is found, a parent that resolves to exact `area.md`
  still counts as a top-level edge to the sentinel, plus a soft
  `area_parent_legacy_root` warning for one train.
- An edge reaches the sentinel only when the parent resolves to the exact
  top-level vault root path. Any nested namesake (such as a tag page or
  `sub/<root_file>.md`) is judged like any other note.
- Bob never creates the root file. `type.md` and other type notes never
  host.

Every top-level area is parented to the vault root (for example `"[[root]]"`
with the default setting).

## Hosts and membership

**Hosts** are the root when it has at least one top-level area, plus every
area note with at least one valid child edge.

The children are notes classified as areas (outside `done/`, excluding the
root itself) whose scalar `parent:` resolves to the root or to another
area. Each area produces at most one parent finding. All parent and cycle
findings are errors; none of them creates a row.

Aliased (`[[love.md|love]]`), path, and heading link forms resolve the way
the Projects catalog resolves them.

For a cycle, the parent edges of the cycle members are dropped. Edges from
non-members into a member remain, so a bad ancestor never suppresses valid
edges beneath it: that member still hosts its valid children.

**Cleanup.** An area note, project note, or the root that holds an owned
`[!areas]` region but is not a host has that region removed. Examples are a
former host whose last child left, or an area retyped as a project. The
heading goes only when its section is then blank. Notes of any other kind
are never touched: an `[!areas]` callout there is authored content.

## Findings

Hard errors:

| Code | Trigger |
| --- | --- |
| `area_parent_missing` | No `parent:` value |
| `area_parent_list` | List-form or duplicate `parent:` keys (more than one parent) |
| `area_parent_unresolved` | Target resolves to no note (suppressed for vault-root/`area` targets when the root is missing) |
| `area_parent_ambiguous` | Target matches several notes |
| `area_parent_self` | Target is the area itself |
| `area_parent_kind` | Target is neither the vault root nor an area note |
| `area_cycle` | The resolved area-to-area walk revisits a note or exceeds 16 hops |
| `area_catalog_damaged` | Malformed `> [!areas` opener; carries the opener's line number |

Soft warnings:

| Code | Trigger |
| --- | --- |
| `area_root_missing` | The configured vault root file does not exist |
| `area_parent_legacy_root` | Parent resolves to legacy `area.md`; set parent to the vault root link |
| `area_parent_unquoted` | Parent otherwise resolves, but uses the unquoted `[[x]]` spelling |
| `area_summary_long` | Summary exceeds 140 characters |
| `area_summary_multiline` | Summary spans multiple lines |
| `area_catalog_stale` | Catalog is missing or differs from the planned rows |

A missing summary is never a finding. Body prose is never scraped.
`area_catalog_stale` covers both missing and stale catalogs, with distinct
messages. Findings never rewrite a file.

## The catalog

Every host lists its whole descendant area forest, nested. Each row is:

```text
> {two spaces per depth}- **[[link]]**[ — summary]
```

The callout is `> [!areas]`, then a lone `>`, then the rows. That is the
same shape the Notebooks and Projects callouts use.

```markdown
## Areas

> [!areas]
>
> - **[[body]]**
> - **[[cash]]**
>   - **[[garden]]**
>   - **[[recur]]**
```

- **Link.** The note stem, or `path-without-md|stem` when the stem alone is
  ambiguous.
- **Summary.** Optional one-line `summary:` rendered as inert text. Titles
  and hues are never stored.
- **Order.** Siblings sort A–Z by stem, ignoring case, with a path
  tie-break.
- **Nothing else.** No glyphs, counts, dates, titles, or hues. Everything
  visual is drawn by clients.

**Placement.** The first write uses the `AREAS` region spec: heading
`Areas`, callout `areas`, before the first real H2, else at EOF. Project
catalogs sit after an existing `## Areas` section. On a host that gets
every catalog at once, the first-write outline is Areas, then Projects,
then Notebooks, then Albums, then Tasks.

**Heading adoption.** If a host has no owned region but has a real
(unfenced, after frontmatter) H2 titled `Areas`, the first write puts only
the callout at the end of that section. The heading is never duplicated,
and the first such heading wins.

**Ownership.** Bob owns exactly the `> [!areas]` callout bytes. The heading,
its position after the first write, and every other byte belong to the
note. Duplicate well-formed regions self-heal by keeping the first. A
malformed `> [!areas` opener is damage: that host is left byte-identical
and reported, while other hosts still apply. The BOM and CRLF endings
survive.

**States.** `missing` (required content, no region), `stale` (differing or
removable content), `current`, or `damaged`.

**Section protection.** `## Areas` is never a section-bullet target or
completion row: `@love#areas` refuses with `areas_section_generated`.

## Agent instructions

`agent_instructions` on an area tells agents what to do on every task in that
area or beneath it, sub-areas and projects included:

```yaml
agent_instructions:
  - "Check the relevant tests first."
```

Use it for guidance that holds for the whole area. A nearer note's instructions
win over an area's, and the text may be published with a task's bead. The
vault root never contributes. See [Agent instructions](agents.md#agent-instructions) for
the accepted values and for when a repository's memory, a SASE block, or the
task's own notes fit better.

## Root album slices

A [root album](records.md#root-albums) (parented to the vault root) is not a
structurally owned child of any area note. `bob albums sync` never writes
record-dependent rows into an area's stored `[!albums]` callout for those
records, and the vault root never gets a stored `## Albums` catalog.

`bob albums list -f json` emits per-area `slices[]` on each root album
(direct area only, `count > 0`). An album that files its records by
[`root`](records.md#root-fields) counts each one under the nearest area at or
above its root, worked out when the report is read. Area Cards paint a
`🌳 <ROOT>` slice badge (for example `🌳 ROOT` or `🌳 LIFE`) at
render time whenever `slice.count > 0`, including areas with zero owned
albums. Cold reports omit slice rows rather than painting zeros. Clicking
the album title opens the album; clicking the local count or lead chip opens
`slice.first_record_path`. See
[Area and Project Cards](reference/plugins/area-and-project-cards.md) and
[Root Card](reference/plugins/root-card.md).

## Commands

`bob areas` lives in the Vault section of `bob --help`, alphabetically
between `albums` and `articles`. Bare `bob areas` defaults to the read-only
`list`.

```text
bob areas [list] [-b DIR] [-f human|json]
bob areas check [-b DIR] [-f human|json]
bob areas sync [-b DIR] [-d] [-f human|json]
```

- Every long option has a short alias; options stay alphabetical.
- Findings do not make `list` nonzero. `check` exits 1 on any error
  (including a damaged catalog), 0 for warning-only or clean reports, and
  2 on usage errors.
- Real I/O failures are reported, never converted into a misleading clean
  scan.
- `list` and `check` are read-only: vault bytes, index, and HEAD are
  unchanged.

| Command | Exit |
| --- | --- |
| `list` | 0 |
| `check` | 1 on any error (including a damaged catalog), else 0 |
| `sync` | 1 on any damaged catalog or write failure, else 0 |

## Sync

`bob areas sync` repairs every generated `## Areas` catalog in one guarded
transaction. A real run takes the shared vault lock, pre-syncs, plans from
one complete snapshot and refuses a partial scan, installs preimage-guarded
edits through `host_catalog::txn`, verifies by re-planning, then makes one
scoped commit `areas: sync catalogs (N notes)` and post-syncs. `-d` prints
colored diffs and writes nothing. A no-op run commits nothing.

A malformed `> [!areas` opener is damage: that host is left byte-identical
and reported, while healthy hosts still apply.

## Nightly

Nightly runs the `areas` step immediately before `projects`, giving the
order: vault-sync, task archive, articles, period notes, areas, projects,
notebooks, albums, vault-sync. The step repairs generated area catalogs and
makes one `areas: sync catalogs (N notes)` commit only when a catalog
changed; a failure here never stops the final sync.

Human `list` prints `Areas · N areas · M catalogs`, the tree rooted at the
root's stem drawn with `├─ └─ │` connectors, then unplaced areas. Each row
shows a `●` in the area's hue (muted is dim) and the bold stem, then the
dim explicit title when `titled`, the dim ` — summary`, and dim chips
`N projects` and `● today` (direct counts, hidden at zero). The footer is
one of: `✓ N catalogs current`; `! N catalogs stale · run bob areas sync`;
or a red damaged line `path:line [code] message`. A findings summary
points at `bob areas check`.

Human `check` groups findings by path: errors as `✗`, warnings as `!`, each
`path:line [code] message`. Then a summary `N areas · E errors · W
warnings`, or `✓ areas match the contract` when clean.

Output respects `NO_COLOR` and piped output.

## JSON

Every envelope carries `schema_version: 1` and emits no ANSI escapes or
human preamble. List and check share one report shape; `check` uses
`"command": "check"`. `ok` is false when any error-severity finding exists.
`root.path`, `root.stem`, and the root catalog's `path` / `host` follow
[`vault.root_file`](reference/configuration.md#vault) (`root.md` / `root` by
default).

```json
{
  "schema_version": 1,
  "ok": true,
  "command": "list",
  "root": { "path": "root.md", "stem": "root", "state": "found" },
  "areas": [
    {
      "path": "cash.md",
      "stem": "cash",
      "link": "cash",
      "title": "Cash",
      "titled": false,
      "summary": null,
      "parent": "root.md",
      "parent_raw": "[[root]]",
      "depth": 1,
      "top": "cash",
      "hue": "magenta",
      "hue_source": "color",
      "children": ["garden.md"],
      "projects": { "direct": 2, "subtree": 2 },
      "today": { "direct": 0, "subtree": 1 },
      "issues": [],
      "contract_issues": []
    }
  ],
  "catalogs": [
    {
      "host": "cash",
      "path": "cash.md",
      "kind": "area",
      "state": "current",
      "rows": [
        { "path": "garden.md", "link": "garden", "depth": 0 }
      ],
      "issues": []
    }
  ],
  "findings": [],
  "counts": {
    "areas": 19,
    "top_level": 7,
    "hosts": 5,
    "errors": 0,
    "warnings": 0,
    "catalogs": { "current": 5, "missing": 0, "stale": 0, "damaged": 0 }
  }
}
```

- `root.state` is `found` or `missing`; `root.path` is null
  unless the state is `found`.
- `areas[]` is tree order (depth-first from the root, siblings A–Z),
  followed by unplaced areas A–Z. `depth` is 1 for top-level areas;
  `depth` and `top` are null when there is no valid chain to the root.
  `parent` is the resolved path of a valid parent, else null.
- `title` comes from the same title derivation notebooks use. `titled` is
  true only when that title came from an H1 or an alias rather than the
  stem.
- `hue` and `hue_source` come from Pomodoro home resolution.
  `hue_source` is `color`, `muted`, or `hash`. Clients render the hue bob
  reports. The root has no hue.
- `contract_issues[]` is additive setting lint for the Area Card foot
  (`note_offclock_shadowed`, `area_color_invalid`, parent/summary codes,
  `agent_instructions_*`, …).
  Catalog stale or damaged codes stay on `issues` and `findings`. See
  [Settings contract](props.md#settings-contract).
- `projects.direct` counts non-terminal project notes whose nearest area
  on their parent walk is this area (through projects, notebooks, and
  albums, 16-hop cap). `subtree` adds descendant areas.
- `today` counts distinct Today tasks from `bob plan`'s daily-note
  pipeline. Each task is attributed to the nearest area on the home walk,
  including a valid `[root::]` override. A missing daily note yields
  zeros. Today data is report-only and never written.
- `catalogs[]` has one record per host or cleanup note, sorted by path.
  `kind` is `root`, `area`, or `project`. `rows[].depth` is relative to
  the host (0 is a direct child). `counts.hosts` counts catalogs with at
  least one row.

See `docs/reference/vault-format.md` for note types and
`docs/reference/json-capture.md` for the report schema.
