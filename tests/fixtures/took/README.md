# Took eligibility vectors

`eligibility.json` is the shared Took task-eligibility contract. The Rust
harness in `src/native/capture/took/tests.rs` executes every case. The Obsidian
mirror must copy this file byte-for-byte to
`plugins/task-status-cycler/scripts/fixtures/took/eligibility.json` and run all
cases except those marked `rust_only`.

Each case is self-contained: `notes` maps vault-relative Markdown paths to
their staged text; `task_path` and `identity` identify the source; `day_path`
names the optional ledger; `today` and `now` pin the clock; `mode` selects the
open-close or already-Done path; and `expected` contains either the stable
refusal string or the eligibility facts. `staged_only` leaves named notes off
disk while keeping them in the snapshot.

Only the Rust resolver can prove `ambiguous-basename-is-unresolved`: it uses
the staged `SnapshotCloseVault` and the vault's note index to distinguish a
unique basename from an ambiguous one. The remaining vectors use explicit or
local links that the Obsidian mirror can resolve with its normal link API.
