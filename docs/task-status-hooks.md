# Task Status Hooks

`bob task reconcile` (formerly `bob task-status-hooks`, still accepted)
makes the current Pomodoro ledger the source of truth for active Obsidian
Tasks promotions and structural cleanup. Run it after capturing or closing
Pomodoro-linked work, after `bob projects sync` writes schedules, and as
part of any vault maintenance that should leave Next, In Progress, and
Blocked markers consistent with today's ledger.
For scheduled task reconciliation and its daily-note readiness gate, see the
[`bob tick` contract](tick.md).

In practice it:

- Owns vault-wide Blocked recovery and completed-reference retirement,
  including after a `bob capture x` close, which deliberately leaves both
  to this command
- Promotes tasks linked under today's open Pomodoros to Next (`[*]`), leaving
  In Progress (`[/]`) alone
- Never lowers Next (`[*]`) or In Progress (`[/]`) when links disappear:
  lanes are sticky and only an explicit release returns them to Ready.
  (In Obsidian, Alt+[ / Alt+] move a linked task between Next and In
  Progress, and reconcile keeps both.)
  The single exception is a Next task that lives in a canonical daily note
  or the selected current ledger, which still clears once unlinked and stale
- Follows task dependency links only on each task's managed Depends-On
  line (`⛓️ **DEPENDS ON:**`, see the
  [task dependency contract](task-dependencies.md)) and promotes those
- Marks a task Blocked (`[?]`) when it has an open Dataview dependency or a
  future `[scheduled:: YYYY-MM-DD]` date
- Cleans the ledger: de-duplicates links across open Pomodoros, retires
  completed references, removes links to canceled tasks, consumes live Task
  Links to effectively Blocked tasks under today's open Pomodoros, deletes
  childless Pomodoros, and repairs `🍅` markers
