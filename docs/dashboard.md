# Dashboard navigation and child pages

The Dashboard (`dash.md`, alias Dashboard) is the calm place to choose
work, review its health, and open supporting collection and task pages.
Its navigation sits immediately after `# Dash`, above `## Tasks`, as
three labeled rows in exact reading and keyboard order: Review, Work,
Browse.

| Group | Badges, left to right | Purpose |
| --- | --- | --- |
| Review | NEW · ROTTEN · CROWDED | Intake, aging work, crowded notes |
| Work | TODAY · REVIEW · WIP · NEXT · READY | Today's plan, agent results waiting on you, and the actionable lanes |
| Browse | PROJECTS · REFERENCES · BLOCKED · STATS ↗ | Open supporting collection and task pages |

Grouping is navigation only. It never changes the freshness walk, lane
semantics, caps, or review sequence, and the Projects collection badge
is not the freshness PROJECTS tier.

## Work badge colors

TODAY, REVIEW, WIP, NEXT, and READY use the same count-to-limit colors in daily `bob-plan`
blocks and on `dash.md`. WIP is the badge of the PENDING lane: the short name helps the
daily badges fit on one line, and the badge still opens `dash#PENDING Tasks`. Counts and limits use exact integer comparisons, never rounded
displayed percentages. For an available nonnegative integer count `n` and positive
integer limit `L`, the colors are:

| Condition | Color |
| --- | --- |
| `n === 0` | grey |
| `0 < n < 2 * L / 5` | blue |
| `2 * L / 5 <= n < 3 * L / 5` | green |
| `3 * L / 5 <= n < 4 * L / 5` | yellow |
| `4 * L / 5 <= n < L` | orange |
| `n === L` | magenta |
| `n > L` | red |

Check zero, strict excess, and exact equality before descending through 80%, 60%, and
40%. Small caps skip bands: cap 1 goes grey → magenta → red, and cap 3 goes blue →
yellow → magenta. Orange first appears at cap 5 (`4/5`). At REVIEW's default cap of 8,
1–3 is blue, 4 green, 5–6 yellow, 7 orange, 8 magenta, and 9 or more red. A NEXT section at `15/15` is
magenta even when a larger whole lane makes it over the whole-lane cap; that condition
remains informational and does not make the section over.

TODAY uses `budget.links` for its count and limit. Types over their cap still override
TODAY to red; types exactly at cap leave the link-based color intact. A missing ledger or
invalid count remains unavailable (`–`). Orange (80% up to the cap) and magenta
(exactly at the cap) are presentation states, not lints or `over` conditions. Magenta
marks a lane that is exactly full, and no other Bob chip uses that hue.

