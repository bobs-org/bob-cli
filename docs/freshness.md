# Task freshness

Confirmed tasks carry `[fresh:: YYYY-MM-DD]`: the local calendar date a human
last confirmed that the task still needs doing as written — its wording,
priority, project, schedule, and dependencies. A visible, non-recurring Ready
task that was never confirmed, whose scheduled deferral returned after its
last confirmation, which was automatically unblocked after its stamp, or
whose review interval expired is due for review.
Planned-today tasks (Today-linked or snoozed for today) and canonical daily-note
tasks are outside the ordinary review scope. Snoozed PRE/POST rows are also held;
ordinary Today-linked PRE/POST rows retain their checklist exception. The morning review then costs roughly "pool ÷ interval +
arrivals" glances instead of the whole pool. Recurring
tasks are never stamped; once a recurring occurrence's date arrives it walks in the
RECURRING tier until it is completed, rescheduled, linked to Today, or cancelled.

The daily lane review reuses the same `[fresh::]` stamp for Pending
(`[/]`) and Next (`[*]`) tasks: each lane has a review cadence
(`freshness.pending_interval` / `freshness.next_interval`, default 1
day), and the morning walk visits PRE → GMAIL → NEW → PROJECTS → REVIEW →
REF → PENDING → NEXT → RECURRING → TICKLER → ROTTEN → POST in explicit tiers.

This file is the contract both implementations cite. The Rust side is
`src/native/freshness/` (`placement.rs`, `state.rs`) with the
`freshness:` config block in `src/native/config/freshness.rs`; the
JavaScript mirror is `api.freshness` in bob-ledger-tools (top-level
api v3, freshness namespace v17; it advertises the `gmailTier`, `inReviewTier`,
`refTier`, `recurringTier`, and `checklistStages` capabilities plus the
`markUnblockedLine` method). The
bob-ledger-tools JavaScript tests use the conformance vectors below verbatim.

The keep-streak contract (`keeps`, `decay`, introduced in schema 4) is specified
here and implemented in Rust in the contract-rust phase. Its
machine-readable parity vectors live in
`tests/fixtures/freshness_keeps/vectors.json`, which both languages
cite: Rust runs the read/reset/placement cases (it has no production
increment API); the sole increment helper is JavaScript
`api.freshness.keepLine`, which landed with the ledger-marks phase
alongside freshness namespace v5 counting, folded pips, and
count-truthful tooltips. The decision card landed with the
decision-card phase (bob-navigation-hotkeys 1.69.0, bob-ledger-tools
1.24.0) and is available immediately on compatible plugins
(freshness namespace v6, card capability v2): single Alt+F/Ctrl+Alt+F
presses on exact, due, at-limit tasks open the consent card and write
nothing, counted and Task Link sessions skip those targets without
changing fresh/count, and marks show the leaf with `Alt+F to decide`
only when the card capability is present and decay is on.
Mixed-version sessions keep counting pips with counting-only wording
and no leaf.

## 1. Definition

- **Task freshness** (aka **freshness**) is the local calendar date a
  human last confirmed that an open task still needs doing as written.
  It is stored as `[fresh:: YYYY-MM-DD]`.
- **Stamp / refresh:** write today's date into `fresh`.
- **Due for review:** an in-scope task in state NEW, RESURFACED, or
  ROTTEN (see §4).
- **Refreshed today:** a task whose `fresh` equals today.

A missing stamp — not `created` — means new. `bob gkeep pull` sets
`created` from the Keep note's creation time
(`src/native/gkeep/render.rs`), so `created` records when the thought
was first captured elsewhere, not when Bryan first saw it in the
vault. Every new capture therefore arrives without `fresh` and is due
as NEW until a human confirms it. Three kinds of birth confirm: a human
`%f` / `%f0` capture, a new-task `%z` snooze, and a new task linked into
today's Pomodoros ([Pulling a task into Today](#today-links)). Each stamps
`[fresh:: today]` through `stamp_fresh` as the last line transformation.
Creation and automation otherwise never stamp.

## 2. Fields, overrides, and config

| What                           | Where                                          | Value                                    |
| ------------------------------ | ---------------------------------------------- | ---------------------------------------- |
| `[fresh:: YYYY-MM-DD]`         | task line, before the trailing Tasks suffix    | optional; absence means "never confirmed" |
| `[refresh:: N]`                | task line, immediately after `fresh`           | optional integer days, 1–365             |
| `[keeps:: N]`                  | task line, immediately after `refresh`         | optional keep streak on the current rung, 1–999; absence means 0 (§2a) |
| `[unblocked:: YYYY-MM-DD]`     | task line, immediately after `keeps`           | optional recorded date of an automatic Blocked → Ready recovery; absence means none (§4) |
| `task_refresh: N`              | frontmatter of the note containing the task    | optional integer days, 1–365             |
| `freshness.interval`           | `~/.config/bob/config.yml`                     | integer days, 1–365, default 7           |
| `freshness.pending_interval`   | `~/.config/bob/config.yml`                     | integer days, 1–365, or `false`; default 1 |
| `freshness.next_interval`      | `~/.config/bob/config.yml`                     | integer days, 1–365, or `false`; default 1 |
| `freshness.project_interval`   | `~/.config/bob/config.yml`                     | optional integer days, 1–365; absent/null inherits |
| `freshness.rotten_daily_budget` | `~/.config/bob/config.yml`                    | optional integer ≥ 1, default off        |
| `freshness.decay`              | `~/.config/bob/config.yml`                     | keep-streak policy: mapping, `true`, `false`, or null (§2a) |
| `freshness.pre_stages`        | `~/.config/bob/config.yml`                     | PRE checklist stage names in walk order (§4)                |
| `freshness.post_stages`       | `~/.config/bob/config.yml`                     | POST checklist stage names in walk order (§4)               |

