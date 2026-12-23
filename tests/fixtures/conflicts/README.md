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
| `queue.json`    | a queued change that Bob could not safely apply                     |
| `undo.json`     | nothing open after an answer that can be taken back                 |
| `error.json`    | a failure, with exit code 1                                         |

`shared_fixtures_are_what_the_command_prints` in `tests/cli/conflicts.rs` makes all but the
last three with real syncs and compares them, after swapping IDs, times and paths for fixed
ones. `queue.json` and `undo.json` are written by hand until `bob conflicts` can print
them. A unit test in `src/native/conflicts/report.rs` reads every file with Bob's own
types.

After a deliberate change, rewrite the generated files and read the diff:

```bash
BOB_UPDATE_GOLDENS=1 cargo test --test cli conflicts::shared_fixtures
```
