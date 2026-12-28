# Requirement vectors

`vectors.json` is the single source of truth for the recursive requirement
recognizer in bob-cli (`src/native/task_reqs.rs`, contract
`docs/task-requirements.md` §1–§2). Its cases are `RQ1`–`RQ32`, covering:

- every positive and negative position (notes, drawers, managed lines, logs,
  notebook-adjacent rows, fences inside list items, quotes, pasted checklists);
- depth up to 5, mixed tab and space indentation, and the `MAX_REQ_DEPTH`
  (16) bound;
- nested `#task` ownership boundaries;
- every mark (`[ ]`, `[-]`, `[>]`, `[x]`/`[X]`, unknown) under open, done,
  and cancelled owners;
- excluded descendants under dropped and carried ancestors;
- a hand-ticked `[x]` intermediate with pending descendants;
- duplicate texts in different branches, which must give distinct row keys;
- trailing `^anchor` capture and clean text;
- whole-token `#task` matching (`#tasks` and `#taskbar` are not tasks).
- bold drawer headers that keep their checkbox children out of reqs.
- checkboxes below direct Gmail wires, which remain ordinary checklists.
- a checkbox nested under a REOPEN LOG entry, which is not a req.
- a checkbox in an Agent Log entry or its logged `sase` block (`RQ32`).
- a link-only mail bullet under a req, which is a wire rather than a req note.
- semantic row keys (`RQ26`–`RQ28`): a req converted from a stamped note, a
  plain and an anchored req, and duplicate titles (one behind a note stamp)
  each key by one semantic text, so close card and carry agree.
- Fenced examples (`RQ29`–`RQ31`) cannot contribute tasks, parents, notes,
  or requirements. Nested fences stay in their requirement's source range.
  An unclosed child stops before the next task at the owner's indentation.

Bob-cli owns this file; the Obsidian twins copy it byte for byte. A behavior
change edits the contract and this fixture together.

## Shape

- `schema_version`: currently `1`.
- `contract`: the contract section this file pins.
- `max_depth`: mirrors `MAX_REQ_DEPTH`; writers refuse deeper reqs as
  `req_depth`.
- `cases[]`: `id`, `title`, `source_lines` (joined with `\n` plus a trailing
  newline), and `expect`.
- `expect.nodes[]` (forest order: owner line, then document order):
  `line`, `depth`, `parent`, `owner` (all 1-based; `parent` is `null` at
  depth 1), `mark` (`open`, `dropped`, `carried`, `legacy-met`, `unknown`),
  `state` (`pending`, `met`, `moot`, `dropped`, `carried`, `excluded`),
  `text` (checkbox and trailing `^anchor` removed), `anchor` (or `null`),
  `path` (dotted 1-based sibling ordinals), `subtree_end` (1-based,
  inclusive), `notes` (1-based inclusive ranges of directly attached note
  lines), `excluded_by`/`excluded_because` (only when excluded),
  `depth_exceeded` (only when true).
- `expect.probes[]` (optional): `line` (1-based) with the expected
  `owner` (1-based, or `null`) and `is_req`.
- `expect.assert_distinct_keys` (optional): every node row key (built with
  `owner_key`) must be distinct and shaped
  `<owner_key>/req/<path>~<8 hex>`.
- `expect.row_keys[]` (optional, with `owner_key`): `line` (1-based),
  `key_text` (the semantic req text, `task_reqs::req_key_text`: the node
  `text` without a valid req birth minute and then a canonical note-stamp
  lead; the field cases live in `tests/fixtures/req_instants/`), and the
  exact `key`
  (`<owner_key>/req/<path>~<first 8 hex of sha256(key_text)>`). bob-cli also
  round-trips each keyed req close card → carry with that key and checks
  that a one-minute owner edit still refuses as `req_close_stale`.

# Layout and writer vectors

