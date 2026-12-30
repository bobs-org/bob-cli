# Task link mark fixtures

The marks that a row about one task wears, shared by bob-cli
(`src/native/task_link_marks`) and bob-plugins (`bob-ledger-tools`). The contract is
`docs/task-link-marks.md`, "In the capture panel". Bob-cli owns these files. Add new
cases at the end; IDs never renumber.

## `catalog.json`

Every mark that Obsidian draws beside a Task Link in the daily note, in draw order.

- `kind`, `order`, `place`: as in the JSON that Bob sends.
- `host`: the CSS class of the plugin's element.
- `renderers`: the plugin source file that draws it in each view, or `null`.
- `surfaces`: for `agenda`, `previews` and `pickers`, a `draw` of `drawn`, `later` or
  `no`. `drawn` says what the client draws it `from` (`marks`, another field, or
  `walks`) and can limit the `rows`. `later` and `no` need a `reason`.

## `vectors.json`

- `defaults`: the clock, time zone, settings, task and row of a case that names none.
- `notes`: whole notes by path.
- `expect`: the `winner` (the agent note's path, or `null`), its `state` (`requested` for
  a task that waits for dispatch), and the exact `marks`.
- `TR`, `TP` and `TM` cases carry the numbers of the plugin's own tests for "Task link
  agent marks". `MK` cases cover the other marks and the row rules.
- `walks_defaults` and `walks_cases`: the clock and daily note, then whole vaults with
  the exact `link_marks` that `bob walks` reports for that day's ledger. `WK` cases cover
  🔓 and 🔑, with the FL, FC and FT rows of `docs/frees-marks.md` they come from.
