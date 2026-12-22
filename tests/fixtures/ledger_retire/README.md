# Ledger retirement vectors

`vectors.json` pins what happens to closed tasks' links in today's
`## Pomodoros` section. bob-cli is the source of truth: the Rust harness in
`src/native/task_complete/tests/retirement_tests.rs` runs every case through
`retire_completed_links`. The `task-status-cycler` plugin in bob-plugins
applies the same rules inside a `Ctrl+Enter` close. It must copy this file
byte-for-byte to
`plugins/task-status-cycler/scripts/fixtures/ledger_retire/vectors.json` and
run every case.

Each case is self-contained. `closed` lists the tasks the operation closed.
`links` maps each link target in the text to its note and task status, where
`x` is Done and an empty `target` is a link into the day itself, at `day_path`.
`day` is the text before the close and `expected` is the text after it.

`rust_only` gives the reason where the plugin deliberately does less than bob.
There `expected` is bob's result only, and the plugin pins its own result in
`scripts/test-task-status-cycler-today-links.cjs`. `bob task reconcile` applies
the rest later.

The vectors stop before Pomodoro names are agreed with the links they hold.