- Settles ended off-clock Event Tasks still parked under an unstarted `()`
  placeholder into closed `[off:: Nm]` MEETs, trimmed around on-clock
  sessions, and completes their task rows (see
  [Settled off-clock events](#settled-off-clock-events))
- Sorts completed timed Pomodoros in canonical daily notes by start time,
  carrying each moved entry's child block with it (see
  [Sorted closed Pomodoros](#sorted-closed-pomodoros))
- Keeps today's Gap Notes on the unrecorded part of their stretch, repairing
  covered pins when the ledger proves the move (see
  [Gap Notes follow their stretch](#gap-notes-follow-their-stretch))
- Coalesces eligible closed, continuous, same-type Pomodoros in the selected
  daily ledger when task and type attribution stays exact (see
  [Coalesced continuous sessions](#coalesced-continuous-sessions))

The latest existing earlier daily note is a read-only recent-activity source:
it supplies the rank an otherwise-unblocked Blocked task recovers to and the
grace that keeps a directly referenced daily-note Next task, but it never
promotes a Ready task and is never written. Completed-task references are retired as struck,
non-embedded links. Live non-transcluded links on dedicated Task Link bullets beneath completed
Pomodoros carry the machine-owned `🍅` marker; mentions, embedded links, and
provenance-unknown retired links do not. Links beneath open Pomodoros are unmarked. A link to an
unambiguously canceled Tasks task is removed from an open Pomodoro without
changing the canceled task itself. Immediate cancellation pruning and later
reconciliation keep authored notes beneath a dedicated link, replacing that
link with the task's clean display text; other text on a mixed line stays.

## Contents

- [Usage](#usage)
- [Sync rules](#sync-rules)
- [Dependency lines](#dependency-lines)
- [Relation lines](#relation-lines)
- [Derived Blocked status](#derived-blocked-status)
- [Blocked task links are consumed](#blocked-task-links-are-consumed)
- [Status grouping](#status-grouping)
- [Pomodoro marker](#pomodoro-marker)
- [Guard rails](#guard-rails)
- [Retries](#retries)
- [Output](#output)
- [Sorted closed Pomodoros](#sorted-closed-pomodoros)
- [Coalesced continuous sessions](#coalesced-continuous-sessions)

## Usage

```bash
bob task reconcile [-b|--bob-dir DIR] [-d|--dry-run] [-f|--format human|json] [-r|--retry-timeout SECONDS]
```

The vault root comes from `--bob-dir`, then `BOB_DIR`, then `~/bob`. The current
daily ledger comes from `BOB_DAY_FILE` when set; otherwise it is
`<vault>/YYYY/YYYYMMDD.md` for the local date or `BOB_NOW` override. When the
selected filename has a valid daily date, that date anchors the historical
lookup and future-schedule boundary even for a fixture or manual override.
Otherwise the effective current date is the anchor. A task scheduled after
the anchor is future; the anchor date itself and earlier dates are not.

Starting strictly before the anchor, the command selects the newest existing
canonical `<vault>/YYYY/YYYYMMDD.md` file. Missing intervening days or weeks
and year boundaries need no special handling. Malformed names, mismatched year
directories, the anchor date, and future dates are ignored. No earlier daily
note is a valid result.

Use `--dry-run` to compute and print the complete sync without writing files.
Repeated successful runs are idempotent. Live runs retry certain transient
failures with jittered backoff, controlled by `-r, --retry-timeout SECONDS`
(default `120`); see [Retries](#retries).

The hidden `task-status-hooks`, `task-status-setter`, and `mark-next-tasks`
spellings remain compatibility-only dispatch aliases and show canonical
usage when asked for help, including the same retry behavior.

## Sync Rules

Within the current daily note's `## Pomodoros` section, the command reads block
links from indented bullets beneath open top-level Pomodoro entries:

```markdown
- [ ] Write and review (0900-0930)
  - [[dev#^write-design]]
  - Review [[Projects/Alpha#^parser-review]]
- [x] Earlier session (0830-0900)
  - 🍅 [[dev#^closed-session-link-is-not-a-next-source]]
```

Only links with a block fragment (`[[note#^block-id]]`) count. Ordinary note
links and heading links do not. Targets resolve by an exact vault-relative
path first and then by a unique, case-insensitive note basename. Ambiguous or
missing targets produce warnings and are not guessed.

The normal resolver is backed by the active vault scan described in
[Guard rails](#guard-rails). As a narrow archive exception, a current or
previous Pomodoro ledger link that names an exact normalized vault-relative
Markdown target beneath the top-level `done/` directory, such as
`[[done/dev_done#^finished]]`, may load that one archive note read-only. This
lets collection-rewritten terminal task links be struck, moved, removed when
canceled, or normalized for recent-activity identity without adding the
archive to active synchronization. Basename links do not search `done/`, and
parent traversal, missing archive files, missing task blocks, and conflicting
block IDs still warn.

The Bob Navigation Hotkeys Task Card already removes a task's live
links from today's open Pomodoros the moment that task is given a future
`scheduled` date (see
[projects.md](projects.md#deferring-a-task-prunes-it-from-todays-open-pomodoros)),
so by the time this command runs it typically sees a smaller root set — a
deferred task's dependency chain never got the chance to seed a promotion
here in the first place.

Before task statuses, completed-reference retirement, or relocation are
planned, the command removes cross-Pomodoro duplicates. For each link that
resolves to a scanned Tasks task, identity is the resolved vault-relative
Markdown path plus block ID. Explicit paths, unique basenames, same-note
targets, aliases, and embeds therefore compare equal when they name the same
task; the same block ID in different notes remains distinct.

Ownership follows file order. The first surviving line beneath an open
Pomodoro owns each resolved task on that line. A dedicated link-only line
beneath a later open Pomodoro is removed when any task on it is already owned
by a different open Pomodoro. Repeats within the same owning Pomodoro do not
cause removal. Every later conflicting dedicated line is removed in one run,
and a line selected for removal does not become the owner of its other links.

A prose line that mixes a duplicate link with other text or links stays. Its
duplicate completed links strike in place (`~~[[...]]~~`); live duplicates
stay live. The kept line still owns its new tasks, so later dedicated repeats
remain duplicates. Following nested lines remain unless independently
selected. If several duplicate tasks identify one dedicated line, the line is
removed and reported once with every canonical task identity. Links beneath
completed or cancelled Pomodoros, top-level entry lines, fenced examples, and
unresolved or non-task targets are not destructive cleanup candidates.

### Canceled Task References

After duplicate-line ownership is decided, every surviving block-link
occurrence beneath an open Pomodoro is checked against the Tasks status
registry. When an occurrence resolves only to tasks with a recognized
`CANCELLED` status, the link is removed. This includes conventional `[-]` tasks
and any configured single-character symbol whose `statusSettings.coreStatuses`
or `statusSettings.customStatuses` entry has type `CANCELLED`. The task itself
remains canceled.

What happens to the bullet follows the rules that
[blocked-link consumption](#blocked-task-links-are-consumed) uses:

| Bullet | Result | `action` |
| --- | --- | --- |
| Only canceled links, and no child list item or continuation paragraph survives | The bullet is removed | `removed` |
| Only canceled links, with surviving child list items or continuation paragraphs | Each link becomes the task's plain text; the children stay | `notes_kept` |
| Other text or links on the same line | Only the canceled link goes; the line and its children stay | `token_removed` |

For example, when `^draft` is canceled:

```markdown
- [ ] Current work (0900-0930)
  - [[blog#^draft]]
    - the opening needs a second example
  - [[blog#^draft]] then [[blog#^publish]]
```

becomes:

```markdown
- [ ] Current work (0900-0930)
  - Draft the post
    - the opening needs a second example
  - then [[blog#^publish]]
```

Plain, embedded, aliased, Pomodoro-marked, and exactly struck forms all
qualify. The plain text is the task's description without its tags, inline
fields, and block ID, or the block ID when no description is left. Nested
bullets are decided first, so a child that is itself removed, or that moves to
another Pomodoro, does not count as a surviving child. The spaces after a
removed link go with it, so the line's children stay nested under it.

Links that survive are treated as if the canceled one had never been there: a
live link still sets its task to Next or keeps it In Progress, and a completed
link is struck and moved as usual. Multiple qualifying occurrences on one
bullet produce separate records in occurrence order, all with the same
`action`.

Completing a task with `bob capture` runs the same planner over today's note, so
canceled links there follow the same rules.

Cleanup is limited to indented bullets owned by open Pomodoros in the selected
daily note. Links beneath completed or canceled Pomodoros, on top-level
Pomodoro lines, outside `## Pomodoros`, or inside fenced examples remain
untouched by this rule. Unresolved links and links that do not resolve to a
scanned Tasks task also remain and keep their warning behavior.

If one block ID matches several Tasks task lines, every match must have a
recognized `CANCELLED` type before the link qualifies. All-canceled
duplicates qualify; canceled/open, canceled/done, and canceled/unknown mixes
remain in place and produce an ambiguity warning. A physical line already
selected by cross-Pomodoro duplicate cleanup is deleted once and does not also
produce a canceled-reference report. Duplicate cleanup remains physical-line
only. When a completed parent bullet is relocated, canceled links beneath it
follow the same rules, so nested notes move with it.

The Task Card Cancel row in Bob Navigation Hotkeys, and a
[cancel-label commit](task-relations.md#17-cancel-labels), apply an
immediate prune of today's open-Pomodoro links using dedicated-bullet
/ token semantics: a dedicated link bullet with no authored child content is
removed with its subtree. When a child list item or nonblank continuation text
survives, the link becomes the task's clean display text and the child content
stays. Other bullets lose only the link token. Struck links,
closed Pomodoros, top-level entry lines, fenced examples, text
outside `## Pomodoros`, and other days' notes stay. Reconcile does
**not** re-derive that same cleanup. Its canceled-reference pass also
removes struck links, which the immediate prune keeps, and it keeps child
notes under a dedicated link bullet by replacing the link with the task's
clean display text.
Reconcile stays authoritative for later healing; the immediate prune is
the gesture's feedback.

### Empty Pomodoros

After duplicate-line removal, canceled-reference removal, blocked-link
consumption, completed-reference retirement or relocation, and marker repair
have been composed, the command removes childless Pomodoro entries from the
selected current daily note only when this pass emptied them. An entry must
have had a list-item child before the pass and none after it; an
already-childless placeholder stays. The cleanup is limited to recognized
column-zero open or completed ledger entries in the real `## Pomodoros`
section; nested checkbox
lookalikes, fenced examples, entries outside the section, and statuses that
the Pomodoro parser does not recognize are left alone.

A Pomodoro is kept when it has at least one real direct Markdown list-item
child, even when that child is plain prose and contains no resolvable task
block link. A closed row with a recorded span, `[t::]`, or `[off::]` is
also kept, preserving recorded session time. Fenced-example bullets do not
count. If this pass empties an entry that owns indented continuation text but
no list-item child, its whole entry block is removed so no orphaned text
remains. Line endings and the original final newline state are preserved.

Empty entries do not count toward the multiple-open-timed-Pomodoro guard and
are not selected as current or completed fallback destinations for completed
reference relocation. Multiple non-empty open timed entries still fail before
any write. Because empty cleanup runs after the other structural rewrites, it
removes entries whose last child was removed or moved away during the same
invocation, while retaining an entry that receives a moved child. Completion
retirement uses the same only-emptied rule; a second run after successful
cleanup is a no-op.

Dry-run reports the same deterministic removals without changing the vault.
Live runs write through the normal guarded snapshot, recovery, and retry path.

### Pomodoro type agreement

After blocked-link consumption and before the guarded write, reconcile runs
the shared name-agreement applier over today's open entries in the daily
output (falling back to the normalized daily note when it has no output).
Each entry's own direct children decide: live links add their missing types
in child order, unsupported types drop only when every child is live or
worked, and any prose or unknown child protects every existing type. MEET
entries, containers, and closed entries keep their names; a MEET entry
holding a non-MEET task reports `meet_mismatch` instead, unless the task is a
[question](questions.md#the-type-is-protected), which may stay there.

Name-tail edits are structural: they obey the quiet period and the
stale-input guard like the rest of the daily rewrite, and they extend the
guarded read-set to the type configuration (`types:`, `plan.default_type`,
`plan.reading_type`, `questions.type`) and the area and project notes the inheritance walk
read. A run changing any of these between planning and writing defers
instead of writing stale names. Renaming never empties an entry, so no
later cleanup is needed.

JSON adds `type_agreement` (`line`, `before`, `after`, `added`, `removed`,
`reason`) and `type_agreement_unrepaired` (`line`, `entry`, optional
`link`, `code`, `message`); `schema_version` stays 1. Human output prints
`≈ renamed — BEFORE → — AFTER (reason)` per rename (`would rename` under
`--dry-run`) and lists unrepaired items briefly. Dry run and apply plan
identical edits.

Costs: a hand-typed entry rename reverts when the links disagree, a
running session can be renamed while watched, and reconcile makes
unattended name writes behind the quiet period.
A second run after a successful cleanup is a no-op.

### Settled off-clock events

During structural cleanup, the command settles ended off-clock Event
Tasks still parked under an unstarted `()` placeholder. Every open Event Task
that is off-clock by the effective clock — `#off` (or a deprecated alias
`#offclock` / `#off-clock` / `#untracked`) or an inherited area/project clock
policy (`offclock: true` or a matching `offclock_types:` list), with `#on`
and `offclock: false` as overrides — whose buffered span
(`max(00:00, start − before)` to `end + after` from its `[buffer::]` field)
has ended and whose only Task Link sits under an open untimed `()` MEET
placeholder settles: back-to-back events cluster (`next.start ≤ cluster end`), every
on-clock timed session's span (closed or running) is subtracted, and each
remaining piece of at least 5 minutes becomes a closed
`- [x] (**SSSS-EEEE** [off:: Nm]) — MEET` in time order, linking
`🍅 ~~[[#^id]]~~` for each event it overlaps. The placeholder links move out
(the empty-Pomodoro rule then deletes a childless placeholder), and each
settled event row is completed (`[x]` plus its done date) through the same
completion path a timed close uses for a meeting that ended inside the
session. The closed MEETs occupy the buffered span, so travel and prep
leave no phantom gaps; the event row itself keeps its meeting span. A cluster
fully covered by on-clock sessions does not settle.
Cancelled, done, and unlinked rows never settle. Settling is idempotent, and
`--dry-run` previews it.
Reconcile settles only today's ledger; `bob gcal sync -D yesterday` closes
eligible ended Event Tasks in an earlier day's note instead.

Human output prints `◌ settled {title} {span} off the clock` per event
(`would settle` under `--dry-run`); JSON adds a `settled[]` array with the
event `title`, one-based `line_number`, `span`, `block_id`, created
`entry_line`, and `minutes`.

### Sorted closed Pomodoros

After settling, reconcile sorts completed Pomodoros with a valid `HHMM-HHMM`
span in the canonical daily note by start time. Ties keep file order. Only
those timed closed entries trade slots; open entries (including the running
row), placeholders, canceled or untimed entries, separators, prose, and fenced
lines keep their relative order. A moved
entry carries its full child block, including indented continuation lines and
blank lines followed by indented content. The pass repairs out-of-order
history on each reconcile and is idempotent. Sorting is structural, so the
quiet period and stale-input guard apply.

Human output prints a `sorted closed Pomodoros` section (`would sort` under
`--dry-run`); JSON adds `sorted_pomodoros[]` with each moved row's `name` and
`span`. The `Summary:` line includes the moved-row count.

### Gap Notes follow their stretch

After type agreement, reconcile plans Gap Note follows against the selected
daily ledger's composed postimage. A note attached before a settled write and
covered by that write follows the exact write-basis rule. Other covered notes
move only when the current ledger proves an unambiguous destination, using the
ledger-basis rule. Today's ledgers use the pinned planning time; a selected
past ledger uses the past-day policy. Unprovable covered notes stay in place
for `bob gaps check` to explain.

A move is staged in the same guarded daily-note write as the other reconcile
changes. It is structural, so the quiet period, stale-input guard, recovery
copies, and dry-run behavior apply. Reconcile reports moves only; it does not
repeat unprovable notes on each tick. A second run after a successful move is
a no-op.

On today's ledger only, the empty-bullet planner then runs on the composed
daily text. A bullets-only change still writes (it re-inserts a hand-deleted
childless bullet on an unnoted gap) and is structural. Human output prints one
dim line such as `◦ added 1 empty gap bullet` or `◦ added 1 empty gap bullet ·
pruned 2` (`would add` / `would prune` under `--dry-run`). JSON adds
`gap_bullets_added[]` (`at`, `start`, `end`, `minutes`) and
`gap_bullets_pruned[]` (`at`, `reason`), omitted when empty.

Human output prints `◦ moved gap note 11:55 → 12:10 · Lunch` (or `would move`
under `--dry-run`); ledger-basis moves append a dimmed `(ledger)`. JSON adds
`gap_notes_moved[]`, with `from`, `at`, `text`, one-based `line`, `start`,
`end`, `minutes`, `open`, and `basis` (`write` or `ledger`). The schema version
stays 1.

### Coalesced continuous sessions

After settling, reconcile coalesces runs only in the selected current daily
ledger when it is under the vault. It never edits an earlier daily note. A row
is eligible when it is a closed, child-bearing Pomodoro with the canonical
`- [x] (**SSSS-EEEE** [t:: Nm]) — NAME` or
`- [x] (**SSSS-EEEE** [off:: Nm]) — NAME` header. The bounds are four-digit
same-day times, the duration is plain minutes, and the non-empty name has no
trailing block ID. Open rows, placeholders, legacy bare spans, rows whose start
and end are the same minute, stopwatch or extra metadata, childless rows, and MEET rows stay unchanged.

Adjacent eligible rows coalesce only when no other Pomodoro or nonblank
column-zero line intervenes, the first end time exactly touches the next start,
both rows use the same clock, their ordered type components match after case
and whitespace normalization, and their direct children use the same
indentation. Any gap or change in type, clock, or indentation ends the run.
Children move verbatim and stay in order; blank lines between sessions are
removed, while blank lines inside a session's child block remain. Reconcile
repeats its greedy pass to a fixed point, so a second run is a no-op.

Every accepted join preserves the minutes Stats and period briefs attribute to
each resolved Task Link and each type component. Each closed session splits its
minutes evenly across deduplicated counted links, with any remainder assigned
to the first link; component minutes use the same split rule. A join that would
change any task or component share stays separate. Sessions counts still drop
by one for each pair of rows joined.

For example, three 5-minute FIX sessions with one distinct Task Link each
coalesce into one 15-minute row when the links remain distinct:

```markdown
- [x] (**0840-0855** [t:: 15m]) — FIX
  - 🍅 [[bob#^first]]
  - 🍅 [[bob#^second]]
  - 🍅 [[bob#^third]]
```

The JSON `coalesced_pomodoros` array reports the resulting `name`, `span`,
`clock` (`worked` or `off`), `minutes`, and ordered source spans and minutes.
Human output prints a `coalesced continuous Pomodoros` section, or
`would coalesce` under `--dry-run`.

### Plugin keymap cleanup

The Bob Navigation Hotkeys, Block ID Prompt, and Task Status Cycler plugins
apply the same childless-entry rule when a keymap removes Task Links. A gesture
deletes an entry only when it removes at least one link or line from that
entry and, after all of the gesture's edits to the note, no direct list-item
child remains. Plain prose children keep the entry; fenced example bullets do
not count. The whole entry block is removed, including continuation text, in
the same editor transaction or vault write as the link removal, so undo also
restores it. Cleanup of today's open Pomodoros is limited to open entries;
selected-link deletion and deferred-only completion can also remove an emptied
closed entry. Placeholders that were already childless are left alone.

A `Ctrl+Enter` close also applies completed-link retirement to today's open
entries at once: a dedicated link moves, struck, to the running session or else
the last completed one. The plugin does this itself, so it also works on
mobile, without a `bob` binary, and on unsaved buffers. Reconcile remains the
authority and repairs whatever the gesture leaves: it also moves prose lines
and strikes live links in completed entries, which the plugin does not. The
cases both sides must agree on are in
`tests/fixtures/ledger_retire/vectors.json`.

The rewritten Pomodoro section is scanned again after duplicate removal,
canceled/completed-reference structural rewrites, marker repair, and empty
Pomodoro cleanup. Only references that will actually be written contribute to
the direct desired-status map and dependency graph, except that live links to
effectively Blocked tasks still seed promotion in the same run and are
consumed afterwards. Thus a removed canceled root, a removed empty Pomodoro,
and any otherwise-unreachable dependency chain stop contributing desired Next
or In-Progress state in that same run, while a live link beside or beneath a
removed canceled link still contributes.

After resolving the surviving direct Pomodoro links, the command reads
dependency edges only from the linked tasks' Depends-On lines, per the
[task dependency contract](task-dependencies.md). Other child links are
content and do not affect dependency promotion. A Depends-On line is the
single managed first-child line holding a task's plain dependency links:

```markdown
- [ ] #task Ship the feature ^ship
  - ⛓️ **DEPENDS ON:** [[#^write-tests]] • [[Quality/Review#^review]]
- [ ] #task Write tests ^write-tests
```

Same-note and cross-note targets use the same resolver as Pomodoro links.
Every resolved line link to a scanned Tasks task is an edge. Links in
other child bullets, including plain links, embeds, and struck links,
are content and never edges. Links into `done/`, fenced examples, and
targets without a matching task block are never edges; archive targets
never warn. Other unresolvable line links emit a warning naming the
referencing task's file and line.

Block fragments are file-scoped: `Alpha.md#^review` and `Beta.md#^review` are
distinct graph nodes, and an explicit note path selects only its named
note. The active-rank graph deliberately traverses these resolved
path-plus-fragment links. Tasks metadata separately determines whether the
displayed status is Blocked, using vault-wide IDs such as `Alpha__review`.

Each surviving direct Pomodoro task has a minimum desired status of Next. A
direct task already In Progress instead seeds In Progress. Every dependency
inherits its source task's effective ranked status, using the order
`[ ] < [*] < [/]`. The effective status is the stronger of the incoming request
and the target's current supported status, so an already-In-Progress
intermediate task promotes lower-status descendants to In Progress. Multiple
parents merge by taking the strongest request.

Traversal uses a monotonic work queue and is cycle-safe: a task is revisited
only when its effective rank increases. Dependencies of dependencies are
included, while a task reached both directly and through a dependency is
counted as direct. Removing a Pomodoro link removes that task's otherwise
unreachable dependency chain from the desired map on the next run.

### Rolling Recent Activity

Status promotion still uses only the structurally normalized current ledger.
Separately, the command builds a recent-activity identity set from every
non-retired block link beneath a recognized Pomodoro in the normalized current
ledger and the selected previous daily note. A struck link is retired and does
not count; aliases, embeds, markers, alternate note spellings, and same-note
links normalize through the usual resolved vault-relative path plus block ID.
Each daily retains its own resolution context, so `[[#^local]]` resolves
against the daily where it appears even when both notes contain identical raw
link text.

The previous daily note is read-only. It never receives duplicate cleanup,
link retirement, marker repair, canceled-reference removal, Pomodoro
relocation, or task-status writes. If it has no `## Pomodoros` section, it is
the selected source with zero references; the command does not fail or fall
through to an older note. Non-retired historical links never promote a Ready
task to Next or In Progress. They feed two read-only consumers: the
recovery-only rank below, and the grace that keeps a directly referenced
daily-note Next task (`KeptNext`) while it remains recent.

Recent roots traverse the same eligible dependency graph as
current promotion roots with the same strongest-rank merge and cycle rules.
This produces a recovery-only rank for unblocking. A Blocked task reached
directly defaults to Next because Blocked has no active rank. An
already-In-Progress task on the dependency path can strengthen downstream
recovery to In Progress. A task absent from this graph recovers to Ready. A
directly planned Snoozed task adds a recovery-only Next rank, merged with the
strongest legitimate activity rank; it does not become a promotion root, add
dependency reach, or create a Pomodoro reference. The recovery rank does not
promote an ordinary Ready task. Daily-note Next grace also includes a directly
planned Snoozed task, so it stays Next while that row remains live or blocked.
Dependency-only recovery still follows the daily-note Next clearing policy
after its Blocked status is gone: a recovered Next outside a daily note stays
Next, while one inside a daily note clears unless directly recent or planned
in Snoozed. Snoozed rows remain byte-identical during reconcile.

Recent activity no longer clears anything. An In Progress task stays In
Progress wherever it lives, however long its links have been gone, and a Next
task outside canonical daily notes (or the selected current ledger) stays
Next. Note kind, directory names, and tags play no role in lane decisions.

## Dependency lines

Task dependency links live on one managed Depends-On line per the
[task dependency contract](task-dependencies.md) §2–§4; this section
summarises the R1–R10 reconciliation that section specifies. Only open
dependents (`TODO`, `IN_PROGRESS`, `ON_HOLD`, including `[?]`) are
reconciled; closed tasks are never touched, and the previous daily
note snapshot is never written.

Reconciliation (contract §4.2) projects each dependent's managed line
links into `[dependsOn::]` in line order (R1), adopting field ids into
a new canonical line when no line exists (R2),
healing a moved link when exactly one scanned task carries its block
id and an unaccounted field id (R3), and rewriting non-canonical
lines to the writer form. Targets without `[id::]` gain one; archive
(`done/`) targets keep their id without a warning and never block, and
their links keep the explicit `done/` path form (the only form the
hooks re-resolve, since `done/` notes sit outside the note index).
Unresolvable links stay verbatim with an `unresolved_dependency_link`
warning and never block, while their unaccounted field ids stay on as
heal breadcrumbs (R4). Non-task targets (R5), self links (R6), and
cycles (R7, every member stays Blocked) warn and are never projected.
Links in other task-body children are content (R8). Label-only lines
are deleted with the field (R9); malformed lines warn and are left
alone (R10). A removal is
never inferred from a missing line — only a present line drops ids —
and lines are never moved or reordered. Projection-only notes flow
through the same guarded snapshot, recovery, and retry path as status
writes and count as structural, so the quiet interval still defers
notes modified less than 2 s ago.

Every run reports `dependency_projection_updates` (kinds
`dependent_field`, `target_id`, `line_removed`),
`adopted_dependency_lines`, `healed_dependency_links`,
`canonicalized_dependency_lines`, and
`dependency_warnings` (`{kind, path, line, detail}`) in JSON, with
matching human sections, a `Dependencies:` summary line, dependency
counts appended to the `Summary:` line, and stderr warnings. A second
run over a reconciled vault reports no dependency changes.

After that projection, a second pass writes the generated `🧱 **BLOCKS:**`
mirror on every open prerequisite (`docs/task-dependencies.md` §14).
It uses the accepted explicit edges from R1–R10 (including id-less
dependents, excluding implicit resident → `^prj` edges and R4/R5/R6,
archive, previous-daily, unencodable, and `^prj` internal targets).
Open owners gain, rewrite, canonicalise, deduplicate, or lose the
line; closed owners freeze; malformed BLOCKS children warn
`malformed_blocks_line` and are left alone; dependents that still
need a mint in a note the quiet interval would refuse are skipped
this run. `dependencies.blocks_lines: false` removes every BLOCKS
line on an open task and mints nothing. JSON reports the additive
`blocks_line_updates` (`{path, line, task, kind, added[], removed[]}`)
and `minted_dependent_block_ids` (`{path, line, block_id}`) arrays;
human output adds a `🧱 BLOCKS lines` group.

## Relation lines

A third pass maintains the generated `🪢 **LINKED FROM:**` mirror from
the authored `🪢 **LINKS:**` lines and from inert text mentions, as
[Task relations](task-relations.md) §6–§7 and §19 specify. It collects
relation edges and mention pairs from every active note plus the
previous daily note and every `done/**/*.md` (read-only),
byte-prefiltered for `LINKS`. When `relations.linked_from_mentions` is
true, the same read also admits notes that contain both `#task` and
`#^`, beside the existing exact-`done/`-target exception above.
Sources resolve through the note index; explicit `done/` targets
resolve through the loaded archives — the same narrow `done/` read
shape as that exception, documented here because the contract
requires it. Open or
closed writable targets gain, rewrite, canonicalise, deduplicate, or
lose the line; targets in `done/` or the previous daily note are never
written. Sources without a `^block-id` are minted silently in the same
pass (no `[id::]`, no `[fresh::]`), except when the owning note is
quiet-deferred — that source is skipped until the next run and never
listed on uncertainty (malformed LINKS, duplicate block ids). Before
collecting relation edges, reconcile folds unlabelled LINKS entries
whose task pair is joined by a dependency in either direction. It only
folds entries on open tasks in writable, non-quiet-deferred notes, and
skips malformed or unresolved pairs, duplicate block ids, and uncertain
targets. Labelled relations stay. This narrow repair is the §22
exception; the only writer that moves a LINKS entry between notes,
including in `done/`, is `bob relations rename --reverse`
([Task relations](task-relations.md) §16 RV10).

`relations.linked_from_lines: false` removes every LINKED FROM line on
a writable task, mints nothing, and disables the plain-link fold as well;
other LINKS entries stay untouched.
`relations.linked_from_mentions: false` removes only `(💬 mentions)`
entries on writable tasks, deleting a line left empty, and mints
nothing for mentions.

JSON reports the additive `absorbed_plain_links[]`,
`linked_from_line_updates`,
`minted_relation_source_block_ids`, and `relation_warnings[]`
(`{kind, path, line, message}`) arrays. Warning kinds are
`malformed_links_line`, `malformed_linked_from_line`,
`unresolved_relation_link`, `relation_target_not_task`,
`self_relation`, and `duplicate_block_id`. `linked_from_line_updates[]`
`absorbed_plain_links[]` rows have `{path, line, source, target,
dependency}`; endpoints are `{path, line, block_id?, text}`, and
`dependency` says `source_waits_on_target` or `target_waits_on_source`.
`linked_from_line_updates[]` rows gain `mentions_added` and `mentions_removed`, the mention subsets
of `added` and `removed`. `minted_relation_source_block_ids[]` rows
gain `reason: "relation" | "mention"`; a source minted for both
reports `relation`. Top-level `mention_edges` counts listed mention
entries. Human output adds an absorbed-plain-links row group and counts
`🪢 −N plain (⛓)` on the Relations line, alongside the `🪢` mirror group
in the dependency style, with mention counts (for example `+2 💬`), and `--dry-run`
previews all of it. A second run over a reconciled vault reports no
relation changes.

## Derived Blocked Status

Dependency lines are reconciled as described in
[Dependency lines](#dependency-lines) before Blocked is derived.

After the full vault scan and the final post-rewrite Pomodoro graph are known,
the command indexes Dataview task identities from both square-bracket and
parenthesized fields:

```markdown
- [ ] #task Parent [dependsOn:: Tasks__child]
- [ ] #task Child [id:: Tasks__child]
- [ ] #task Equivalent parenthesized metadata (dependsOn:: Tasks__child)
```

A recognized non-terminal parent is blocked when any `dependsOn` value matches
at least one open task with the same vault-wide `id`. `TODO`, `IN_PROGRESS`,
and `ON_HOLD` targets are open. `DONE`, `CANCELLED`, and `NON_TASK` targets do
not block, and neither do unrecognized target statuses. Missing IDs are
ignored; if an ID is duplicated, any recognized open instance is sufficient.
Self-dependencies, chains, and cycles therefore remain blocked under the same
direct Tasks 8 semantics. Only direct metadata decides a parent's marker;
transitive blocking follows because Blocked is itself an open `ON_HOLD`
status.

The same scan retains a calendar-valid `scheduled` value from trailing
square-bracket or parenthesized task metadata:

```markdown
- [ ] #task Tomorrow [scheduled:: 2026-07-17]
- [/] #task Later (scheduled:: 2026-07-20)
```

Whitespace and other supported trailing Tasks metadata may appear in either
order. The value must have the exact `YYYY-MM-DD` shape and name a real
calendar date. It blocks only when it is strictly later than the effective
daily anchor, so yesterday and today do not block while tomorrow and later do.
A Gmail `#awaiting_reply` row is that ordinary scheduled hold: a future nudge
date blocks it, and an arrived date does not. Reconcile never inserts, moves,
or reasserts `#awaiting_reply`, and it never rewrites that scheduled field to
match a Gmail send. Only a new counted Gmail message, or an acknowledged
`bob gmail send`, changes the hold ([Watch](gmail.md#watch)).
The project date lives as inline `[scheduled::]` on `^prj`;
`bob projects sync` and Bob Navigation Hotkeys propagate it into ordinary
task-level `scheduled` fields. From that point this command treats those
fields, and the `^prj` date itself, exactly like any other inline task
schedule. The `^prj` lifecycle task keeps its separate `#hide` surfacing
contract.

Blocked is derived state: a recognized open task is blocked when it has at
least one open dependency, a valid future schedule, or both. A task that
lives in a blocked project is Blocked too, and so is every open task in
that project's sub-projects (recursively through `parent:`): a sub-project
inherits each ancestor's `^prj` reasons, and its `^prj` and residents are
Blocked with a `project_dependency` or `project_schedule` reason naming the
ancestor. Project blocking comes from the
project's open `^prj` task alone: its projected Depends-On prerequisites and
its inline `[scheduled::]` date (`^prj` links to its own note or any
descendant never project and
warn `project_internal_dependency`; a parent cycle warns
`project_parent_cycle`). While `^prj` carries any such reason,
every open resident of the note — nested and `#ref` tasks included, fenced
lines excluded — is Blocked with a `project_dependency` or `project_schedule`
reason, and carries exactly one machine-owned `#prj_is_blocked` tag; `^prj`
itself carries the tag exactly when it inherits a reason from an ancestor.
A hand-set `[?]` on `^prj` is not a reason and blocks nobody. Residents inherit `^prj`
links as implicit promotion edges, and dependency promotion never raises a
`^prj` target into a lane — the walk continues through it to that project's
prerequisites. A direct Task Link raises `^prj` to Next like any other task.
The full `^prj` line-model rule, tag placement, and
consumption of links to Blocked tasks are in
[task-dependencies.md §13](task-dependencies.md#13-project-dependencies). This combined
state overrides Ready (`[ ]`), Next (`[*]`), and In Progress (`[/]`), including
Pomodoro promotion for a task inherited from a scheduled project. A task
already `[?]` remains Blocked until every reason is gone. The rendered
checkbox shows which reason holds
(`docs/blocked-marks.md`), while storage stays `[?]`. Only then does it
return to the stronger of the active and recovery-only ranks: Next when
directly recent, In Progress only when a stronger eligible dependency path
requests it, or Ready when unreachable. Every automatic Blocked-to-Ready
recovery writes `[unblocked:: today]` on the recovered line unless the row is
out of freshness scope, unstamped, already a scheduled tickler, or landing in
Next/Pending; stale `[unblocked::]` fields (`fresh` newer than the field) are
pruned from open lines. A directly referenced Blocked task
does not recover to its status from before blocking because no hidden
previous-status field is stored. Terminal parents and unknown/custom parent
statuses remain untouched even when they retain dependency or scheduled
metadata.

Ctrl+Enter recovery in the Task Status Cycler plugin is intentionally narrower
and immediate. After that keypress actually changes one or more tasks to Done,
the plugin reopens only Blocked dependents that directly name one of those
tasks and have no other recognized open dependency in the post-close vault
snapshot. The immediate target is the derived rank: `[?]` becomes `[ ]`,
or `[*]` when the dependent has a live link in the post-gesture day text —
and a dependent this close fully unblocked is offered as a successor
(Next when picked) in the same pass, per
[task-dependencies.md §12](task-dependencies.md#12-successor-offers).
It reads unsaved open Markdown buffers, preserves
the active cursor, skips stale or failed notes without rolling back completed
tasks, and serializes recovery with closed-reference retirement. A later
`bob task reconcile` run remains authoritative across the whole vault and
may promote the recovered task to Next or In Progress. Closing a dependency
never reopens a Done, canceled, non-task, unknown, unrelated, or already-active
dependent, and Ctrl+Enter does not clean unrelated Blocked tasks with no
dependencies. Two guards keep this recovery truthful: a Blocked dependent
with a strictly future `scheduled` date stays Blocked (recovered only once
the date is reached or removed), and `Ctrl+Enter` on a Task Link that
resolves to a Cancelled task is consumed with a "reopen it first" notice
instead of completing the owning Pomodoro. The picker's Cancel gesture reuses
this same recovery through Task Status Cycler's versioned
`api.recoverBlockedDependents` entry point; when that API is missing or fails,
the cancel still lands and this command recovers the dependent later.

Ctrl+Enter on a Blocked `[?]` `#task` closes it to Done in one gesture, matching
bob-cli `RootPolicy::Explicit` and capture `!`. That covers a future-scheduled
or dependency-blocked root, a `#prj_is_blocked` resident, and a Blocked `^prj`.
Dependents recover through the same immediate pass as any other Ctrl+Enter
close; closing `^prj` recovers project-only residents. The future `scheduled`
date stays on the closed line and no Schedule Log retirement is written. Task
Link, transclusion, and Pomodoro CloseLink paths still refuse Blocked targets.

Hand-unblocking with the Task Status Cycler plugin's option-bracket cycle
(`<option+]>`/`<option+[>` on a `[?]` task, to Ready or Cancelled) retires the
future schedule that caused the Blocked marker, which is what keeps this
command from immediately re-deriving `[?]` on its next run. A remaining open
dependency, or a project-level date on `^prj` that
`bob projects sync` re-propagates onto residents, still re-blocks the task
on the next run. `Alt+]` / `Alt+[` on a `[?]` `^prj` that leaves the project with no
remaining reason (its date retired, no Depends-On target that resolves to
an open task; a missing id never blocks) strips `#prj_is_blocked` from
every open resident and recovers those whose only reason was the project,
writing `[unblocked::]` when freshness.md §5's WRITE rule applies. Cycling
`^prj` to Cancelled recovers the same way even though the note is then no
longer `project(T)`, and a transcluded `^prj` recovers residents in its
source note. Closed lines stay untouched.
Cycling any task into Done through the same keys runs the same immediate
recover-and-offer pass as Ctrl+Enter above (offering what the close
unblocked, linking only the picked rows);
cycling into Cancelled runs recovery only and never offers. Reopening the
predecessor the same day through Ctrl+Enter takes back untouched picked
successor links from that pass and restores their statuses and freshness
fields.

The installed Tasks registry must contain exactly one compatible status:

```json
{
  "symbol": "?",
  "name": "Blocked",
  "nextStatusSymbol": " ",
  "availableAsCommand": true,
  "type": "ON_HOLD"
}
```

If a planned Blocked or unblocked write needs this contract and the definition
is missing, duplicated by symbol/name, or incompatible, the command exits with
an actionable error before any note write.

The command scans Markdown task lines allowed by the Obsidian Tasks
`globalFilter` setting. If that setting cannot be read, the filter defaults to
`#task`. The combined transition precedence is:

| Existing status | Desired/reachability state | Result |
| --- | --- | --- |
| done, canceled, non-task, or unknown | any derived blocking reason | unchanged |
| `[ ]`, `[*]`, or `[/]` | open dependency and/or future schedule | `[?]` |
| `[?]` | open dependency and/or future schedule | unchanged |
| `[?]` | no blocking reason; desired In Progress | `[/]` |
| `[?]` | no blocking reason; desired Next | `[*]` |
| `[?]` | no blocking reason; unreachable | `[ ]` |
| `[ ]` | desired Next | `[*]` |
| `[ ]` or `[*]` | desired In Progress | `[/]` |
| `[*]` | desired Next | unchanged |
| `[/]` | desired Next or In Progress | unchanged |
| `[*]` in a canonical daily note or the current ledger | unreachable, not directly recent | `[ ]` |
| `[*]` in a canonical daily note or the current ledger | unreachable, directly recent | unchanged (`kept_next`) |
| `[*]` outside daily notes | unreachable | unchanged (sticky lane) |
| `[/]` | unreachable | unchanged (sticky lane) |
| `[ ]` | unreachable | unchanged |
| done, canceled, non-task, or unknown/custom | any | unchanged |

Ranked propagation itself is monotonic and never lowers a dependency target.
Removing a dependency link therefore does not perform a matching rollback. The
daily-note cleanup rule resets only a Next task that lives in a canonical
daily note or the selected current ledger and is no longer reachable from the
final open-Pomodoro graph (unless directly recent). Every other unlinked Next
or In Progress task keeps its lane. Open Dataview dependency derivation takes
precedence over the cleanup rule, producing one stable final state.

The machine-managed `#task #ref ... ^ref` reading task in a generated reference
note is an ordinary scanned task. Promoting it to `[*]` or `[/]` therefore
flows through the next highlights sync as the corresponding reference status;
clearing an unreachable daily-note `[*]` back to `[ ]` flows through as
`status: ready`. Blocking it to `[?]` is status-neutral for highlights sync:
the reference keeps its stored lane and needs no PDF marker write; unblocking
flows through like any other checkbox change. Generated reference notes are ordinary notes for lane
purposes: their `[/]` tasks are sticky like any other. Because the highlights lifecycle is also
stored in the PDF marker, preview with `bob ref scan --dry-run` and use a
reviewed `bob ref scan --write-pdfs` when marker write-back is needed.

Completion is classified separately from Next synchronization. Conventional
`[x]` and `[X]` tasks are complete. A custom checkbox symbol is also complete
when its entry in `statusSettings.coreStatuses` or
`statusSettings.customStatuses` has type `DONE`. `CANCELLED`, `IN_PROGRESS`,
`ON_HOLD`, `NON_TASK`, unknown, and unchecked statuses are not complete.

## Blocked task links are consumed

After transitions compute the final Blocked set (newly blocked tasks plus
unchanged `[?]` rows that still have a reason), the command removes those
tasks' live, unstruck Task Links under **today's open** Pomodoros. Closed
entries, `🍅` history, other days, and Depends-On links are never touched.

A link-only bullet is removed when it has no child list items and no
continuation paragraphs. With children or indented continuation text, it keeps
them and the task's plain text replaces the link. On any other line, only the
link token is removed. The empty-Pomodoro rule then runs and may delete a running
timed entry (accepted; matches cancel). Before removal, the link seeds
promotion along `edges(T)` exactly as a surviving link would, so open
prerequisites (own plus inherited) rise to at least Next. A link whose
target's last reason clears in the same run is kept.

Human and JSON output report each occurrence as
`consumed_blocked_references`
(`{path, line, pomodoro, task, reasons, promoted[]}`). Emptied entries fold
into `removed_empty_pomodoros`. Dry-run output equals the live write, and a
second run changes nothing except the documented daily-note exception: a
prerequisite in a canonical daily note promoted only by consumption follows
the sticky-lanes R9 carve-out and may clear on the next run.

See [task-dependencies.md §13.5](task-dependencies.md#135-consumption) and
the PDL vectors.

## Writers settle note-local structure

`settle_note` applies the note-local changes in one ordered pass: future
`[scheduled::]` values on recognized open `#task` rows become `[?]` when the
date is later than the selected day, then eligible area and project notes get
their status groups and badges refreshed. It preserves the line endings and
returns a line map for rows that survive grouping. On canonical daily notes,
settle also sorts timed closed Pomodoro rows in start-time order. A future schedule never
unblocks a task or writes `[unblocked::]`; when marking the task blocked, the
pass prunes a stale `[unblocked::]` field using the same rule as reconcile.

`bob task reconcile` composes this pass into each note it writes. The shared
writer helper loads the selected daily path, date, and Tasks classification
once, and every status- or residence-changing writer settles its notes through
it in the same write: capture, `bob ref today`, `task move`, `task split`,
`task merge`, snooze mutations, ref-task insert/edit, highlights sync, and the
Gmail/gkeep sync writers. The end-to-end acceptance suite (`tests/cli/settle_acceptance.rs`)
drives each wired writer and asserts reconcile then plans nothing note-local
and tidy stays at zero. Reconcile remains the safety net for clock-driven and
vault-wide work (see below), not the repair path for stale groups and badge
counts.

Dependency resolution, project and inherited block reasons, dependency tags,
`[unblocked::]` writes, freshness and keep updates, daily-ledger cleanup, and
clock-driven work remain reconcile-only. The settle pass handles only a task's
own future schedule and its note-local groups and badges.

## Status Grouping

After all final checkbox changes and daily-note structural cleanup are
composed, the command groups eligible `[[area]]` and `[[project]]` note
`Tasks` sections. Grouping is applied to the composed bytes, so a task promoted
to Next, blocked by a future schedule, completed, canceled, or reopened in the
same run lands in the group matching its final status. Area/project notes with
no checkbox edits are still grouped when their current layout needs it.

Ready `[ ]` tasks remain in the unheaded intake directly under `Tasks`, along
with introductory prose and new ordinary captures. Decorated containers also
get a generated status-count badge row before the intake. The generated groups
are plain child headings owned by title and shape: a heading directly under a
`Tasks` container (or under an authored topic inside one) is managed if and
only if its title is exactly `Next & In Progress`, `Blocked`,
`Done & Canceled`, or one of the split titles `Review`, `In Progress`, and `Next`,
**and** its body holds only movable task blocks and blank lines. `bob capture`
section completion, `bob capture-sections`, and `@route#` placement skip these
headings.

### One section or three

Started tasks come in two layouts. The **joined** layout puts Next and In
Progress tasks under one heading:

```markdown
# Project

## Tasks
[`⚪ 1 open`](#Project#Tasks) · [`🔵 2 next/wip`](#Project#Tasks#Next%20&%20In%20Progress) · [`🔴 1 blocked`](#Project#Tasks#Blocked) · [`🟢 2 done/canceled`](#Project#Tasks#Done%20&%20Canceled)

Project context.

- [ ] #task Later idea ^idea

### Next & In Progress

- [/] #task Finish implementation ^finish
- [*] #task Review ^review

### Blocked

- [?] #task Wait for dependency ^wait

### Done & Canceled

- [x] #task Agreed scope ^scope
- [-] #task Superseded option
```

The **split** layout gives each lane its own heading, and its own chip in the
badge row:

```markdown
## Tasks
[`⚪ 1 open`](#Project#Tasks) · [`🔵 1 review`](#Project#Tasks#Review) · [`🟡 1 wip`](#Project#Tasks#In%20Progress) · [`🟢 1 next`](#Project#Tasks#Next) · `🔴 0 blocked` · `✅ 0 done/canceled`

- [ ] #task Later idea ^idea

### Review

- [/] #task Check the draft [[agents/2026/k1|🤖 k1]] ^check

### In Progress

- [/] #task Finish implementation ^finish

### Next

- [*] #task Read the proposal ^read
```

`plan.split_lane_sections` in the [Bob config](reference/configuration.md#plan)
chooses the layout:

| Value | Effect |
| --- | --- |
| absent or `null` | Each container keeps the layout it has. A split heading, or the six-chip badge row, means split. A container with neither is joined. |
| `true` | Three sections. A joined container is converted. |
| `false` | One section. A split container is converted back. |

A container is converted when something next writes its note, or by the next
`bob task reconcile`, which looks at every note.

A `[/]` task belongs in `Review` while an agent that its own line links waits
on you, by the same rule as the
[REVIEW lane](plan.md#the-review-lane). Bob reads this from the agent note, not
from the task:

- One waiting agent is enough, whatever the others are doing.
- With no agent link, or only agents that do not wait, the task goes to
  `In Progress`.
- When Bob cannot tell, because a linked agent note is missing, unreadable, or
  damaged, or the `agents` block is invalid, a task under `Review` stays there
  and any other goes to `In Progress`.

So the layout of a note depends on the note, the agent notes its `[/]` tasks
link, and the config. Nothing is remembered between runs. An agent that starts
or stops waiting moves its task at the next reconcile, and `bob tick` runs
reconcile when an agent note or the config changes.

An invalid or unreadable switch never converts anything. Writers print one
warning and keep each container's layout, and `bob plan` exits 2. Only the
switch itself counts here: a mistake in another `plan` key does not turn it
off, and a mistake in the switch does not reset the other keys. An existing
config file that cannot be read still fails `bob task reconcile`, as before.

Every command that groups tasks follows the same rules: reconcile, capture,
`bob task archive`, `reroll`, `move`, `split` and `merge`, `bob snooze`, the
`bob ref` commands, and Gmail and Keep imports. They check the config and the
agent notes they read again just before writing, and plan again or refuse when
one has changed. The exception is the merge in `bob vault-sync`, which always
keeps the layout and leaves tasks where they are.

### Groups and the badge row

A group exists only while it holds a task: empty groups are never emitted,
and group order stays fixed (`Next & In Progress`, or `Review`, `In Progress`
and `Next`, then `Blocked` and `Done & Canceled`), so a returning group always
lands in the same place. A
container is decorated (badge row plus groups) if and only if it holds at
least one groupable task (Next, In Progress, Blocked, Done, or Canceled).
When it holds none, the badge row and every group heading go, and any Ready
task found inside an old group returns to the intake.

The badge row has fixed-order chips: open, next/wip, blocked, and
done/canceled, or in the split layout open, review, wip, next, blocked, and
done/canceled. Counts are per-container and non-recursive: the open chip counts
root task blocks that remain in that container's intake, while the other chips
count that container's generated status groups. A chip whose group does not
exist renders as a plain unlinked code span (`` `🔴 0 blocked` ``); the `open`
chip always links to the container heading. Each linked chip points at the
counted heading using Obsidian's nested heading path form, such as
`#Project#Tasks#Blocked`; if any heading segment in the container ancestry
contains `#`, the whole row is rendered as unlinked code-span chips because
that path cannot be represented safely.

The row is recognized by its exact generated grammar: the four or six
fixed-order code-span chips above, each optionally wrapped in a heading link,
joined by `·`. On every grouping
rewrite, duplicate or relocated rows in the intake are regenerated into the
slot directly beneath the `Tasks` or authored-topic heading, so a capture
that temporarily lands above the row is self-healed on the next run. An
orphaned badge row in a container with no generated groups and no groupable
tasks is removed. A row inside a managed group fails closed with
`misplaced_badge_row`; the affected container's bytes are left unchanged.
Legacy `<!-- bob:task-status-badges:v1 -->` comments are removed on the next
rewrite.

Badge counts are a written snapshot, not a live Obsidian view. `bob capture`
and manual checkbox edits can make them stale, as can `bob task archive` in a
note it did not rewrite (it regroups every source it rewrites in the same
write); the next `bob task reconcile` run reconciles the row idempotently.

The command preserves authored topic headings under a `Tasks` section. Direct
task blocks are grouped locally inside the container where they already live,
so a custom `### Backend` topic receives its own generated child groups rather
than losing its context. Re-running on unchanged semantic input is
byte-identical. A rewritten container keeps whether it ended with a blank line,
its line endings, and its end-of-file shape, but the gap before the next heading
is normalized to at most one blank line: a heading for an empty group that the
rewrite drops takes its separator with it, so the gap left when
`bob task archive` empties `Done & Canceled` does not grow across archive
cycles.

Only root task blocks accepted by the configured Tasks `globalFilter` move.
The parent root's final status chooses the destination; nested children, notes,
links, block IDs, metadata, continuations, and internal fenced snippets travel
with that root. Ordered-list task roots and tasks nested under ordinary list
items are reported as unsupported for grouping and left intact. H6 `Tasks`
containers, ambiguous Markdown boundaries, group-title headings holding
non-task content (`ownership_collision`), legacy comments with an unknown kind
or in the intake (`malformed_ownership`), legacy comments under the wrong
title (`renamed_marked_heading`), duplicate group headings, badge rows inside
groups (`misplaced_badge_row`), and authored child headings inside a managed
group are warnings; the affected container is left unchanged, but other safe
containers may still be written. Legacy
`<!-- bob:task-status-group:v1:* -->` comments are removed on the next
rewrite. An older `bob` re-adds the comments and empty groups (losslessly), so
upgrade every host that runs reconcile or reroll together.

Grouping never creates a missing `Tasks` section. It excludes canonical daily
notes, the selected current daily ledger even when `BOB_DAY_FILE` points
outside the vault, the selected previous daily, ordinary notes, read-only
archive references, hidden directories, `done/`, `_generated/`, and
`_templates/`.

`bob task reroll` composes derived Blocked status and this same grouping into
its own write (see [randomize.md](randomize.md#what-a-re-roll-writes)), so
after a randomize run this command has nothing left to change in those
notes. `bob capture` keeps adding Ready tasks to the intake before
generated group headings; a later `bob task reconcile` run moves that task
only if its final status becomes Next, In Progress, Blocked, Done, or Canceled.

### Retired links to completed tasks

For each bullet beneath an open or completed Pomodoro that contains a block
link resolving unambiguously to a completed Tasks task, the command retires
that link as `~~[[...]]~~`. Aliases and neighboring text are preserved, so
`[[dev#^done|result]]`, `![[dev#^done|result]]`, and
`~~![[dev#^done|result]]~~` all become
`~~[[dev#^done|result]]~~`. On mixed-content bullets, only links proven
complete are changed. Canonical struck links are unchanged.

## Pomodoro Marker

The marker records that a dedicated Task Link bullet participated in a
completed Pomodoro. A dedicated bullet's body is exactly one `[[path#^id]]` or
`![[path#^id]]` block link (alias allowed) after stripping 🍅 markers, one
trailing `#`, and one enclosing `~~…~~` pair. On those bullets the marker still
belongs to the individual link and is normalized from each occurrence's syntax
before retirement. Every other line under a completed entry — prose that
mentions a task, or two links on one line — has an expected marker count of
zero; close and reconcile strip any 🍅 they find there.

| Link state | Canonical grammar |
| --- | --- |
| completed, live non-transcluded | `🍅 [[dev#^write-tests]]` |
| completed, embedded | `![[dev#^reference]]` |
| retired with recorded participation | `🍅 ~~[[dev#^write-tests|alias]]~~` |
| retired with unknown/embed provenance | `~~[[dev#^reference]]~~` |
| mixed content | `Work on [[a#^x]] and ~~[[b#^y]]~~` |

The sync adds or canonicalizes markers on live non-transcluded links on
dedicated Task Link bullets beneath completed Pomodoros and removes markers
from mentions and embedded links. For an already struck non-embedded link on a
dedicated bullet, it preserves whether a marker exists: an existing marker is
canonicalized, but a missing marker is not backfilled because the strike may
be the only surviving evidence that the link was retired from a transclusion.
Open Pomodoros are unmarked. Cancelled (`[-]`) Pomodoros, fenced code, the
top-level Pomodoro line, and links outside `## Pomodoros` are untouched.
Marker repair is decoration-only and never changes Next/dependency selection.

The containing bullet is relocated according to this order:

1. The single open top-level Pomodoro with a valid time range is the current
   Pomodoro.
2. If there is no current Pomodoro, the last completed (`[x]` or `[X]`)
   top-level Pomodoro in document order is used.
3. If neither exists, the bullet stays where it is and only the link is
   struck.

A `-T/--took` close hands Bob the identity to record. That identity
bypasses relocation rules 1–3: its dedicated link moves into the new
past row, and sibling links, sibling notes, and the placeholder stay. When
the answer is `0`, the link moves into the current Pomodoro by rule 1 if that
Pomodoro is running, and is consumed if not. Every other completed identity
in the same capture still follows rules 1–3.

Relocation happens at bullet granularity. Nested descendants move with their
parent, multiple moved bullets retain their document order, and the root
indentation is normalized to the destination's child indentation. When the
current Pomodoro is already the owner, only retirement is needed. A repair
found beneath a completed Pomodoro is always normalized in place and is never
moved into a newer session. On a dedicated bullet moved to the completed fallback, a
completed embedded link becomes unmarked `~~[[...]]~~`, while a completed live
non-transcluded link becomes `🍅 ~~[[...]]~~`. Mentions moved there stay
unmarked. A bullet moved to the current open Pomodoro remains unmarked.

For example, a completed task under a future Pomodoro is moved to the current
timed entry:

```markdown
- [ ] Current work (0900-0930)
  - ~~[[dev#^finished]]~~
- [ ] Future work
```

With no timed open entry, the last completed entry is the fallback:

```markdown
- [x] Earlier work
  - 🍅 ~~[[dev#^finished]]~~
- [ ] Future work
```

With only untimed open entries, the link is struck in place because no
relocation target exists. Both reconcile and the scoped capture-side
retirement run this same structural planner with its dedupe flag on, so a
carried copy is dropped when the destination entry already links the task.
A live non-transcluded link moved to the completed fallback still gets the
tomato marker when it is the first copy; a duplicate is never inserted.

A task must have a trailing `^block-id` to be linked. The edit changes only
the status character, preserving indentation, list markers, descriptions,
block IDs, and line endings.

The active vault scan skips dot-prefixed directories, `done/`, `_generated/`,
and `_templates/`, so archived tasks and templates are never synchronized.
Exact `done/...` Pomodoro-reference targets from the current or previous
ledger may be loaded as a read-only supplemental catalog, but they are not
counted as scanned files, never receive status writes, and never participate
in dependency propagation or derived Blocked state. Consequently, a dependency
link into `done/` is still reported as unresolved; the archived task itself
remains untouched.

## Guard Rails

The command exits with status 1 and writes nothing when the current daily note
is missing, has no `## Pomodoros` section, or contains multiple non-empty open
timed Pomodoros. The multiple-open-timed error names each conflicting entry
with its one-based line and time range, for example
``Bob daily note has multiple open timed Pomodoros: First (line 3, 0900-0930),
Second (line 5, 0930-1000); close all but one with `bob capture x`, or
mark it `[x]` ``. Empty timed entries are pruned instead of making the current
Pomodoro ambiguous. A valid but empty current section is a valid source of
truth: it clears every daily-note `[*]` task without recent-activity grace
and leaves every other lane untouched. This distinction prevents a
missing or malformed current ledger from causing a mass clear.

The previous daily is optional and never weakens those current-ledger guards.
No previous note is valid, while a selected previous note with no Pomodoros
section is a successful empty historical source. The selected file remains
byte-for-byte read-only even when the current ledger and task notes change.

A planned Blocked/unblocked status edit also fails atomically when the Tasks
registry is unreadable or its Blocked definition is missing, duplicated, or
incompatible. Dry-run uses the same guard. This prevents both an unknown `[?]`
marker and partial composition with daily-note structural edits.

Live runs compute the complete plan outside the shared
vault-maintenance lock (`BOB_VAULT_SYNC_LOCK_FILE`, the same lock as
`bob vault-sync` and `bob nightly`): scans, planning, and the two-second
structural quiet wait all happen unlocked, so ordinary edits and other
writers are never blocked by planning. Only then does the command acquire
the lock, verify the two-second quiet interval without sleeping, and
validate every captured planning input — scanned notes, the current and
previous daily, loaded archive notes, Tasks settings (missing or present),
inventories, and the scan manifest — comparing complete bytes plus
regular-file identity, not only mtime or length. Validation covers live
no-op plans too: a changed read-only input still cancels a no-op with no
note writes. A concurrent save, a replacement inode, a symlink substitution,
a changed Tasks settings file, a new or deleted scan candidate, or a
planning clock that reaches the plan's [`next_boundary`](#output) (the
next Bob-local day or an earlier eligible buffered off-clock event end)
or moves backward cancels the run with no note writes. Replacements are staged as uniquely created temporaries in the
destination directories; originals and proposed bytes are stored first under
`${XDG_STATE_HOME:-$HOME/.local/state}/bob-cli/task-status-hooks/<vault-hash>/<run-id>/`.
Recovery failure prevents note writes. A later failure after some notes have
already been replaced reports the applied and remaining paths and does not
roll earlier notes back. The guard is released immediately after application
or failure, before read-only plan-budget enrichment. Byte checks and atomic
rename reduce lost-update risk but cannot provide a true compare-and-swap
against an editor that does not coordinate with the command. When a note
needs structural status grouping or a dependency projection-only write, the
live writer also requires a two-second quiet interval after that note's
observed modification time; if the timestamp is uncertain, in the future,
or changes during the bounded wait, the run is deferred with no note writes.
`BOB_NOW` does not affect this real filesystem check. An unsaved Obsidian
buffer is not observable, and a save can still race the final check. Recovery
copies are the observed originals and intended outputs for compare/merge into
the current note, not a blind vault restore. `--dry-run` does not wait, lock,
stage, or write recovery records. A live no-op acquires the lock to
validate and then releases it, but writes no recovery or note staging
artifacts. Lock contention, a changed input, and a quiet-period deferral all
exit with status 1; the retry controller described in [Retries](#retries)
reruns each of those automatically within its budget. A partial apply also
exits with status 1 but is never retried automatically — its reason can
combine different failure stages, so treat it as an instruction to inspect
the recovery directory and rerun by hand once the vault settles, not as
something the automatic policy replays for you.

Unresolved direct or dependency links are warnings, not failures. If duplicate
task block IDs occur in one resolved note, every matching task is synchronized
and the ambiguity is reported. Completed-link normalization proceeds only when
all duplicate matches are complete; conflicting completion states are warned
and left structurally unchanged. Canceled-reference removal likewise
proceeds only when every match has a recognized `CANCELLED` status; mixed
cancellation states are warned and retained.

## Retries

Live runs (anything without `--dry-run`) wrap one complete sync attempt in a
bounded, jittered-backoff retry controller. `-r, --retry-timeout SECONDS` sets
the budget (default `120`); `0` performs exactly one attempt and preserves
the pre-retry fail-fast behavior. Lock contention and every other retryable
reason share the same per-attempt backoff ceiling, but they spend the window
differently: a pending plan blocked only by the lock keeps its computed plan
and polls the acquisition every 150 ms until the window ends or the overall
remaining budget runs out, whichever comes first — the planner never reruns
on a poll tick. Any other retryable failure (a changed vault, a missed quiet
interval, an unstable read) sleeps through the full jittered backoff and
then rebuilds the plan from scratch, never replaying a stale plan or staged
output from an earlier attempt. Backing off between attempts therefore never
holds the shared maintenance lock, and an in-flight attempt is always
allowed to finish; the budget only gates whether another attempt starts,
never a running one.

Only these existing failure reasons are ever retried automatically, using
an explicit allowlist rather than error-message matching or a blanket retry
on exit status 1:

| Failure | Automatic action |
| --- | --- |
| `lock_contention` | Poll the pending acquisition every 150 ms inside the backoff window; when the window expires without the lock, advance the schedule and rebuild. |
| `vault_changed`, `quiet_period`, `unstable_read` | Sleep the full backoff and rebuild; retry only when the attempt applied no files. |
| `partial_apply`, or any error that lists applied files | Stop and retain recovery details. |
| `recovery_failed`, `unsupported_file`, `io`, `agent_request_refused`, validation errors, and unknown or missing reasons | Stop immediately. |

Backoff delays follow ceilings of 2, 4, 8, 16, then 30 seconds and capped
there, drawing a random subsecond delay from the upper half of each ceiling
so retries do not synchronize with the vault-sync LaunchAgent timer. Lock-contention polling uses that same window as its deadline instead
of sleeping through it, checking the lock roughly every 150 ms without
replanning or rewriting anything. Each sleep is clamped to the remaining
budget, and the elapsed budget is checked again before every new attempt, so
the command never starts another attempt once the budget is exhausted.

Each retry decision prints one concise timestamped line with a run identifier,
attempt number, elapsed time, failure reason, error detail, next delay, and
the recovery directory when the failed attempt left one. Once the retry
sequence ends, one more timestamped summary line reports success, an exhausted
budget, or a terminal stop, with the attempt count and elapsed time — an
exhausted budget is never reported as a success. In default human mode, these
routine retry decision and summary lines use stdout so successful scheduled
runs can append retry progress with the normal final report. In `--format json`
mode, retry progress remains on stderr so stdout continues to contain exactly
one parseable final JSON object. An uncontended run, whose first attempt either
succeeds or fails terminally, prints none of these retry lines.

`--dry-run` always uses exactly one attempt and never enters the retry
controller's sleep or logging behavior, even when `--retry-timeout` is
supplied; it still creates no lock, recovery records, staged files, or
modified notes.

This command does not manage its own log file; the scheduler owns
redirection. For the default human cron invocation, append stdout with
`>> logfile` so routine retry progress and the final result are logged while
warnings and terminal failures still go to stderr and can trigger scheduler
mail. JSON schedulers that want a combined log must choose explicitly whether
to keep stderr separate for retry progress or merge it with `2>&1`. This
project's own staggered Mac job runs under cronrun, which logs both streams
and mails only failures; see
[Mac scheduled maintenance](vault-git-sync.md#mac-scheduled-maintenance).

## Output

Human output lists every Next promotion, In-Progress promotion, daily-note
Next clear, Blocked transition, unblock, duplicate line removal,
empty Pomodoro removal, retired reference, move, marker repair, settled
off-clock event, and sorted closed Pomodoro, plus every
removed link to a canceled task, followed by a summary. The legacy
`cleared in progress` section is retained but always empty, and the kept line
(`kept X already next · Y in progress`) counts only daily-note Next grace
keeps plus In Progress tasks that already held a desired rank. The selected
previous daily path and its reference count appear in changed and no-op
reports.
Canceled-reference rows show the target, block ID, original one-based line
number, owning Pomodoro, and what happened to the bullet. Blocked
rows identify the reason kinds (`local_dependency`, `local_schedule`,
`project_dependency`, `project_schedule`), the future scheduled date, open
dependency IDs, and — for inherited reasons — the project path with its open
prerequisite IDs or schedule date; unblocked rows include unresolved IDs when
present. Tag writes appear under `added/stripped project-blocked tags` and
`[unblocked::]` writes and prunes under `wrote/pruned unblocked fields`, each
with its own trailing `Summary:` counts. Duplicate removals show the
original daily-note line number, text, owning Pomodoro, and canonical task
identities. Marker additions and removals have their own
`marked`/`unmarked` sections and summary counts. Dependency-derived promotions
carry a `(dependency)` suffix. Next and In-Progress promotions have separate
sections and summary counts. Empty-Pomodoro removals appear under
`removed empty Pomodoros` or `would remove empty Pomodoros`, show the original
one-based Pomodoro line number and line text, and have their own summary
count. Grouping changes appear under
`grouped task sections` or `would group task sections`, with the note path,
heading ancestry, open intake count, per-group root-task counts, and moved-block count. A
successful live write that changed notes also prints the recovery-copy
directory. Dry-run uses the same planning path and reports what would happen
without changing any file. Warnings go to stderr. A no-op prints a single
`already in sync` summary line only when task statuses, daily-note links, grouping,
and grouping diagnostics are all unchanged.

When a plan budget is available, both changed and no-op reports print one
meter line, for example `plan 7/10 links · TODAY 7 · REVIEW 3/8 · PENDING 5/10 · NEXT 12/15`.
It follows the sync stats line on changed runs and the `already in sync`
summary on no-op runs. Over-cap meters are red. REVIEW counts the `[/]` tasks
whose agent is waiting on you, PENDING counts the rest, and an invalid
`agents:` config prints `REVIEW –`; see [Plan](plan.md#the-review-lane).
When the report carries plan warnings, the line appends the count and points
at `bob plan`, for example `· 2 plan warnings (run bob plan)`; individual
plan lints are never printed here. The budget is read-only: it never changes
the exit code and never writes anything. An invalid plan config prints a
single stderr warning and reports `plan_budget` as `null`.

JSON mode prints one object on stdout with these stable fields:

The additive `next_boundary` field is the earliest future instant when
reconcile can change its result without file edits. It is the next Bob-local
day boundary, or an earlier buffered end for an eligible open off-clock Event
Task under an unstarted placeholder. The value is an RFC 3339 timestamp.

```json
{
  "ok": true,
  "dry_run": true,
  "daily_file": "2026/20260710.md",
  "next_boundary": "2026-07-11T00:00:00Z",
  "previous_daily_file": "2026/20260703.md",
  "open_pomodoros": 1,
  "references": 2,
  "previous_daily_references": 3,
  "recent_activity_references": 4,
  "dependency_references": 1,
  "scanned_files": 128,
  "marked_next": [
    {
      "path": "dev.md",
      "line_number": 12,
      "block_id": "write-design",
      "description": "Write the design",
      "dependency": false
    },
    {
      "path": "dev.md",
      "line_number": 18,
      "block_id": "write-tests",
      "description": "Write tests",
      "dependency": true
    }
  ],
  "marked_in_progress": [
    {
      "path": "dev.md",
      "line_number": 24,
      "block_id": "review-tests",
      "description": "Review tests",
      "dependency": true
    }
  ],
  "cleared": [],
  "cleared_in_progress": [],
  "marked_blocked": [
    {
      "path": "dev.md",
      "line_number": 30,
      "block_id": "ship",
      "description": "Ship the feature",
      "from": "/",
      "to": "?",
      "open_dependency_ids": ["dev__review"],
      "unresolved_dependency_ids": [],
      "future_scheduled_date": "2026-07-12",
      "reason_kinds": ["local_dependency", "local_schedule"],
      "project_path": null,
      "project_open_dependency_ids": [],
      "project_scheduled_date": null
    }
  ],
  "unblocked": [
    {
      "path": "dev.md",
      "line_number": 38,
      "block_id": "released",
      "description": "Release the feature",
      "from": "?",
      "to": "*",
      "open_dependency_ids": [],
      "unresolved_dependency_ids": ["deleted_task"],
      "future_scheduled_date": null,
      "reason_kinds": [],
      "project_path": null,
      "project_open_dependency_ids": [],
      "project_scheduled_date": null
    }
  ],
  "prj_is_blocked_tags_added": [
    {
      "path": "Projects/Alpha.md",
      "line_number": 12,
      "block_id": "write-tests"
    }
  ],
  "prj_is_blocked_tags_stripped": [],
  "unblocked_fields_written": [
    {
      "path": "dev.md",
      "line_number": 44,
      "block_id": "polish",
      "date": "2026-07-16"
    }
  ],
  "unblocked_fields_pruned": [],
  "struck_completed_references": [
    {
      "target": "dev",
      "block_id": "finished",
      "pomodoro": "- [ ] Future work",
      "removed_embed": false
    }
  ],
  "embedded_completed_references": [],
  "moved_completed_references": [
    {
      "target": "dev",
      "block_id": "finished",
      "source_pomodoro": "- [ ] Future work",
      "destination_pomodoro": "- [ ] Current work (0900-0930)"
    }
  ],
  "marker_added_references": [
    {
      "target": "dev",
      "block_id": "finished",
      "pomodoro": "- [x] Earlier work"
    }
  ],
  "marker_removed_references": [],
  "removed_canceled_references": [
    {
      "target": "dev",
      "block_id": "canceled-work",
      "line_number": 8,
      "pomodoro": "- [ ] Current work (0900-0930)",
      "action": "notes_kept"
    }
  ],
  "consumed_blocked_references": [
    {
      "path": "2026/20260710.md",
      "line": 12,
      "pomodoro": "- [ ] Current work (0900-0930)",
      "task": {
        "path": "Projects/Alpha.md",
        "block_id": "ship"
      },
      "reasons": ["project_dependency"],
      "promoted": [
        {
          "path": "dev.md",
          "block_id": "write-design"
        }
      ]
    }
  ],
  "removed_duplicate_lines": [
    {
      "line_number": 9,
      "pomodoro": "- [ ] Later work",
      "line": "  - [[Alpha#^ship|duplicate]]",
      "duplicate_tasks": [
        {
          "path": "Projects/Alpha.md",
          "block_id": "ship"
        }
      ]
    }
  ],
  "removed_empty_pomodoros": [
    {
      "line_number": 12,
      "line": "- [ ] () — PLAN"
    }
  ],
  "settled": [
    {
      "title": "Lunch with Kelly",
      "line_number": 5,
      "span": "1200-1300",
      "block_id": "lunch-with-kelly",
      "entry_line": 9,
      "minutes": 60
    }
  ],
  "sorted_pomodoros": [
    { "name": "READ", "span": "0755-0820" },
    { "name": "MEET", "span": "0830-0845" }
  ],
  "gap_notes_moved": [
    {
      "from": "11:55",
      "at": "12:10",
      "text": "Lunch",
      "line": 22,
      "start": "12:10",
      "end": "13:00",
      "minutes": 50,
      "open": false,
      "basis": "ledger"
    }
  ],
  "coalesced_pomodoros": [
    {
      "name": "FIX",
      "span": "0840-0855",
      "clock": "worked",
      "minutes": 15,
      "sources": [
        { "span": "0840-0845", "minutes": 5 },
        { "span": "0845-0850", "minutes": 5 },
        { "span": "0850-0855", "minutes": 5 }
      ]
    }
  ],
  "grouped_task_sections": [
    {
      "path": "Projects/Alpha.md",
      "original_heading_line": 12,
      "heading_ancestry": ["Alpha", "Tasks"],
      "open": 1,
      "next_and_in_progress": 3,
      "review": 1,
      "in_progress": 1,
      "next": 1,
      "blocked": 1,
      "done_and_canceled": 1,
      "moved_block_count": 1,
      "moved_blocks": [
        {
          "original_line": 17,
          "destination": "review"
        }
      ]
    }
  ],
  "grouping_warnings": [
    {
      "path": "Projects/Beta.md",
      "original_heading_line": 20,
      "heading_ancestry": ["Beta", "Tasks"],
      "code": "ownership_collision",
      "message": "status-group heading in \"Tasks\" at line 20 contains non-task content"
    }
  ],
  "dependency_projection_updates": [
    {
      "kind": "dependent_field",
      "path": "dev.md",
      "line": 30,
      "detail": "dependsOn := dev__review"
    }
  ],
  "adopted_dependency_lines": [],
  "healed_dependency_links": [],
  "canonicalized_dependency_lines": [],
  "dependency_warnings": [
    {
      "kind": "unresolved_dependency_link",
      "path": "dev.md",
      "line": 30,
      "detail": "link [[missing#^gone]] kept verbatim; it never blocks"
    }
  ],
  "blocks_line_updates": [
    {
      "path": "dev.md",
      "line": 34,
      "task": "Review the outline",
      "kind": "inserted",
      "added": ["[[#^ship]]"],
      "removed": []
    }
  ],
  "minted_dependent_block_ids": [
    {
      "path": "inbox.md",
      "line": 12,
      "block_id": "call-back"
    }
  ],
  "linked_from_line_updates": [
    {
      "path": "dev.md",
      "line": 36,
      "task": "Design a retry policy",
      "kind": "inserted",
      "added": ["[[#^fix-retries]]"],
      "removed": []
    }
  ],
  "absorbed_plain_links": [
    {
      "path": "dev.md",
      "line": 36,
      "source": {
        "path": "dev.md",
        "line": 34,
        "block_id": "fix-retries",
        "text": "Design a retry policy"
      },
      "target": {
        "path": "dev.md",
        "line": 42,
        "block_id": "write-tests",
        "text": "Write tests"
      },
      "dependency": "source_waits_on_target"
    }
  ],
  "minted_relation_source_block_ids": [
    {
      "path": "inbox.md",
      "line": 4,
      "block_id": "fix-retries"
    }
  ],
  "relation_warnings": [],
  "applied_files": [],
  "deferred_files": [],
  "recovery_directory": null,
  "lock": {
    "waited_ms": 0,
    "attempts": 1,
    "held_ms": 4
  },
  "kept_next": 0,
  "kept_in_progress": 1,
  "unresolved_references": [],
  "plan_budget": {
    "date": "2026-07-10",
    "daily_file": "2026/20260710.md",
    "caps": { "max_links": 10, "max_next": 15, "max_pending": 10, "max_ready": 100, "max_review": 8 },
    "status": "ok",
    "links": { "count": 2, "cap": 10, "over": false },
    "today": { "count": 0 },
    "next": { "count": 0, "cap": 15, "over": false },
    "pending": { "count": 0, "cap": 10, "over": false },
    "review": { "count": 0, "cap": 8, "over": false },
    "today_tasks": [],
    "today_roots": [],
    "theme_names": ["GOALS"],
    "entries": [
      {
        "line": 5,
        "name": "GOALS",
        "components": ["GOALS"],
        "exempt": false,
        "running": false,
        "highlight": true,
        "links": 2
      }
    ],
    "warnings": []
  }
}
```

`scanned_files` counts only Markdown notes included in the active vault scan;
it does not include read-only archive notes loaded only for exact `done/...`
Pomodoro references or for relation `LINKS` sources, mention sources, and
explicit `done/` targets. `references` retains its input-count contract and counts
unique raw direct Pomodoro block links before structural cleanup; consumers do
not need to reinterpret that older field. A canceled reference removed during
this run therefore remains part of `references`, while the post-rewrite graph
excludes it. `dependency_references` counts additional unique task blocks reached
through dependency edges in the final rewritten ledger.
`previous_daily_file` is the optional vault-relative selected historical path;
it is `null` when no earlier canonical daily exists.
`previous_daily_references` counts unique eligible non-retired raw links in
that note, or zero for no note or a note without a Pomodoros section.
`recent_activity_references` counts unique resolved path-plus-block roots from
the normalized current and previous sources before dependency traversal.
`marked_next` contains only `[ ] -> [*]` changes, while
`marked_in_progress` contains both `[ ] -> [/]` and `[*] -> [/]` changes. Each
change item's `dependency` boolean distinguishes direct references from
dependency-only graph reachability. `marked_blocked` and `unblocked` are
additive fields and do not duplicate changes into those older arrays.
`cleared` lists only daily-note `[*] -> [ ]` changes: a Next task that lives
in a canonical daily note or the selected current ledger and lost its links
without recent-activity or live-or-blocked Snoozed grace. Every other unlinked
Next or In Progress task keeps its lane and never appears here.
`cleared_in_progress` is an
always-empty compatibility list (the In Progress rollback is retired) with the
same path, line, block ID, description, and dependency shape. `kept_next`
counts directly recent or directly planned Snoozed daily-note Next tasks held
by grace; sticky non-daily Next tasks stay without incrementing it. Their
`from`/`to` values are the actual checkbox symbols, and their dependency-ID
arrays and nullable `future_scheduled_date` explain the derived decision. The
date is present only when the task-level schedule is later than the effective
anchor. Each
`removed_canceled_references` item represents one removed occurrence and
contains its link `target`, `block_id`, one-based original `line_number`,
owning `pomodoro`, and `action`: `removed`, `token_removed`, or `notes_kept`
(see [Canceled Task References](#canceled-task-references)). Multiple
qualifying occurrences on one bullet remain separate entries with the same
`action`. The array follows deterministic file/occurrence order. Each
`consumed_blocked_references` item is one live Task Link removed because its
target is effectively Blocked: the daily-note `path`, one-based `line`, owning
`pomodoro`, the blocked `task` `{path, block_id}`, `reasons` (the §13.9
kinds), and `promoted[]` identities raised along `edges(T)` by that
consumption seed. Each
`removed_duplicate_lines` item represents one dedicated link-only line and
contains its one-based original `line_number`, original `line`, owning
`pomodoro`, and one or more canonical path-plus-block `duplicate_tasks`.
Mixed prose duplicates strike in place and report through
`struck_completed_references`, not here.
`removed_empty_pomodoros` contains one item per deleted Pomodoro entry in source
document order. First-pass deletions (canceled links, completed-link
retirement) report the original daily-note `line_number` and `line`.
Consumption-pass deletions (emptied after blocked-link removal) report
the composed daily-note text after that first rewrite pass. Compatibility
counters such as
`open_pomodoros` and `references` keep their input-count meaning and are not
decremented by this cleanup. `settled` contains one item per settled
off-clock Event Task with its `title`, one-based event `line_number`, `span`,
`block_id`, created closed-MEET `entry_line`, and `minutes`.
`sorted_pomodoros` is always present and contains one `{name, span}` item per
closed row moved by the start-time sort.
`coalesced_pomodoros` is always present and contains one item per final
coalesced row with its original `name`, resulting `span`, `clock`, summed
`minutes`, and ordered `sources[]` (`span` and `minutes`). Each unresolved reference
contains `target`, `block_id`, and `reason`; marker-reference entries contain
`target`, `block_id`, and the owning `pomodoro` line.
`grouped_task_sections` contains only containers whose bytes changed for
grouping, with original source heading lines and moved-block destinations
reported from the pre-move source. It now includes containers that returned
to a plain layout, with all group counts at 0. Its `open` count is the number
of root task blocks emitted into that container's intake after the transform,
including recovered or structurally ineligible tasks that remain there.
`next_and_in_progress` is always the total of started tasks. In the
[split layout](#one-section-or-three) `review`, `in_progress`, and `next` divide
that total, and a moved block's `destination` is one of those names. In the
joined layout the three are `null`, and the `destination` is
`next_and_in_progress`. The other destinations are `intake`, `blocked`, and
`done_and_canceled`.
`grouping_warnings` contains safe-to-report container diagnostics; warnings do
not by themselves make `ok` false.
`dependency_projection_updates` lists every reconciled field, target-id, and
line-removal edit with its `kind`, `path`, one-based `line`, and `detail`;
`adopted_dependency_lines`, `healed_dependency_links`, and
`canonicalized_dependency_lines` list the adopted, healed, and canonicalized
lines in the same shape, and `dependency_warnings` lists
`{kind, path, line, detail}` rows (for example `unresolved_dependency_link`,
`previous_daily_target`, `unencodable_dependency_target`,
`dependency_field_ids_dropped`, `malformed_blocks_line`).
`blocks_line_updates` lists each BLOCKS-line insert, rewrite,
canonicalization, removal, or deduplication with `path`, one-based `line`,
owner `task` description, `kind`, and `added`/`removed` canonical links;
`minted_dependent_block_ids` lists each dependent `^block-id` minted so a
BLOCKS entry can name it. `linked_from_line_updates` lists each LINKED FROM
insert, rewrite, canonicalization, removal, or deduplication in the same
shape, with `mentions_added` / `mentions_removed` naming the mention
subsets of `added` / `removed`; `minted_relation_source_block_ids` lists
each source `^block-id` minted so a LINKED FROM entry can name it, with
`reason: "relation" | "mention"`; `mention_edges` counts listed mention
entries; `absorbed_plain_links` lists each plain LINKS entry folded because
a dependency joins the pair; its endpoint and direction shape is documented
above; `relation_warnings` lists
`{kind, path, line, message}` rows (`malformed_links_line`,
`malformed_linked_from_line`, `unresolved_relation_link`,
`relation_target_not_task`, `self_relation`, `duplicate_block_id`). The
human report mirrors these with projected-field, adopted, healed,
canonicalized, `🧱 BLOCKS`, and `🪢 LINKED FROM` sections plus
`Dependencies:` and `Relations:` lines, and the `Summary:` line appends the
same counts.
`applied_files`, `deferred_files`, and `recovery_directory` describe live
application. On dry-run and live no-op, `applied_files` and `deferred_files`
are empty and `recovery_directory` is `null`; on a successful live write,
`applied_files` lists the vault-relative notes replaced and
`recovery_directory` points to the recovery record. Every success and error
document also carries a `lock` object with three nonnegative integers:
`waited_ms` sums contention waiting (excluding planning and non-lock
backoffs), `attempts` counts actual OS lock probes across the invocation,
and `held_ms` sums guarded intervals from acquisition through release. An
uncontended live acquisition reports one probe with zero wait; dry-run and
failures before acquisition report all zeros. `bob tick` appends the same
numbers to the tasks step `detail` (see [tick](tick.md)). JSON failures also
remain machine-readable as `{ "ok": false, "error": "...", "reason": "..." }`
and include applied/deferred paths plus recovery directory when available;
they carry `"plan_budget": null`.
`embedded_completed_references` is a deprecated, always-empty compatibility
field for one contract cycle.

`plan_budget` holds the shared plan report described in
[`plan.md`](plan.md): date, daily file, caps, status, types/links
meters, Today count and rows, REVIEW/PENDING/NEXT lane meters, type names,
entries, and warnings. It is computed read-only from
the original daily note, before this run's ledger cleanup, so a live sync
can leave the final ledger with different counts. It is `null` when there
is no daily note, when the Pomodoros section is absent and there are no
planned Snoozed rows, or when the plan config is invalid. A Snoozed-only
daily note still reports the snoozed meter and forecast with Today and
current ledger links at zero.
