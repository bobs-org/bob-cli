# REVIEW group conformance vectors (IR)

Shared fixture for `docs/freshness.md` §10 "REVIEW group (IR1–IR16)". The Rust
suite (`src/native/freshness/in_review_tests.rs`) is the source of truth.
The copy for bob-ledger-tools belongs, byte-for-byte, at
`plugins/bob-ledger-tools/scripts/fixtures/freshness_in_review/vectors.json`,
and both languages must pass every case.

`defaults` holds the clock (`today`, `now`, `timezone`) and the agent notes
every case can link. A note is its frontmatter fields, by vault path; a case's
own `notes` add to them, and can be mail notes too.

Each case has:

- `rows`: raw Markdown, so both languages also run their own link rules.
  `text` is the task line at `path` and 1-based `line`, and `children` are
  the lines right below it. The lines between rows are blank. `today: true`
  means today's Pomodoro ledger links the row.
- `config`: an optional Bob config document.
- `order`: the whole queue as `path:line` keys.
- `expect`: one entry per queued row. `tier` and `decide` are always there, and
  `base_tier` is there when it differs from `tier`. A REVIEW row adds `agent`
  (the JSON object of `bob freshness list`) and `words`: who waits, why, and for
  how long, with ` · ` between the parts.
- `counts`: the expected review counts, where a case pins them.
