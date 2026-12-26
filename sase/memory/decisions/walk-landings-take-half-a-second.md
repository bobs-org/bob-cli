---
keyword: Walk Landings Take Half A Second
aliases:
  - walk landing speed target
  - review walk speed budget
summary:
  After a review answer, the next note shows within 0.5 s (median) and 1 s (worst)
  of the answer's notice, with five tabs open; background refreshes wait for the
  landing, and a miss gets a follow-up bead.
metadata:
  status: accepted
  decided: 2026-12-26
---

*Accepted · project*

**Applies to.** bob-plugins: a review answer that leads to another note
([[decisions:answering-advances-the-walk]]), and any refresh, card, mark, or report
read in bob-ledger-tools or bob-navigation-hotkeys that a note write or a tab switch
can start.

**Claim.**

1. **Target.** From the answer's notice to the next note on screen: median under
   0.5 s and worst under 1 s, with five tabs open on a copy of the real vault.
2. **The landing goes first.** Between the write and the landing, no ordinary refresh
   lane runs, no card repaints, and no `bob` process starts. The queued work runs
   right after.
3. **Work follows change.** A tab switch rereads a report only when a write, a
   failure, or its age calls for it. An identical report repaints nothing. A property
   card in a hidden tab waits until that tab is shown.
4. **Counts guard it, times judge it.** `scripts/test-walk-landing-performance.cjs`
   checks claims 2 and 3 on every `npm test`. `npm run profile:obsidian -- --landings
   10` on athena measures claim 1, and `reviewWalk.timings()` shows real landings on
   the Mac.
5. **A miss gets a follow-up bead.** It does not widen or block the change that
   found it.

**Why.** In Bryan's recording, one Alt+P answer took about 10 s to open the next
note. Obsidian was repainting every card in every open tab, and the next note waited
in line. Measured on athena, twenty landings per build:

| | Before (`fb6fde07`) | After |
| --- | ---: | ---: |
| Notice to next note, median / worst | 3.01 s / 3.84 s | 0.51 s / 0.73 s |
| `bob` processes per landing, median | 14 | 4 |
| Updates to hidden editors, median | 476 | 96 |

The worst landing meets the target. The median misses it by about 0.01 s, and the
largest cost left is one vault-wide freshness rebuild, about 0.14 s of each landing.

Rejected alternatives:

- **Median under 1 s and worst under 2 s.** It is easier to pass, and it hides small
  slowdowns.
- **A time limit in the test suite.** Counts are steadier than times on a shared
  machine.
- **Dropping the save before a switch.** That save stops one note's text from
  overwriting another, and landings with it took about 0.3 s.

**Cost.** New refresh work must go through the burst lanes so that a landing can hold
it. After an edit, a card shows its old count for a second or two. Each timed check
needs a real Obsidian run on athena.

**Reopens when.** Timings from Bryan's own walks on the Mac miss the target, above all
in a session left open overnight, or the vault or the usual number of tabs grows a lot.

Evidence: `plan:202612/review_walk_landing_speed_1.md` with reviewer decisions
`speed_target = half_second` and `record_speed_budget = yes`; epic `bob-cli-17p.1`;
bob-plugins `57a858ab` (hold), `7b5b7d40` and `9166f618` (quiet reports), `6eae5713`
(visible tabs only); measurements `file:explicit:b64de53c9d76c661279916fa`; report
`file:explicit:945592abaeeb2013faa8fbf8`; method in
`docs/develop/plugins/profiler.md`, mounted from bob-plugins.
