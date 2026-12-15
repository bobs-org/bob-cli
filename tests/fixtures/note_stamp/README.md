# Note-stamp vectors

`vectors.json` is the single source of truth for the shared note-stamp
grammar in bob-cli (`src/native/note_stamp.rs`). Record notes, capture, and
split all use these bytes. bob-plugins copies the file byte for byte; a
behavior change edits bob-cli first.

Cases are `{id, op, input, expect}` with `op` of `stamp`, `strip`, or
`gate`, plus `owner` cases shaped `{id, op, doc, line, expect}`. Stamp and
gate cases may set `signer`; they share the fixture `minute` unless a case
overrides it.

Covered:

- a plain body
- both date-colon forms (`YYYY-MM-DD:` and `YYYY-MM-DD HH:MM:`)
- an unsigned canonical lead
- a signed canonical lead
- an invalid calendar date
- a malformed interior
- multibyte text beside the dash

`strip` removes only a canonical lead, signed or not. Date-colon leads,
malformed stamps, and plain text stay.

## Birth-minute gate

`gate` cases run `stamp_task_note_text` (Rust) and `stampTaskNoteText`
(plugins): a note filed on an existing task, whose owning task line is
`task`. Each runner reads the task's birth minute with its own
`task_instants` resolver (`tests/fixtures/task_instants/`), so only a valid
`created_at` counts. A case without `task` has no owning task. Covered:

- the birth minute itself (unstamped), the next and the previous minute
- a legacy task without `created_at`
- the same clock time on the previous day
- a date-colon backdate and a canonical lead in the birth minute
- an agent signer in the birth minute (signed as usual)
- a mismatched, misplaced, or recurring companion (all stamped)
- a real-midnight birth (`T00:00` is a minute, not "no time")
- a closed task (its birth minute still counts)

The rule that a note written with its task (the same capture draft, or
the `o` / `O` scaffold that opened right after its task) is never stamped
sits in the callers, before this gate, so it also holds across a minute
rollover and on agent runs. Capture and plugin tests cover it.

`owner` cases pin how a note line in `doc` finds its task: `expect` is the
0-based owning task line, or `null`. A note under a requirement belongs to
the requirement's task, even when the requirement carries its own birth
minute (`NS37`): the gate still reads the task's `created_at`. A note in a
`^prj` note's `## Notes` belongs to the `^prj` line; a note under a nested
task belongs to that task. Only the
plugins resolve an owner from a note's line (the `o` / `O` note scaffold),
so only they run these cases; capture names its owner by the block ID or
task ref it targets.

## Shape

- `schema_version`: currently `1`.
- `minute`: the write minute stamp cases use unless overridden.
- `cases[]`: `id`, `op` (`stamp`, `strip`, `gate`, or `owner`), `input`,
  `expect`, optional `signer`, optional `minute`; `gate` cases add optional
  `task`; `owner` cases carry `doc` (lines), `line`, and `expect` (a line
  index or `null`) instead of `input`.
