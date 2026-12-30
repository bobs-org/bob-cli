# Walk attention

One attention fact per bracket-walk family, shared by the Obsidian walker
footer and Bob Mac Capture's idle-agenda marks. `bob walks` is the
headless report. It is read-only: it never stamps a task, never walks a
queue, and never writes the vault.

The families are `s` (review), `t` (Today), `w` (lanes), `a` (agents), and `b`
(bank), shown in that order. `n` (links) never carries attention and stays out
of the report. In JSON, `t` and `a` are the top-level `today_walk` and
`agent_walk` objects, and the schema 1 `walks` array stays exactly `s`, `w`,
`b`. A family's
mark is on exactly when the family is `available` and has `attention`.
bob-ledger-tools' selector pushes and Bob Mac Capture's idle-agenda marks
both follow this page.

The report also carries the counts behind Obsidian's Gmail envelope. They are
not a walk and have no family letter; see [Gmail tasks](#gmail-tasks).

## Families

Each family is computed on its own. A failure in one makes only that family
`available: false` with a `reason`; the others still report. A freshness
scan failure makes `s`, `w`, and `a` unavailable, and the
[Gmail tasks](#gmail-tasks) with them, because they share one snapshot. An invalid plan config makes only `t` and `w` unavailable. An invalid
`agents:` config block makes only `a` unavailable. `s` then keeps every waiting row in
PENDING, or in REF when it is a reading task, and `w` counts every `[/]` row. A
missing or unusable daily ledger makes `t` unavailable, and a freshness scan
failure alone leaves a valid `t` standing. An invalid
bank config makes only `b` unavailable. A teaching-empty bank (no
`bank.md` and no `bank/` folder) is available with waiting 0.

### s — review

One `freshness::scan::scan`. Counts come from the same helper
`bob freshness list` uses, so `walk` and `by_tier` cannot disagree.

The `s` mark is on exactly when `]s` has a row to land on: attention
iff `walk > 0`, with the panel reading `Review clear` when there is
nothing to land on.

- **commitments** = pre + gmail + new + projects + in_review + ref + pending +
  next + recurring + tickler.
- **attention** iff `walk > 0`.
- **tier** = the first non-zero of all twelve groups in walk order: PRE →
  GMAIL → NEW → PROJECTS → REVIEW → REF → PENDING → NEXT → RECURRING →
  TICKLER → ROTTEN → POST. That is where a fresh `]s` enters the walk.
  REVIEW's value is `in_review`, because `review` is a tier of `a`.
- **label** (attention only), in three forms:

  | commitments | label |
  | --- | --- |
  | ≥ 2 | `Review: {walk} due · {commitments} commitments — {TIER} first` |
  | 1 | `Review: {walk} due · 1 commitment — {TIER} first` |
  | 0 | `Review: {walk} due · commitments done — {TIER} first` (echoes the walk's own "Commitments done" notice) |

  Footer labels: PRE, GMAIL, NEW, PROJECTS, REVIEW (in_review), REF, WIP
  (pending), NEXT, RECUR (recurring), TICKS (tickler), ROTTEN, POST.

PRE, REF, and POST share cyan, GMAIL and NEW share red, REVIEW and TICKLER share blue,
and ROTTEN is orange.
[GMAIL](freshness.md#4-evaluation) gathers due email tasks from the other
groups, so it can raise `commitments` but never `walk`: a stale email task
counts as a commitment there, and as upkeep in ROTTEN. REVIEW gathers the due
PENDING tasks whose agent waits, so it changes neither number. REF gathers the due
reading tasks that those two groups leave. It can raise `commitments` but never `walk`,
because a stale reading task counts as a commitment there. `counts.walk` is the
Mac `s` count.

### t — Today

The `t` mark is on exactly when the TODAY badge is red. It reads the saved
[plan budget](plan.md) `links` meter for the local day, the one `bob plan`
reports, with the same cap, deduplication, and clock rules.

- **excess** = `max(0, links − cap)`, with the cap from `plan.max_links` (10).
  It is the number of counted links to take off today's plan to reach the
  limit.
- **attention** iff `excess > 0`. Exactly at the cap is calm, even though the
  badge is magenta there.
- **tier** is `over`, the same red as `w`.
- **label** (attention only): `Today: 12/10 links · 2 over limit`.
- `counts.excess` is the Mac `t` count.

`t` counts planned links, not walk stops. Unresolved and prose links count
toward the budget, so `t` can be red while `]t` has nowhere to land. Off-clock
tasks are walkable but uncapped, so a long walk can be calm.
[Red badge, nowhere to walk](today-marks.md#red-badge-nowhere-to-walk) shows an
example. The snoozed forecast, whole-lane pressure, and unsaved draft changes
never light it.

`t` is unavailable, with a `reason` and no counts, when there is no daily note
for today, the note has no `## Pomodoros` section, the note cannot be read, the
plan config is invalid, or `BOB_DAY_FILE` names a dated note for another day.
An existing empty section is available at 0. The report never creates the note.

The idle agenda gets the same object without running this report:
`bob capture-pomodoros --tasks -f json` adds `today_walk` next to `plan_budget`
when `t` is lit, and omits the key otherwise. Both come from one projection of
one meter, so a mark can never disagree with the badge it was saved beside.

### w — lanes

Uses the same snapshot. Lane counts exclude planned-today membership of the `]w`
walk, not due-for-review counts:

- **pending**: `snapshot.pending` rows, without the ones in
  [REVIEW](plan.md#the-review-lane). Those tasks have an agent waiting on you, so
  `a` already covers them. The `lanes` array has no REVIEW entry
- **next**: `snapshot.next` rows
- **ready**: `snapshot.ready` rows whose review bucket is neither `new`
  nor `rotten`

All three exclude planned-today rows (`is_today || is_snoozed_today`) and the vault-root
`dash.md` (case-insensitive). Caps come from `plan.max_pending` (10),
`plan.max_next` (15), and `plan.max_ready` (100). **over** iff
`count > cap`; exactly at cap is not attention. **attention** iff any
lane is over. **excess** = `Σ max(0, count − cap)` over all three lanes;
it is the fewest task changes that silence `w`. **attention** iff
`excess > 0`. **tier** is `over`. **label** lists over lanes only, in
lane order: `Lanes over limit: WIP 12/10 · NEXT 16/15`. `counts.excess`
is the Mac `w` count.

Snoozed membership comes from resolved Asleep, Due, or Blocked rows in today's
note. It excludes recurring and PRE/POST review rows as well. Ready and ignored
rows add no membership; live ledger links win. `Today` remains ledger-only, and
`bob plan`'s full REVIEW/PENDING/NEXT meters are independent of these walk exclusions.
Both `s` attention/first tier and `w` excess are derived after filtering.

### a — agents

The `a` mark counts the open tasks whose agent is waiting on Bryan. It counts
tasks, not agent notes: most Review and Failed notes are linked from no open
task, and those have nowhere to land.

A task is in the walk when both hold:

1. It is an indexed, open task line (`[ ]`, `[*]`, `[/]`, or `[?]`) in a live
   note, with `#task` as its own word. `#tasks`, `#task/sub`, and a tag inside
   inline code do not count. Hidden directories, `_templates`, `_generated`,
   `_conflicts`, root `done/`, [album tracks](records.md), and the vault-root
   `dash.md` (case-insensitive) are skipped.
2. Its **own line** links a waiting agent. Links on child bullets belong to no
   task; a nested `#task` qualifies through its own line.

Nothing else about the task matters. Snoozed, scheduled, blocked, and `#hide`
tasks count, because the agent waits whatever day the task is planned for.

The [REVIEW lane](plan.md#the-review-lane) uses this same rule for `[/]` tasks.
Its count is never larger than `counts.tasks`, because it leaves out other
statuses and tasks that the lane hides. The `]s` walk's
[REVIEW group](freshness.md#4-evaluation) holds only the ones due for their daily lane
check. One report reads each linked note at most once, whichever
families ask.

A link counts when its target is exactly `<agents.folder>/<YYYY>/<stem>`, with
an optional `.md`, fragment, and alias. Embeds and links in inline code are
ignored, and a link to the wrong year never falls back to another note with the
same stem. The linked [agent note](agents.md#frontmatter) must exist and carry a
nonempty `agent` and `run`, a known `state`, and an `evidence` count, which is
the [agent chip's](agents.md#agent-chip) own damage rule. Only frontmatter is
read, so a damaged note body changes nothing.

| Group | `state` | tier | Hue |
| --- | --- | --- | --- |
| `NEEDS YOU` | `needs_you` | `needs_you` | accent |
| `FAILED` | `failed` | `failed` | red |
| `REVIEW` | `review`, `review_thin` | `review` | green |

Every other state is ignored, `held` and `declined` included. So are a
superseded note (nonempty `next`) and a returned run with a nonempty
`change_request`, which [redo](agents.md#redo) writes without changing the
state. An unreadable link is skipped on its own and never hides a good one.

- A task counts once, under its most urgent waiting agent. The later link on the
  line wins a tie. One agent linked from two open tasks counts twice.
- **attention** iff `counts.tasks > 0`, the sum of the three groups. It is the
  count both clients show beside `a`.
- **tier** is the first occupied group in table order.
- **label** (attention only) joins the nonzero groups:
  `Agents: 1 needs you · 1 failed · 3 to review`. Two or more read `2 need you`.
- The walk itself is ordered by group, then newest `state_since` (unknown last),
  then task path and line.

`]a` stops at exactly the tasks counted here, in that order, and then wraps. It
only moves the cursor; [Agent walk](reference/plugins/agent-walk.md) covers the
keys and the landing toast. Accepting the first task's agent in the example
above takes the count from 5 to 4, and the next `]a` lands on the failed task.
Obsidian updates as soon as it indexes the change. Mac Capture updates on its
next `bob walks` refresh.

A missing agents folder is available at 0.

### b — bank

`bank::scan::scan_bank` plus `bank::list::build` with the waiting filter,
across every `bank/YYYY-MM.md` month. `[ ]` is waiting; `[x]` or `[X]` is
acknowledged (the rule [Bank](bank.md) already defines). **attention** iff
`waiting > 0`. **tier** is `waiting`. **label**:
`Bank: 3 waiting · oldest Mon Nov 3`, using the bank walk's long day
label (`weekday month day`, unpadded day). Drop ` · oldest …` when no
date is known.

## Gmail tasks

`gmail_tasks` holds the two counts Obsidian shows in its status bar, so Bob Mac
Capture can show the same pills without reading the vault.
[Gmail task indicator](mail-link-marks.md#gmail-task-indicator) decides which
tasks count, their order, and the words.

- `news` counts the email tasks that are new or have a reply, and `due` counts
  the ones that are due again. A list with nothing to count is null.
- `label` is the first line of Obsidian's tooltip and `lines` is the rest: up to
  three tasks, then `+N more`.
- These counts are often larger than the `s` mark's GMAIL group. That group
  holds only rows `]s` visits, while the envelope also counts a reply on a
  Blocked, planned, snoozed, or daily-note task.
- The rows, the mail notes, and the reply rule come from the scan behind `s`. If
  that scan fails, `gmail_tasks` is `available: false` with a `reason`, and both
  lists are null.

The order of the **due again** lines can differ from Obsidian's during a walk.
Obsidian remembers where each note was, so its lines can keep their old order
after you answer one. The counts do not differ.

## Link marks

`link_marks` holds the planning marks of the Task Links in today's saved ledger: 🔓 for
a task that was unblocked today, and 🔑 for one that frees others when it closes.
[Planning marks](task-link-marks.md#mark-planning) decides which links get one and what
it says. They are not a walk. They are here because this report already reads every task
in the vault, which the [agenda](capture.md#agenda-marks) does not.

| Field | Value |
| --- | --- |
| `ledger_line` | The link's 1-based line in the daily note, as in the agenda |
| `path` | The linked task's note, vault-relative with `.md`: the agenda's `relative_target` |
| `block_id` | The linked task's block ID |
| `marks` | At least one mark, in draw order. [Their fields](task-link-marks.md#mark-fields) are the agenda's |

- The first three fields together name one agenda row. A client adds the marks to that
  row in the order of `order`. It ignores an entry with no such row, because the agenda
  can be newer than this report.
- `date` says which day the ledger is for. Never add the marks to another day's rows.
- Every link has its own entry, even when several lead to one task. Links without a mark
  have none.
- The key is left out when no link has a mark. It is also left out when there is no
  ledger for today or the scan behind `s` failed.
- `bob walks` does not print these marks for people.

## Labels

bob owns the labels, byte-for-byte equal to the walker footer's push
labels minus the plugin-only ` — click to show` / `; click to show`
hints. Separators are the middle dot ` · ` and the em dash ` — `.

## JSON (schema_version 1)

New optional fields keep version 1; only a breaking change bumps it.
`walks` is always `s`, `w`, `b`. `today_walk` is the `t` family object;
`agent_walk` is the `a` family object. `gmail_tasks` is the
[Gmail envelope](#gmail-tasks). Older versions of `bob` omit any of the three.
[`link_marks`](#link-marks) is there only when a link has a mark.
`tier` and `label` are non-null exactly
when `attention` is true. An available `t` carries
`"counts": {"links": N, "cap": N, "excess": N}`. An available `a` carries
`"counts": {"tasks": N, "needs_you": N, "failed": N, "review": N}`, where
`tasks` is the sum of the other three. An available `s` carries
`"counts": {"walk": N, "commitments": N}`. An available `w` carries
`"counts": {"excess": N}` and `lanes` (all three, each with `lane`,
`label`, `count`, `cap`, `over`).
An available `b` carries `"counts": {"waiting": N}` and
`"oldest_waiting": "YYYY-MM-DD" | null`. `date` is the local today the
evaluation used. Unavailable families add `reason` and omit family extras.

```json
{
  "ok": true,
  "schema_version": 1,
  "date": "2026-11-17",
  "walks": [
    {
      "family": "s",
      "name": "review",
      "available": true,
      "attention": true,
      "tier": "next",
      "label": "Review: 14 due · 4 commitments — NEXT first",
      "counts": { "walk": 14, "commitments": 4 }
    },
    {
      "family": "w",
      "name": "lanes",
      "available": true,
      "attention": true,
      "tier": "over",
      "label": "Lanes over limit: WIP 12/10",
      "counts": { "excess": 2 },
      "lanes": [
        { "lane": "pending", "label": "WIP", "count": 12, "cap": 10, "over": true },
        { "lane": "next", "label": "NEXT", "count": 9, "cap": 15, "over": false },
        { "lane": "ready", "label": "READY", "count": 61, "cap": 100, "over": false }
      ]
    },
    {
      "family": "b",
      "name": "bank",
      "available": false,
      "attention": false,
      "tier": null,
      "label": null,
      "reason": "invalid bank config: …"
    }
  ],
  "today_walk": {
    "family": "t",
    "name": "today",
    "available": true,
    "attention": true,
    "tier": "over",
    "label": "Today: 12/10 links · 2 over limit",
    "counts": { "links": 12, "cap": 10, "excess": 2 }
  },
  "agent_walk": {
    "family": "a",
    "name": "agents",
    "available": true,
    "attention": true,
    "tier": "needs_you",
    "label": "Agents: 1 needs you · 1 failed · 3 to review",
    "counts": { "tasks": 5, "needs_you": 1, "failed": 1, "review": 3 }
  },
  "gmail_tasks": {
    "available": true,
    "news": {
      "count": 4,
      "label": "4 new or replied email tasks",
      "lines": ["↩ Ada · 9d — job", "New · Bo — job", "↩ Cy · 2d — job", "+1 more"]
    },
    "due": null
  },
  "link_marks": [
    {
      "ledger_line": 12,
      "path": "sase.md",
      "block_id": "epic-chain",
      "marks": [
        {
          "kind": "unblocked",
          "place": "after",
          "order": 60,
          "text": "🔓",
          "label": "Unblocked today by ✓ Fix apollo machine!"
        },
        {
          "kind": "frees",
          "place": "after",
          "order": 70,
          "text": "🔑 1",
          "label": "Closing this frees 1 task\n• Review the runs · sase"
        }
      ]
    }
  ]
}
```

Exit 0 whenever the report prints, including unavailable families.
Nonzero only for clap usage errors or an unusable vault root, with the
existing unversioned `{"ok": false, "error": …}` JSON envelope.

## Human output

```text
s ● Review: 14 due · 4 commitments — NEXT first
t ● Today: 12/10 links · 2 over limit
w ● Lanes over limit: WIP 12/10
a ● Agents: 1 needs you · 1 failed · 3 to review
b · Bank clear
✉ ● 2 new or replied email tasks · 1 email task due again
```

The `●` takes the family's tier hue through the existing styler, honoring
`NO_COLOR` and non-TTY output. Calm lines are dim: `Review clear`,
`Today within limit`, `Lanes within limits`, `Agents clear`, `Bank clear`. An
unavailable family prints
`? unavailable — <reason>`, dim.

The last line, `✉`, holds the [Gmail tasks](#gmail-tasks). Its `●` is red when
any task is new or replied, and orange when tasks are only due again. With
nothing to count it reads `Email clear`.

## Conformance vectors

Rust tests in `tests/cli/walks.rs` run these verbatim, and bob-ledger-tools' JS
tests check the walker footer against them. Goldens live in
`tests/fixtures/walks/`: `walks-clear.json`, `walks-all.json`, and
`walks-bank-unavailable.json` keep the older three-family shape as
compatibility inputs, `walks-today-over.json` keeps the four-family shape
without `agent_walk`, `walks-agents.json` has all five families lit but no
`gmail_tasks`, and `walks-gmail.json` adds both envelopes to the five families.

| Id  | Setup                                                               | Expected                                                                                 |
| --- | ------------------------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| S1  | ROTTEN 1                                                            | on, tier `rotten`, walk 1, commitments 0, `Review: 1 due · commitments done — ROTTEN first` |
| S2  | POST 1                                                              | on, tier `post`, walk 1, commitments 0, `Review: 1 due · commitments done — POST first`     |
| S3  | NEW 1, ROTTEN 1                                                     | on, tier `new`, walk 2, commitments 1, `Review: 2 due · 1 commitment — NEW first`           |
| S4  | PRE 1, NEXT 2                                                       | on, tier `pre`, `Review: 3 due · 3 commitments — PRE first`                                |
| S5  | TICKLER 2                                                           | on, tier `tickler`, label ends `TICKS first`                                               |
| S6  | ROTTEN 2, POST 1                                                    | on, tier `rotten`, walk 3, commitments 0, `Review: 3 due · commitments done — ROTTEN first` |
| S7  | nothing due                                                         | off, `tier`/`label` null, walk 0; human line `· Review clear`                              |
| S8  | GMAIL 1 (a new email task), NEW 1, ROTTEN 1                         | on, tier `gmail`, walk 3, commitments 2, `Review: 3 due · 2 commitments — GMAIL first`      |
| S9  | GMAIL 1 (a stale email task), POST 1                                | on, tier `gmail`, walk 2, commitments 1, `Review: 2 due · 1 commitment — GMAIL first`       |
| S10 | `[/]` tasks with a returned and a running agent, NEXT 1, ROTTEN 1   | on, tier `in_review`, walk 4, commitments 3, `Review: 4 due · 3 commitments — REVIEW first` |
| S11 | a `[/]` task whose agent failed, POST 1                             | on, tier `in_review`, walk 2, commitments 1, `Review: 2 due · 1 commitment — REVIEW first`  |
| S12 | S10 with an invalid `agents:` config                                | on, tier `pending`, the same walk and commitments, `… — WIP first`; only `a` unavailable    |
| S13 | REF 1 (a stale reading task), POST 1                                | on, tier `ref`, walk 2, commitments 1, `Review: 2 due · 1 commitment — REF first`           |
| S14 | REF 2 (a new and a Next reading task), PENDING 1, ROTTEN 1          | on, tier `ref`, walk 4, commitments 3, `Review: 4 due · 3 commitments — REF first`          |
| S15 | S14 and a `[/]` reading task whose agent returned                   | on, tier `in_review`, walk 5, commitments 4, `Review: 5 due · 4 commitments — REVIEW first` |
| T1  | no daily note, no Pomodoros section, or a `BOB_DAY_FILE` dated for another day | unavailable with a reason and no counts; no note is created |
| T2  | valid empty section, 9/10, 10/10                                    | off, excess 0                               |
| T3  | 11/10 → 12/10 → 10/10                                               | excess 1, then 2 with a new label, then off |
| T4  | cap 2, four links and a duplicate                                   | on, `Today: 4/2 links · 2 over limit`       |
| T5  | closed, exempt, struck, fenced, snoozed, and off-clock links, including an inherited clock | not counted; a snoozed forecast over the cap stays off |
| T6  | cap 2, three unresolved or prose links                              | on, excess 1, with no Today tasks           |
| T7  | same task keys through a cap-only change, a clock-only change, then midnight | each change re-reads the meter; the next day uses its own note |
| T8  | `s`, `t`, `w`, and `b` lit, then only the link cap is raised        | only `t` clears; `s`, `w`, `b` are unchanged |
| W1  | PENDING 11, cap 10                                                  | on, `WIP 11/10`, excess 1                   |
| W2  | PENDING 10, cap 10                                                  | off, excess 0                               |
| W3  | a Today-linked `[/]` task                                           | not counted                                 |
| W4  | an unstamped (NEW) Ready task                                       | not in READY                                |
| W5  | a ROTTEN Ready task                                                 | not in READY                                |
| W6  | rows in `dash.md`                                                   | not counted                                 |
| W7  | future-scheduled, `#hide`, dependency-blocked, or `_templates` rows | not counted                                 |
| W8  | READY 101, cap 100                                                  | on, `READY 101/100`, excess 1               |
| W9  | PENDING 11, NEXT 22, plan.max_next 20                               | on, WIP 11/10 · NEXT 22/20, excess 3        |
| W10 | 10 moving `[/]` tasks and 1 whose agent returned, cap 10            | off, excess 0; `a` counts the returned one  |
| W11 | the same tasks with an invalid `agents:` config                     | on, `WIP 11/10`; only `a` unavailable       |
| A1  | one open task, agent in `review`, then `review_thin`                | on, tier `review`, 1, `Agents: 1 to review` |
| A2  | five tasks: 1 `needs_you`, 1 `failed`, 3 review                     | on, tier `needs_you`, 5, `Agents: 1 needs you · 1 failed · 3 to review` |
| A3  | `claimed`, `queued`, `running`, `held`, `unknown`, `accepted`, `dropped` | off, 0                                 |
| A4  | closed tasks linked to `review` and `failed` agents                 | off                                         |
| A5  | tasks that each link several agents                                 | each counts once; most urgent wins, then the later link |
| A6  | missing, damaged, and superseded notes; embeds, inline code, child bullets | ignored; a good link beside a damaged one counts |
| A7  | one `review` agent linked from two open tasks, one of them nested   | 2                                           |
| A8  | a `review` agent gains a `change_request`, then a `failed` agent is linked | off, then `failed`                   |
| A9  | blocked, scheduled, future-start, snoozed, and `#hide` tasks        | all count                                   |
| A10 | excluded paths; missing and near-miss `#task` tags                  | not counted; the same names elsewhere count |
| A11 | no agents folder, a custom folder, an invalid `agents.folder`       | 0; counted; only `a` unavailable            |
| A12 | 2 `needs_you`                                                       | `Agents: 2 need you`                        |
| A13 | `declined`                                                          | ignored; a `failed` agent on the same line counts |
| A14 | accept, drop, and close on three single-agent tasks                 | 3, then 2, 1, and off                       |
| A15 | missing or bad evidence, wrong year, damaged body with valid facts  | only the damaged body counts                |
| A16 | drop one of two waiting agents, then redo the other                 | 1 with a new winner, then off               |
| B1  | one `[ ]` row under a day heading                                   | waiting 1                                   |
| B2  | `[x]` and `[X]` rows                                                | waiting 0                                   |
| B3  | waiting rows in two months                                          | oldest comes from the earlier month         |
| B4  | invalid bank config                                                 | `b` unavailable; `s` and `w` still reported |

T1–T7 live in `tests/fixtures/walks/today-attention.json` as step-by-step vaults
with the exact expected `today_walk` object. Each step runs `bob walks`,
`bob capture-pomodoros --tasks`, and `bob plan` against one saved ledger. T8's
ledger is published for clients as
`tests/fixtures/capture_pomodoros/agenda-today-over.json` and the matching
`tests/fixtures/walks/walks-today-over.json`.

Both clients test against byte-identical copies of the T fixtures. bob-plugins
replays each T1–T7 step through its live Today cache and selector, and
bob-mac-capture checks that each step's `t` mark matches the badge. One input
differs: the Obsidian badge does not see a code fence opened on a list item, as
Bob does, so bob-plugins runs T5 with that fence at the margin.

A1–A16 live in `tests/fixtures/walks/agent-attention.json` as step-by-step
vaults with the exact expected `agent_walk` object. Each step also lists the
`queue`: every waiting task in walk order, with the link that won it, so equal
totals cannot hide a wrong landing. `walks-agents.json` uses the A2 example.
Both clients test against byte-identical copies. bob-plugins replays every step
through its queue, its live plugin, and its selector push, and checks the
`queue` rows. bob-mac-capture checks that each step's `a` mark has the same
tier and label, and a count equal to the length of `queue`.

L1–L12, the [REVIEW lane](plan.md#review-conformance-examples) vectors, live in
`tests/fixtures/walks/review-lane.json`. Their `pending` section count is the `w`
pending count.

GI1–GI20, the [Gmail task indicator](mail-link-marks.md#conformance-vectors)
vectors, live in `tests/fixtures/walks/gmail-tasks.json` as step-by-step vaults
with the exact expected `gmail_tasks` object. bob-plugins tests against a
byte-identical copy: it replays every step through its live indicator and
compares the counts and the whole tooltip.

WK1–WK32, the [link marks](#link-marks) vectors, are the `walks_cases` of
`tests/fixtures/task_link_marks/vectors.json`. Each is a small vault with the exact
`link_marks` array. bob-plugins runs them through the models behind its own 🔓 and 🔑.

W `excess` expectations are bob-only, because the walker footer renders no
`w` count.

## Related

- [Task freshness](freshness.md)
- [Plan budget, Today, and lanes](plan.md)
- [Today marks](today-marks.md)
- [Agent notes](agents.md)
- [Task link marks in the capture panel](task-link-marks.md#capture-panel)
- [Agent walk keys and toast](reference/plugins/agent-walk.md)
- [Mail link marks and the Gmail task indicator](mail-link-marks.md)
- [Bank](bank.md)
- [`bob walks`](reference/cli/walks.md)


### Planned-today vectors

[Freshness SP1–SP17](freshness.md#planned-today-conformance-sp) specifies the shared
reader/review contract, backed by `tests/fixtures/walks/planned-today.json` and
executable CLI tests. The fixture checks `bob freshness list`, `bob walks`,
`bob plan`, and `bob snooze` against the same task and daily note. In particular,
SP5 preserves the Today-linked checklist exception, SP13 tests the wake transition,
and SP16 proves that holding one of 11 Pending tasks removes lane attention at a
cap of 10 while the full plan meter remains 11. Schema 1 is unchanged.
