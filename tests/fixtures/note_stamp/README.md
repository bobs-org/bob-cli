# Note-stamp vectors

`vectors.json` is the single source of truth for the shared note-stamp
grammar in bob-cli (`src/native/note_stamp.rs`). Record notes, capture, and
split all use these bytes. bob-plugins copies the file byte for byte; a
behavior change edits bob-cli first.

Cases are `{id, op, input, expect}` with `op` of `stamp` or `strip`. Stamp
cases may set `signer`; they share the fixture `minute` unless a case
overrides it.

Covered:

- a plain body
- both date-colon forms (`YYYY-MM-DD:` and `YYYY-MM-DD HH:MM:`)
- an unsigned canonical lead
- a signed canonical lead
- an invalid calendar date
- a malformed interior
- multibyte text beside the dash

`strip` removes only a canonical lead, signed or not. Date-colon leads,
malformed stamps, and plain text stay.

## Shape

- `schema_version`: currently `1`.
- `minute`: the write minute stamp cases use unless overridden.
- `cases[]`: `id`, `op` (`stamp` or `strip`), `input`, `expect`, optional
  `signer`, optional `minute`.
