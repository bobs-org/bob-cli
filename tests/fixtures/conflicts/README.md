# Conflict list fixtures

What `bob conflicts -f json` prints, for the clients that show it
([contract](../../../docs/conflicts.md#json)). Obsidian and Bob Mac Capture test against
copies of these files. Everything in them is made up; never add text from a real vault.

| File            | Shows                                                               |
| --------------- | ------------------------------------------------------------------- |
| `zero.json`     | nothing open, sync healthy                                          |
| `halted.json`   | sync stopped, with nothing open                                     |
| `task.json`     | a lost task that a note still links to                              |
| `edit.json`     | both sides changed one task                                         |
| `deletion.json` | one side deleted a task that the other side changed                 |
| `file.json`     | two versions of a file that Bob does not merge                      |
| `removed.json`  | `task.json` with `-r`, so with Recently removed                     |
| `queue.json`    | a queued change that could not be made, and now can be tried again  |
| `undo.json`     | nothing open after an answer that can be taken back                 |
| `error.json`    | a failure, with exit code 1                                         |

`answers/` has what `bob conflicts resolve` and `bob conflicts undo` print with `-f json`
([contract](../../../docs/conflicts.md#answer-json)), all about the conflict in `edit.json`:

| File                    | Shows                                                       |
| ----------------------- | ----------------------------------------------------------- |
| `answers/preview.json`  | `resolve -c restore -d`: what it would do, nothing written  |
| `answers/resolved.json` | the same answer given, with the receipt that takes it back  |
| `answers/stale.json`    | an answer to a list that has changed since, with exit code 3 |
| `answers/undone.json`   | that answer taken back                                      |

Real syncs and answers make every file but one, and compare it after swapping IDs, times and
paths for fixed ones: `shared_fixtures_are_what_the_command_prints` in
`tests/cli/conflicts.rs`, `shared_fixtures_are_what_the_commands_print` in
`tests/cli/conflict_answers.rs`, and `shared_fixtures_are_what_the_command_lists` in
`tests/cli/note_queue.rs`. `error.json` is written by hand. A unit test in
`src/native/conflicts/report.rs` reads every list with Bob's own types.

After a deliberate change, rewrite the generated files and read the diff:

```bash
BOB_UPDATE_GOLDENS=1 cargo test --test cli shared_fixtures_are_what_the_command
```