`layout.json` (`RL1`–`RL117`) and `writes.json` (`RW1`–`RW124`) pin the task
block layout module (`src/native/task_block_layout.rs`, contract
`docs/task-requirements.md` §3). bob-cli owns both files; each plugin copies
them byte for byte after updating bob-cli first. A behavior change edits the
contract and these fixtures together. Source notes are `source_lines` joined
with `\n` plus a trailing newline (`eol: "crlf"` joins with `\r\n`), and every
line number is 1-based. `RL53`–`RL61` and `RW54`–`RW57` pin a req-owning
`^prj` task's `## Notes` home (slots, tidy, note homes, first-req scoop,
req→note, CRLF); `RL61` also proves a bold `**Notes**` drawer is reused.
`RL62`–`RL63` pin the `^prj` `## Notes` home before its first requirement.
`RL64`–`RL65` and `RW69` pin Gmail wire preservation through layout checks,
tidy, and the first-req scoop; `RL65` also covers the managed REOPEN LOG.
`RL66`–`RL70` pin the authored insertion slot before a drawer, including
drifted notes and a pinned Gmail wire. `RL71`–`RL73` pin `NOTES`-first
ordering and authored placement on zero-req tasks. `RL74` keeps a nested
note subtree ahead of a drawer without consuming the blank line before it;
`RL75` pins tidy's whole-subtree ordering while the Gmail wire stays in its
original direct-child slot.
`RL76`–`RL88` pin the SASE zone: the `sase-block` slot after the managed
links, the first-req slot after the SASE block, the out-of-zone violation
for a block after a req, tidy's move of the block ahead of the reqs, the
unchanged loose note home on a zero-req task with a block, opener
canonicalization, empty hostless omission, empty named-machine keep, and
invalid extra-info identity.
`RL89`–`RL104` pin the answer zone: the `answer` slot, the link, req, and
SASE slots below an answer, its drift and `duplicate_answer` violations,
tidy moving it with its details and never filing it into `NOTES`, and the
loose note home below it.
`RL105`–`RL109` pin Bob's warning rows: no violation and no tidy with one
direct row, tidy filing loose notes around them, a warning keeping its slot in
a reorder, and the loose note home below one.
`RL110`–`RL117` pin the Agent Log as the last child: the `log`, `agent-log`,
`drawer`, and `sase-block` slots around one, a log below it out of zone, and
tidy moving it last with its details and logged blocks.
`RW35`, `RW58`–`RW68`, and `RW94`–`RW99` pin the Ctrl+] drawer lift: any
recognized drawer entry becomes a req, a drawer the gesture empties loses its
header, and the lifted entry stops at the drawer boundary and at any nonblank
non-list line at or shallower than its own indent (headings, column-0 prose,
horizontal rules, and same-indent prose inside the drawer), while preserving
internal blank lines in nested subtrees and CRLF line endings.
`RW70`–`RW85` pin the Ctrl+] birth-minute translation
(`docs/task-requirements.md` §5): a plain, unsigned, timed note lead becomes
the req's trailing `[created_at::]` through the write gate (plain in the
reference minute, stamped on another day or under an owner without a birth
minute, before a trailing `^anchor`, CRLF, and through a drawer lift);
signed, `00:00`, date-colon, recurring-owner, and already-fielded leads stay
verbatim; and a valid req field becomes the note's canonical lead, while an
invalid field or an existing lead keeps every byte.
`RW31` and `RW86`–`RW93` pin the last-requirement Ctrl+] rule: with no other
req owned by the same task and no recognized `NOTES` drawer, the head
converts in place (keeping its line, indent, descendants, blank lines, and
surrounding rows); a `^prj` owner still files into `## Notes`, an existing
`NOTES` drawer (any case) still receives the note, and a translated head
that would be a drawer or Gmail wire refuses as `not_a_note`.
`RW100`–`RW110` pin Zone 4 SASE set, replace, clear, empty hostless
omission, `sase_invalid`, and named-machine set (including a machine-only
empty fence).
`RW111`–`RW115` pin the writers beside an answer: the first-req scoop leaves
it, Ctrl+] refuses it, its details, and a requirement that would become one,
and a new SASE block lands below it.
`RW116`–`RW124` pin the writers beside a warning row: both first-req scoops
leave it, Ctrl+] refuses it and a requirement that would become one, and the
same text deeper in the block toggles like any note. A refusal row that was
filed into `NOTES` (a leaf in the exact written form) refuses with
`not_a_note`, as does a requirement that would read as one there.

## `layout.json`

`slots[]`, `violations[]`, `tidy[]`, and `note_homes[]` each hold cases with
`id`, `title`, `source_lines`, `task` (the task's line), and `expect`:

- `slots[]` adds `kind` (`cancel-log`, `answer`, `managed-link`, `sase-block`,
  `req`, `authored`, `drawer`, `notes-drawer`, `log`); `expect` is
  `{line, indent}`, the line to insert before (one past the last line
  appends) and the indentation.
- `violations[]`: `expect` lists `{line, kind}` with `kind` one of
  `out-of-zone`, `notes-not-first`, `note-outside-notes`, `duplicate_answer`, in
  document order.
- `tidy[]`: `expect` is `null` when the block is canonical (and for a task
  that is not open), else `{lines, moves, notes_filed, notes_created}`. Applying
  tidy to its own output must give `null`.
- `note_homes[]`: `expect` is `{home: "loose", line, indent}`,
  `{home: "notes", line}` (the existing `**Notes**` drawer), or
  `{home: "new-notes"}`.

## `writes.json`

`date` is the gesture's field date. `stamp` (`YYYY-MM-DD HH:MM`) is the lead
every new Cancel Log entry carries. Each case adds `op` and its
inputs, plus an optional `preimage` that replaces the expected text of the
target line (a mismatch must refuse as `req_stale`):

- `drop`: `line`, `reason`. `expect`: `{lines, log, descendants}` with `log`
  one of `none`, `created`, `prepended`.
- `restore`: `line`. `expect`: `{lines, descendants}`.
- `toggle`: `line`. `expect`: `{lines, direction, line, depth, scooped,
  notes_created}` with `direction` `note-to-req` or `req-to-note`, and `line`
  the toggled item's line after the write.
- `insert`: `task`, `blocks` (each opens with `- [ ] text` and carries its own
  relative indentation). `expect`: `{lines, first_line, line_count, scooped,
  notes_created}`.

Every `expect` is either that object or `{refused: code}`. The `**Notes**` drawer
is created only when a note lands in it (`notes_drawer_birth =
with_first_note`).
