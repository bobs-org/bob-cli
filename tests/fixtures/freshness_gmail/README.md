# GMAIL review group conformance vectors (GM)

Shared fixture for `docs/freshness.md` §10 "GMAIL review group
(GM1–GM18)". The Rust suite (`src/native/freshness/mail_tests.rs`) is the
source of truth. bob-ledger-tools copies this file byte-for-byte to
`plugins/bob-ledger-tools/scripts/fixtures/freshness_gmail/vectors.json`.
Both languages run every case.

`defaults` holds the clock (`today`, `now`, `timezone`) and the mail notes
every case can link. A note is its frontmatter fields, by vault path; a
case's own `notes` add to them.

Each case has:

- `rows`: raw Markdown, so both languages also run their own wire rule.
  `text` is the task line at `path` and 1-based `line`, and `children` are
  the lines right below it. The lines between rows are blank. `today: true`
  means today's Pomodoro ledger links the row.
- `config`: an optional `freshness:` YAML document.
- `order`: the whole queue as `path:line` keys.
- `expect`: one entry per queued row. `tier` and `decide` are always there;
  a GMAIL row adds `base_tier`, `mail` (the JSON object of
  `bob freshness list`), and `words`, its reason with ` · ` between parts.
- `counts`: the expected review counts, where a case pins them.
