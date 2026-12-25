# Task settle vectors

`vectors.json` is a versioned golden contract for the pure note-local settle
pass. Each text value stores logical lines, a line ending (`\n` or `\r\n`),
and whether the final line ending is present. Expected line maps use zero-based
physical line indices; removed lines are omitted. `warning_codes` lists the
grouping warnings in order. The cases cover status destinations and badge
refresh, future local schedules and their boundaries, note eligibility,
newline preservation, both lane layouts, and every `GroupingSkipCode`.

A case can say what the engine is told besides the note:

| Key      | Values                                | Without it                               |
| -------- | ------------------------------------- | ---------------------------------------- |
| `layout` | `keep`, `split`, `joined`             | `keep`: each container keeps its layout  |
| `agents` | per block ID, whether an agent waits: `waiting`, `not_waiting`, `unknown` | every answer is `unknown` |

An engine that runs the vectors must also check that `keep` changes nothing.
Convert each input to `split`, then to `joined`, and settle each result again
with `keep` and the same `agents`. The bytes must stay the same.

The input of the `joined_engine_…` cases is real output of a bob that knew only
the joined layout (`5284715`), run on a split note. The same text is in
`tests/fixtures/task_status_groups/split.regrouped-by-joined-engine.md`.

Update bob-cli first, then copy: this directory is canonical. Keep
`plugins/bob-ledger-tools/scripts/fixtures/task_settle/` byte-identical by
copying these files after any change; never edit the plugin copy directly.
