# Task TODO vectors

These files are the single source of truth for the TODO detector in bob-cli
(`src/native/task_todos.rs`, contract `docs/task-todos.md`). Bob-cli owns them and
every plugin twin copies them byte for byte. A behavior change edits the contract
and these fixtures together. Add new cases at the end; IDs never renumber.

Each file has `schema_version` (currently `1`), `contract`, and `cases[]`. Every
case has an `id`.

## `vectors.json` (`TT1`–`TT41`)

- `source_lines`: joined with `\n` plus a trailing newline. `{"repeat": text,
  "times": n}` stands for `n` copies of one line. Optional `eol: "crlf"` joins
  with `\r\n`. Optional `global_filter` (default `#task`) and `gmail_folder`
  (default `mail`).
- `expect.tasks[]`: every task in the note, in document order, with its one-based
  `line`, `block_id` (or `null`), `count`, `items[]`, and `faded[]` (markers in a
  closed task, which never count).
- An item has `kind`, one-based `line`, `header`, `header_span`, `body_span`,
  `paint_spans[]`, and `excerpt`. Spans are half-open UTF-8 byte ranges in the raw
  line, without its line ending.

## `card.json` (`TC1`–`TC25`)

- Input: `gesture` (`arm`, `reopen`, `split`, `carry`, `promote`), `armed_count`
  (every task the write arms), and `tasks[]` (only those with TODOs: `path`,
  `title`, `count`).
- `expect`: `title`, `subtitle`, `consequence`, and the `keep` and `confirm`
  labels, or `null` when there is nothing to ask.

## `arming.json` (`TR1`–`TR28`)

- `before` and `after`: whole notes by path, as source lines.
- `targets[]`: which task is which across the write, as `{before, after}` pairs of
  `{path, line}`. A `null` `before` is a new task. The case supplies the pairing;
  it does not test how a writer finds it.
- `expect`: `ask`, `armed_count`, `total` markers, and `tasks[]`: every newly armed
  task in target order, with its `count`, zero included.
