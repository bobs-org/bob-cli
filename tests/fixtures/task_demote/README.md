# Task-demote vectors

`vectors.json` is the single source of truth for how a task becomes a
requirement or a note again (`docs/task-demote.md`). bob-cli owns the file. A
behavior change edits the contract first, then the vectors, in one commit.

`demote_conformance_vectors_match_byte_for_byte` in
`src/native/task_demote/tests.rs` runs every case. It also checks what holds for
every demote: the row's note is written first and the task's old note last, only
changed notes are written, and no ID in the row's branch is used twice.

## Input

| Key | Meaning |
| --- | --- |
| `files` | The whole vault, by path |
| `task` | The task's locator |
| `into` | The locator given to `--into` |
| `row` | The `note:line` given to `--row`, one-based |
| `now` | The minute of the demote, `YYYY-MM-DDTHH:MM`. Without it, no birth minute is written |
| `question_type` | The task type that marks a question in `config.yml` |

Settings are those of a vault whose lanes are Todo, Next, In Progress, Done, and
Canceled.

## Expectation

A refusal has `ok: false`, `code`, `message`, and `merge_works`.

A plan has `ok: true` and:

| Key | Meaning |
| --- | --- |
| `files` | Every note the demote changes, byte for byte. A note that is not listed must not change |
| `home` | Where the task went. `owner` is null outside every task, and `depth` is null for a note |
| `requirements`, `notes` | What came along |
| `dropped` | Each removed field, in report order |
| `links_kept` | Links to the row and to rows under it |
| `owner_notes_filed` | Notes of the chosen task that moved into its drawer |
| `renamed_block_ids`, `repaired_files` | As split reports them |

A count of zero and an empty list are left out.

## Cases

| Cases | Pin |
| --- | --- |
| DM01–DM20 | Where the task goes |
| DM21–DM31 | What happens to each part of it, within one note |
| DM32–DM35 | Another note |
| DM36–DM66 | Refusals, and links that are none |
| DM67 | Generated mentions follow the new owner |
| DM68 | The Agent Log refusal |

A row's words are never made up: each expectation was read against the contract
before it was pinned.