**Interval precedence.** A configured project_interval overrides every other level for ^prj rows (source project). References have no special cadence, although due ones walk together in [REF](#4-evaluation): Ready references use the ordinary chain refresh → task_refresh → freshness.interval → 7; Pending and Next references use their lane interval, like other tasks. Otherwise interval(t) for an ordinary task in a walked lane is that lane's interval (pending_interval for [/] with source pending, next_interval for [*] with source next), overriding the Ready chain below. The note override applies by residence, not through parent links. The one exception is an [idea note](idea-notes.md): its tasks use its owner's `task_refresh`, and a value in the idea note itself is ignored. pending_interval: false / next_interval: false turns that lane's walk off for ordinary tasks, including references, but never ^prj review — PROJECTS walks even with the lane off; an absent or null lane value means the default 1. An absent/null project key inherits the Ready chain.

**Invalid values.**

- An invalid task or note value is linted and falls through to the
  next level.
- An invalid `freshness:` block is a config error. `bob freshness`
  exits 2; ledger-tools falls back to the defaults and marks them
  `invalid`.
- Unknown keys are ignored, and a mistyped `freshness:` must not break
  any other config loader (it is read as a raw `serde_yaml::Value`,
  mirroring how `plan:` is loaded).

Example:

```yaml
freshness:
  interval: 7 # Ready backlog review cadence
  pending_interval: 1 # [/] lane daily review; false = not walked
  next_interval: 1 # [*] lane daily review; false = not walked
  # project_interval: 1 # ^prj review cadence; absent/null inherits
  pre_stages: [terminal, periods, browser] # PRE stages in walk order; absent/null/[] = file order
  post_stages: [periods] # POST stages in walk order; the Morning review stays unstaged, so last

  # rotten_daily_budget: 15 # counts upkeep outside the lanes; never hides tasks
```

A stage list is a list of tag names without `#` (one leading `#`
may be quoted: `"#browser"`). Each entry is lowercased
(Unicode-aware) and must match `^[\p{L}\p{N}_/-]+$`, must not be a
reserved checklist name (`task`, `gtd`, `pre`, `post`), and must be
unique within its list. Absent, null, or `[]` means file order for
that tier. A rejected list — a non-list value, a non-string entry,
an empty or ungrammatical name, a reserved name, or a duplicate —
ignores that list alone as `[]` and emits one
`freshness_stages_invalid` diagnostic naming the key and the first
problem; the other list and every other freshness key still apply,
and the freshness block is never marked invalid. A typo can never
break the walk.

Booleans (including `false`), zero, negatives, values above 365,
fractional numbers, strings, and containers are config errors for the
tracker keys; `bob freshness` exits 2 while ledger-tools uses the
complete default config and flags it invalid. Other config loaders
still ignore a malformed freshness block.

**Mobile config caveat.** On mobile, when the config file is
unavailable, ledger-tools uses the defaults above and marks them
`invalid` rather than failing; a config edit on desktop is visible
within the existing 60-second tick. `bob freshness` on desktop still
exits 2 for an invalid `freshness:` block. The mobile/missing-file
fallback carries neither tracker override and cannot see Bryan's
desktop settings.

## 2a. Keep streaks and task decay

**Storage.** `[keeps:: N]` is a streak of due keeps on the current
rung (WIP `[/]`, Next `[*]`, or Ready `[ ]`): how many times in a
row a due task on that rung was confirmed without any other change.
It is a decimal integer 1–999; absence means 0 and writers omit
zero. Increment saturates at 999 and never wraps. Readers accept
existing bracket or paren field syntax, select the first valid
value, and emit `keeps_invalid` and `keeps_duplicate` as appropriate;
if none is valid, they report 0. `fresh_misplaced` also covers
`keeps` and `unblocked` inside the Tasks suffix. A successful keep
canonicalizes and repairs malformed/duplicate placement. Generic
stamps remove all `keeps` fields and all `unblocked` fields. An
uncounted keep preserves the valid semantic value while
canonicalizing it. Do not introduce a second lifetime counter or
alias: the Rotten Log entry count below is display-only history,
counted from dated entries at read time and never stored as a field.

Canonical form:

```markdown
- [ ] #task Rename queue input [fresh:: 2026-10-08] [refresh:: 14] [keeps:: 2]
      [unblocked:: 2026-10-08] [created:: 2026-09-12] [priority:: medium] ^rq
```

Output order is `fresh`, optional `refresh`, optional `keeps`,
optional `unblocked`, then the existing Tasks suffix, tags, and
block ID. `keeps` and `unblocked` extend the suffix scan as
run-extending **non-Tasks** keys; they are never added to the Tasks
key registry. `unblocked` must never be appended after the Tasks
suffix: both Rust Tasks parsers stop at the first unknown key, so
they would lose `scheduled`, `dependsOn`, and `id`. Both Rust
parsers see the same Tasks fields before and after writes. Task
body, child blocks, quote prefixes, CRLF, and final-newline state
follow the existing writer rules. No metadata leaks into clean task
descriptions or capture previews.

**Counting, clearing, and storage.** Exact eligibility authorizes counting
only for an exact due row on its rung's tier: a row of the pre-write queue
with `entry.path === path`, `entry.originalMarkdown === rawLine`, and
PENDING for a pending lane, NEXT for a next lane, or ROTTEN/TICKLER for a
ready lane. Path and exact text are always required; a nearby line or a
block ID alone never authorizes. Exactly one row must match:

- A row on the editor's line (`entry.line === editorLine + 1`) wins, even
  when the queue holds the same text on another line.
- The queue lags a write, so an earlier answer in the note may have moved
  the row. With no row on the editor's line, the text must match exactly
  one queue row, and the live note must resolve that row to the editor's
  line. A copy of the line never counts while the original is still in
  the note.

The sole increment helper is
`api.freshness.keepLine(line, dateText, { counted })`. It guards the line
itself, even when `counted` is true: a readable `[fresh::]` must be before
today, and a line with no readable one (absent, or only malformed or future
dates) counts only when its status is `[/]` or `[*]`, whose lanes are due
without a stamp (§4). Rust reads/clears/reports with no
increment path (the seed preserve-mode exception aside). A v5 provider
with a missing or throwing `keepLine` fails without writing, while pre-v5
falls back to the uncounted old stamper. The event table:

- Alt+F / Ctrl+Alt+F on an exact due target on its rung's tier stamps and
  increments once in the same write, unless an active decision is required.
  The counted rung is WIP for `[/]`, Next for `[*]`, the priority level
  label for a prioritized `[ ]`, else Ready.
- The first due keep of a WIP or Next task with no readable `[fresh::]`
  counts like any other: it asks, writes `[keeps:: 1]`, and logs. A task
  captured or moved straight into a lane starts this way.
- NEW (a Ready task never stamped), FRESH/early, Today-linked, PROJECTS
  rows, other excluded targets, and unresolved cache matches stamp through `keepLine` uncounted and
  preserve the streak. Early and Today-linked WIP/Next keeps stamp quietly
  with an "early · not counted" notice: no prompt and no Rotten Log entry.
- A due keep on a WIP task in [REVIEW](plan.md#the-review-lane) stamps uncounted
  and preserves the streak, with an "in review · not counted" notice: no prompt, no
  Rotten Log entry, and never a decay card. The task is not stalled; its agent waits on
  Bryan. This holds wherever the row walks, a GMAIL row included. Next and Ready tasks
  are not in that lane, so theirs count as usual, and so does a WIP task whose agent Bob
  cannot read.
- A repeated same-day keep preserves the streak and is byte-identical.
- Pulling an unchanged Next or WIP task into Today, or working it there,
  stamps uncounted and preserves the streak ([below](#today-links)).
- Every other supported human stamp clears the streak, even same-day.
- Close/cancel preserves the streak on the closed line.
- Automation, randomize, and seed neither increment nor reset.
- Recurring and closed targets are refused.
- PROJECTS trackers never `decide` and their explicit keeps are uncounted.
  Due Ready references use ordinary keep counting and can reach the
  approved-decay decision at the keep limit. Dependency capture (`bob
  capture` `&`) is a generic stamp that clears `keeps`.
- A keep on a `returned_by: unblocked` TICKLER row neither increments
  nor resets `[keeps::]`, and `decide_for` never opens the decision
  card for it (`unblock_keeps`). The row is still due and still
  stamps `[fresh:: today]`, which clears `[unblocked::]`.
- Reconcile lane raises strip every `[keeps::]`: `MarkNext`,
  `MarkInProgress`, and `Unblock` to Next or In Progress clear the
  streak in the same write so a Ready count cannot leak into a
  higher rung. `Unblock` to Ready preserves it.

Due WIP (Pending) and Next rows can `decide` when their keep count has
already reached the rung's limit. The next individual keep opens the decay
card without stamping; batch keeps skip these rows, leaving them due for
an individual decision. The keep that reaches the limit still stamps. A WIP
row in REVIEW does not decide while its agent waits. Its count stays, so the
first due keep after you answer the agent can open the card. A card that is
already open when the agent returns writes nothing.

What Rust guarantees today:

- every generic human stamp (`stamp_fresh`, `set_refresh`,
  including same-day stamps) clears `keeps`;
- refusals (not a task, recurring, closed) write nothing, so the
  streak stays on the closed line;
- randomize and the seed neither increment nor reset —
  `seed.rs::stamp_change` stamps through the private preserve-mode
  primitive, so the cutover never silently resets a streak;
- capture's existing `stamp_fresh` consumers clear `keeps` through
  the same default;
- a link that leaves a Next or WIP task's lane and schedule alone stamps
  through `confirm_today_link`, which keeps `keeps` and `refresh`, clears
  `unblocked`, and never increments;
- reconcile lane raises (`MarkNext`, `MarkInProgress`,
  `Unblock(Next|InProgress)`) strip `keeps` through `clear_keeps`;
  `Unblock(Ready)` preserves the streak.

No backfill: seeded dates, captured dates, and old `fresh` stamps are
not evidence of keeps. Git sync may lose an increment during conflict
recovery; this scalar is not an exact global event counter. Cache
uncertainty under-counts. Hand editing remains unobserved.

**Rotten Log and the decay card.** The rung-aware card is available as soon
as compatible plugins are installed. It writes rung transitions and Stay
reasons alongside the existing counted-keep entries.

**Rotten Log.** Every counted keep — Alt+F/Ctrl+Alt+F on an exact due row
on its rung's tier, or the decay card's Stay — first asks "Why stay in
<rung>?" ("at <level>?" for P-levels) with the rung allowance shown
(`keep 1 of 2 in Next`), and writes one rung-qualified entry under a
`🥀 **ROTTEN LOG**` direct child in the same write as the stamp. A blank
Enter logs `🤷 no reason given`; Esc writes nothing. Counted keep entries
read `*YYYY-MM-DD* — <reason> · kept N× in <Rung>` (lanes and Ready) or
`*YYYY-MM-DD* — <reason> · kept N× at <Level>` (P-levels), with N the
streak after that keep, newest first. Stay, step, re-roll, and drop
entries follow the same grammar (see the vault format); the rung-aware
card writes Step, Stay, and Drop events through the same managed log.
For P-levels, `<Level>` is the configured priority level label, never the
stored `[priority::]` value.

A counted keep whose entry cannot be written — duplicate `🥀 ROTTEN LOG`
markers or an unreadable history — writes nothing at all: repair the
markers first. Freshness gestures never ask for or write a Work Log
summary; the Work Log keeps its real writers (unlink, release, close,
Task Link pause). Per-rung tallies (`🥀 WIP 2 · Next 1 · Ready 3`,
derived at read time, legacy entries included) are display-only history:
unlike `[keeps:: N]` they never reset, and nothing reads them to change
decay, buckets, tiers, lanes, Today, schedule, priority, or freshness.
Grammar lives in [the vault format](reference/vault-format.md). See
[Rotten Keeps Are Logged](develop/decisions.md#rotten-keeps-are-logged) and
[Next keeps ask for an optional Rotten Log reason](develop/decisions.md#next-keeps-ask-for-an-optional-rotten-log-reason).

**Configuration.**

```yaml
freshness:
  decay:
    keeps: 3          # fallback for every rung; default 3
    pending_keeps: 2  # WIP [/]; integer 0–999 or false
    next_keeps: 2     # Next [*]; integer 0–999 or false
    ready_keeps: 2    # Ready [ ] and every P-level; integer 0–999 or false
    # enter: P1
```

`decay` absent, null, `true`, or `{}` means enabled with 3 keeps on
every rung. `false` keeps counting/display but never asks or skips.
`keeps` is the fallback allowance (integer 0–999). A rung's
effective allowance is its `pending_keeps` / `next_keeps` /
`ready_keeps` key, then `keeps`, then 3. `false` on one rung means
count and display that rung but never ask. `0` asks on every due
keep for that rung, never NEW. Unknown keys are ignored.
`enter` is an optional nonempty configured priority
label; absent/null uses interval-aware entry (first ladder level whose
`min_days` is at least the effective refresh interval, so Bryan's
`interval: 3` and P1 `min_days: 3` enter P1, and the documented
interval-7 example still enters P2). Invalid scalar types,
fractional/negative/out-of-range values, `true` on a rung key, and
malformed blocks follow the current freshness config failure
contract: Rust exit 2; plugin defaults with `invalid` diagnostics.
Priority config validity is resolved against the existing priority
loader, not a second hard-coded P1–P4 table.

**Availability.** Decay decisions are available as soon as decay is
enabled and compatible plugins are loaded. There is no calendar gate,
replacement date, or counting-only period. On an exact, due Ready
ROTTEN/TICKLER task at the keep limit, a single Alt+F/Ctrl+Alt+F
press opens the consent card and writes nothing, while counted and
Task Link sessions skip those targets (`N needs a decision`) without
changing fresh/count. Below threshold they keep counting normally
through exact pre-write matching into `keepLine`, with `kept N×`
tails on the Fresh notice. A card still requires an explicit gesture,
never a timer write. `freshness.decay: false` remains the off-switch:
count and show pips, without cards or decision skips. New navigation
with an older ledger falls back to counted keeps; new ledger with
older or missing navigation shows pips without a card promise.

**Read-time decision flag.** `decide = enabled && limit(lane) is
"ask at L" && keeps >= L && due tier for that lane`, where the due
tier is PENDING for pending, NEXT for next, and ROTTEN/TICKLER for
ready. Unblock ticklers, PROJECTS, recurring, checklist overlays,
planned-today rows, and PENDING rows whose agent waits (§4) never decide.
The annotation means a choice is
due, not permission to execute an action. The shared approved-decay
action planner (`planFreshnessDecayCard` in bob-navigation-hotkeys)
turns that flag into stable previewed rung decisions — WIP → Next →
Ready → configured priority levels, with a final-level roll in place —
as specified in `docs/projects.md` ("Approved-decay decision planner").
Card capability v3 includes the rung-aware rows and guarded commit adapters:
each rung offers Step, Stay, Reword, and Drop; Ready also offers Less often
and explicit configured levels. Step, Stay, and Drop append a dated Rotten Log
event in the same undo step as their task change. Lane moves never write a
Work Log, and Stay resets the keep count after recording its reason.

## 3. Placement rule

The Rust helper is `stamp_fresh` / `set_refresh`; the JavaScript
ones are `api.freshness.stampLine` / `setRefreshLine` / `keepLine` /
`markUnblockedLine` in bob-ledger-tools (`keepLine` is the sole
increment helper and landed with the ledger-marks phase;
`markUnblockedLine` is the sole `[unblocked::]` writer, namespace
≥ v12). One helper per language, pinned by the shared vectors below.
Rust reads, clears, and reports `keeps` and `unblocked`; the seed's
private preserve-mode primitive is the only Rust path that keeps a
streak while stamping. Every stamp (Rust stamp helpers; JS
`stampLine` / `keepLine`) removes `[unblocked::]`.

1. **Scope.** The helpers handle Tasks' Dataview format only, which is
   the vault's format. `bob freshness` refuses to run when the vault's
   Tasks settings use another format. Task-line detection strips
   leading `>` quote markers first (up to three spaces before each
   `>`, one optional space after), matching both Rust parsers — a
   quoted task is still a task.
2. **The Tasks suffix.** Scan from the end of the line, the way both
   parsers do:
   - first an optional trailing ` ^id` (the `BLOCK_LINK` grammar);
   - then repeatedly whitespace plus one of:
     - a `[k:: v]` or `(k:: v)` field whose key is a Tasks key
       (`priority start created scheduled due completion cancelled
       repeat onCompletion id dependsOn`), whatever its value,
       following `trailing_inline_field`'s grammar;
     - a `fresh`, `refresh`, `keeps`, or `unblocked` field, or a
       `closed_at` / `created_at` minute companion
       ([Task birth and close minutes](task-instants.md#placement));
     - a trailing tag (the `HASH_TAG_AT_END` grammar).
   - Never scan past the start of the task body. If the body begins
     with the global filter token `#task`, never scan past the end of
     that token.

   The **Tasks suffix** starts at the leftmost Tasks element of that
   run (a Tasks-key field, a tag, or `^id`). `fresh` / `refresh` /
   `keeps` / `unblocked` fields and `closed_at` / `created_at`
   companions at the run's left edge are run-extending non-Tasks
   keys, not part of it. The full canonical order is
   `[fresh::] [refresh::] [keeps::] [unblocked::] [closed_at::]
   [created_at::]`, then the Tasks suffix.
3. **Canonical output.**
   - Remove every `fresh`, `refresh`, `keeps`, and `unblocked` field
     on the line. Each removal also collapses the whitespace it
     leaves to a single space.
   - Peel the trailing `closed_at` / `created_at` companions off the
     cleaned head; they are re-emitted after the freshness group with
     their bytes and relative order kept.
   - Rebuild as `head.trim_end() + " " + "[fresh:: D]" + ("
     [refresh:: N]" if a refresh value is kept) + (" [keeps:: K]" if
     a keeps value is kept) + (" [unblocked:: U]" if an unblocked
     value is kept) + (" " + companions if any were peeled) + (" " +
     suffix if there is a suffix)`.
   - The kept refresh value is the first valid existing one;
     `set_refresh` replaces or removes it. Generic stamps keep no
     `keeps` value (they clear the streak) and no `unblocked` value
     (they clear the field); the seed preserve-mode keeps the first
     valid existing `keeps` and omits zero, and never writes
     `unblocked`. `markUnblockedLine` keeps existing `fresh` /
     `refresh` / `keeps` and sets `[unblocked:: today]`, replacing
     any older value. `mark_unblocked` / `markUnblockedLine` insert
     it before the trailing companions (UB20).
   - The suffix bytes themselves are never changed.
   - Freshness never repairs companions. One inside the suffix or
     detached in the description is left untouched (P25, P26);
     `bob task tidy` repairs it. A stale JavaScript stamper that
     predates companions places `fresh` between a companion and
     `created` (`[created_at::] [fresh::] [created::]`); readers
     tolerate that order, and the next Rust stamp restores the
     canonical one (P22).
4. **No churn.** If the canonical output equals the input byte-for-byte
   (the line is already stamped today and canonical), report `changed:
   false`.
5. **Refusals.** Return the line unchanged with a reason for:
   - a line that is not a task line;
   - a recurring task (a `repeat` field in the suffix): its occurrence walks in RECURRING
     once it arrives (§4), and Tasks would copy the stamp into the next occurrence;
   - done and cancelled tasks, which callers must not stamp.
6. **Invariance.** For every vector, the Tasks fields both Rust parsers
   extract are identical before and after: status, dates, priority,
   recurrence, `id`, `dependsOn`, tags, block ID. So are the Obsidian
   Tasks fields the JavaScript tests can check. `[unblocked::]` is a
   run-extending non-Tasks key, so `scheduled`, `dependsOn`, and `id`
   after it still parse (UB12). The same holds for the `closed_at` /
   `created_at` companions (P21–P26, UB20).

## 4. Evaluation

Computed at read time, never stored. `today` is the vault's local
calendar date (`BOB_NOW` in tests).

`is_today` stays membership in dedicated Task Links under today's open Pomodoros.
`is_snoozed_today` is membership in the shared Snoozed classifier's planned set:
resolved Asleep, Due, or Blocked rows in today's note. Their union is
`planned_today`. Ready, terminal, Event, malformed, unresolved, ambiguous,
duplicate-loser, struck-history, and previous-day rows add no snoozed membership.
A live ledger link wins over an unstruck Snoozed row. Identity is resolved
vault-relative path plus block ID, including aliases, embeds, and same-note links.
These inputs are read-only: review never wakes rows, stamps tasks, or emits notices.
A missing note/section is empty; Snoozed-only notes need no Pomodoros heading.

```text
tags'(t)      = t's tags, lowercased, compared as whole tokens
                (#gtd/pre ≠ #gtd, #pressed_juice ≠ #pre)
checklist(t)  = pre   if #gtd ∈ tags' ∧ #pre ∈ tags'
              | post  if #gtd ∈ tags' ∧ #post ∈ tags' ∧ #pre ∉ tags'
              | none
checklist_scope(t)
              = checklist(t) ≠ none
                ∧ status symbol (as written on the line) ∈ { ' ', '*', '/', '?' }
                ∧ ¬dependency-blocked ∧ ¬(scheduled > today)
                ∧ ¬hidden (the existing #hide predicate, case-insensitive substring, unchanged)
                ∧ path has no _templates / _conflicts segment (existing predicate)
                ∧ ¬is_snoozed_today(t)
                (recurring, canonical daily note, and Today-linked are NOT exclusions here)
stages(k)      = normalized freshness.pre_stages (k = pre) | freshness.post_stages (k = post);
                [] when absent, null, or rejected (§2)
stage(t)       = for a row in checklist_scope with kind k: the FIRST name in stages(k)
                that t carries as an exact whole-token tag (case-insensitive, the same
                tag tokens as #pre/#post, anywhere on the line); none otherwise.
                Always none outside PRE/POST.
stage_index(t) = index of stage(t) in stages(k); +∞ when none
stage_rank(t)  = 1-based position of t among queue rows of the same tier and stage;
                none when unstaged
stage_total(t) = number of queue rows of the same tier and stage; none when unstaged
                (both computed over the full queue, before --limit)
in_scope(t)   = status type TODO ("[ ]") ∧ lane-visible ∧ ¬recurring
                ∧ ¬in a canonical daily note (YYYY/YYYYMMDD.md) ∧ ¬planned_today(t)
                  lane-visible = the NEXT/PENDING lane predicate on each side: not done,
                  not dependency-blocked, not under _templates or _conflicts,
                  no scheduled date after today, no #hide
                  (see "Tracking review" below)
identity(t)   = exact trailing ^prj → prj; else none
                (^prj-extra, description text, and links/embeds never qualify)
fresh(t)      = latest valid fresh date on the line; none if absent
                (malformed ⇒ ignored + lint; future date ⇒ none + lint)
unblocked(t)  = latest valid unblocked date on the line; none if absent
                (malformed ⇒ ignored + lint)
returned_on(t)= latest of
                  scheduled(t)  if fresh(t) < scheduled(t) ≤ today
                  unblocked(t)  if fresh(t) exists ∧ fresh(t) ≤ unblocked(t) ≤ today
returned_by(t)= scheduled | unblocked  (the source of returned_on; scheduled on a tie)
state(t)      = NEW         if no fresh(t)
              | RESURFACED  if returned_on(t)
              | ROTTEN      if today ≥ fresh(t) + interval(t)
              | FRESH       otherwise
                (Ready only; lane rows keep a null state)
lane(t)       = pending if status symbol "/"
              | next    if status symbol "*"
              | ready   if status type TODO ("[ ]")
              | none    otherwise (Blocked, closed, custom non-TODO)
walk_scope(t) = lane(t) ≠ none ∧ lane-visible ∧ ¬recurring ∧ ¬canonical daily note ∧ ¬planned_today(t)
lane_interval = pending_interval (pending) | next_interval (next);
                default 1; false = that lane is not walked
interval(t)   = identity(t)=prj with project_interval: project_interval, source project
              | ordinary task in a walked lane: lane interval, source pending | next
              | otherwise: task refresh → note task_refresh → freshness.interval → 7
                (^prj always uses the Ready chain or project interval)
lane_due(t)   = walked ordinary lane ∧ (no fresh(t) ∨ today ≥ fresh(t) + lane_interval)
tracker_due(t)= ^prj lane ∧ walk_scope ∧ (no fresh(t) ∨ resurfaced
                ∨ today ≥ fresh(t) + interval(t)); a disabled lane walk
                never disables ^prj review
due_on(t)     = checklist: none
                ordinary lane row: fresh(t) + lane_interval, or none when unstamped
                ^prj lane row: effective tracker due date, or none when unstamped
                RESURFACED: returned_on(t); ROTTEN/FRESH: fresh(t) + interval(t); NEW: none
due(t)        = checklist_scope(t) ∨ (in_scope(t) ∧ state(t) ≠ FRESH)
tier(t)       = checklist(t) if checklist_scope(t)
              | recurring if recurring_due(t)
              | projects  if due ^prj (Ready or lane; actual lane retained)
              | new       if Ready ∧ state NEW
              | pending   if lane pending ∧ walk_scope ∧ lane_due
              | next      if lane next ∧ walk_scope ∧ lane_due
              | tickler   if state RESURFACED
              | rotten    if state ROTTEN
              | none      otherwise
                (recurring rows never reach lower rules)
```

```text
recurring(t)       = t carries a Tasks recurrence (`repeat` field) — the existing predicate on each side
occurs_on(t)       = the earliest of t's valid `scheduled`, `due`, and `start` dates (Tasks' "happens" date);
                     none when it has none of them
recurring_scope(t) = recurring(t) ∧ checklist(t) = none
                     ∧ lane(t) ≠ none                       (status ` `/TODO type, `*`, or `/`; `[?]` and closed rows stay out)
                     ∧ lane-visible                         (the existing predicate: not dependency-blocked, no #hide,
                                                             not under _templates/_conflicts, no scheduled > today)
                     ∧ ¬canonical daily note ∧ ¬planned_today(t)
recurring_due(t)   = recurring_scope(t) ∧ occurs_on(t) exists ∧ occurs_on(t) ≤ today
tier(t)            = checklist(t)   if checklist_scope(t)              (unchanged; beats everything)
                   | recurring      if recurring_due(t)                 (beats every other rule; trackers included)
                   | the existing rules otherwise (recurring rows never reach them: in_scope/walk_scope keep ¬recurring)
due_on(t)          = occurs_on(t) for recurring rows; days_overdue = today − occurs_on(t) (0 on the day)
state, bucket      = unchanged: null for every recurring row (they stay out of in_scope)
decide             = false for recurring rows; lane and interval fields are reported as today
```

The recurring tier is an overlay applied after the checklist overlay, so that no
early return in the evaluator can drop it. In Rust: `evaluate` =
`overlay_recurring(overlay_checklist(evaluate_without_checklist(…)))`. The recurring
overlay is a no-op whenever the row is a checklist member. It sets `tier`, `due_on`,
`days_overdue`, and `decide = false`, and leaves `state`, `lane`, `fresh`, interval,
keeps, and lints alone.

**GMAIL regroups due email tasks.** The rules above give each row its *base tier*.
The GMAIL overlay then moves some of those rows:

```text
base_tier(t)  = tier(t) by every rule above
mail(t)       = the mail notes t is wired to, in order
reply(t)      = the first of mail(t) with a newer reply; none otherwise
tier(t)       = gmail         if base_tier(t) ∈ {new, pending, next, tickler, rotten}
                                 ∧ mail(t) is not empty
                                 ∧ (state(t) ∈ {NEW, RESURFACED, ROTTEN} ∨ reply(t) exists)
              | base_tier(t)  otherwise
mail_note(t)  = reply(t), else the first of mail(t)       (GMAIL rows only)
```

Both definitions live in [Mail link marks](mail-link-marks.md): a *wire* is its
[wire rule](mail-link-marks.md#which-mail-notes-a-row-is-wired-to), and a *newer
reply* is rules 2 and 3 of its [reply badge](mail-link-marks.md#reply-badge). In
practice:

- Every due Ready email task walks in GMAIL.
- A due Pending or Next email task walks there only when a newer reply is waiting.
  Otherwise it keeps its daily lane check.
- PRE, POST, PROJECTS, and RECURRING rows never move, because they are answered in
  their own ways.

GMAIL never adds a row. The queue holds the same rows with and without it, so `walk`
does not change, and neither do `state`, `bucket`, due dates, `decide`, the dash
sections and chips, or the upkeep budget. **Answers follow the base tier:** keep
counting, decay, lane release, and key hints treat the row as if it had stayed in its
old group. Only its place, label, and color come from GMAIL. A mail note that cannot
be read wires nothing, so its row stays in its base tier. The walk group is not the
lane: a WIP email task whose agent waits is in REVIEW, so it does not decide here
either.

**REVIEW regroups due tasks that wait on Bryan.** The REVIEW overlay runs next. It
moves only rows that GMAIL left alone, but it holds the decay question of both:

```text
agent(t)      = the agent waiting on t: the most urgent one its own line links,
                and the later link on a tie; none otherwise
tier(t)       = in_review     if tier(t) = pending after GMAIL ∧ agent(t) exists
              | unchanged     otherwise
decide(t)     = false         if base_tier(t) = pending ∧ agent(t) exists
              | unchanged     otherwise
```

"Waiting" is the [agent walk's rule](walks.md#a-agents), the one behind the
[REVIEW lane](plan.md#the-review-lane): the agent asked something, failed, or returned
work. In practice:

- Only PENDING rows move. PRE, POST, PROJECTS, RECURRING, and NEXT rows stay where they
  are, and so does an email task with a newer reply, which is already in GMAIL.
- REVIEW never adds a row. The queue holds the same rows with and without it, so `walk`,
  the commitment total, and every due date stay the same.
- **A waiting task never decides.** Its keeps [only stamp](#2a-keep-streaks-and-task-decay),
  even when a newer reply walks it in GMAIL, where `agent` stays null.
- **Other answers follow the base tier,** as in GMAIL. `base_tier` stays `pending`, so
  lane release acts as if the row had not moved.
- A task you already confirmed today does not come back when its agent returns later
  that day. `]a` covers it. The REVIEW lane counts every waiting `[/]` task, due or not,
  so it can be larger than this group.
- **If Bob cannot tell, the row stays in PENDING** and can decide, or walks in REF when it is a reading
  task. That covers a missing or damaged
  agent note and an invalid `agents:` config. In Obsidian it also covers notes that
  are still loading. With `pending_interval: false` no PENDING
  row is due, so there is no REVIEW group.

The machine name is `in_review`, and every label says REVIEW. `review` is already a group
of the agent walk, with a different color.

**REF regroups due reading tasks.** The REF overlay runs last, on the rows GMAIL and
REVIEW left alone:

```text
reading(t)    = `#ref` is one of t's tags, outside inline code     (whole tag, any case)
                ∨ t's block ID is exactly ^ref
tier(t)       = ref           if tier(t) ∈ {new, pending, next, tickler, rotten} after REVIEW
                                 ∧ reading(t)
              | unchanged     otherwise
```

Reports walk right after REVIEW because closing the work there can close its report too,
through a [`closed after`](task-relations.md#25-close-after-labels) link. In practice:

- REF never adds a row, and it has no interval of its own. The queue holds the same rows
  with and without it, so `walk`, `state`, `bucket`, `decide`, and every due date stay
  the same.
- **Answers follow the base tier,** as in GMAIL and REVIEW. `base_tier` keeps the old
  group, so keep counting, decay, lane release, and key hints act as if the row had not
  moved.
- **GMAIL wins, then REVIEW.** A due PENDING reading task with a newer reply walks in
  GMAIL. Without one it walks in REVIEW if its agent waits, and otherwise in REF.
- A stale reading task moves too. It then counts as a commitment, not as upkeep, so
  `commitments` can rise while `walk` does not.
- PRE, POST, PROJECTS, and RECURRING rows never move. A book's `^prj` carries `#ref` and
  stays in PROJECTS. Its chapters do not carry `#ref`, so they stay where they are.
- A `^ref-…` ID without the tag is ordinary work. The tag is what modern reading tasks
  carry; the bare `^ref` keeps older ones in the group.
- A tag inside inline code is text. A run of backticks closes at the next run of the same
  length, and one that never closes is literal.

There is no setting. With no due reading task the group does not appear.

The queue holds every row with a tier, in order PRE → GMAIL → NEW → PROJECTS → REVIEW → REF → PENDING → NEXT → RECURRING → TICKLER → ROTTEN → POST. Within RECURRING the order is due_on ↑, path ↑, line ↑ (oldest occurrence first). PRE/POST sort by stage first (unstaged last), then file order; other tiers keep their existing comparator:

```text
Order (pre)    = stage_index ↑, path ↑, line ↑
Order (post)   = stage_index ↑, path ↑, line ↑
Order (new)    = path ↑, line ↑                      (unchanged: split out of the shared arm)
```

**Note grouping.** Inside a tier, a note's rows walk together. The note takes
the place of its most urgent row, and its other rows follow. So the table below
gives two orders: the rows inside one note, and the notes by their leading rows.
PRE and POST do not group; they keep stage order, then file order. A note is
never carried across a tier boundary, so a less urgent row can walk before a more
urgent one in another note.

Obsidian keeps each note's place in each tier until the day or the freshness
config changes, or the plugin reloads. Answering a note's most urgent row
therefore never moves the note, which would drop other notes behind the `]s`
cursor. A task that arrives during the walk sorts inside its note without
moving it. `bob freshness list` has no cursor and recomputes every place on
each run, so after an answer its note order can differ from Obsidian's.

| Tier | Order within the tier |
| --- | --- |
| pre | stage_index ↑ (unstaged last), path ↑, line ↑ |
| gmail | new and replied rows first: `turn_since` ↑ (oldest first, unknown last), created ↑, path ↑, line ↑; then rows due again: TICKLER before ROTTEN, due_on ↑, path ↑, line ↑ |
| new | path ↑, line ↑ |
| projects | never-confirmed first, due_on ↑, created ↑, path ↑, line ↑ |
| in_review | needs you, then failed, then to review; `state_since` ↓ (newest first, unknown last), path ↑, line ↑ |
| ref | by `base_tier` in walk order (new, pending, next, tickler, rotten), then that tier's own order |
| pending | never-stamped first, due_on ↑, created ↑, path ↑, line ↑ |
| next | same as pending |
| recurring | due_on ↑, path ↑, line ↑ |
| tickler | due_on ↑, path ↑, line ↑ |
| rotten | interval ↑, due_on ↑, created ↓, path ↑, line ↑ |
| post | stage_index ↑ (unstaged last), path ↑, line ↑ |

GMAIL's order matches the two lists of the [Gmail task indicator](mail-link-marks.md#gmail-task-indicator). `turn_since` sorts by its instant, so times written in different zones still compare correctly. REVIEW's order is the agent walk's, and `state_since` sorts by its instant too. Note grouping applies to REF as a whole: a note's first REF row brings its other REF rows along, even when their base tiers differ.

A missing created always sorts after dated peers. The commitment tiers are PRE, GMAIL, NEW, PROJECTS, REVIEW, REF, PENDING, NEXT, RECURRING, and TICKLER. They sit before the Commitments done boundary. ROTTEN is upkeep, and POST is the closing tier after ROTTEN. A PROJECTS row never acquires a decay decision for being rotten underneath; a stale reference decides as any ROTTEN row does, although it walks in REF. Checklist rows resolve only by completion through Tasks and are never stamped by the walk.

Counts keep state and tier distinct:

- `due`, `new`, `resurfaced`, `rotten`, and `fresh` count evaluated
  Ready states over the full review universe (`due = new +
  resurfaced + rotten`), including eligible Ready trackers once each.
  Pending/Next rows retain null state and never contribute.
- `by_tier` counts the actual full queue with all twelve machine tier
  keys (zeroes for empty tiers); `walk = sum(by_tier.values())`,
  before any `--limit`.
- `in_review_due`, `ref_due`, `pending_due`, `next_due`, `projects_due`, `pre_due`, `post_due`, `recurring_due`, and `gmail_due` each equal their tier count, for symmetry. A replied lane row therefore counts in `gmail_due`, not in `pending_due` or `next_due`, a waiting one counts in `in_review_due`, not in `pending_due`, and a reading one that neither group took counts in `ref_due`. State counts such as `new` and `rotten` do not depend on the group.
- `refreshed_today` keeps its meaning.
- New count `upkeep_today`: tasks of any status outside `_templates`
  / `_conflicts` whose `fresh` equals today and whose status symbol is
  neither `/` nor `*`. A `%f0` birth stamp counts like any Ready stamp;
  `%f` births Next (`[*]`) and never count, like any Next row.
- `budget_met = budget set ∧ upkeep_today ≥ budget ∧ new == 0`
  (unchanged raw formula; outstanding commitment tiers take
  precedence in notices/status mode).

Every `✓` meter displays `upkeep_today`: `✓ N today`, or `✓ N/B
today` with a budget.

RESURFACED beats ROTTEN when both hold: a deferral that returned, or
an automatic unblock, is due as soon as it returns. The tickler makes
a short deferral (for example a P1 roll of 2–7 days) due as soon as
it returns, without any hooks write. The `fresh ≤ unblocked` tie is
deliberate: a task blocked by a stamped gesture in the morning and
unblocked that afternoon still resurfaces. TICKLER rows with the same
`due_on` sort by path, then line, and note grouping keeps one project's
residents contiguous whatever their `due_on`. An unblock tickler is
bucket `rotten` like any tickler, so
the `NEW ∪ TICKLER ∪ ROTTEN ∪ READY` partition is unchanged. Tiers
never feed buckets or chips: `state`/`bucket` and the partition text
below are unchanged. A due `^prj` whose inline date arrived after its
stamp is PROJECTS, not TICKLER (PROJECTS beats TICKLER).

**Buckets.** The stable read-time bucket contract for dashboard
gating:

```text
bucket(t)     = new     if state(t) = NEW
              | rotten  if state(t) = RESURFACED or ROTTEN
              | null    if state(t) = FRESH or null (out of scope)
```

READY applies the visible TODO Ready pool plus `bucket !== "new"
&& bucket !== "rotten"` — never `state === "fresh"`, which would
lose freshness-exempt tasks. A null bucket alone never proves a task
is Ready. With the supported plugin and a ready cache, the visible
pool partitions as `B = NEW ∪ TICKLER ∪ ROTTEN ∪ READY`, pairwise
disjoint (TICKLER is bucket rotten with state resurfaced).

Bucket conformance: S1 maps to `new`; S3, S4, and S11 map to
`rotten`; S2, S5, S7, and S12 map to null; every S13 row maps to
null.

**Tracking review (projects).** PROJECTS remains the one special tracker group, for visible ^prj tasks. References use ordinary freshness: Ready refs can be NEW, RESURFACED, or ROTTEN, Pending/Next refs come due on their lane interval, and fresh Ready refs do not enter the walk. Their due rows then walk in REF, unless GMAIL or REVIEW takes them.

- Project identity is the exact trailing block ID prj on a real task. ^prj-extra, description text, and [[x#^prj]] links/embeds are never identities; legacy lines without the cosmetic #prj tag stay supported.
- A ^prj row is reviewed when it does not carry #hide. bob projects sync owns that tag. A hidden ^prj is out of scope, like any hidden task.
- A #hide tag hides a reference task like any task. Other exclusions still apply: unsupported/closed/blocked status, dependency blocking, recurring, template/conflict path, canonical daily note, Today membership, and future inline scheduling.
- The checkbox stays authoritative: done/canceled tasks disappear. Creation, import, and sync never auto-confirm; existing confirmation dates are preserved.
- A visible ^prj reviews on project_interval when set, otherwise the Ready chain refresh → task_refresh → freshness.interval → 7. It is due in PROJECTS even when Ready state is NEW or RESURFACED. A [*]/[/] ^prj keeps its lane and the same cadence; a disabled lane walk never disables PROJECTS. Project trackers never decide and never count keeps.
- References have ordinary freshness and keep eligibility. Every due reference in REF is a commitment, a stale one included. A stale one can still use the normal keep/decay decision path of ROTTEN, its base tier. Pending/Next references have null state/bucket and use the ordinary lane cadence. The `#ref` tag and the bare `^ref` ID decide only where a due reference walks; no config field changes that, and nothing gives a reference its own interval.

Reference conformance compares tag-only #ref and legacy ^ref tasks against an otherwise-identical ordinary task: interval/source, state, bucket, `base_tier`, due date, overdue days, keeps, and decision eligibility match, and only `tier` differs. The base tier of an unstamped Ready ref is NEW; of a resurfaced ref, TICKLER; of an expired Ready ref, ROTTEN, which can decide at the keep limit. Lane refs use PENDING/NEXT cadence with null state/bucket; disabled lanes suppress them like ordinary lane tasks. Hidden, blocked, Today-linked, daily-note, template/conflict, and future-scheduled refs remain excluded. ^prj remains the only freshness tracker exception and keeps its project cadence and PROJECTS tier.

**Machine vocabulary (schema 19).** Human and machine output use the twelve current groups PRE → GMAIL → NEW → PROJECTS → REVIEW → REF → PENDING → NEXT → RECURRING → TICKLER → ROTTEN → POST. The current JSON contract is schema 19. Every queue row has `base_tier`, which differs from `tier` only when `tier` is `gmail`, `in_review`, or `ref`. A REF row has no other field of its own: `base_tier` says where it came from. A GMAIL row's `mail` object holds `note` (the mail note's vault path), `who` (string or null), `turn_since` (as written, or null), and `reply`; `mail` is null on every other row. `reply` is true when the row was confirmed before and has a newer reply. It is false on a never-confirmed Ready row, which reads as new in either turn. A REVIEW row's `agent` object holds `note` (the agent note's exact vault path), `name` (one printable line of at most 60 characters, or the note's own name when nothing in it prints), `group` (`needs_you`, `failed`, or `review`), and `since` (the note's `state_since` as written, or null when it has none); `agent` is null on every other row. `config` echoes the effective normalized `pre_stages` and `post_stages` lists; every queue row gains `stage` (string or null), `stage_rank`, and `stage_total` (integers or null). `config.decay` reports `enabled`, `keeps`, `enter`, and `limits: {pending, next, ready}` (each an integer or `false`). `decide` can be true on due PENDING and NEXT rows as well as due Ready ROTTEN/TICKLER. Queue rows gain `returned_by` (`scheduled` | `unblocked`) and, when present, `unblocked_on`. It contains no reference cadence or interval source. The histogram has exactly these twelve keys, including zero values; walk equals the sum of by_tier before --limit. References remain ordinary tasks in the state counts.

Schema history is historical: schemas 6–12 accepted a project and/or reference cadence, and schemas 7–12 included a REFERENCES tier. That tier had its own interval and left reading tasks out of keep counting; REF has neither rule. Schema 19 adds the REF group (`by_tier.ref` and `ref_due`); it breaks readers that expect `new`, `pending`, `next`, `tickler`, and `rotten` in `by_tier`, or `pending_due` and `next_due`, to count due reading tasks. Schema 18 adds the REVIEW group (`by_tier.in_review`, `in_review_due`, and per-row `agent`); it breaks readers that expect `pending` to count every due In Progress task. Schema 17 adds the GMAIL group (`by_tier.gmail`, `gmail_due`, and per-row `base_tier` and `mail`); it breaks readers that expect a due email task's `tier` to be its base group. Schema 16 adds checklist stages (`config.pre_stages` / `post_stages`; per-row `stage`, `stage_rank`, `stage_total`; PRE/POST sort by stage). Schema 15 adds per-rung decay limits and lane `decide`. Schema 14 adds `returned_by` / `unblocked_on` for the unblock tickler. Schema 13 removes the reference-specific fields and redistributes those tasks through the ordinary evaluator. Schema 12 re-keyed ref review identity from exact ^ref to the #ref tag; schema 11 added recurring, schema 10 renamed returned to tickler, schema 9 added PRE/POST, schema 8 removed the decay calendar gate, and earlier schemas introduced tracker and project fields. Those historical shapes do not describe current output. The shared seed envelope advances with the schema constant; seed behavior is unchanged.

Bob-ledger-tools keeps top-level api v3 and advances api.freshness.version to 17. The current namespace advertises trackerReview, gmailTier, inReviewTier, refTier, recurringTier, checklistTiers, `checklistStages`, and `markUnblockedLine`; it no longer advertises referenceReview or refTagIdentity. Queue entries carry `stage`, `stageIndex`, `stageRank`, and `stageTotal`, while `config()` exposes normalized `preStages` and `postStages`. `reviewEntryView()` supplies the same uppercase stage detail to the footer and navigation landing toasts, with a stage-local count only for stages with multiple due rows; a narrow footer drops that count before shortening the stage name. JS writers call `api.freshness.markUnblockedLine` (namespace ≥ v12). When it is missing, they recover without the field and `console.warn`. Since v15 they also carry `baseTier` and, on GMAIL rows, `mail` (`note`, `who`, `turnSince`, `reply`); v14 and earlier have no GMAIL group and keep each email task in its base tier. Since v16 REVIEW rows carry `agent` (`note`, `name`, `group`, `since`) and `linkCh`, the UTF-16 column of that agent's link (0 for the line's first), and counts have `inReviewDue`. Agent changes regroup the queue while you walk it. v15 has no REVIEW group: its queue, counts, and footer keep each waiting row in PENDING. Since v17 counts have `refDue`, and a REF row's `baseTier` says which group it came from. Adding or removing `#ref`, or an agent returning on a PENDING reading task, regroups the queue while you walk it. v16 has no REF group and keeps each reading task in its base tier. Public config/count fallbacks match warm snapshots. Navigation may present a REFERENCES entry only when explicitly marked as legacy from a freshness namespace <=10; the new producer never creates one, and the compatibility path preserves old loaded-provider rows until plugin reload.

Dashboard freshness.reviewModel NEW/ROTTEN chips still project memoized evaluated states onto the existing visible Ready pool. Hidden review-only rows never feed a badge for a section that excludes them. The status bar footer, ]s, and CLI use the full review counts. The desktop walker footer shows its `s` review panel only while `s` is the active bracket walk (a quiet dot on the selector's `s` marks due commitments off-`s`); it shows nonempty groups in walk order with short labels WIP for PENDING, RECUR for RECURRING, and TICKS for TICKLER; it splits TICKLER from ROTTEN so the commitment/upkeep boundary is visible. With nothing due the `s` panel reads `⟳ Review clear` instead of hiding. The desktop footer paints each group and the current tier in that tier's own color. A glyph sets apart the groups that share one: an envelope for GMAIL, an eye for REVIEW, and the `#ref` tag's open book for REF. The footer also marks the commitments/upkeep boundary with a hairline divider, and drops groups from the end of the walk (marked `…`) when space runs out. Dashboard ROTTEN chips still fold TICKLER plus ROTTEN. Review r/N and TIER i/M are queue positions, not completed-task counts. Jump notices and CLI output use full tier names. `bob walks` reports the same `s` attention fact (commitments > 0); see [Walk attention](walks.md).

**One-release legacy budget key.** A config that still sets
`freshness.stale_daily_budget` keeps working for one release: when
only the old key is present it supplies the budget, and when both
keys are present the canonical `rotten_daily_budget` wins (including
an explicit null, which means budget off) while the old value is
ignored. Either case emits exactly one
`freshness_stale_daily_budget_deprecated` diagnostic per loaded
config — in `bob freshness` human/JSON warnings and in the plugin
lints — without marking the config invalid. An invalid value for the
selected key is still a config error.

Line numbers are 1-based in JSON and docs. Tasks' `lineNumber` is
0-based, so convert it.

**Lints:** `fresh_malformed`, `fresh_future`, `fresh_duplicate`,
`fresh_misplaced` (a `fresh`/`refresh`/`keeps`/`unblocked` inside the Tasks
suffix; the next stamp repairs it), `refresh_invalid` (per task),
`keeps_invalid` (a `keeps` value that is not a decimal integer 1–999;
ignored) and `keeps_duplicate` (more than one `keeps` field; the
first valid one wins), `unblocked_malformed` (an `[unblocked:: …]`
value that is not a valid `YYYY-MM-DD` date; ignored) and
`unblocked_duplicate` (more than one `unblocked` field; the latest
valid one wins), and `task_refresh_invalid` (per note),
`freshness_stale_daily_budget_deprecated` (once per loaded config
when the removed `stale_daily_budget` key is present; see above).
`today_link_unresolved` passes through unchanged from the Today
engine. Checklist lints apply only to open tasks: `checklist_tag_incomplete`
(`#pre` or `#post` without `#gtd`), `checklist_tag_conflict`
(`#gtd #pre #post`; PRE wins), and `checklist_repeat_not_when_done`
(a checklist member whose `repeat` lacks `when done`).
Checklist stage lints: `freshness_stages_invalid` (once per loaded
config per rejected `pre_stages` / `post_stages` list:
`freshness.<key> <problem>; list ignored, <TIER> keeps file order`),
`checklist_stage_conflict` (an open checklist row carrying two or
more names from its kind's list:
`checklist row carries several stages; the earliest-listed (<name>) wins`;
the winner is the row's stage), and `checklist_stage_unused`
(a listed stage with no open member row, scheduled or not:
`<pre|post> stage '<name>' has no open #gtd #<pre|post> row; check the tag or the list`).
The conflict and unused lints run over every task, like the other
checklist lints; a future-scheduled row still counts as a member,
so the unused lint fires only for a real typo on either side.
`recurring_undated` fires for an open recurring task with no
checklist tags, a lane status, outside `_templates`/`_conflicts`, and
no valid `scheduled`, `due`, or `start`: "recurring task has no
scheduled, due, or start date; the review walk cannot tell when it
comes due". `recurring_invalid_rule` fires for an open row whose
`[repeat::]` the engine refuses (keyed off the raw field, because
`RichTask.is_recurring` is false for invalid rules); the message
quotes the rule. `recurring_stale_fields` fires for an open recurring
row that still carries any spawn-stripped per-occurrence companion
(`fresh`, `keeps`, `unblocked`, `created_at`); `bob task tidy` removes
them. `recurring_recipe_stranded` is report-only: an open and a closed
recurring row sit adjacent at the same indent, share a rule and
normalized description, the open row's `created` equals the closed
row's close date, and the closed row still has reqs or named drawers
while the open clone has none. The message names both lines. Task minute lints (`task_time_duplicate`,
`task_time_malformed`, `task_time_misplaced`, `task_time_on_recurring`,
`closed_at_on_open_task`, `task_time_mismatch`) fire on any task, open
or closed, for each invalid `created_at` / `closed_at` companion; see
[Task birth and close minutes](task-instants.md#lints). They are
Rust-only.

## 5. Who stamps

**Rule:** a supported human gesture that already rewrites an open
task's line stamps that task in the same write, as the last
transformation of the line, if the task is still open and
non-recurring afterwards. Stamps apply in every lane, because a Next,
Pending, or Blocked task may come back to Ready later. A stamp dated
today on a canonical line is a no-op.

| Surface                | Stamps | Never stamps |
| ---------------------- | ------ | ------------ |
| bob-navigation-hotkeys — reverse Blocks stage | Ctrl+Shift+Alt+B, Task Card ⇧B, the palette command, the BLOCKS-line entries, and the BLOCKS chip × all use one writer and stamp each changed dependent T once when its Depends-On line changes, on add and remove, including counted and Task Link gestures | Source N's target-id, lane, and BLOCKS edits, including a minted id and generated mirror; N is never stamped |
| bob-navigation-hotkeys | Alt+F and Ctrl+Alt+F stamp through `api.freshness.keepLine` (counted only under exact eligibility); Alt+N commit and release; the Task Card (`Space`; `1`–`4`, `0`, Enter/Schedule, `b`, `f`, `x`, Ctrl+D; Ctrl+Shift+B is the same card route as `b`) and the stages its actions open, in single, counted and Task Link mode; each open task moved by Ctrl+Shift+M; routed moves stamp like a Ctrl+Shift+M move; the Ctrl+Enter recommended roll and decay; decision-card outcomes write through the existing writers (Step and level picks through the priority or lane writer, Stay/Reword through freshness stamp writers, Less often through set-refresh, Drop through the cancel writer plus Rotten Log) | the cancel row (including the decay cancel), a task that Ctrl+Shift+M files as a note or merges, create-project-note-from-task, the `!` transclusion toggle (a pure toggle that never rewrites a task line) |
| task-status-cycler     | Alt+[ / Alt+] (including counted and transcluded targets) when the result is an open status, including leaving Blocked by hand; Ctrl+Enter reopening a done task; **picked successor offers** on a Done close (Ctrl+Enter / Alt+] into Done), which stamp like a lane-raising link; each task worked in today's Pomodoro when Ctrl+Enter closes it; a carried requirement pulled into Today | closing the completed task itself (done or cancelled), unpicked recoveries, cancelled closes, Ctrl+Shift+] bullet → `#task` (that is creation), the dependency-ID normalizer, `recoverBlockedDependents` |
| block-id-prompt        | Ctrl+Shift+Enter, `^^` and `((` into [today's open Pomodoros](#today-links), and any other day's link that rewrites the task line (Ready/Blocked → Next, a new block ID) | unlink, Task Link removal, Ctrl+6 rename |
| `bob capture`          | human `%f` / `%f0` birth stamps on the one created task (plus new-task `%z` snooze, which stamps like a link); dependency drop on an existing dependent; [a link into Today](#today-links) (the link direction of `@route+id!`, Ensure Next, solo `@route:id` / `^route:id`, link-then-close, `x=` for earlier today) and a new task born with one; every task worked when `x` closes today's Pomodoro; a carried requirement pulled into Today; an `&note:id` dependency capture that edits an existing open dependent (its Depends-On line, derived fields, or Blocked status), a `*note:id` capture that edits T (its Depends-On line, derived fields, or Blocked status), **picked `--pull-in` offers**, including a task created earlier in the same draft; each open task an `--inbox-route` answer moves; each open task a project-note capture move bullet or `- ^^` pick moves (same stamp as Ctrl+Shift+M) | other new tasks on any route (including new tasks with `&` or `*` modifiers that end up unlinked), `x` complete of the closed task itself, unpicked successor recoveries, unlink, start rows, sub-bullets, prerequisite target-ID and lane promotion edits, an existing owner's target-ID and lane edits under `*`, an unchanged repeat `&` or `*` |
| Automation             | — | hooks, `projects sync`, `task reroll`, `task move`, `gkeep pull`, `gmail sync`, `gmail send`, `ref`, `task archive`, `nightly`, `vault-sync`, `capture-task-id` |
| `bob freshness seed`   | the one-time cutover (a documented exception) | — |
| Hand editing           | — | not monitored; edit, then press Alt+F |

### Pulling a task into Today {#today-links}

Putting a task in today's plan by hand answers the review question, so it
confirms the task: `]s` leaves it alone for the rest of the day, even after
the Pomodoro closes or the link is removed. It is due again tomorrow on its
usual lane interval.

| Gesture | Confirms |
| --- | --- |
| Link into one of today's open Pomodoros (`@route:id`, `^route:id`, `@route+id`, `@route+id!`, a picked offer, `bob ref today`, Ctrl+Shift+Enter, `^^`, `((`) | The task, even when it is already Next or WIP or the link already exists |
| Hand a task to an agent from the [Task Card](reference/plugins/task-card-agent-runs.md), when that links it there or raises Ready to Next | The task |
| Create a task linked there (`@route:id` with a body, a ` :id` list or project-note bullet, `<`, a picked `@route:id@` offer) | The new task |
| Record a task as worked earlier today (`x=`), or link and close it (`=x`) | The task |
| Work a linked task, then close today's Pomodoro (`x`, Ctrl+Enter) | Each worked task, including one that is already WIP |
| Pull a carried requirement into Today while closing its owner | The new task |
| Move a link from a closed Pomodoro into an open one today (Ctrl+Shift+M) | The task |
| Snooze a Next or WIP task for later today | The task |

- **What a confirmation changes.** When the task's lane, schedule and
  dependencies stay as they are, only the stamp is written: `[keeps::]` and
  `[refresh::]` stay, `[unblocked::]` goes, and the count never rises.
  Giving the task a block ID or a type does not count as a change here. A
  link that raises the lane, retires a schedule or drops a dependency is a
  generic stamp and clears `[keeps::]`, and so is a successor picked while
  completing a task.
- **What confirms nothing.** A link the guard refuses, a Blocked task that
  only gains a history link, an unpicked offer, a deferred (`#`), embedded,
  struck or prose link, an unlink, a reshuffle between open Pomodoros, and a
  link in another day's note that leaves the lane alone. A close that drops, defers or completes a
  task neither grants nor removes a stamp.
- **Bob's own links confirm nothing.** Calendar sync, a woken snooze,
  reconcile, and agent claims write no stamp.
- **Daily notes and recurring tasks.** This rule adds no stamp to a task
  that lives in a daily note, such as an Event Task, and recurring tasks are
  never stamped.
- **Older plugins.** Obsidian writes an uncounted stamp through
  `api.freshness.keepLine`. Without it the gesture still links, unstamped.

The conformance vectors are `tests/fixtures/today_links/vectors.json`, run by
`tests/cli/capture/today_links.rs` and by the plugins against the same file.

Deferrals: scheduling a task into the future stamps it, and it becomes
Blocked. When it returns it is RESURFACED. Automatic Blocked → Ready
returns never stamp: `[unblocked::]` is a freshness input, not a stamp.
A **picked successor offer** stamps `[fresh:: today]`, clearing
`[unblocked::]` and `[keeps::]`, whether the task already existed or was
created in the same draft. Unpicked
recoveries keep the WRITE rule below and never stamp. Automation
(hooks, sync, reroll, archive, Gmail watch) still never stamps.

**Who writes `[unblocked::]`.** On every automatic transition of an
open task from Blocked `[?]` to Ready `[ ]` — reconcile Unblock;
capture/cycler close recovery (including `project_member`); nav/cycler
project recovery of residents; nav recoveries of lines other than the
gesture's own line (the gesture stamps its own line); Gmail reply lift
(`bob gmail sync` and acknowledged `bob gmail send`); and Gmail reply
reopen (`bob gmail sync` reopens a closed Gmail Task on a counted reply
or bounce) — evaluated on the recovered line. Gmail lift removes the
exact `#awaiting_reply` token and that hold's `[scheduled::]` **before**
applying the WRITE skips, so a nudge-due Ready row still qualifies
(UB16–UB18). Gmail reopen removes the same hold the same way, then a
blocker-free Ready result marks unblocked with the same skips (UB19).
Skip when any of:

- the row is outside freshness scope (recurring, hidden, daily note, planned-today, …);
- it has no `[fresh::]` (NEW is already due);
- `fresh(t) < scheduled(t) ≤ today` (already a scheduled tickler);
- the recovery lands in Next or Pending (the lane walk covers it).

Else set `[unblocked:: today]`, replacing any older value. Reconcile
prunes `[unblocked:: U]` when `fresh > U`. JS writers call
`api.freshness.markUnblockedLine` (namespace ≥ v12).

Placement is the exception to the copy-small-helpers rule: nav,
task-status-cycler, and block-id-prompt call
`api?.freshness?.stampLine?.(line, dateText) ?? line` on
bob-ledger-tools (api `version >= 3`), and nav calls
`api.freshness.keepLine` (v5) for explicit keeps, with a source comment at each
call site. A missing stamp only means Bryan sees the task once more;
a misplaced stamp hides Tasks fields — so the risky part lives in one
place, and when ledger-tools is absent or old the gesture simply
doesn't stamp. Clicking a freshness mark only reveals the raw field
for editing and never stamps.

Before Alt+F or Ctrl+Alt+F stamps a validated due WIP (`[/]`) or Next
(`[*]`) target, it asks once "Why keep it in <rung>?" with the rung
allowance shown, and always writes a rung-qualified Rotten Log entry
(blank logs `🤷 no reason given`). Early and Today-linked lane targets
stamp quietly with an "early · not counted" notice. In a counted or Task
Link batch, one shared reason applies to every counted target, each
logged with its own rung tail. A WIP target in REVIEW stamps quietly too,
at its limit as well, with an "in review · not counted" notice. Escape
cancels the refresh, so the task
stays due and Ctrl+Alt+F does not advance. Freshness gestures never ask
for or write a Work Log summary.

Only bob-navigation-hotkeys writes the Rotten Log (single keeps,
counted batches, Task Link sessions, and the decay card's Step, Stay, and
Drop actions).
`bob capture`, Rust, hooks, and all other automation never
write it: capture's stamps stay generic and clear `keeps` through the
same default as any other generic stamp.

## 6. Review ritual

**Morning:**

1. `]s` from outside the queue when no review task is current starts at PRE (the first nonempty group). `[S` / `]S` cycle occupied review groups and always land on the destination group's first due task. With no origin, `]S` enters the first nonempty group and `[S` enters the last.
2. Complete each PRE chore with Ctrl+Enter or Ctrl+Alt+F, or skip it with
   `]s`. On the PRE/POST row the walk just landed on, Ctrl+Enter completes
   it through Tasks (including a still-`[?]` chore) and moves to the next
   live row of that group with a completion and landing toast. The final
   PRE chore's Ctrl+Enter lands on the next review group's first due row,
   where `]s` would go, with `PRE done` and the landing in one toast; a
   short guard swallows a repeated rapid press. It stays only when nothing
   else is due, or the walk would wrap back to a skipped PRE chore.
   Ctrl+Alt+F also completes and advances, crossing the same way; Alt+F
   completes in place. When Ctrl+Enter or Ctrl+Alt+F
   finishes the last live due row of a checklist stage, the done line adds
   `· <STAGE> ✓` after the task text, for example
   `✓ Done · Read email · BROWSER ✓ · Ctrl+Enter → next PRE`. The walk never
   pauses at a stage boundary. Checklist rows never stamp.
   Elsewhere, Ctrl+Enter on any landed row completes and advances, but
   never steps onto a checklist row: on the last lane row before POST it
   stays with a `]s → POST` hint (Ctrl+Alt+F crosses).
   Keep import is the PRE chore "Import inbox tasks from Google Keep".
3. Walk commitments through GMAIL → NEW → PROJECTS → REVIEW → REF → PENDING → NEXT → RECURRING → TICKLER with ]s / Ctrl+Alt+F until the notice says Commitments done. GMAIL comes first because the PRE chores read and import mail, so its tasks are up to date when you get there. Answer a GMAIL row as you would in its base tier: Alt+N still releases a row marked `in NEXT` or `in WIP`. REVIEW comes before PENDING, so finished work gets an answer before work that is still moving; answer its rows as PENDING ones, except that a keep there only stamps. REF comes next, so a report linked to work you just closed can close before you reach it. N]s / N[s move N entries along that queue and wrap with the existing notice. N]S / N[S move N occupied groups and wrap at the occupied ends. NEW is never capped or skipped. In PROJECTS, replenish the empty project with Ctrl+Alt+F; stamping a project advances to the correct next entry with its block ID and #hide preserved. Answer a REF row as you would in its base tier; its first words name that tier. In RECURRING the occurrence date has arrived: complete it (Ctrl+Enter), do it today
   (Ctrl+Shift+Enter), move its scheduled date past today (Space), or skip/stop
   it from the Task Card (Space x); recurring rows are never stamped.
   Ctrl+Alt+F on a landed RECURRING row behaves like Alt+F: it writes nothing,
   shows the recurring-tier notice, and stays on the row.
   In the lanes, ask "still in this lane?": keep with Ctrl+Alt+F
   (a due lane keep asks why it stays and always logs a rung-qualified
   entry; an early one, or one in REVIEW, stamps quietly; Escape leaves the task due), do it today with
   Ctrl+Shift+Enter (picks a Pomodoro), release with Alt+N. Every answer on a landed row
   moves on to the next remaining review item in the same keystroke —
   including a resolving Task Card commit. Ctrl+Shift+M never advances: it moves the
   task, or [files it as a note](guides/move-or-file-a-task.md), and follows it there.
   `<C-o>` returns to the source, and the next `]s` resumes the walk where the row was.
   A filed task is canceled, so it leaves the queue; a reading that was only linked is
   still due, and the walk comes back to it. A close from a `]s`
   landing whose successor card committed with a Ctrl+J jump pin lands on the
   pinned task and parks the walk; the next `]s` / `[s` resumes at the closed
   row's neighbour. Focusing the pinned task never stamps it and never uses up
   a review landing. The walk follows rows by
   note and line text and moves only from the row just answered, so a move, a
   Work Log, Rotten Log, or SCHEDULE LOG insert, or any other line shift never makes an
   answer or `]s` skip rows or jump ahead. Alt+F is the one answer that
   stays on the row;
   `]s` skips without answering, and `<C-o>` returns to the row just
   answered. For a tickler, "not now" is a priority roll: press Alt+P to
   take the Task Card's recommended roll or decay in one key; a task with
   no priority takes P1. An immediate
   roll or decay uses the existing Ctrl+Enter path and advances the walk;
   when the recommendation is cancel, the card appears and a second Alt+P
   confirms it. Alt+F on a due lane row asks why it stays and always
   writes a rung-qualified entry to the Rotten Log; an early lane row
   stamps quietly.
   Space `1`–`4` remains available to choose a specific
   priority. Clear CROWDED to 0 (split,
   sequence, defer, drop via `bob ready`) and choose a highlight (≤3
   themes, highlight first). CROWDED does not depend on how far ROTTEN
   review got.
4. ROTTEN is optional upkeep until 0, the budget, or you stop. The
   commitments → ROTTEN boundary notice includes `]S closes the review`
   when POST remains. A counted keep on a due row on its rung's tier asks
   "Why keep it in <rung>?" and writes one rung-qualified Rotten Log
   entry with the stamp; a blank Enter logs `🤷 no reason given`, while
   Esc writes nothing.
5. From ROTTEN, `]S` jumps to POST's first row when POST remains. Complete
   Morning review last with Ctrl+Enter or Alt+F. On a multi-row POST
   checklist, Ctrl+Enter and Ctrl+Alt+F move to the next row, Alt+F stays
   and counts remaining rows, and the review closes on the last row. POST
   answer advancement never wraps; a staged POST row (the `#periods` Weekly
   review) walks before the unstaged Morning review and uses the `]s skip`
   hint, not "closes the review". Manual `[S` / `]S` still cycle occupied
   groups.

The Obsidian walker footer keeps a condensed version of that `]s` notice
in its `s` panel, visible only while `s` is the active bracket walk, including
the compact Alt+P roll preview in its hint slot when the row has a
recommendation; the full preview detail is in its tooltip. Off the walk, it
shows the Alt+P preview for an open task with a priority, and the `]] next`
hint otherwise. When nothing is due, the `s` panel reads `⟳ Review clear`
(with the Alt+P preview kept on a prioritized cursor row). On a REF row it says why the row is due, then the
base group's own words: `new`, `in WIP · confirmed yesterday`, `in NEXT · never confirmed`,
`scheduled Dec 20`, or `rotten 2d · every 7d`. On a TICKLER row, or a
GMAIL or REF row whose base tier is TICKLER, the Alt+P preview shows as a highlighted `Alt+P` answer chip (for example `Alt+P decay P2→P3`),
red when the recommendation is cancel.
Its trailing group summary omits the current review group;
the full summary shows when no review row is current. Wrap and boundary preambles stay transient in the notice.

**First walk:** release the lanes to their caps.

**Weekly:** if more than about 90% of NEXT reviews end in keep,
lengthen `next_interval` to 2–3 and leave Pending at 1.

Review outcomes, one key each (every row except "edit" stamps by
itself): still right (Ctrl+Alt+F → next; Alt+F stays); see it less often
(Space `f`, then 14 / 30 / 90 → next); not now (Alt+P takes the
recommended roll or decay, or sets P1 when the task has no priority → next; a cancel requires a second press; use
Space `1`–`4` to choose a level); do today (Ctrl+Shift+Enter picks a Pomodoro / Alt+N → next); route an
inbox task (every non-closing Task Card answer, Ctrl+Shift+Enter, and Alt+N ask where it goes
as the last step before writing, then answers → next); route to a
project, or file it as a note (Ctrl+Shift+M follows the task; ]s resumes); drop (Space `x` → next); sequence
(Space `b` → next); wording wrong (edit, then Alt+F stays);
already done (Ctrl+Enter → next, never onto a checklist row; a jump pin parks and lands on the pin); recurring occurrence due
(Ctrl+Enter done · Ctrl+Shift+Enter today · Space reschedule · `]s` skip — never stamped).

A landing is the exact row `]s` just put the cursor on, in today's walk:
the same note, the same line text, and the row still due. An answer shows
one toast — what was done, then where the walk landed — except Task Card
commits, whose rich notice cards keep their own toast with the landing
following on its own. `Alt+N` also answers from any due walk row, not only
the landing: a reworded or hand-reached row whose note and line text are in
the pre-write queue advances once to that row's walk successor. Walk keys are
ignored until a landing finishes. After each advance the walk holds a ~350 ms
settle window that swallows double presses; a fast habitual `]s` after the
window can still skip a row (`[s` or `<C-o>` recovers it).

The current review task is the row the walk last landed on, and it outlives
the landing (cursor moves and other notes). On a relative walk key, when a
live current review task exists and is not selected, `]s` / `[s` (and
Ctrl+Alt+J/K) first return to it: `[s` returns too, the count is ignored,
there is a `<C-o>` jump back, the landing is re-armed, and `[S` / `]S` group
jumps never return. It ends on a new landing, an answer on its landing, a landed
Ctrl+Shift+M park, a pinned-close park, a stamp or applied decision-card choice on the row
itself, an empty queue, the day change or a reload, or when its row is no
longer due with the same path and text; a stamp or answer elsewhere does
not end it.

A due at-limit task's Alt+F opens the decision card as soon as compatible
plugins are loaded. Every rung offers Step, Stay, Reword, and Drop; Ready also
offers Less often and configured level picks. Counted and Task Link sessions
skip such tasks with `N needs a decision`. Stay opens the in-card reason
stage: Enter stamps, clears the keep count, and writes one Rotten Log entry;
Esc returns to the choices, and a second Esc writes nothing. Step and Drop
also write one dated Rotten Log entry with the task change.
See `docs/projects.md` "Approved-decay decision planner".

## 7. `bob freshness`

Headless review queue (`bob freshness list`, human and JSON) and a
guarded, idempotent, staggered cutover seed (`bob freshness seed`)
that aborts on any parse change. `seed` is hidden from `bob freshness`
help and completion; it stays callable with all its guards and must
not be re-run.

Running `bob freshness` with no subcommand runs `list`.

```bash
bob freshness [-b|--bob-dir DIR] [-f|--format human|json] [-l|--limit N]
bob freshness list [-b|--bob-dir DIR] [-f|--format human|json] [-l|--limit N]
bob freshness seed [-b|--bob-dir DIR] [-d|--dry-run] [-F|--force] [-f|--format human|json]
```

`-b/--bob-dir` selects the vault (default `BOB_DIR`, then `~/bob`).
`list` options: `-f/--format human|json` (default `human`) and
`-l/--limit N` (queue rows only; counts always cover the whole
vault). Human output is colored only on a TTY:

```text
bob freshness · Thu 2026-10-08 · every 7d · pending 1d · next 1d · keeps 3

  REVIEW 90 due · 7 pre · 3 gmail · 4 new · 2 projects · 3 in review · 4 ref · 7 pending · 15 next · 4 recurring · 14 tickler · 26 rotten · 1 post · ✓ 12 today

  PRE 7
    gtd_daily.md:1      Check weather           Checklist · complete to resolve
  GMAIL 3
    job.md:12           Lease renewal           ↩ Ada · 9d · fresh 2026-09-28
    house.md:8          Paint quote             New · Bo · created 2026-10-07
    house.md:20         Roof follow-up          Follow-up due · Cy · fresh 2026-10-05
  NEW 4
    gkeep_inbox.md:14   Pick up our daughter    created 2026-09-30
    garden.md:8         Order more seeds        created 2026-09-30
  PROJECTS 2
    home.md:10          Replenish home          Empty project · never confirmed · every 7d (default)
    work.md:44          Staff the launch        Empty project · due today · fresh 2026-10-01 · every 7d (default)
  REVIEW 3
    bob.md:31           Fix the importer        bob-cli-16i · failed · 2h · fresh 2026-10-07
    bob.md:18           Write the guide         bob-cli-15t · to review · 9h · fresh 2026-10-07
    home.md:22          Compare the quotes      quotes · to review · 1d 4h · never confirmed · created 2026-10-06
  REF 4
    bob.md:40           Read the importer notes New · created 2026-10-07
    work.md:30          Read the design review  in WIP · due today · fresh 2026-10-07 · every 1d (pending)
    home.md:31          Read the loan guide     tickler · scheduled 2026-10-06 · fresh 2026-10-02
    paper.md:8          Read the paper          rotten 2d · fresh 2026-09-29 · every 7d (note)
  PENDING 7
    sase.md:40          Land the epic           never confirmed · created 2026-09-20
    work.md:12          Ship the report         due today · fresh 2026-10-07 · every 1d (pending)
  NEXT 15
    …
  RECURRING 4
    recur.md:3          Pay salary              Recurring · 7d overdue · since 2026-10-01
    cash.md:9           Apply for unemployment  Recurring · due today
  TICKLER 14
    b.md:40             Week habits             tickler · scheduled 2026-10-07 · fresh 2026-10-05
    p.md:12             Draft the pitch         tickler · unblocked 2026-10-08 · fresh 2026-10-01
  ── commitments done above · upkeep below ──
  ROTTEN 26
    d.md:1              Water the herbs         due today · fresh 2026-10-07 · every 1d (task)
    a.md:2              Rename queue input      rotten 3d · fresh 2026-09-28 · every 7d (note)
  ── review closeout ──
  POST 1
    gtd_daily.md:20     Morning review          Closeout · complete last
```

- The `REVIEW N due` total is `walk`.
- Human vocabulary says "tickler"; the machine `state` stays
  `resurfaced`. A TICKLER row reads `unblocked YYYY-MM-DD` when
  `returned_by` is `unblocked`, else `scheduled YYYY-MM-DD`. There is
  no reason suffix: the reason is not stored.
- A GMAIL row says why it is there, then its last confirmation:
  `↩ Ada · 9d` (a newer reply and its age), `New · Ada` (never
  confirmed), `Follow-up due · Ada` (the nudge date of an
  `#awaiting_reply` task has come), `Returned today · Ada`,
  `Returned 2d ago · Ada`, or `Stale 2d · Ada`. A lane row adds `in NEXT`
  or `in WIP`. An unknown sender is left out. Sender names come from email,
  so only their first line prints, without control characters.
- A REVIEW row names its agent, says why it waits (`needs you`, `failed`, or
  `to review`), and how long it has: `bob-cli-16i · to review · 9h`. Then comes
  its last confirmation. The age reads as on the
  [agent chip](agents.md#agent-chip), and it is left out when the note's
  `state_since` is missing, unreadable, or in the future. Agent names come from
  agents, so they print on one line, without control characters.
- A REF row says why it is due, because the group mixes five reasons: `New`,
  `in WIP`, `in NEXT`, `tickler`, or how stale it is. The rest is what its base
  tier prints.
- A disabled lane shows `pending off` in the header.
- The header always shows the keep threshold: `keeps 3` when every
  rung uses the same allowance, `keeps WIP 2 · Next 3 · Ready 2`
  when they differ, `off` for a `false` rung, `keeps 3 · decay off`
  with decay off, and `keeps 0 · asks every review` when every rung
  is zero. Only a capable installed card promises `next review asks`.
- Human rows show `kept N×` when the streak is nonzero and
  `· decide` where the read-time choice is due. A REVIEW row never shows it.
- Each tier heading carries its count and is omitted when empty.
- A tier with a non-empty stage list names its configured order on the
  heading (`PRE 9 · terminal → periods → browser`). A staged
  row replaces the generic first word of its detail with the stage
  (`TERMINAL 1/2 · complete to resolve`, or `PERIODS · complete to
  resolve` when the stage holds one row); the count appears only for
  stages with two or more due rows. Staged POST rows use the PRE action
  (`complete to resolve`); unstaged rows keep `Checklist · complete to
  resolve` and `Closeout · complete last`.
- The dim divider appears only when rows exist on both sides.
- Lane rows overdue by `n ≥ 1` days read `{n}d overdue`.
- With a budget, the meter reads `✓ 12/15 today`.
- `--limit` truncates rows, never counts.
- Lints go last, unchanged. An invalid `agents:` config adds one
  `agents_config_invalid` warning, `REVIEW is unavailable: …`.

`text` is the clean description; queue `line` numbers are 1-based.
The seed was a one-time cutover and must not be re-run.

**Fallback.** With a missing, old, or throwing freshness API, dash
keeps legacy READY visibility and counts, NEW and both rotten groups
render empty, and NEW/ROTTEN badges show `–` (never zero). Native
`bob query` has no Obsidian `app.plugins`, so NEW/ROTTEN are empty
and READY is ungated there; `bob freshness list` is the headless
review interface.

The current JSON contract is schema_version 19. It includes config interval, pending_interval/next_interval, project_interval, rotten_daily_budget, `pre_stages`, `post_stages`, and normalized decay (`enabled`, `keeps`, `enter`, and `limits: {pending, next, ready}` as integer or `false`); counts due/new/resurfaced/rotten/fresh, in_review_due/ref_due/pending_due/next_due/projects_due/pre_due/post_due/recurring_due/gmail_due, a twelve-key by_tier histogram, walk, decide, refreshed_today, upkeep_today, budget, and budget_met; queue rows with the twelve current tiers, `base_tier`, `mail` (`note`, `who`, `turn_since`, `reply` on GMAIL rows, else null), `agent` (`note`, `name`, `group`, `since` on REVIEW rows, else null), lane/state/bucket, interval_source task/note/config/default/pending/next/project, due metadata, keeps, decide (true on due PENDING, NEXT, and Ready ROTTEN/TICKLER at the rung limit, but false on a `base_tier` pending row whose agent waits), `returned_by`, `unblocked_on` when present, `created_at` (the task's valid birth minute beside `created`, omitted when absent), `stage`, `stage_rank`, and `stage_total`; and warnings. It has no reference interval and no reference interval source. Counts cover the whole vault regardless of --limit. The Obsidian walker footer's `s` panel abbreviates PENDING as WIP, RECURRING as RECUR, and TICKLER as TICKS; it omits empty groups and the current group. A NEW project counts once in PROJECTS, and a due reading task once in REF.

Seed options: -d/--dry-run, -F/--force, -f/--format human|json. Ready tasks without a valid `fresh` are grouped by note
and bin-packed largest-note-first into 7 buckets; a note bigger than
`ceil(total / 7)` splits into consecutive line-order chunks, and ties
break by path, then bucket index. Bucket `k` (1–7) lands on `today −
7 + k`, raised per task to `max(bucket date, today − interval(t) +
1, scheduled(t) when due)` so nothing is due on cutover day and
nothing arrives RESURFACED, and clamped to today. Every other eligible open,
non-recurring task without a valid stamp gets today, including Today-linked
and snoozed tasks. Planned-today prevents assigning a spread-out backlog date; it
does not skip the seed stamp or its counters. A Ready row ignored by the Snoozed
classifier still uses ordinary backlog placement. Tasks tagged `#hide` and tasks in daily notes, `_templates`,
`_conflicts`, or dot-directories are excluded. "Without a valid stamp"
includes missing, malformed, and future-dated `fresh` values.

If candidates remain, the seed refuses when any eligible task already
carries a valid `fresh` dated before today (unless `--force`). `--force`
bypasses that refusal; it does not rewrite existing valid stamps. A rerun
with no candidates reports zero newly stamped tasks, even if bucket stamps
are older than today. Later captures remain unconfirmed and should be reviewed
normally.

The seed aborts without writing notes when any changed task line would parse
differently under either Rust parser. A writing run then re-reads all touched
files before the first write and refuses if one changed; `--dry-run` stops
after planning and parse validation, without that file recheck. Each file is
written through a temp file plus rename. The JSON contract is
`schema_version: 19` with `ok`, `date`, `dry_run`,
`stamped` (`ready`, `other`), `buckets` (`fresh`, `due_on`, `count`,
`notes`), `skipped` (`already_stamped`, `recurring`,
`out_of_scope`), `files`, and `warnings`. The shared schema constant
also moves the `seed` envelope to 19, with seed content unchanged. Seed
candidate selection is unchanged, and list stays read-only. The `buckets`
dates describe the initial distribution: `fresh` is the unadjusted bucket
date, and `due_on` adds the global interval. Per-task adjustments described
above can make the written stamps and actual due dates differ from these
summary dates; the report does not list each task's final stamp.

The pre-write guards abort without note changes, but a filesystem failure
during the multi-file write can leave earlier files stamped. The error reports
the files already written; use the vault's Git history to recover them before
retrying. This seed does not use capture's batch rollback mechanism.
It does not lock the vault or recheck files between that pre-write validation
and their replacement; avoid editing the affected notes during the seed.

Exit codes: 0 on success; 1 for I/O errors and seed refusals; 2 for
an invalid `freshness:` block or a non-Dataview task format.

## 8. Surfaces

| Surface | Phase |
| ------- | ----- |
| bob freshness | fresh-cli: schema 19 tiered walk with checklist stages PRE → GMAIL → NEW → PROJECTS → REVIEW → REF → PENDING → NEXT → RECURRING → TICKLER → ROTTEN → POST; due email tasks in GMAIL; due tasks with a waiting agent in REVIEW; due reading tasks in REF; ordinary reference freshness, project cadence for ^prj, recurring occurrences, PRE/POST checklists, per-rung decay limits, lane `decide`, and `[unblocked::]` ticklers. |
| `bob capture` | capture-stamps (landed: plan_task_link + `x` close stamp via `stamp_fresh`; existing-dependent `&` dependency stamp via the same helper; a `*` edit to T stamps T the same way; human `%f` / `%f0` birth stamps plus new-task `%z` stamps; [links into Today](#today-links), existing or new; capture otherwise never stamps trackers, an unlinked new N, or an existing owner's target-ID and lane edits) |
| bob-ledger-tools | ledger-freshness (landed: api v3 `api.freshness` + status bar in 1.8.0; tracking review under namespace v6 with the `trackerReview` capability; walker footer (review `s` panel with additive `reviewEntryView` and the compact `api.quickRoll` preview in its hint slot, plus lane `w` and links `n` panels)) |
| bob-navigation-hotkeys | nav-review, nav-stamps (landed: Alt+N + Ctrl+Shift+P/Ctrl+Shift+M/! stamping + refresh row in 1.44.0; PROJECTS tier walk with `trackerReview` capability and legacy v3/v4 fallback; `]s` landing notices append the Alt+P recommended-roll preview; additive `api.quickRoll` v1) |
| task-status-cycler | cycler-link-stamps (landed: Alt+[/Alt+] + Ctrl+Enter reopen stamping in 1.18.0) |
| block-id-prompt | cycler-link-stamps (landed: Ctrl+Shift+Enter + ^^ stamping in 1.16.0) |
| `rotten.md` (aliases `Review`, `Freshness review`, `Rotten Tasks`) | dash-gating (landed: live summary plus always-present TICKLER and ROTTEN groups; tasks stay in source notes, rows are click-through views) |
| `dash.md` | dash-gating (landed: TODAY → NEW → PENDING → NEXT → READY sections; grouped Review / Work / Browse navigation with NEW/PENDING/NEXT/READY/CROWDED/BLOCKED/ROTTEN/TODAY plus PROJECTS/REFERENCES chips; gated READY with whole-lane tooltip; CROWDED via `noteReady` v1 opening crowded.md; PROJECTS/REFERENCES via `dashboardCollections` v1 opening dash_projects/dash_references with Base-contract guards) |
| `crowded.md` + `bob-ready-notes` + heading chips | per-note Ready cap rollout (landed: Crowded Notes page, ranked-bar code block, live `ready n/cap` chips on each note's `## Tasks` heading) |
| freshness mark | fresh-mark (landed: bob-ledger-tools 1.10.0 Live Preview + rendered views) |
| keep-reason prompt (single keeps, counted batches, Task Link sessions, every rung) | rotten-log (landed: nav 2.54.0 single keeps, 2.56.0 batches; nav-keeps counts due WIP/Next with rung-qualified always-logged entries, early lane keeps stamp quietly) |
| decay-card Stay stage | rotten-log (landed: nav 2.55.0; in-card reason stage, one transaction, Esc back to the choices; v3 adds rung steps and Rotten Log events) |
| freshness mark tooltip rotten line | rotten-log (landed: bob-ledger-tools 1.65.0; per-rung tallies `🥀 WIP 2 · Next 1 · last …` in source-note Live Preview + reading views only, never Tasks query rows) |
| note snapshots (`bob` highlights/ref) | rotten-log (open tasks: one condensed `KEPT` row with the newest entry; include-closed snapshots: every entry) |
| Mac idle agenda rotten chip | rotten-log (`🥀 Rotten log` header folding with the other logs, `🥀 N` chip after `⚒ N` / `🗓 N`) |

## 9. Placement conformance examples

D = `2026-10-08`. Each gives the input line, the expected line, and
`changed`. The bob-ledger-tools JavaScript tests use these verbatim.

Pomodoro ledger headlines are refused as `not_task` by every fresh-producing
placement writer. Line-only placement recognizes a leading `()` placeholder or a
compact `HHMM-HHMM` / colon `HH:MM-HH:MM` range immediately after the checkbox;
it does not search ordinary task prose for a time range. Context-aware callers
also refuse any top-level checkbox row under `## Pomodoros`, including legacy
headlines without a parseable range. Refusals preserve every byte, including
existing freshness fields. Nested real tasks and Task Link targets outside the
Pomodoros section remain eligible. This covers generic stamps, keeps, refresh
set/clear, and Rust's preserve-keeps stamp; `[unblocked::]` placement is unchanged.

- **P1 bare:** `- [ ] #task Buy milk` →
  `- [ ] #task Buy milk [fresh:: 2026-10-08]` (`changed: true`)
- **P2 created:** `- [ ] #task Buy milk [created::2026-09-29]` →
  `- [ ] #task Buy milk [fresh:: 2026-10-08] [created::2026-09-29]`
- **P3 block ID only:** `- [ ] #task Pick up Abby ^pickup` →
  `- [ ] #task Pick up Abby [fresh:: 2026-10-08] ^pickup`
- **P4 interleaved suffix:**
  `- [ ] #task Plan trip [created::2026-08-26] #hide [priority:: high] ^trip` →
  `- [ ] #task Plan trip [fresh:: 2026-10-08] [created::2026-08-26] #hide [priority:: high] ^trip`
- **P5 unknown field stays left:**
  `- [ ] #task Read X [[#^h-8bac|🔖]] [h:: e629] [created::2026-08-28]` →
  `- [ ] #task Read X [[#^h-8bac|🔖]] [h:: e629] [fresh:: 2026-10-08] [created::2026-08-28]`
- **P6 spacing:**
  `- [ ] #task Rahway  [created:: 2026-07-15]  [scheduled:: 2026-08-10] ^rahway` →
  `- [ ] #task Rahway [fresh:: 2026-10-08] [created:: 2026-07-15]  [scheduled:: 2026-08-10] ^rahway`
  (the head collapses to one space; the suffix bytes are untouched)
- **P7 restamp:**
  `- [ ] #task Buy milk [fresh:: 2026-10-01] [created::2026-09-29]` →
  the same line with `[fresh:: 2026-10-08]`
- **P8 same day:**
  `- [ ] #task Buy milk [fresh:: 2026-10-08] [created::2026-09-29]` →
  byte-identical, `changed: false`
- **P9 misplaced:**
  `- [ ] #task Buy milk [created::2026-09-29] [fresh:: 2026-10-01]` →
  `- [ ] #task Buy milk [fresh:: 2026-10-08] [created::2026-09-29]` (the
  reader reports `fresh_misplaced` on the input)
- **P10 duplicates:**
  `- [ ] #task A [fresh:: 2026-09-01] B [fresh:: 2026-09-20] [created::2026-09-01]` →
  `- [ ] #task A B [fresh:: 2026-10-08] [created::2026-09-01]` (the
  reader reports `fresh_duplicate` and uses 2026-09-20)
- **P11 refresh follows fresh:**
  `- [ ] #task Rename queue input [refresh:: 14] [created::2026-09-10] [priority:: low]` →
  `- [ ] #task Rename queue input [fresh:: 2026-10-08] [refresh:: 14] [created::2026-09-10] [priority:: low]`
- **P12 set / clear refresh:** `set_refresh(P2 output, 30)` →
  `- [ ] #task Buy milk [fresh:: 2026-10-08] [refresh:: 30] [created::2026-09-29]`,
  and `set_refresh(…, none)` removes it
- **P13 recurring refused:**
  `- [ ] #task Water plants [repeat:: every week] [created::2026-09-01]` →
  unchanged, refused as `recurring`
- **P14 global-filter floor:** `- [ ] #task #hide ^x` →
  `- [ ] #task [fresh:: 2026-10-08] #hide ^x`, and
  `- [ ] #task #prj Ship it #hide ^prj` →
  `- [ ] #task #prj Ship it [fresh:: 2026-10-08] #hide ^prj`
- **P15 parenthesized field:** `- [ ] #task Call mom (created:: 2026-09-01)` →
  `- [ ] #task Call mom [fresh:: 2026-10-08] (created:: 2026-09-01)`
- **P16 indented Blocked:**
  `\t- [?] #task Deferred [created::2026-09-01] [scheduled:: 2026-10-20]` →
  `\t- [?] #task Deferred [fresh:: 2026-10-08] [created::2026-09-01] [scheduled:: 2026-10-20]`
- **P17 done refused:** `- [x] #task Old [completion:: 2026-10-01]` →
  unchanged, refused as `closed`
- **P18 quoted:** `> - [ ] #task Quoted [created::2026-09-01]` →
  `> - [ ] #task Quoted [fresh:: 2026-10-08] [created::2026-09-01]`
  (quote markers are stripped for task detection only, mirroring the
  vault scanner; the `>` bytes stay in place, and more than three
  leading spaces before `>` is still not a task)
- **P19 Pomodoro ledger rows:** every input below returns the exact same
  bytes, `changed: false`, refused as `not_task` by generic stamp,
  set/clear refresh, and counted/uncounted keep; Rust preserve-keeps also
  refuses them unchanged:
  - `- [ ] (**0920-0950** [t:: 30m]) — FOCUS`
  - `- [x] (**0920-0950** [t:: 30m]) — FOCUS [fresh:: 2026-10-01]`
  - `- [ ] () — PLANNED`
  - `- [ ] (09:20 - 09:50) — FOCUS`
  - `- [ ] (0920 - 0950) [fresh:: 2026-10-01] [refresh:: 14] [keeps:: 2]`
  - `\t- [ ] (**0920-0950**) — INDENTED`
  - `> - [ ] (**09:20-09:50**) — QUOTED`
- **P20 time in ordinary prose:** `- [ ] #task Review 09:20-09:50 before lunch` →
  `- [ ] #task Review 09:20-09:50 before lunch [fresh:: 2026-10-08]`
- **P21 created companion:**
  `- [ ] #task Call the dentist [created_at:: 2026-10-08T09:30] [created::2026-10-08] ^dentist` →
  `- [ ] #task Call the dentist [fresh:: 2026-10-08] [created_at:: 2026-10-08T09:30] [created::2026-10-08] ^dentist`
- **P22 stale-host order:**
  `- [ ] #task Call [created_at:: 2026-10-01T09:30] [fresh:: 2026-10-02] [created::2026-10-01]` →
  `- [ ] #task Call [fresh:: 2026-10-08] [created_at:: 2026-10-01T09:30] [created::2026-10-01]`
- **P23 refresh and companion:**
  `- [ ] #task Rename [fresh:: 2026-10-01] [refresh:: 14] [created_at:: 2026-09-10T08:00] [created::2026-09-10] [priority:: low]` →
  the same line with `[fresh:: 2026-10-08]`
- **P24 both companions:**
  `- [ ] #task A [closed_at:: 2026-10-05T10:00] [created_at:: 2026-10-01T09:30] [created::2026-10-01]` →
  `- [ ] #task A [fresh:: 2026-10-08] [closed_at:: 2026-10-05T10:00] [created_at:: 2026-10-01T09:30] [created::2026-10-01]`
  (freshness never repairs companions)
- **P25 inside suffix:**
  `- [ ] #task A [created::2026-10-01] [created_at:: 2026-10-01T09:30]` →
  `- [ ] #task A [fresh:: 2026-10-08] [created::2026-10-01] [created_at:: 2026-10-01T09:30]`
- **P26 detached:**
  `- [ ] #task Ask [created_at:: 2026-10-01T09:30] about it [created::2026-10-01]` →
  `- [ ] #task Ask [created_at:: 2026-10-01T09:30] about it [fresh:: 2026-10-08] [created::2026-10-01]`

## 10. State conformance examples

Today `2026-10-08`, the default config (interval 7, both lanes
1), and a Ready, visible, non-recurring task in `a.md` unless noted.
The bob-ledger-tools JavaScript tests use these verbatim.

- **S1 new:** no `fresh` → `new`
- **S2 fresh:** `fresh 2026-10-02` → `fresh`, `due_on 2026-10-09`
- **S3 boundary:** `fresh 2026-10-01` → `rotten`, `due_on 2026-10-08`,
  `days_overdue 0`
- **S4 overdue:** `fresh 2026-09-20` → `rotten`, `due_on 2026-09-27`,
  `days_overdue 11`
- **S5 task beats note:** `[refresh:: 14]`, note `task_refresh: 3`,
  `fresh 2026-10-01` → `fresh` (task source, due 2026-10-15)
- **S6 note beats config:** note `task_refresh: 3`, `fresh 2026-10-05`
  → `rotten` (note source)
- **S7 config:** `freshness.interval: 10`, `fresh 2026-10-01` →
  `fresh` (config source, due 2026-10-11)
- **S8 invalid overrides fall through:** `[refresh:: 0]` →
  `refresh_invalid`, and note `task_refresh: soon` →
  `task_refresh_invalid`; both fall through to config 7
- **S9 malformed:** `[fresh:: 2026-13-01]` → `new` + `fresh_malformed`
- **S10 future:** `[fresh:: 2026-10-09]` → `new` + `fresh_future`
- **S11 resurfaced:** `fresh 2026-10-05`, `scheduled 2026-10-07` →
  `resurfaced`, `due_on 2026-10-07`
- **S12 not resurfaced:** `fresh 2026-10-07`, `scheduled 2026-10-07` →
  `fresh`
- **S13 out of scope** (state `null`): a recurring task (its recurring row is undated,
  so it never reaches RECURRING); a `[?]`
  with a future `scheduled`; `[*]`; `[/]`; `#hide`; `_templates/x.md`;
  daily note `2026/20261008.md`; a Ready task linked under today's
  open Pomodoro; a `[ ]` whose `dependsOn` names an open task.
  Note that `[*]` and `[/]` keep a null `state` and `bucket` but are
  in tier scope (see L1).
- **S14 queue order (rewritten).** Given NEW `b.md:3` and NEW `a.md:9`;
  ROTTEN due 2026-10-01 at `c.md:2`; RESURFACED due 2026-10-07 at
  `a.md:4`; ROTTEN due 2026-10-07 at `a.md:2`. The order is `a.md:9`,
  `b.md:3`, `a.md:4` (tickler), `c.md:2`, `a.md:2`.
- **S15 counts (updated):** `refreshed_today` counts a `[*]` and an
  `[x]` stamped 2026-10-08, but not a Ready task stamped 2026-10-07;
  `upkeep_today` counts the `[x]` but not the `[*]`. With budget 15,
  15 upkeep and 0 new → `budget_met: true`; with 1 new → `false`.
- **Q1 (Bryan's example).** All four tasks are ROTTEN:
  - `d.md:1` `[refresh:: 1]`, fresh 10-07, created 09-01;
  - `c.md:1` fresh 09-28, created 09-04;
  - `b.md:1` fresh 09-28, created 09-01;
  - `a.md:1` fresh 09-30, created 09-01.
  Order: `d.md:1` (A), `c.md:1` (D), `b.md:1` (C), `a.md:1` (B).
- **Q2 (tier order beats path order).** NEW `e.md:1`; `[/]` `d.md:1`
  fresh 10-07; `[*]` `c.md:1` fresh 10-07; TICKLER `b.md:1` fresh
  10-05 scheduled 10-07; ROTTEN `a.md:1` fresh 09-20. Order: e, d, c,
  b, a, with tiers new, pending, next, tickler, rotten.
- **L1.** A `[*]` stamped 10-08 is in no tier. A `[*]` stamped 10-07
  has tier `next`, `due_on` 10-08, `days_overdue` 0, interval 1 from
  source `next`, and null `state`/`bucket`.
- **L2 (lane overrides refresh).** A `[/]` with `[refresh:: 30]`
  stamped 10-07 has tier `pending` and interval 1 from source
  `pending`.
- **L3.** An undated recurring `[*]`, a Today-linked `[*]`, a `[*]` in
  `2026/20261008.md`, and a `#hide` `[*]` are each in no tier.
- **L4.** With `next_interval: false`, a never-stamped `[*]` is in no
  tier, and its interval falls back to the Ready chain (7, default).
  `next_interval:` null means 1.
- **L5 (lane order).** Five `[/]` tasks:
  - `z.md:9` never stamped, created 09-01;
  - `b.md:1` fresh 10-01, created 09-15;
  - `a.md:5` fresh 10-07, created 09-10;
  - `a.md:2` fresh 10-07, created 09-20;
  - `a.md:1` fresh 10-07, no created.
  Order: z.md:9, b.md:1, a.md:5, a.md:2, a.md:1.
- **R1 (TICKLER beats older ROTTEN).** TICKLER `b.md:1` (fresh 10-05,
  scheduled 10-07) comes before ROTTEN `a.md:1` (fresh 09-20, due
  09-27).
- **R2 (tickler order).** `x.md:1` scheduled 10-06 created 09-01,
  `w.md:1` scheduled 10-07 created 09-05, `y.md:1` scheduled 10-07
  created 09-01. Order: x, w, y.
- **B1.** 20 lane stamps plus 5 Ready stamps today, budget 15 →
  `upkeep_today` 5, `refreshed_today` 25, `budget_met: false`. Adding a
  Blocked `[?]` and an `[x]` stamped today → `upkeep_today` 7.

**Checklist tiers (CL1–CL12).** Today is 2026-10-08. The prefix is
`CL`, because `C1–C13` already name config vectors.

- **CL1.**
  `- [ ] #task #gtd #pre Brush teeth [repeat:: every day when done] [scheduled:: 2026-10-01]`
  → tier `pre`, lane `ready`, state and bucket null, due, `due_on` null.
- **CL2.**
  `- [?] #task #gtd #pre Check weather [repeat:: every day when done] [scheduled:: 2026-10-08]`
  → tier `pre`, lane null, in the queue.
- **CL3.** Each of these has no tier and is absent from the queue: CL2 with an open
  dependency; CL1 with `[scheduled:: 2026-10-09]`; CL1 plus `#hide`; CL1 under
  `_templates/`.
- **CL4.** CL1 linked under today's open Pomodoro (Today), and CL1 in canonical daily
  note `2026/20261008.md` → both still `pre`.
- **CL5.**
  - `#pre` without `#gtd` → none, lint `checklist_tag_incomplete`.
  - `#gtd #pressed_juice` → none, no lint.
  - `#gtd/pre` → none, no lint.
  - `#GTD #Pre` → `pre`.
- **CL6.** `#gtd #pre #post` → `pre`, lint `checklist_tag_conflict`.
- **CL7.** One-off, unstamped `- [ ] #task #gtd #post Write retro` → tier `post`, state
  `new`, bucket `new`. It counts in `new` and `post_due`.
- **CL8.** One task per surviving tier comparator → queue order pre, new, projects, ref, pending, next,
  recurring, tickler, rotten, post when the example reference and ordinary task are both due. `walk = Σ by_tier`, and `due`/`new`/`rotten` equal the same
  vault without the checklist rows (except a CL7-style one-off member's own state).
- **CL9.** A recurring checklist row refuses a stamp (Rust `stamp`, JS
  `stampLine`/`keepLine`). `keeps`, `upkeep_today`, and `refreshed_today` are unchanged,
  and `decide` is false.
- **CL10.** After completion with the next occurrence inserted above
  (`- [ ] … [scheduled:: 2026-10-09]`, then `- [x] … [completion:: 2026-10-08]`),
  neither line is in the queue.
- **CL11.** `[*]` with `#gtd #pre` → `pre` (lane `next`). `#gtd #post … ^ref` → `post`.
  Checklist beats lane tiers and trackers.
- **CL12.** A `#gtd #pre` row with `[repeat:: every day]` and no `when done` → `pre`,
  lint `checklist_repeat_not_when_done`.

**Checklist stages (CS1–CS16, SC1–SC10).** Today 2026-11-09,
`pre_stages: [terminal, periods, browser]`, `post_stages: [periods]`
unless a vector overrides them, rows are open recurring `when done`
`[?]` rows scheduled on or before today unless noted. The
machine-readable form is
`tests/fixtures/freshness_stages/vectors.json`, which both languages
cite (the Rust suite in `src/native/freshness/stage_tests.rs` is the
source of truth; bob-ledger-tools keeps a byte-for-byte copy and runs
every case whose `runners` include `js`). Lint assertions stay
Rust-only; only the config-level lint is mirrored in JS.

- **SC1.** No `freshness` block → `pre []`, `post []`, no diagnostic.
- **SC2.** `pre_stages: null` → `[]`, no diagnostic.
- **SC3.** `pre_stages: []` → `[]`, no diagnostic.
- **SC4.** `pre_stages: [Terminal, "#periods", browser]` →
  `[terminal, periods, browser]`.
- **SC5.** `pre_stages: browser` → pre invalid → `[]` plus one
  `freshness_stages_invalid`; post `[periods]` unaffected.
- **SC6.** `pre_stages: [gtd]` (also `task`, `pre`, `post`, `#PRE`)
  → invalid, reserved.
- **SC7.** `pre_stages: [browser, Browser]` → invalid, duplicate.
- **SC8.** `["web browser"]` (also `""`, `"#"`, `3`, `{a: 1}`)
  → invalid (grammar / empty / non-string).
- **SC9.** `pre_stages: [gtd]` + `post_stages: [periods]` → pre `[]`
  plus one diagnostic; post `[periods]`.
- **SC10.** Invalid `pre_stages` + `interval: 3` → interval 3 kept;
  the freshness block is not invalid.
- **CS1.** L1 `#gtd #pre Brush`; L9 `#gtd #pre #browser Weather`
  → L9, L1.
- **CS2.** L1 `#browser`; L2 `#terminal` → L2, L1 (config beats line).
- **CS3.** `#gtd #pre #browser #terminal X` → stage `terminal`
  (earliest-listed, not first-written); lint
  `checklist_stage_conflict`.
- **CS4.** CS2 rows, no stage config → L1, L2; every `stage` null
  (regression).
- **CS5.** `#Browser` / `#browsers` / `#browser/x` /
  `#web/browser` / `#brower` → `browser` / none / none / none / none.
- **CS6.** PRE `#periods`, POST `#periods`, POST `#terminal`
  → PRE periods 1/1; POST periods 1/1; POST `#terminal`
  unstaged (not in the post list).
- **CS7.** `- [ ] #task #browser Ready thing` (no fresh)
  → tier `new`, stage null, no lint; identical to the row
  without the tag.
- **CS8.** `pre_stages: [gtd]`, rows as CS2 → PRE in path/line
  order; one diagnostic; POST stages still apply.
- **CS9.** `#gtd #pre #terminal` scheduled 2026-11-10
  → absent from the queue; still counts as a member (no
  `checklist_stage_unused` for terminal).
- **CS10.** NEW rows in `a.md`/`b.md` beside staged PRE rows
  → NEW order byte-identical to the old comparator.
- **CS11.** L2 periods, L3 terminal, L5 terminal, L4 and L6 unstaged
  → L3 terminal 1/2, L5 terminal 2/2, L2 periods 1/1, L4, L6
  (rank/total null).
- **CS12.** `a.md:1` unstaged PRE; `b.md:9` `#browser` PRE
  → `b.md:9` first (stage beats path).
- **CS13.** L15 `#gtd #post Morning review`; L24 `#gtd #post #periods
  Weekly review` → L24, L15.
- **CS14.** `pre_stages: [terminal, periods, brower]`, no open row
  carries `#brower` (a done row does) → one
  `checklist_stage_unused` for pre `brower`.
- **CS15.** Staged `[ ]`, `[*]`, and `[?]` PRE rows
  → sorted by stage like each other; lanes unchanged.
- **CS16.** `#task #gtd #pre Weather #browser` (tag at the end)
  → stage `browser` in the walk.

**GMAIL review group (GM1–GM18).** Now is 2026-12-22 12:00 in New York, default
config unless noted. The vectors are the raw Markdown and mail-note fields in
`tests/fixtures/freshness_gmail/vectors.json`. `src/native/freshness/mail_tests.rs`
runs every one through a real scan, and bob-ledger-tools runs its byte-for-byte copy.
A second Rust test drops the wires from every vector and checks that only `tier`,
`mail`, the tier histogram, and the counts that mirror it change.

| ID | What it pins |
| --- | --- |
| GM1 | An unconfirmed Ready email task is `New`, even with a reply waiting. |
| GM2 | A stale Ready task moves with or without a reply; one not due yet stays out. |
| GM3 | A returned task moves: `Follow-up due`, `Returned today`, `Returned 2d ago`. |
| GM4 | A reply on the day of the stamp is newer only with `[unblocked:: today]`. |
| GM5 | A due lane row moves only for a newer reply, and says `in NEXT` or `in WIP`. |
| GM6 | On a never-confirmed lane row, any reply is newer. |
| GM7 | `turn_since` counts by the calendar date written in it, whatever its offset. |
| GM8 | A confirmed row whose `turn_since` is missing has no newer reply. |
| GM9 | `decide` follows the base tier. |
| GM10 | PRE, PROJECTS, RECURRING, and POST rows never move. |
| GM11 | Held, planned-today, and freshly confirmed rows stay out of the walk. |
| GM12 | A lane that is not walked gives GMAIL nothing. |
| GM13 | The wire rule: only the row and direct link-only children wire. |
| GM14 | The first wire with a newer reply names the row, else the first wire. |
| GM15 | A sender is one line with `::` folded, and is left out when unknown. |
| GM16 | The whole order inside GMAIL, comparing `turn_since` as instants. |
| GM17 | A note's email tasks walk together from its most urgent row. |
| GM18 | Ten groups in order, all but REVIEW and REF, and the counts beside them. |

**REVIEW group (IR1–IR17).** Now is 2026-12-24 12:00 in New York, default config unless
noted. The vectors are the raw Markdown and agent-note fields in
`tests/fixtures/freshness_in_review/vectors.json`.
`src/native/freshness/in_review_tests.rs` runs every one through a real scan, and the
same rule in bob-ledger-tools must pass a byte-for-byte copy. A second Rust test drops the agents from
every vector and checks that the rows and the totals stay the same, that only the
`in_review` and `pending` counts trade rows, and that `decide` differs only where a
waiting agent held it on a PENDING base.

| ID | What it pins |
| --- | --- |
| IR1 | `needs_you`, `failed`, `review`, and `review_thin` move a due row, in that order. |
| IR2 | An agent in any other state leaves the row in PENDING. |
| IR3 | A run that was sent back or replaced no longer waits; a question still does. |
| IR4 | With several links the most urgent agent wins, then the later link. |
| IR5 | Newest `state_since` first, by instant; a missing or bad time goes last, with no age. |
| IR6 | PRE, NEW, PROJECTS, NEXT, RECURRING, TICKLER, ROTTEN, and POST rows never move. |
| IR7 | An email task with a newer reply stays in GMAIL; without one it moves to REVIEW. |
| IR8 | Confirmed, planned, blocked, hidden, and future-scheduled rows stay out of the walk. |
| IR9 | A waiting agent holds the decay question; no agent, a running one, or a missing note does not. |
| IR10 | A note's REVIEW rows walk together; its PENDING rows wait for their own group. |
| IR11 | With `pending_interval: false` there is no REVIEW group. |
| IR12 | With an invalid `agents:` config every row here stays in PENDING. |
| IR13 | Only links into the configured `agents.folder` count. |
| IR14 | A missing or damaged note, or a link off the task's own line, changes nothing. |
| IR15 | A name is one printable line, else the note's own name. |
| IR16 | Eleven groups in order, all but REF, and the counts beside them. |
| IR17 | A waiting agent holds a WIP row's question in GMAIL too; Next and Ready rows still decide. |

**REF group (RF1–RF14).** Now is 2026-12-28 12:00 in New York, default config unless
noted. The vectors are the raw Markdown and note fields in
`tests/fixtures/freshness_ref/vectors.json`.
`src/native/freshness/reading_tests.rs` runs every one through a real scan, and the same
rule in bob-ledger-tools must pass a byte-for-byte copy. A second Rust test turns REF off
in every vector and checks that the rows, dates, state counts, `walk`, and each `decide`
stay the same, and that each REF row is back in its base tier.

| ID | What it pins |
| --- | --- |
| RF1 | A due reading task moves from NEW, PENDING, NEXT, TICKLER, and ROTTEN; an ordinary twin stays. |
| RF2 | The tag is whole, in any case, anywhere on the line. `#references` and `#ref/books` do not count. |
| RF3 | A tag inside inline code does not count; one beside the code does. |
| RF4 | An exact `^ref` counts without the tag; a `^ref-…` ID does not. |
| RF5 | PRE, POST, PROJECTS, and RECURRING rows, a book's `^prj`, and its chapters never move. |
| RF6 | GMAIL wins, then REVIEW, then REF, on the same base tier. |
| RF7 | A missing or damaged agent note leaves the row in REF, unless a newer reply is in GMAIL. |
| RF8 | With an invalid `agents:` config reading tasks walk in REF and the rest in PENDING. |
| RF9 | A lane that is not walked gives REF nothing. |
| RF10 | Confirmed, planned, snoozed, blocked, hidden, later, closed, and daily-note rows stay out. |
| RF11 | Base tiers in walk order, each with its own order inside. |
| RF12 | A note's REF rows walk together across base tiers; its other rows wait for their groups. |
| RF13 | `decide` follows the base tier. |
| RF14 | All twelve groups in order, and the counts beside them. |

**Recurring tier (RC1–RC12).** Today `2026-10-08`, default config (interval 7, lanes 1), path `a.md` and Ready `[ ]`
unless noted. "→ none" means no tier and `state` null.

- **RC1 arrived:**
  `- [ ] #task Pay salary [repeat:: every month on the 1st] [scheduled:: 2026-10-01]` →
  tier `recurring`, lane `ready`, `state`/`bucket` null, `due_on` 2026-10-01,
  `days_overdue` 7, `decide` false.
- **RC2 arrives today:** the same with `[scheduled:: 2026-10-08]` → `recurring`,
  `due_on` 2026-10-08, `days_overdue` 0.
- **RC3 not yet:** `[scheduled:: 2026-10-09]` → none (not lane-visible).
- **RC4 due only, past:** `[repeat:: every year] [due:: 2026-10-05]` with no `scheduled`
  → `recurring`, `due_on` 2026-10-05, `days_overdue` 3.
- **RC5 due only, future:** `[due:: 2026-10-20]` with no `scheduled` → none.
- **RC6 earliest date wins:** `[start:: 2026-10-02] [due:: 2026-10-20]` → `recurring`,
  `due_on` 2026-10-02, `days_overdue` 6.
- **RC7 undated:** `- [ ] #task Water plants [repeat:: every week]` → none. Rust
  `bob freshness list` reports warning `recurring_undated` for it. This is also why L3
  and S13 (whose recurring rows carry no dates) stay unchanged.
- **RC8 lanes:** a recurring `[*]` and a recurring `[/]`, each with
  `[scheduled:: 2026-10-01]` → `recurring`, keeping lane `next` / `pending` and null
  state. Neither is ever `next` or `pending` tier.
- **RC9 exclusions:** a recurring row with `[scheduled:: 2026-10-01]` that is any of the
  following → none:
  - Today-linked;
  - in `2026/20261008.md`;
  - `#hide`;
  - dependency-blocked;
  - under `_templates/`;
  - `[?]` (not a lane).
- **RC10 checklist wins:**
  `- [ ] #task #gtd #pre Brush teeth [repeat:: every day when done] [scheduled:: 2026-10-01]`
  → `pre`, never `recurring`. CL1–CL12 are unchanged.
- **RC11 a stray stamp is ignored:** `[fresh:: 2026-10-08] [scheduled:: 2026-10-01]` on
  a recurring row → still `recurring`, with null `state`. Stamping that line is still
  refused. Rust `bob freshness list` also reports `recurring_stale_fields` for the
  leaked `[fresh::]`.
- **RC12 order and counts:** the RECURRING rows are:
  - `b.md:3` scheduled 10-05
  - `a.md:9` scheduled 10-05
  - `a.md:2` scheduled 10-01

  Add NEW `w.md:1`, a `[*]` `n.md:1` stamped 10-07, and TICKLER `t.md:1` (fresh 10-05,
  scheduled 10-07). The RECURRING order is `a.md:2`, `a.md:9`, `b.md:3`. Counts:
  - `by_tier.recurring` 3, `recurring_due` 3, `walk` 6;
  - `due` 2 (NEW + resurfaced; recurring rows add nothing);
  - `upkeep_today` unchanged.

  RC12 full order: `w.md:1` (new), `n.md:1`
  (next), `a.md:2`, `a.md:9`, `b.md:3` (recurring), `t.md:1` (tickler).

Lints are Rust-only (`bob freshness list` LINTS). They apply only to open tasks, not to
done or cancelled lines in archives. The recurring lints (`recurring_undated`,
`recurring_invalid_rule`, `recurring_stale_fields`, `recurring_recipe_stranded`)
never write; `bob task tidy` is the repair for leaked per-occurrence fields.
`recurring_recipe_stranded` stays report-only until the raw-click backstop
repairs the pair.

**Note grouping (NR1–NR8).** Today `2026-10-08`, default config. Rows are written
`path:line`. NR6–NR8 need the remembered places (§4), so only the bob-ledger-tools
tests run them.

| Id | Setup | Expected order | Runs in |
| --- | --- | --- | --- |
| NR1 | PENDING, all due today: `a.md:9` created 10-01, `b.md:1` 10-02, `a.md:3` 10-03, `c.md:1` 10-03, `b.md:5` 10-04 | a9, a3, b1, b5, c1 | both |
| NR2 | NR1 plus a due NEXT row `a.md:20` | NR1, then a20 | both |
| NR3 | ROTTEN: `d.md:1` `[refresh:: 1]`; `c.md:2` and `d.md:5` on 7 days, `c.md:2` due earlier | d1, d5, c2 | both |
| NR4 | TICKLER: `a.md:1` returned 10-06, `b.md:1` 10-07, `a.md:4` 10-08; and the same dates as RECURRING rows | a1, a4, b1 | both |
| NR5 | PRE: `b.md:1` and `a.md:1` in stage 2, `b.md:9` in stage 1 | b9, a1, b1 | both |
| NR6 | NR1, then `a.md:9` is answered, same remembered places | a3, b1, b5, c1 (a fresh build gives b1, b5, a3, c1) | plugin |
| NR7 | NR6, then an unstamped `[/]` arrives at `c.md:9` | a3, b1, b5, c9, c1 | plugin |
| NR8 | NR6, then the date or the config changes | same as a fresh build | plugin |

## 10a. Keep-streak conformance vectors (K1–K15)

D = `2026-10-08`. The machine-readable form of K1–K13 below —
plus the `C` config, `D` decide, and `B` boundary vectors — is
`tests/fixtures/freshness_keeps/vectors.json`, which both languages
cite. Rust runs the read/reset/placement cases and has no production
increment API; the JS side runs the increment vectors through
`api.freshness.keepLine`. K14 and K15 live only in the bob-plugins
tests, like the other increment cases.

- **K1 absent:** no `keeps` → `keeps 0`, no lints.
- **K2 first valid:** `[fresh:: 2026-10-01] [keeps:: 2]` preserved
  (seed mode) →
  `- [ ] #task Rename queue input [fresh:: 2026-10-08] [keeps:: 2]`.
- **K3 refresh/keeps order:** `[keeps:: 2] [refresh:: 14]
  [fresh:: 2026-10-01]` on a line with a Tasks suffix canonicalizes
  to `fresh`, `refresh`, `keeps`, then the suffix.
- **K4 same-day preservation:** a canonical `[fresh:: 2026-10-08]
  [keeps:: 2]` line stamped in preserve mode is byte-identical
  (`changed: false`).
- **K5 generic stamp clears:** the same line stamped generically
  loses `keeps` (`changed: true`), even same-day.
- **K6 set-refresh clears:** `set_refresh(…, 30)` on a line with
  `refresh` and `keeps` writes `[fresh:: D] [refresh:: 30]` with no
  `keeps`.
- **K7 stale stamp clears:** `[fresh:: 2026-10-01] [keeps:: 1]`
  stamped generically → `[fresh:: 2026-10-08]`, no `keeps`.
- **K8 misplaced:** `[created::…] [keeps:: 2]` reads `keeps 2` with
  `fresh_misplaced`; the next stamp repairs it to canonical order.
- **K9 duplicates and invalid values:** two `keeps` fields →
  `keeps_duplicate`, first valid wins; `0`, negative, fractional,
  `1000`, and non-numeric values → `keeps_invalid` and report 0; an
  invalid value beside a valid one lints `keeps_invalid` and keeps
  the first valid value.
- **K10 ceiling and NEW:** `[keeps:: 999]` reads 999 (increments
  saturate at 999 on the JS side); a never-confirmed task reads
  `keeps 0`.
- **K11 refusals preserve:** done/cancelled and recurring lines are
  refused unchanged — the streak stays on the closed line, and there
  is no write.
- **K12 parser invariance:** for every vector, the Tasks fields both
  Rust parsers extract are identical before and after, exactly as §9
  requires for `fresh`/`refresh`/`keeps`/`unblocked`.
- **K13 exact keys:** similarly named keys (`keep`, `Keep`,
  `keepsx`) are not `keeps`; the key match is exact and
  case-sensitive. Readers accept bracket and paren field syntax.
- **K14 moved row:** a due row whose queue line number is stale still
  counts exactly once when its path and exact text match one queue row
  and the live note holds that text only on the kept line. Edited text,
  a copy of the line, and two matching rows elsewhere stamp uncounted.
- **K15 unstamped lanes:** a counted keep of `- [/] #task A` or
  `- [*] #task A` writes `[fresh:: 2026-10-08] [keeps:: 1]`, also when
  its only stamps are malformed or future; `- [ ] #task A` writes only
  `[fresh:: 2026-10-08]`. An uncounted keep adds no `keeps`, and a
  second same-day keep is byte-identical.

Config vectors C1–C13 pin `decay` normalization (absent, null,
`true`, `{}`, `false`, `keeps: 0`, fixed `enter`, and each invalid
shape) and stay byte-stable. C14–C21 pin per-rung `pending_keeps` /
`next_keeps` / `ready_keeps` (override, `keeps` fallback, 0 / `false`
/ 999, null fallback, and invalid shapes). Decide vectors D1–D8 pin
`decide`: at-limit Ready due rows on every local day, below-limit
Ready rows, TICKLER coverage, NEW never, `keeps: 0` asking on every
due Ready re-confirmation, `decay: false` never asking, and at-limit
Next due rows deciding. D9–D18 pin PENDING at/below the limit,
Next below, `next_keeps: false`, `pending_keeps: 0`, Today-linked
never, PROJECTS never, unblock ticklers never, and the `keeps`
fallback plus Next override. Boundary vectors B1–B5 pin immediate
availability on 2026-10-04, 2026-10-08, 2026-10-18, 2026-10-19, and
2026-10-20. Rows have carried `keeps`/`decide` since schema 4, and
the current schema is 15; counts carry `decide`; `config.decay`
reports normalized `enabled`, `keeps`, `enter`, and `limits`. CLI
human rows show `kept N×` and `· decide` where true; the header
collapses equal rungs to `keeps N` and spells mixed rungs as
`keeps WIP X · Next Y · Ready Z`. Counts cover the full queue
regardless of `--limit`.

## 10b. UB — unblocked vectors

Today `2026-10-08`. Implementations copy these rows into tests, citing
the vector id in a comment. `[unblocked::]` is a run-extending
non-Tasks key in the freshness group
`[fresh::] [refresh::] [keeps::] [unblocked::]`, then any
`[closed_at::] [created_at::]` companions, then the Tasks suffix.

| # | situation | outcome |
| --- | --- | --- |
| UB1 | reconcile Unblock of an in-scope Ready recovery with `[fresh:: 2026-10-01]` | writes `[unblocked:: 2026-10-08]`, replacing any older value; `returned_by: unblocked`; `due_on` 2026-10-08; tier TICKLER |
| UB2 | skip NEW: recovered line has no `[fresh::]` | no `[unblocked::]`; already due as NEW |
| UB3 | skip scheduled tickler: `fresh 2026-10-01`, `scheduled 2026-10-07` | no `[unblocked::]`; already RESURFACED from scheduled |
| UB4 | skip Next/Pending landing: recovery lands `[*]` or `[/]` | no `[unblocked::]`; the lane walk covers it |
| UB5 | skip recurring | no `[unblocked::]`; outside freshness scope |
| UB6 | skip hidden (`#hide`) | no `[unblocked::]`; outside freshness scope |
| UB7 | stamp (Alt+F, `stampLine`, `keepLine`, capture `&`) on a line with `[unblocked:: 2026-10-08]` | field removed |
| UB8 | prune: `[fresh:: 2026-10-08] [unblocked:: 2026-10-07]` | reconcile drops `[unblocked::]` (`fresh > U`) |
| UB9 | tie `fresh == U`: `[fresh:: 2026-10-08] [unblocked:: 2026-10-08]` | RESURFACED, `returned_by: unblocked`, `due_on` 2026-10-08 (the `fresh ≤ unblocked` rule) |
| UB10 | both sources: `fresh 2026-10-01`, `scheduled 2026-10-06`, `unblocked 2026-10-07` | `due_on` is the latest (2026-10-07); `returned_by: unblocked` |
| UB11 | both sources tie: `fresh 2026-10-01`, `scheduled 2026-10-07`, `unblocked 2026-10-07` | `due_on` 2026-10-07; `returned_by: scheduled` |
| UB12 | parser invariance | a line with `[unblocked:: 2026-10-08]` before `[scheduled::]`, `[dependsOn::]`, and `[id::]` still parses those Tasks fields identically before and after |
| UB13 | keep on an unblock tickler (`returned_by: unblocked`) | stamps `[fresh:: today]`; `[keeps::]` unchanged (neither increment nor reset); `decide` stays false; `[unblocked::]` cleared by the stamp |
| UB14 | TICKLER tie order | two unblock ticklers with the same `due_on` sort by path ↑, then line ↑ (one project's residents are contiguous); `created` is not a key |
| UB15 | `^prj` whose inline `[scheduled:: 2026-10-07]` arrived after `[fresh:: 2026-10-01]` | RESURFACED into PROJECTS, not TICKLER |
| UB16 | Gmail reply lift (H7): `- [?] #task #awaiting_reply … [fresh:: 2026-10-01] [scheduled:: 2026-10-10]` | removes the tag and scheduled field, recovers `[?]` to `[ ]`, writes `[unblocked:: 2026-10-08]`; `returned_by: unblocked`; `due_on` 2026-10-08; tier TICKLER |
| UB17 | Gmail overdue-nudge lift (H8): `- [ ] #task #awaiting_reply … [fresh:: 2026-10-01] [scheduled:: 2026-10-07]` | removes the tag and scheduled field first, then writes `[unblocked:: 2026-10-08]` (the hold date no longer trips the scheduled-tickler skip) |
| UB18 | Gmail reply lift of NEW (H10): held row with no `[fresh::]` | recovers `[?]` to `[ ]`; no `[unblocked::]`; already due as NEW |
| UB19 | Gmail reply reopen: a closed Gmail Task reopened by a counted reply or bounce, blocker-free and Ready with `[fresh:: 2026-10-01]` | reopens to `[ ]`, removes the hold tag and date, writes `[unblocked:: 2026-10-08]`; `returned_by: unblocked`; `due_on` 2026-10-08; tier TICKLER |
| UB20 | `mark_unblocked` on `- [ ] #task A [fresh:: 2026-10-01] [created_at:: 2026-10-01T09:30] [created::2026-10-01]` | writes `- [ ] #task A [fresh:: 2026-10-01] [unblocked:: 2026-10-08] [created_at:: 2026-10-01T09:30] [created::2026-10-01]` (`[unblocked::]` lands left of the companions) |

WRITE skips that the recovered line is a canonical daily-note task
follow UB5/UB6 (outside freshness scope). Capture/cycler close
recovery and nav/cycler project recovery of residents follow UB1
with the same skips. Gmail reply lift follows UB16–UB18, then the
same skips on the recovered line. Gmail reply reopen follows UB19
with the same skips.

## 11. Display: the freshness mark

The freshness mark is display-only and lives only in bob-ledger-tools.
Nothing ever writes it: `[fresh:: YYYY-MM-DD]` stays the only stored
form, and Rust surfaces already strip inline fields
(`note_tasks::clean_description`). The mark is computed at render time
from the stamp, the interval, and the shared evaluator that also
drives `bob freshness list`, the status bar, Ctrl+Alt+J, and
`freshness.md`.

**Principles.** Store absolute, show relative. One glyph lifecycle,
borrowed from the status bar: `✓` when confirmed today, a lease ring
that drains as the task ages, `⟳` when due (Alt+F turns `⟳` back into
`✓`). Loud only when actionable: only tasks the evaluator says are
due get color and a capsule. Truthful or neutral: when the plugin
cannot identify the exact task, the mark shows only the neutral lease
and never a guessed "due"; non-canonical stamps keep their Dataview
pill, flagged as needing repair. Reversible and editable: the cursor
or a click reveals the raw text, source mode shows raw text, a session
toggle restores the old pills, and without bob-ledger-tools the vault
falls back to today's pills.

**Anatomy and tones.** A mark is `[glyph][label][interval?]`,
rendered at 0.8em in the interface font with tabular numerals, sitting
on the text baseline.

| Tone | When | Glyph | Color |
| ---- | ---- | ----- | ----- |
| `today` | age 0 on an open task | circle-check (full ring + tick) | `--task-status-next` green |
| `aging` | evaluator says FRESH, or the task is unresolved | lease ring: faint track + arc for the remaining lease | `--text-muted` |
| `due` | evaluator says ROTTEN or RESURFACED | `⟳` (rotate-cw) | `--color-orange`: the only loud tone (14% tinted capsule, 1px inset ring, weight 650) |
| `resting` | evaluator says out of scope (Next, In Progress, Blocked, linked today, …) or the task is closed | lease ring | `--text-faint`, quieter still |

Each tone is also distinguished by its glyph, and `due` by its
capsule, so the marks stay readable for color-blind users.

**Label, ring, and interval.** `ageDays = days(fresh → today)`, never
negative because future stamps get no mark. The label is `today` at
age 0, otherwise `{N}d` (`1d`, `7d`, `282d`); days are always the
unit, matching `bob freshness`. The interval is lane-aware per §4: a
lane task in a walked lane uses its lane interval, otherwise the
existing precedence (task `refresh`, then the note's `task_refresh`,
then `freshness.interval`, then 7). `remaining =
clamp((interval − ageDays) / interval, 0, 1)`, rounded to 4 decimals:
full on the day of confirmation, empty exactly when due (at 0 only
the faint track is drawn). The ring starts at 12 o'clock, drawn
clockwise for `remaining`. The interval suffix `/{N}d` appears only
when the effective interval source is `task`, and never on the `today`
tone; note, config, default, and lane intervals stay tooltip-only.
`freshnessMarkEveryPhrase` renders the `pending`/`next` sources as
` (pending lane)` / ` (next lane)`.

**Tooltip.** An `aria-label` with `data-tooltip-position="top"`,
lines joined with `\n`, never containing `::`. Dates use fixed English
names independent of locale (`Thu, Oct 1`; the year is appended only
when it differs from today's year: `Tue, Dec 30, 2025`). Relative
age: `today`, `yesterday`, or `N days ago`. `every …` reads `every N
days` (or `every 1 day`), plus ` (this task)`, ` (this note)`, or
` (config)` for those sources and nothing for the default, plus
` (pending lane)` / ` (next lane)` for the lane sources and
` (project)` for the project tracker source. Line 1:
`Confirmed today` at age 0, otherwise `Confirmed {date} ·
{relative}`. Line 2 is picked by resolution rather than tone: closed
or out of scope → `Not in the review queue: {reason}`; a due lane
row → `Daily {PENDING|NEXT} review due since {dueOn} · every …`; a
lane row stamped today → `Next review {fresh+interval} · every …
({pending|next} lane)`; a PROJECTS row → `Empty project` with its
confirmation/due detail and effective project interval (never a daily
lane review or a generic hidden-task exemption); ROTTEN →
`Due for review since {dueOn} ·
every …`; RESURFACED → `Resurfaced {scheduled}: scheduled after it
was confirmed`; FRESH or unresolved with the lease running → `Next
review {fresh+interval} · every …`; unresolved with the lease over →
`Review lease ended {fresh+interval} · every …`. Line 3, `due` tone
only: `Alt+F to confirm` (lane rows add the lane keep/release/today
keys per M9). Lane and project-tier rows with a tier get the `due`
tone and lane rows stamped today get the `today` tone. Lane tasks
outside the walk (Today, daily note, disabled lane, recurring,
hidden ordinary tasks) keep `resting` with the existing reasons —
but a disabled lane never takes a project tracker out of the walk. Reasons by
status symbol: `*` Next, `/` In Progress, `?` Blocked, `x`/`X` Done,
`-` Cancelled, any other non-space symbol `status [s]`; for `[ ]`,
the first that applies: `linked today`, `in a daily note`,
`recurring`, `in _templates or _conflicts`, `scheduled for {date}`,
otherwise `hidden or dependency-blocked`.

**Eligibility.** A Live Preview task line gets a mark only when
`freshnessTaskStatus(line) !== null` (quote-aware), the line has
exactly one `fresh` field and it is square-bracketed, and
`readFreshness(line, today)` yields a date with none of
`fresh_malformed`, `fresh_future`, `fresh_duplicate`, or
`fresh_misplaced`. Refresh folding: when the line's only `refresh`
field is square-bracketed, starts exactly one space after the `fresh`
field, and parses (1–365), it folds into the mark; otherwise it stays
a Dataview pill. Space folding: when the character before `[fresh::`
is a space, the decoration range starts at that space and the widget
restores the gap, so the mark wins over Dataview's widget by
position. Lines inside code and lines in source mode never get a
mark. Rendered views (a text node) skip the task-line and misplaced
checks, because Tasks may have split off the suffix: the node must
hold exactly one square-bracketed `fresh` field with a strict,
non-future date, with adjacent refresh folding as above; text inside
`code`, `pre`, `.bob-fresh-mark`, or `.dataview.inline-field` is
never touched.

**Resolution.** Exact first: a memo row with the same `path`, the
same 0-based line, and `rawLine === lineText` (Live Preview only),
modelled via `freshnessEvaluate`. Then consensus: every memo row in
`path` whose own mark source text equals this mark's source text;
when at least one candidate exists and all models are deep-equal, use
it. Otherwise unresolved: a neutral lease with tone `today` or
`aging`, the interval from the line plus `noteFreshnessRawFor(path)`
plus config, and `data-resolved="false"`. In Live Preview the line's
own status symbol always applies the closed override, even when the
memo is a moment behind.

**Interaction and surfaces.** Live Preview: the mark hides while any
selection range overlaps the field span (Dataview's inclusive rule),
so moving the cursor in shows the raw text; a mousedown on the mark
places the cursor at the start of the field and focuses the editor
(the mark never writes; Alt+F confirms); marks recompute on edits,
viewport and selection changes, the debounced freshness refresh, and
the date rollover, with widgets comparing a model key in `eq()` so an
unchanged mark never flickers. Rendered views (reading view, Tasks
query results such as `dash.md` and `freshness.md`, embeds, hover
previews) render when the host renders and refresh when it
re-renders. Repair flag: while marks are on,
`body.bob-fresh-marks` is set and any leftover `fresh`/`refresh`
Dataview pill in Live Preview is a non-canonical stamp, shown at full
opacity with a dashed orange border. Session toggle: the "Toggle task
freshness marks" command (default on) flips the marks and the body
class, refreshes every editor, and shows a Notice.

**Folded keep display (shipped ledger-tools 1.23.0/1.24.0).** From
`freshnessMarkModel`, the keep-pip and leaf rendering, and the tooltip
builder near the `Alt+F to decide` string (tests
`scripts/test-ledger-tools-freshness-keeps.cjs`,
`scripts/test-ledger-tools-freshness-decision-card.cjs`):

- Faint filled dots after the label: `--text-faint`, or subdued orange
  inside a due capsule, never green or red.
- Dot cap: 3 by default; the threshold itself for thresholds 1–2;
  overflow `+N`; the exact count in the accessible text.
- The leaf replaces `⟳` with `data-decide="true"` only when the nav card
  capability is present and decay is on. Due lane rows (PENDING, NEXT)
  show the leaf only with nav's rung-aware card (capability 3+); with
  an older or missing card they keep counting pips and the lane hint,
  never a decision promise.
- Folding: exactly one valid square-bracket `[keeps:: N]` one space after
  the folded fresh/refresh run is folded. Noncanonical fields keep the
  dashed repair pill.
- Selection or click reveals the whole raw span and never writes.
- Ambiguous consensus stays neutral, and closed or out-of-scope tasks show
  dots quietly without a leaf.
- Tooltip wording: `Kept N reviews in a row · Bob asks at L`, where L
  is the row's rung allowance (`pending`/`next`/`ready` resolved
  against the `keeps` fallback), the `Alt+F to decide` hint, and
  counting-only/off wording otherwise
  (`Kept N reviews in a row` alone without the card capability,
  `· decay off` with decay off or a `false` rung, `· Bob asks every
  review` for a zero threshold).
- A `[/]` mark whose task is in [REVIEW](plan.md#the-review-lane) keeps its tier and
  its dots, but shows no leaf and leaves out `Bob asks …`, below the limit and after a
  stamp too. Both come back when the agent stops waiting, without a task edit.
- Rotten-log line (shipped ledger-tools 1.65.0, per-rung tallies with nav-keeps):
  `🥀 WIP 1 · Ready 2 · last Oct 16 — waiting for the weekend…` after
  the keeps line and before the action line (`🥀 Ready 1 · …` for one rung)
  for one entry). The reason truncates to 48 characters with `…`;
  `🤷 no reason given` shows as is. It appears only where the task's
  child block is available from the same source document (Live
  Preview, reading view of the source note); absent, empty, or
  ambiguous logs show nothing, and Tasks query rows, the dashboard,
  and `rotten.md` results never show it.

**Live verification (Bryan, in Obsidian).**

- Task lines in Live Preview show `✓ today`, the ring with `Nd`,
  and `⟳ Nd` in an orange capsule; no Dataview `FRESH` pill appears
  beside a mark.
- Moving the cursor into a mark, or clicking it, reveals
  `[fresh:: …]` for editing.
- Alt+F on a `⟳` task flips it to `✓ today` within about a second.
- Space `f` → 14 shows `/14d` from the next day.
- `dash.md` and `freshness.md` Tasks results and reading view show
  marks; the freshness.md DUE group shows `⟳`.
- A hand-broken stamp (`[fresh:: 2026-13-01]`) shows the dashed
  repair pill.
- "Toggle task freshness marks" restores the old pills and back
  again.
- The marks look right in the light and dark themes.
- Metadata Menu does not double-decorate the field.
- Tooltips show their lines. If Obsidian collapses `\n`, record
  that as a follow-up rather than changing the format.

**Rejected alternatives.** Stored-syntax changes (emoji, compact
codes, stored relative ages) would leave Dataview's field index,
rot overnight, and rewrite both implementations plus ~540 vault
lines. CSS-only restyles cannot compute an age, lease, or review
state. Hiding `fresh` entirely loses the due signal. Lane-by-CSS
accents contradict the queue for `#hide`, linked-today, and
RESURFACED tasks; exact-or-neutral wins.

## 12. Mark conformance examples

Today `2026-10-08` (Thursday), config interval 7. Each M vector is a
Ready, visible, non-recurring task in `a.md` that the evaluator
resolves, unless noted. Tooltip lines are separated by `⏎` here; the
code joins them with `\n`. The bob-ledger-tools JavaScript tests use
these vectors verbatim.

- **M1 today:**
  `- [ ] #task Buy milk [fresh:: 2026-10-08] [created::2026-09-29]`
  → text `[fresh:: 2026-10-08]`, foldSpace true; tone `today`, glyph
  `check`, label `today`, intervalLabel null, remaining 1. Tooltip:
  `Confirmed today ⏎ Next review Thu, Oct 15 · every 7 days`.
- **M2 aging:** `[fresh:: 2026-10-05]` → age 3, label `3d`,
  remaining 0.5714, tone `aging`, glyph `ring`. Tooltip:
  `Confirmed Mon, Oct 5 · 3 days ago ⏎ Next review Mon, Oct 12 ·
  every 7 days`.
- **M3 boundary:** `[fresh:: 2026-10-01]` → ROTTEN; tone `due`, glyph
  `refresh`, label `7d`, remaining 0. Tooltip:
  `Confirmed Thu, Oct 1 · 7 days ago ⏎ Due for review since Thu, Oct
  8 · every 7 days ⏎ Alt+F to confirm`.
- **M4 yesterday:** `[fresh:: 2026-10-07]` → label `1d`, remaining
  0.8571. Tooltip:
  `Confirmed Wed, Oct 7 · yesterday ⏎ Next review Wed, Oct 14 · every
  7 days`.
- **M5 folded refresh:**
  `- [ ] #task Rename queue input [fresh:: 2026-10-05] [refresh:: 14] [created::2026-09-10] [priority:: low]`
  → text `[fresh:: 2026-10-05] [refresh:: 14]`; label `3d`,
  intervalLabel `/14d`, remaining 0.7857. Tooltip:
  `Confirmed Mon, Oct 5 · 3 days ago ⏎ Next review Mon, Oct 19 ·
  every 14 days (this task)`.
- **M6 refresh today:** `[fresh:: 2026-10-08] [refresh:: 14]` → tone
  `today`, label `today`, intervalLabel null. Tooltip:
  `Confirmed today ⏎ Next review Thu, Oct 22 · every 14 days (this
  task)`.
- **M7 note interval:** note `task_refresh: 3`,
  `[fresh:: 2026-10-06]` → label `2d`, remaining 0.3333,
  intervalLabel null. Tooltip:
  `Confirmed Tue, Oct 6 · 2 days ago ⏎ Next review Fri, Oct 9 ·
  every 3 days (this note)`.
- **M8 resurfaced:**
  `- [ ] #task Week habits [fresh:: 2026-10-05] [scheduled:: 2026-10-07]`
  → tone `due`, glyph `refresh`, label `3d`, remaining 0.5714.
  Tooltip:
  `Confirmed Mon, Oct 5 · 3 days ago ⏎ Resurfaced Wed, Oct 7:
  scheduled after it was confirmed ⏎ Alt+F to confirm`.
- **M9 (changed).** `- [*] #task Ship it [fresh:: 2026-09-20]`
  gives tone `due`, glyph `refresh`, label `18d`, remaining 0.
  Tooltip: `Confirmed Sun, Sep 20 · 18 days ago ⏎ Daily NEXT review
  due since Mon, Sep 21 · every 1 day (next lane) ⏎ Alt+F keep · Alt+N
  release · Ctrl+Shift+Enter today`.
- **M10 (changed).** `- [*] #task Ship it [fresh:: 2026-10-08]` gives
  tone `today`. Tooltip: `Confirmed today ⏎ Next review Fri, Oct 9 ·
  every 1 day (next lane)`.
- **M11 closed:**
  `- [x] #task Old [fresh:: 2026-10-08] [completion:: 2026-10-08]` →
  tone `resting`, glyph `ring`, label `today`. Tooltip:
  `Confirmed today ⏎ Not in the review queue: Done`.
- **M12 unresolved, running:** as M2 with no resolution → tone
  `aging`, resolved false, tooltip as M2.
- **M13 unresolved, lease over:** `[fresh:: 2026-09-20]` on `[ ]`,
  unresolved → tone `aging`, label `18d`, remaining 0. Tooltip:
  `Confirmed Sun, Sep 20 · 18 days ago ⏎ Review lease ended Sun, Sep
  27 · every 7 days`.
- **M14 linked today:** a Ready `[fresh:: 2026-10-05]` task linked
  under today's open Pomodoro → tone `resting`. Line 2:
  `Not in the review queue: linked today`.
- **M15 other year:** `[fresh:: 2025-12-30]`, unresolved → label
  `282d`. Tooltip:
  `Confirmed Tue, Dec 30, 2025 · 282 days ago ⏎ Review lease ended
  Tue, Jan 6 · every 7 days`.
- **M16 quoted:**
  `> - [ ] #task Quoted [fresh:: 2026-10-05] [created::2026-09-01]` →
  a mark with foldSpace true.
- **M17 invalid refresh is not folded:**
  `[fresh:: 2026-10-05] [refresh:: 0]` → text
  `[fresh:: 2026-10-05]`, interval 7 (default), intervalLabel null;
  the refresh stays a pill.
- **M18 non-adjacent refresh:**
  `- [ ] #task X [refresh:: 14] [fresh:: 2026-10-05]` → text
  `[fresh:: 2026-10-05]`, interval 14 `(this task)`, intervalLabel
  null.
- **M19.** M9's line with `next_interval: false` gives tone `resting`,
  line 2 `Not in the review queue: Next`.
- **M20.** `- [/] #task Land it [fresh:: 2026-10-07] [refresh:: 30]`
  folds the refresh into the mark but shows no `/30d` suffix, because
  the effective source is `pending`. Tone `due`, label `1d`. Line 2:
  `Daily PENDING review due since Thu, Oct 8 · every 1 day (pending
  lane)`.
- **N1–N6, no mark (source null):**
  - N1 malformed `[fresh:: 2026-13-01]`;
  - N2 future `[fresh:: 2026-10-09]`;
  - N3 duplicate:
    `- [ ] #task A [fresh:: 2026-09-01] B [fresh:: 2026-09-20] [created::2026-09-01]`;
  - N4 misplaced:
    `- [ ] #task Buy milk [created::2026-09-29] [fresh:: 2026-10-01]`;
  - N5 parenthesized: `- [ ] #task Call mom (fresh:: 2026-10-05)`;
  - N6 not a task: `- Buy milk [fresh:: 2026-10-05]`.
- **C1–C3, consensus:**
  - C1: two `a.md` rows with source `[fresh:: 2026-10-01]`, both Ready
    and ROTTEN → the `due` model.
  - C2: the same pair, but one row is Next → null, so the mark is
    unresolved.
  - C3: no candidate rows → null.
- **MK1 no count:** `[fresh:: 2026-10-05]` with no `keeps` → `keeps 0`,
  dots null, tooltip as M2 with no keeps line.
- **MK2 aging with 2:** `[fresh:: 2026-10-05] [keeps:: 2]` (FRESH) →
  dots `••`, tone `aging`; without the card capability the keeps line
  is counting-only (`Kept 2 reviews in a row`).
- **MK3 due below threshold:** ROTTEN `[fresh:: 2026-09-30] [keeps:: 2]`
  → dots `••`, glyph `refresh` (not a leaf), line 3 `Alt+F to confirm`.
- **MK4 at-limit leaf:** ROTTEN `[fresh:: 2026-09-30] [keeps:: 3]` with
  `decide`, the nav card capability, and decay on →
  glyph `leaf`, `data-decide="true"`, dots `•••`, keeps line
  `Kept 3 reviews in a row · Bob asks at 3`, line 3 `Alt+F to decide`.
- **MK5 overflow:** `keeps 4` at limit 3 → dots `•••`, overflow `+1`
  (rendered `•••+1`), keeps line `Kept 4 reviews in a row · Bob asks at 3`.
- **MK6 repair:** duplicate `[keeps:: 2] [keeps:: 3]` or paren
  `(keeps:: 2)` never folds (`keeps` null); the fields stay visible
  Dataview pills with the dashed repair styling.
- **MK7 lane leaf:** `- [*] #task Ship it [fresh:: 2026-10-07]
  [keeps:: 3]` is a due NEXT row at its rung limit: with nav's
  rung-aware card (capability 3+) → tone `due`, glyph `leaf`,
  `data-decide="true"`, dots `•••`, keeps line
  `Kept 3 reviews in a row · Bob asks at 3`, line 3 the lane hint
  `Alt+F keep · Alt+N release · Ctrl+Shift+Enter today`. The same row
  with only the capability-2 card → glyph `refresh`,
  `data-decide="false"`, keeps line `Kept 3 reviews in a row` alone.
  The WIP mirror `- [/] #task Land it [fresh:: 2026-10-07]
  [keeps:: 3]` behaves the same in PENDING.
- **MK8 rung off:** MK7's line with `next_keeps: false` never decides:
  glyph `refresh`, keeps line `Kept 3 reviews in a row · decay off`.

## 13. Rollout log

There is no freshness trial: no ritual change, release, or tuning waits on a trial window or keep rule; tune intervals or the budget whenever the walk needs it.

- 2026-10-01: per-note CROWDED surfaces (`bob ready`, the dash chip, crowded.md, the heading chips) went live; gesture notices are a separate follow-up.
- 2026-10-01: the tiered morning review walk went live (schema 3, lane intervals, tier notices, walk anchor).
- 2026-10-04: PRE/POST checklist tiers went live (schema 9, ledger 1.29.0 / namespace v7, nav 2.3.0, cycler API v2).
- 2026-10-04: Ctrl+Enter walks the PRE/POST checklist (nav 2.4.0 / nav api v2, cycler 1.25.0).
- 2026-10-06: answering a landed row advances the walk (nav 2.6.1 / nav api v3, cycler 1.26.0, block-id-prompt 1.22.0, ledger 1.29.2).
- 2026-10-06: Ctrl+Shift+M from a landing follows the task to its destination and never advances; the next ]s resumes at the moved row's neighbour (nav 2.7.0).
- 2026-10-06: the walk keeps queue order across line shifts; it follows rows by note and text and moves only from the row just answered (nav 2.7.1).
- 2026-10-06: inbox routing went live — on an open inbox task, every non-closing Ctrl+Shift+P answer and Ctrl+Shift+Enter asks where the task goes before writing, acts then moves without following, and advances the walk as an answer (nav 2.10.0, block-id-prompt 1.23.0).
- 2026-10-08: `]s` / `[s` away from the current review task first return to it; the next press steps from there (nav 2.13.0).
- 2026-10-09: ref review re-keyed from the exact `^ref` block ID to the `#ref` tag (schema 12, ledger 1.37.0 / namespace v10 with `refTagIdentity`): Ready `#ref` rows keep REFERENCES on the reference cadence (never NEW, never decide); `[*]`/`[/]` refs walk PENDING/NEXT as ordinary lane tasks; the `#hide` bypass survives only for exact `^ref` rows until closeout.
- 2026-10-10: closeout removed the transitional hidden-tag bypass for exact reference rows (schema 12, historical shape; ledger 1.39.0 / namespace v10): hidden rows stay out of the walk like any hidden task.
- 2026-10-10: schema 13 and freshness namespace v11 removed the reference cadence and REFERENCES review group. References now use ordinary freshness, lane groups, keep/decay eligibility, and commitment/upkeep rules.
- 2026-10-12: schema 14 and freshness namespace v12 add `[unblocked::]` (returned_by / unblocked_on, `markUnblockedLine`). Automatic Blocked → Ready recoveries resurface as TICKLER.
- 2026-11-08: Gmail reply lift is another `[unblocked::]` writer (UB16–UB18). It removes `#awaiting_reply` and the hold date before applying WRITE skips, so a nudge-due Ready row still resurfaces.
- 2026-11-14: Gmail reply reopen is another `[unblocked::]` writer (UB19). A blocker-free Ready reopen marks unblocked with the same WRITE skips; recurring and `^prj` rows refuse instead.
- 2026-10-23: Rotten Log went live — every counted keep asks "Why
  keep it as written?" and writes one dated `🥀 **ROTTEN LOG**` entry
  with the stamp (bob-navigation-hotkeys 2.53.0 grammar/reader, 2.54.0
  single keeps, 2.55.0 decay-card Keep stage, 2.56.0 counted and Task
  Link batches, 2.56.1 card header fix; bob-ledger-tools 1.65.0 mark tooltip line; Mac agenda
  `🥀 N` chip; bob-cli managed-log registry with agenda `log:
  "rotten"` and snapshot `KEPT` rows).
- 2026-10-31: `Alt+N` routes inbox tasks (probe refusals, then the Work Log
  prompt for a Pending release, then the route picker; `↵` acts and moves,
  `⇧↵` stays, `Esc` cancels) and answers from any due walk row, not only
  the landing (nav 2.63.0).
- 2026-11-01: Next keeps ask why they stay in Next; blank Enter stamps only,
  while a typed reason writes `· kept in Next` without changing `[keeps::]`
  (bob-navigation-hotkeys 2.64.0; bob-ledger-tools 1.81.0).
- 2026-11-02: schema 15 adds per-rung decay limits
  (`config.decay.limits`) and lets `decide` be true on due PENDING
  and NEXT rows. Reconcile lane raises strip `[keeps::]`.
- 2026-11-02: nav-keeps counts due WIP/Next keeps with rung-qualified
  always-logged Rotten Log entries (`kept N× in WIP / in Next / in Ready`,
  `kept N× at <Level>`); early and Today-linked lane keeps stamp quietly;
  freshness gestures never write the Work Log; lane `decide` rows count
  and log until the rung-aware card ships.
- 2026-11-05: checklist stages went live in `bob freshness` (schema
  16): `freshness.pre_stages` / `post_stages` order PRE/POST rows by
  stage ahead of unstaged rows, with per-row `stage`, `stage_rank`,
  and `stage_total`, staged human details and tier headings, and the
  `freshness_stages_invalid`, `checklist_stage_conflict`, and
  `checklist_stage_unused` lints (Rust-only except the config-level
  one, which the JS mirror adopts with the shared fixture). bob-ledger-tools
  1.100.0 / freshness namespace v14 mirrors the order, exposes
  `checklistStages`, and shows stage details in the footer and landing toasts.
- 2026-11-05: staged POST rows use `Ctrl+Enter done · ]s skip` in bob-ledger-tools
  1.101.1, while unstaged POST rows keep `Ctrl+Enter done · closes the review`;
  bob-navigation-hotkeys 2.75.0 adds `· STAGE ✓` to completion lines that finish
  a checklist stage. The nav and freshness docs describe the stage-end tick and
  continuous walk across stage boundaries.
- 2026-11-16: Ctrl+Enter on the last PRE chore lands on the next review group with a 1.5 s extra-press guard (nav 2.83.0).
- 2026-11-21: a successor-card Ctrl+J jump pin lands on the pinned offer after the close and parks the walk; the next ]s resumes at the closed row's neighbour (nav 2.95.0 / successors v5 / reviewWalk v2 / notice v5, cycler 1.52.0 / api v6, Mac Capture Pull-In card).
- 2026-12-14: the walk finishes a note before it moves on. A note's rows walk
  together inside each group except PRE and POST, and Obsidian keeps each note's
  place for the day (bob-ledger-tools 1.187.31; the JSON shape stays schema 16).
- 2026-12-22: `bob freshness` and `bob walks` gather due email tasks in GMAIL,
  between PRE and NEW (schema 17). The rows, dates, and answers stay the same.
  bob-ledger-tools 1.194.0 (freshness namespace v15, `gmailTier`) shows the group
  in Obsidian, and bob-navigation-hotkeys 2.122.0 answers its rows by base tier.
- 2026-12-25: `bob freshness` and `bob walks` gather due PENDING tasks whose agent waits
  on Bryan in REVIEW, between PROJECTS and PENDING (schema 18). The rows, dates, and
  answers stay the same. bob-ledger-tools 1.213.0 (freshness namespace v16,
  `inReviewTier`) shows the group in Obsidian, and bob-navigation-hotkeys 2.131.0
  walks it.
- 2026-12-26: every due keep asks. A row that an earlier answer moved in the same
  note still counts or opens its decay card (bob-navigation-hotkeys 2.136.1), and
  the first due keep of an unstamped WIP or Next task counts (bob-ledger-tools
  1.217.1). Silent stamps from before are not repaired.
- 2026-12-28: `bob freshness` and `bob walks` gather due reading tasks in REF, between
  REVIEW and PENDING (schema 19). The rows, dates, and answers stay the same. A stale
  reading task now counts as a commitment. bob-ledger-tools 1.230.0 (freshness
  namespace v17, `refTier`) shows the group in Obsidian, and bob-navigation-hotkeys
  walks it.
- 2026-12-29: a WIP task whose agent waits on Bryan no longer decides. Its keeps stamp
  without counting (bob-ledger-tools 1.237.0, bob-navigation-hotkeys 2.152.0). The JSON
  schema and the freshness namespace stay at 19 and 17.

## 14. Keep-streak rollout, rollback, and calibration

Deployed 2026-10-03: bob-navigation-hotkeys 1.69.0 plus bob-ledger-tools
1.24.0 synced byte-identical from the linked source, and `bob`
reinstalled from this checkout (schema 5, capture resets). Counting and
folded pips went live then; cards, the leaf, decision skip, and the
'next review asks' promise were still gated behind 2026-10-19 at that
release.

This release removes that calendar gate: bob-navigation-hotkeys 2.2.0
plus bob-ledger-tools 1.28.0, freshness JSON schema 8, freshness
namespace v6, and card capability v2. Decisions are available
immediately after installing compatible plugins. Mixed-version
sessions fall back: new nav + old ledger counts; new ledger +
old/missing nav shows pips without a card promise.

Rollback is config-only and never touches task lines: set
`freshness.decay: false` to disable card interception while preserving
counting and pips; the session mark toggle restores raw pills. This
rollout changed no global config, note intervals, or inbox residence.

Calibration is a lightweight human tally one month after this ungated
rollout: decision count, Keep/Drop outcomes, and TICKLER load for two
weeks after the first card wave, from counts, decision logs, and git
history — no telemetry service or automatic tuning. If most cards
(>50%) are Keep, consider limit 4; if most are Drop, consider limit 2.

Human smoke checklist (no Obsidian UI was available in this headless
rollout, so visual verification is still open; automated mark-surface
and modal interaction tests pass): light and dark themes, dense lines,
narrow widths, Live Preview and reading/Tasks/embeds views, dots and
leaf, raw reveal on selection and click, card focus order and key hints,
explicit cancellation, and one undo step — on fixture tasks only, never
by forcing live task dates or counters.

Rotten Log rollback: the logs remain as plain bullets — no cleanup
write exists and none is planned. There is no off-switch; at about
0.6 prompts a morning a plugin rollback is enough. An older nav
without the registered grammar would convert the marker into a task
during project conversion, so roll forward rather than back.


### Planned-today conformance (SP)

The executable cross-command inputs are in
`tests/fixtures/walks/planned-today.json`, run by
`tests/cli/walks.rs::snoozed_planned_today_vectors_agree_across_freshness_walks_and_plan`.
The plugin reader/evaluator should mirror these stable IDs. Unless overridden, the
clock is 2026-11-17 12:00 UTC; `jobs.md` has one unstamped `[*] #task Work ^job`,
and today's Snoozed row targets 15:30. A held row has no review tier, no decay
choice, and no `w` lane membership. It creates no Today membership. Full plan
NEXT/PENDING counts keep their usual lane predicate.

| ID | Input or change | Expected review / lane behavior |
| --- | --- | --- |
| SP1 | Asleep Next | no tier, `w` count 0; plan NEXT 1, Today 0 |
| SP2 | Pending with 11:00 target (Due) | no tier, `w` count 0; plan PENDING 1, Today 0 |
| SP3 | Blocked `#gtd #pre` | no PRE tier; remains outside lanes |
| SP4 | Ready `[ ]` with Snoozed row | row ignored; NEW tier, Today 0 |
| SP5 | Next PRE plus live ledger link | snooze ignored as already linked; PRE still walks; Today 1 |
| SP6 | Next recurring occurrence due today | no RECURRING tier |
| SP7 | Next `#gtd #pre` | no PRE tier |
| SP8 | Pending `#gtd #post` | no POST tier |
| SP9 | Read previous day's note with today's clock | snooze ignored; NEXT tier, `w` count 1 |
| SP10 | Struck `woke 11:00` history without a live link | NEXT tier, `w` count 1, Today 0 |
| SP11 | Embedded aliased link to the task | same result as SP1 |
| SP12 | Snoozed-only daily note | same exclusions as SP1, Today 0 |
| SP13 | Wake a Due Next row; wake again | no review tier before/after; Today 0→1; task fields unchanged; second wake is a no-op |
| SP14 | Placement receives `is_snoozed_today=true` on a Ready recovery | no automatic `[unblocked::]` write |
| SP15 | Ordinary Next plus live ledger link | no tier, Today 1; snooze ignored as already linked |
| SP16 | 11 Pending, one snoozed, cap 10 | `w` count 10, excess 0, no attention; plan PENDING 11 |
| SP17 | Isolated seed: 7 backlog Ready, linked Ready, snoozed Next/Pending/Blocked, ignored Ready | 8 backlog stamps, 4 today stamps; repeat writes none and reports 12 already stamped |

SP13/SP16 are executable CLI lifecycle/count tests in `tests/cli/walks.rs`;
SP14 is a placement unit test; SP17 runs in `tests/cli/freshness.rs` on a temporary
vault. State unit tests also apply the snoozed flag to each ordinary lane,
recurring overlay, and PRE/POST overlay, preserving the separate Today flag.
The `s` attention, first tier, and counts always derive from the remaining queue.
No JSON schema version changes for these internal inputs.
