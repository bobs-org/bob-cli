---
keyword: Capture Panel Leans Toward Obsidian's Task Marks
summary: >-
  Daily Task Link marks in Obsidian default to appearing in Bob Mac Capture too,
  computed by Bob in `marks` in the same order and shape unless `catalog.json`
  records a surface exception.
aliases:
  - capture task link marks
  - capture panel mark parity
  - task link marks catalog
metadata:
  status: accepted
  decided: 2026-12-30
---

**Applies to.** Every task row in Bob Mac Capture (agenda, capture previews, task
pickers, and any future capture-panel surface), bob-cli's `src/native/task_link_marks`
and capture/walks JSON reports, and bob-plugins' `bob-ledger-tools` daily Task Link
renderers.

**Claim.**

1. **Start from parity with Obsidian.** When Obsidian shows a mark beside a link to a
   task in a daily note, start from the assumption that the capture panel shows it too,
   with the same meaning, draw order, and shape.
2. **Bob computes it; the app only draws.** Bob derives every panel mark from its own
   facts and sends it in the shared `marks` payload (or `link_marks` on `bob walks` for
   whole-vault marks). Bob Mac Capture renders what it receives and never infers mark
   meaning on its own, following [[decisions:mac-capture-is-a-thin-client]].
3. **Exceptions are explicit and recorded in the catalog.** Omitting or deferring a mark
   on a surface is fine when computing it would violate a keystroke latency budget under
   [[decisions:capture-keystrokes-have-latency-budgets]], crowd the row, or mean nothing
   on that surface. Record the decision (`drawn`, `later`, or `no`) and its reason for
   every surface (`agenda`, `previews`, `pickers`) in
   `tests/fixtures/task_link_marks/catalog.json`.

**Why.** Without a default direction and a shared catalog, each new Obsidian task-link
mark silently falls behind in the capture panel and later requires a separate follow-up
request, while planners adding new panel surfaces have no standing baseline for which
marks belong on a row. Putting the rule in both the catalog test (which catches new
Obsidian renderers) and the decisions roster (which reaches planners before code is
written) keeps both sides aligned without forcing unsuitable marks onto keystroke lanes.
Rejected alternatives:

- **Opt-in per mark by separate request.** Leaves capture rows missing agent, TODO, and
  clock context until Bryan notices and files another request for each mark.
- **Unconditional mirroring on every surface.** Whole-vault marks such as unblocked and
  frees, or body-reading TODO counts on picker rows, would blow keystroke latency
  budgets or add noise where no Pomodoro or schedule context exists.
- **Letting Bob Mac Capture derive marks from raw text or vault reads.** Breaks
  [[decisions:mac-capture-is-a-thin-client]] and splits rule ownership across Rust,
  JavaScript, and Swift.
- **Catalog test alone, with no decision record.** Catches new Obsidian widgets in
  `bob-plugins`, but would not reach planners designing new capture-panel surfaces in
  `bob-cli` or `bob-mac-capture`.

**Cost.** Every daily Task Link mark now has a second home in bob-cli (or an explicit
surface rationale in `catalog.json`), shared conformance fixtures (`catalog.json` and
`vectors.json`) copied across `bob-cli` and `bob-plugins`, and a plugin test that fails
until new daily Task Link renderers are classified.

**Evidence.** Epic plan `plan:202612/capture_panel_task_marks.md` (bead `bob-cli-1ax.1`,
sponsored by `bob-cli-1ax`, `record_direction = yes`); core commit `c7e905110`
(`feat(capture): send Obsidian's task marks with the agenda`, bead `bob-cli-1ax.1.1`);
contract `docs/task-link-marks.md` ("In the capture panel"); shared fixtures
`tests/fixtures/task_link_marks/catalog.json` and `vectors.json`; parity and widget
discovery tests in `bob-plugins` (`scripts/test-ledger-tools-task-link-marks-parity.cjs`,
bead `bob-cli-1ax.1.5`).

**Reopens when.** Marks crowd capture-panel rows enough that parity hurts scannability,
or Bob Mac Capture stops being a thin client of Bob.

Builds on [[decisions:mac-capture-is-a-thin-client]],
[[decisions:idle-capture-shows-ledger-agenda]],
[[decisions:idle-capture-mirrors-walk-attention]], and
[[decisions:capture-keystrokes-have-latency-budgets]].
