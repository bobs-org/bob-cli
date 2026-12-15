# Requirement birth-minute vectors

`vectors.json` is the single source of truth for the requirement
`created_at` contract in `docs/task-instants.md` §Requirements: the req-mode
resolver, placer, and remover, the semantic req text, the effective birth
minute over the req forest, and the write gate. bob-cli runs every case in
`src/native/req_instants/tests.rs`. bob-plugins copies the file byte for
byte for its JavaScript twins; a behavior change edits bob-cli first.

## Shape

- `schema_version`: currently `1`.
- `contract`: the contract section this file pins.
- `cases[]`: each has an `id`, an `op`, and a `title`, plus:
  - `resolve` (`RI*`): `input` line and `expect`
    `{minute: "YYYY-MM-DDTHH:MM"|null, issue: code|null}`. A line that is
    not req-shaped reports any occurrence as `req_time_misplaced`.
  - `place` (`RP*`): `minute`, `input`, and `expect`
    `{line, refused: code|null}`. A refusal returns the input unchanged.
    `changed` is true exactly when `expect.line` differs from `input`.
  - `remove` (`RR*`): `input` and `expect`, the output line.
  - `key_text` (`RK*`): `input`, a req's node text (checkbox and trailing
    `^anchor` already removed), and `expect`, the semantic req text.
  - `forest` (`RF*`): `source_lines` (joined with `\n` plus a trailing
    newline; `eol: "crlf"` joins with `\r\n`) and `expect.nodes[]` in
    forest order, each `{line, depth, created_at, effective, key_text}`:
    `line` is 1-based, `created_at` is the node's valid minute or `null`,
    `effective` is its effective birth minute (its own field, else its
    structural parent's, ending at the owner task's valid `created_at`),
    and `key_text` is the semantic req text of the node.
  - `gate` (`RG*`): `source_lines`, `parent` (the 1-based line of the new
    head's structural parent: the owner task or a req), `head` (the new
    head line, optionally followed by the subtree the same gesture
    writes), `minute` (the gesture minute M), optional
    `in_creation_session` (default `false`), and `expect`, the gated
    head. A runner finds the parent's owner, reads its valid `created_at`
    and whether it is recurring, resolves R (the parent's effective birth
    minute), and calls the gate.

Every minute is a strict `YYYY-MM-DDTHH:MM`.

## Coverage

- Resolve, valid: a trailing field; a field before a trailing `^anchor`;
  real midnight `T00:00`; zero spaces after `::`; ASCII-space padding;
  trailing whitespace; depth 3; a numbered list marker; `#taskbar` (not the
  filter token); dropped and carried (`[>]`) reqs; a note-stamp lead; emoji
  and accents; a CRLF line ending; a plain req (absent, no issue); a field
  inside inline code (masked: absent, no issue).
- Resolve, issues: the paren form, an uppercase key, a space before `::`, a
  space for `T`, seconds, a date alone, an impossible date, and a value
  straddling inline code (`req_time_malformed`); two fields, a paren copy,
  and duplicates beside `created` (`req_time_duplicate`); text, two
  anchors, a glued anchor, or inline code after the field, a field after a
  `^anchor`, a quoted line, a `#task` line, and a note bullet
  (`req_time_misplaced`); a `created` date (`req_time_with_created`); a
  `closed_at` (`req_time_with_closed_at`).
- Place: appending; before an anchor; dropping trailing whitespace; an
  already placed field (no change); replacing a minute; moving a field from
  after the anchor or from mid-text; collapsing duplicates; normalizing a
  paren copy; midnight; a field in inline code staying; a carried stub; a
  note-stamp lead; a numbered marker; emoji; LF and CRLF endings kept;
  refusals beside `created` or `closed_at`, on a `#task` line, a note
  bullet, a quoted line, a field straddling inline code, and another key
  case.
- Remove: a trailing field; a field before the anchor; a no-op; duplicates
  with their whitespace; a field in inline code (untouched); CRLF kept.
- Key text: the pinned order (anchor, then field, then note lead), signed
  leads, date-colon leads (kept), a carried stub link, and invalid fields
  (malformed, misplaced, beside `created`, duplicated, in inline code),
  which stay.
- Forest: born-with-the-task, added-later, and later nested reqs;
  inheritance through plain children; inline code, fences, and quotes;
  a legacy owner; invalid fields inheriting; a CRLF note; the depth 16/17
  (`MAX_REQ_DEPTH`) boundary, where a req past the bound still reads its
  minute; a nested `#task` as its own reference; a recurring owner; the
  semantic text of an anchored, stamped, note-led req.
- Gate: the owner's exact minute (plain), the next and previous minute
  (stamped), the same clock time on another day (stamped), an unknown or
  invalid owner minute (stamped), the creation session (plain), a
  recurring owner (plain), real midnight (plain), a closed owner's birth
  minute (plain); under a stamped req at its minute (plain) and later
  (stamped); under a plain child of a stamped req, where the stamped
  ancestor's minute is R; an invalid parent field (R is the owner's);
  only the subtree root stamped; an anchored head; an indented head; a
  CRLF head and subtree; emoji; a head that already carries a valid or
  malformed field, a second pass, and a `#task` head (bytes kept).

bob-cli also checks properties over these cases: every non-refused
placement resolves with its minute, and placing, removing, or gating a
second time changes nothing; a placed field never changes the req's row
key; and the line-level resolver agrees with the forest on every req.
