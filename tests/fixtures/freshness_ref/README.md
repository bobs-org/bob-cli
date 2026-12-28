# REF group conformance vectors (RF)

Shared fixture for `docs/freshness.md` §10 "REF group (RF1–RF14)". The Rust
suite (`src/native/freshness/reading_tests.rs`) is the source of truth.
The copy for bob-ledger-tools belongs, byte-for-byte, at
`plugins/bob-ledger-tools/scripts/fixtures/freshness_ref/vectors.json`,
and both languages must pass every case.

`defaults` holds the clock (`today`, `now`, `timezone`) and the agent and mail
notes every case can link. A note is its frontmatter fields, by vault path; a
case's own `notes` add to them.

Each case has:

- `rows`: raw Markdown, so both languages also run their own tag, link, and
  block-ID rules. `text` is the task line at `path` and 1-based `line`. The
  lines between rows are blank. `today: true` means today's Pomodoro ledger
  links the row, and `snoozed: true` means today's `## Snoozed` section holds
  it until 15:30.
- `config`: an optional Bob config document.
- `order`: the whole queue as `path:line` keys. A row that is not listed is not
  in the walk.
- `expect`: one entry per queued row. `tier` and `decide` are always there, and
  `base_tier` is there when it differs from `tier`.
- `counts`: the expected review counts, where a case pins them.

REF only regroups. Run every case with the REF overlay off as well: the rows,
`walk`, dates, state counts, and `decide` must match, and each REF row must be
back in its `base_tier`.