[REVIEW](plan.md#the-review-lane) holds the In Progress tasks whose agent returned,
failed, or is asking you something. PENDING holds the rest, so no task is in both. REVIEW
in the Work row is a lane, while the Review row is about task freshness.

Daily `bob-plan` REVIEW/WIP/NEXT/READY badges use the same live section counts and colors,
including on older daily notes; older notes retain their own TODAY ledger but use current
live REVIEW/WIP/NEXT/READY counts. CLI warnings and navigation notices continue to check
the whole lane, including TODAY, while daily `bob-plan` cap lint lines follow the
displayed section counts. An unavailable count remains `–` with neutral styling
and unavailable accessibility text; it is never converted into numeric zero. Missing
ledger data or a missing Pomodoros section remains unavailable, rather than a synthetic
`0/limit`.

NEW, ROTTEN, and CROWDED share one Review count rule: muted grey with `0 ✓` when the
count is zero, red for every positive count, and `–` when unavailable. ROTTEN follows its
displayed count even below the escalation threshold or after the upkeep budget is met.
Daily `bob-plan` blocks show CROWDED right after READY only while it is red; zero and
unavailable render nothing there, and the dash keeps its always-on chip.

BLOCKED is informational and has no cap. Its count stays available for navigation and
uses the same informational accent as PROJECTS and REFERENCES regardless of its size.

## REVIEW section

The Work row shows the REVIEW badge between TODAY and WIP without any edit to `dash.md`.
When the note's script asks Bob Ledger Tools for the PENDING lane's badge, the plugin draws
REVIEW in front of it. A script that also asks for `"review"` still gets one badge.

A REVIEW section is optional. `dash.md` is your own vault note and does not ship with Bob,
and without that section the returned tasks are listed under `PENDING Tasks`. The badge
opens the right place in both cases, in daily notes as well:

| `dash.md` has | REVIEW opens |
| --- | --- |
| `REVIEW Tasks` | `dash#REVIEW Tasks` |
| only `PENDING Tasks` | `dash#PENDING Tasks` |

Its tooltip text for screen readers names the heading it will open. WIP always opens
`dash#PENDING Tasks`.

To list the returned tasks on their own, make these two edits by hand.

**1. Add the section.** Paste this above `### PENDING Tasks`:

````markdown
### REVIEW Tasks

```tasks
status.type is IN_PROGRESS
filter by function globalThis.app?.plugins?.plugins?.["bob-ledger-tools"]?.api?.isInReview?.(task) === true
filter by function globalThis.app?.plugins?.plugins?.["bob-ledger-tools"]?.api?.isToday?.(task) !== true
filter by function globalThis.app?.plugins?.plugins?.["bob-ledger-tools"]?.api?.isSnoozedToday?.(task) !== true
sort by created
```
````

**2. Take those tasks out of PENDING.** In the `### PENDING Tasks` block, add this line
right after `status.type is IN_PROGRESS`:

```text
filter by function globalThis.app?.plugins?.plugins?.["bob-ledger-tools"]?.api?.isInReview?.(task) !== true
```

No In Progress task is then listed in more than one of the TODAY, REVIEW, and PENDING
sections.

The edits do no harm with a `bob-ledger-tools` older than 1.210.0, which has no
`isInReview`: REVIEW is empty, and PENDING lists every task. The automatic badge needs
1.222.0. A headless `bob query` of these blocks has no plugin to ask, so it gives the same lists.
Use `bob plan` for the count.

## Child pages

Root-level notes with hierarchy from frontmatter `parent: "[[dash]]"`:

- `dash_projects.md` (alias Dashboard Projects): `# Projects`,
  `[[dash|← Dashboard]]`, one short description of active projects, and
  `![[projects.base#🚀 Active]]`.
- `dash_references.md` (alias Dashboard References): `# References`,
  `[[dash|← Dashboard]]`, one short reading-queue description, one empty
  ` ```bob-reading-board ` fence, and `![[refs.base#🔖 Reading Queue]]`. The
  board is a read-only kanban (Reading, Next, Ready, Snoozed) drawn from
  `bob ref list` JSON; the table follows it. The REFERENCES badge still
  counts the Reading Queue Base view, not the board. The board's fence,
  lanes, and keys are in [ref.md](ref.md#reading-board-in-obsidian). The
  **Open Reading Board** command opens this page, as **Open Stats** opens
  `dash_stats`.
- `dash_stats.md` (aliases Stats, Dashboard Stats): `# Stats`,
  `[[dash|← Dashboard]]`, one short derived-metrics description, and one
  empty ` ```bob-stats ` fence. The Browse row ends with a label-only
  `STATS ↗` chip (no count) with the same chip chrome, hover preview,
  and click/Enter/Ctrl-click behavior as the other Browse chips. The
  block draws the schema-1 report from `bob stats`; metric meanings,
  the review journal, and CLI options live in
  [stats.md](stats.md). The daily-note counterpart is the
  [Day strip](stats.md#day-strip).

Neither child carries `type: [[project]]`, and no project or reference
note moves. The two `.base` files keep all views, filters, columns,
formulas, grouping, and sorting. The badge always describes the child's
default view, even if a visit switches the embedded table elsewhere.

## Count scopes

- PROJECTS links to `dash_projects`: project notes in the Active view,
  counted once per path. Tooltip:
  `N projects in Active (wip). Open Projects.`
- REFERENCES links to `dash_references`: Markdown reference notes in
  the Reading Queue, counted once per path. Tooltip:
  `N references in Reading Queue (next, wip, ready). Open References.`

A successfully evaluated empty view is `0`. Incomplete metadata, a
failed source read, or an unrecognized view contract is `–` with a
short reason in the tooltip and accessibility label. One unavailable
collection never hides the other collection or any task badge.
Collection size is informational and never turns red.

## Source and view contract guard

`api.dashboardCollections` (namespace v1, top-level api stays v3)
mirrors the two default views without a general Bases interpreter.
Project type must resolve through Obsidian's link resolver to
`project.md`; a list type never counts. Project status must be exactly
`wip`: case matters, and a list status never counts. References use the
same exact status equality, the exact `ref/` prefix, and the Markdown
extension. No task-only Today, hide, freshness, schedule, or dependency
filters apply to either collection.

A note hidden by Obsidian's **Settings → Files and links → Excluded
files** counts in neither badge, because Bases leaves it out of the
table too. The plugin asks Obsidian's undocumented
`metadataCache.isUserIgnored(path)`. If that method is missing or
throws, only notes in a `_conflicts/` folder are left out.

The plugin parses both `.base` files with the existing Obsidian
`parseYaml` dependency and validates only membership-affecting
structure, including any result limit, tolerating presentation-only
changes. A changed filter or renamed view marks that collection
unavailable instead of advertising a stale count. To rename a view or
change its filter, change three things together: the Base, the child
page's embed, and the plugin's contract (its predicate and validator).
Base definitions load asynchronously outside the synchronous
`snapshot()`; metadata and vault events refresh open badges after a
short debounce, stale async completions are discarded, and widgets are
keyed by owning component and kind with cleanup on unload. There is no
per-badge polling, and `eval`, table DOM scraping, and private Bases
query APIs are never used.
