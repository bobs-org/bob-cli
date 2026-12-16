# Task close-field vectors

`vectors.json` pins the bytes of the three close-field engines: Rust
`task_close_fields`, the cycler twin, and the navigation twin. bob-plugins
owns the file at
`plugins/task-status-cycler/scripts/fixtures/task_close_fields/vectors.json`;
this copy must stay byte-identical. A behavior change edits both together.

Rust families map onto the fixture as:

- `set_close(Done)` = `set_reappend.x`
- `set_close(Cancelled)` = `set_upsert["-"]` on lines that already carry
  `[completion::` (the yl / unclosed-completion cases)
- `clear_close` = `clear["x-"]`

JS Cancelled upsert trims end-of-line trailing whitespace and collapses a
wide gap before `^id` to one space. Rust Cancelled upsert keeps both. The
shared-vector loader therefore compares Cancelled upsert only when the
input already has a `[completion::` prefix.

`clear["-"]` is the plugin clear: it always tidies the tail. Rust
`clear_close_status(Cancelled)` leaves trailing whitespace when no
cancelled field was present. Those spacing differences stay family-local;
do not harmonize them without a vault-wide migration.

`dispatcher` and `cancel_batch` are plugin-only. Minute cases with
placement `reappend` + status `x`, or placement `upsert` + status `-`,
are the Rust close-minute family.
