# Block merge fixtures

Synthetic three-way merges for `src/native/vault_block_merge/`. Every note here is made
up; never copy text from a real vault.

A fixture is one `.txt` file. The first line says what it shows. Sections follow, each
opened by a `@@ name` line:

| Section        | Meaning                                                           |
| -------------- | ----------------------------------------------------------------- |
| `@@ base`      | the common ancestor                                               |
| `@@ local`     | this host's version                                               |
| `@@ remote`    | the version from `origin/master`                                  |
| `@@ merged`    | the expected note under the default policy                        |
| `@@ set aside` | one line per disagreement: side, kind, unit, title, and ID if any |
| `@@ refused`   | instead of the last two: part of the reason the note is refused   |

The default policy keeps the remote version of a conflict and puts local additions first.
Other tests swap the two sides of every fixture, and merge each version against an
unchanged one, which must come back byte for byte.

`vault_sync_merges_every_block_merge_fixture` in `tests/cli/vault_merge.rs` also runs every
fixture through one real sync between two clones, and checks the notes, the journal, and
the log against the same expected sections.

After a deliberate change, rewrite the expected sections and read the diff:

```bash
BOB_UPDATE_GOLDENS=1 cargo test --lib vault_block_merge::tests::fixtures_merge_as_written
```
