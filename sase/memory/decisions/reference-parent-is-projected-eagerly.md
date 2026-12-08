---
keyword: A Reference's Parent Is Projected Eagerly From Its Reading Task
aliases:
  - reference lives where its reading task lives
  - residence rule
  - eager parent projection
  - bob ref reparent
  - parent follows the reading task
summary:
  "A v2 reference lives where its reading task lives: every Bob writer that moves
  the reading task updates the task, the managed embed, and frontmatter parent: in
  one write batch; reference-side parent changes go through bob ref reparent, and
  the scan is a loud backstop."
metadata:
  status: accepted
  decided: 2026-12-06
---

**Applies to.** bob-cli (the Rust task-move engine, `bob ref reparent`, and
`bob ref scan`), bob-plugins (the Ctrl+Shift+M mover and the reference-side
gestures), Bob Mac Capture's Bob Refs Change Parent card, and the Bob vault's
reference notes.

**Claim.** For every v2 reference, the reading task's residence, the managed
embed's target, and frontmatter `parent:` agree after every Bob write.

- Every writer that moves a reading task applies one shared residence rule and
  writes all three in one write batch: the Rust engine (`bob task move`, `-t`,
  capture moves and transfers, inbox routing, `bob task restore -d`) and its
  JavaScript twin (Ctrl+Shift+M, counted moves, plugin inbox routing). Shared
  golden vectors keep the two equal.
- Reference-side gestures (Ctrl+Shift+- on a ref note, the Ref Card Lives under
  row, a YAML `parent:` edit, Bob Refs Change Parent) are real reparents through
  `bob ref reparent`, which moves the reading task. They never write `parent:`
  alone on a task-owned note.
- Frontmatter-owned references (v1 closed trackers, legacy and zorg notes) keep
  `parent:` as their truth; reparenting them is a guarded `parent:` span edit.
- The scan stays the backstop for hand edits and reports every revert of a
  present, different `parent:` with the `bob ref reparent` command that would
  have honored it.

**Why.** Projecting `parent:` only at scan time broke both directions: a moved
task left `parent:` stale for hours, and a `parent:` edit was silently undone.
On 2026-12-06 a YAML edit of a ref note's parent (vault commit `f4c1096f9`) was
reverted five minutes later by the next Mac scan (`67dbc0015`) with no notice.
Most references (63%) have no live task, so the reference, not the task, is the
unit a reparent addresses.

Rejected alternatives:

- **Keep projection lazy (scan-only).** It leaves `parent:` stale after every
  move and keeps silent reverts.
- **Make the scan move the task to match an edited `parent:`.** A move from a
  device running an older plugin would look like a hand edit and be reverted.
- **Have Ctrl+Shift+M spawn `bob ref reparent`, or a bob planning subprocess.**
  It breaks unsaved buffers, one-step undo, and counted moves, and adds a
  versioned protocol and lock latency to an instant gesture. The JS twin plus
  shared vectors and the scan backstop bound drift.
- **A command-private rule.** Every other mover would keep producing stale
  parents.

Evidence: research report
`research:202612/ref_reparent_shared_residence_rule/ref_reparent_shared_residence_rule__final.md`
(§1 incident and library composition, §3 invariant, §6 risks); plan
`plan:202612/ref_reparent_residence_rule.md`; epic `bob-cli-vg`. bob-cli
`3fb73444` (residence rule and `tests/fixtures/ref_residence/vectors.json`),
`54e5f56f` and `4816230f` (`bob ref reparent`, archive transplant), `e0af0904`
(scan `parent_reverts`); bob-plugins `610d7fe1` (JS twin); `docs/task-move.md`,
`docs/ref.md`, and `docs/highlights-ref-sync.md`.

**Cost.** Two implementations of the rule (Rust and JavaScript) must stay equal
through the shared vector fixture. An older plugin build degrades to a stale
`parent:` the scan heals. The PDF marker's `parent` stays a birth hint the scan
refreshes. Nested destinations that the ref-task index does not recognize as a
residence get a warning and keep scan healing instead of an eager write.

**Reopens when.** Reading-task residence stops being the source of truth for v2
references, or the movers consolidate onto one engine so the twin and its vector
fixture can retire.

Links [[decisions/reference-renames-keep-identity]] (reparent keeps the same
identity fields) and [[decisions/task-move-never-advances-the-walk]] (the JS
twin keeps walk parking).
