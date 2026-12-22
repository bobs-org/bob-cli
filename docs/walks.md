# Walk attention

One attention fact per bracket-walk family, shared by the Obsidian walker
footer and Bob Mac Capture's idle-agenda marks. `bob walks` is the
headless report. It is read-only: it never stamps a task, never walks a
queue, and never writes the vault.

The families are `s` (review), `t` (Today), `w` (lanes), and `b` (bank), shown
in that order. `n` (links) never carries attention and stays out of the report.
In JSON, `t` is the top-level `today_walk` object, and the schema 1 `walks`
array stays exactly `s`, `w`, `b`. A family's
mark is on exactly when the family is `available` and has `attention`.
bob-ledger-tools' selector pushes and Bob Mac Capture's idle-agenda marks
both follow this page.

## Families

Each family is computed on its own. A failure in one makes only that family
`available: false` with a `reason`; the others still report. A freshness
scan failure makes both `s` and `w` unavailable, because `w` uses the same
snapshot. An invalid plan config makes only `t` and `w` unavailable. A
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

- **commitments** = pre + new + projects + pending + next + recurring +
  tickler.
- **attention** iff `walk > 0`.
- **tier** = the first non-zero of all nine groups in walk order: PRE →
  NEW → PROJECTS → PENDING → NEXT → RECURRING → TICKLER → ROTTEN →
  POST. That is where a fresh `]s` enters the walk.
- **label** (attention only), in three forms:

  | commitments | label |
  | --- | --- |
  | ≥ 2 | `Review: {walk} due · {commitments} commitments — {TIER} first` |
  | 1 | `Review: {walk} due · 1 commitment — {TIER} first` |
  | 0 | `Review: {walk} due · commitments done — {TIER} first` (echoes the walk's own "Commitments done" notice) |

  Footer labels: PRE, NEW, PROJECTS, WIP (pending), NEXT, RECUR
  (recurring), TICKS (tickler), ROTTEN, POST.

PRE and POST share cyan; ROTTEN is orange. `counts.walk` is the Mac `s`
count.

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
tasks are walkable but uncapped, so a long walk can be calm. The snoozed
forecast, whole-lane pressure, and unsaved draft changes never light it.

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

- **pending**: `snapshot.pending` rows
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
`bob plan`'s full NEXT/PENDING meters are independent of these walk exclusions.
Both `s` attention/first tier and `w` excess are derived after filtering.

### b — bank

`bank::scan::scan_bank` plus `bank::list::build` with the waiting filter,
across every `bank/YYYY-MM.md` month. `[ ]` is waiting; `[x]` or `[X]` is
acknowledged (the rule [Bank](bank.md) already defines). **attention** iff
`waiting > 0`. **tier** is `waiting`. **label**:
`Bank: 3 waiting · oldest Mon Nov 3`, using the bank walk's long day
label (`weekday month day`, unpadded day). Drop ` · oldest …` when no
date is known.

## Labels

bob owns the labels, byte-for-byte equal to the walker footer's push
labels minus the plugin-only ` — click to show` / `; click to show`
hints. Separators are the middle dot ` · ` and the em dash ` — `.

## JSON (schema_version 1)

New optional fields keep version 1; only a breaking change bumps it.
`walks` is always `s`, `w`, `b`. `today_walk` is the `t` family object;
older versions of `bob` omit it. `tier` and `label` are non-null exactly
when `attention` is true. An available `t` carries
`"counts": {"links": N, "cap": N, "excess": N}`. An available `s` carries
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
  }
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
b · Bank clear
```

The `●` takes the family's tier hue through the existing styler, honoring
`NO_COLOR` and non-TTY output. Calm lines are dim: `Review clear`,
`Today within limit`, `Lanes within limits`, `Bank clear`. An unavailable family prints
`? unavailable — <reason>`, dim.

## Conformance vectors

Rust tests in `tests/cli/walks.rs` run these verbatim; bob-ledger-tools'
JS tests do the same in a later phase. Goldens live in
`tests/fixtures/walks/`: `walks-clear.json`, `walks-all.json`, and
`walks-bank-unavailable.json` keep the older three-family shape as
compatibility inputs, and `walks-today-over.json` has all four families lit.

| Id  | Setup                                                               | Expected                                                                                 |
| --- | ------------------------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| S1  | ROTTEN 1                                                            | on, tier `rotten`, walk 1, commitments 0, `Review: 1 due · commitments done — ROTTEN first` |
| S2  | POST 1                                                              | on, tier `post`, walk 1, commitments 0, `Review: 1 due · commitments done — POST first`     |
| S3  | NEW 1, ROTTEN 1                                                     | on, tier `new`, walk 2, commitments 1, `Review: 2 due · 1 commitment — NEW first`           |
| S4  | PRE 1, NEXT 2                                                       | on, tier `pre`, `Review: 3 due · 3 commitments — PRE first`                                |
| S5  | TICKLER 2                                                           | on, tier `tickler`, label ends `TICKS first`                                               |
| S6  | ROTTEN 2, POST 1                                                    | on, tier `rotten`, walk 3, commitments 0, `Review: 3 due · commitments done — ROTTEN first` |
| S7  | nothing due                                                         | off, `tier`/`label` null, walk 0; human line `· Review clear`                              |
| T1  | no daily note, no Pomodoros section, or a `BOB_DAY_FILE` dated for another day | unavailable with a reason and no counts; no note is created |
| T2  | valid empty section, 9/10, 10/10                                    | off, excess 0                               |
| T3  | 11/10 → 12/10 → 10/10                                               | excess 1, then 2 with a new label, then off |
| T4  | cap 2, four links and a duplicate                                   | on, `Today: 4/2 links · 2 over limit`       |
| T5  | closed, exempt, struck, fenced, snoozed, and off-clock links, including an inherited clock | not counted; a snoozed forecast over the cap stays off |
| T6  | cap 2, three unresolved or prose links                              | on, excess 1, with no Today tasks           |
| T7  | same task keys through a cap-only change, a clock-only change, then midnight | each change re-reads the meter; the next day uses its own note |
| T8  | all four families lit, then only the link cap is raised             | only `t` clears; `s`, `w`, `b` are unchanged |
| W1  | PENDING 11, cap 10                                                  | on, `WIP 11/10`, excess 1                   |
| W2  | PENDING 10, cap 10                                                  | off, excess 0                               |
| W3  | a Today-linked `[/]` task                                           | not counted                                 |
| W4  | an unstamped (NEW) Ready task                                       | not in READY                                |
| W5  | a ROTTEN Ready task                                                 | not in READY                                |
| W6  | rows in `dash.md`                                                   | not counted                                 |
| W7  | future-scheduled, `#hide`, dependency-blocked, or `_templates` rows | not counted                                 |
| W8  | READY 101, cap 100                                                  | on, `READY 101/100`, excess 1               |
| W9  | PENDING 11, NEXT 22, plan.max_next 20                               | on, WIP 11/10 · NEXT 22/20, excess 3        |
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

W `excess` expectations are bob-only, because the walker footer renders no
`w` count.

## Related

- [Task freshness](freshness.md)
- [Plan budget, Today, and lanes](plan.md)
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
