# Task-split vectors

`vectors.json` is the single source of truth for split-bullet planners in
bob-cli and bob-plugins (`docs/task-split.md` §6). Its cases are `SP1`–`SP93`,
covering cursor, count, clamped count, line-range, non-contiguous `nth`, and
`match` selection; anchor reuse; silent owner mint; alias flattening (`|`,
`]]`, `#`, links, emphasis); 80-character truncation; bold drawers;
tab- and space-indented notes; daily-note routing to a root note and to the
inbox; section bullets routed to `## Tasks` (created when missing); disabled
mentions; every refusal code in §5.1; requirement carry
(`docs/task-requirements.md` §6): `[>]` stubs, whole-branch moves with
rebased depth, the NOTES rule, move maps, the innermost-candidate rule, and
the `split_req_excluded` and `split_overlap` refusals; dropping a
canonical note stamp from a new task's title, alias, and minted ID;
dropping every bracketed inline field (`created`, `created_at`,
`closed_at`, `fresh`, `by`) the same way; and birth minutes from the
optional `now` input (`docs/task-instants.md` §Witness rule); and the
`[>]` stub keeping a carried requirement's valid birth minute
(`docs/task-requirements.md` §6); and block IDs that another row or the
destination note already uses (`docs/task-split.md` §2, Block IDs).

bob-plugins copies this file byte-for-byte. A behavior change edits
bob-cli first; never hand-edit the copy.

## Provenance

Minted block IDs were computed with the real `mint_block_id`
(`src/native/capture_block_ids.rs`), via a throwaway `cargo test --lib`
probe printout, never by guessing. The alias strings follow §5.2
(flatten wikilinks/Markdown links, strip emphasis, `|` → `/`, drop `[`/`]`,
collapse whitespace, truncate at 80 characters on a word boundary with `…`).

## Input schema

Each case's `input` holds `files`, `owner {path, line}`, `selection`,
`today` (`YYYY-MM-DD`, the `[created:: today]` every new task gets), and
`settings`. The optional `now` (`YYYY-MM-DDTHH:MM`) is the gesture's birth
minute: the planner stamps each new task `[created_at:: now]` directly left
of `[created:: today]` when the resolver accepts it. Absent `now` means no
minute, so every case without it is date-only.

## Section contracts

| Section | Pins |
| --- | --- |
| `cases` | input files, owner line, and selection → byte-exact postimage files, new task records, cursor line, and notice |
| `SP25`–`SP29` | refusal codes `split_already_task`, `split_stub`, `split_managed_line`, `split_not_splittable` with their messages |
| `SP5` | clamped counts report `requested` vs `split` |
| `SP10` | silent owner mint reported as `owner_minted_id` |
| `SP20`–`SP21`, `SP30` | cross-note placements reported as `root_note`, `inbox`, or `tasks_section` |
| `SP31` | punctuated `WHAT IS SASE?` drawer entry splits inside its drawer |
| `SP32`–`SP39`, `SP44`–`SP48`, `SP50` | carried requirements: `[>]` stub bytes, the new block's layout, `req_depth`, and the `moves` map (1-based `from` in the owner's note before, `to` in the task's note after) |
| `SP40`–`SP43`, `SP49` | requirement refusals `split_not_splittable` (dropped, carried), `split_req_excluded`, and `split_overlap` |
| `SP51` | a split with children lands directly below the owner's block when more follows |
| `SP52` | a bold note under a drawer remains splittable note content |
| `SP53`–`SP54` | cursor on a REOPEN LOG or Gmail wire refused as `split_managed_line` |
| `SP55` | a count split moves only the notes; the REOPEN LOG subtree and wire stay |
| `SP56`–`SP61` | a canonical note stamp is dropped from the title, alias, and minted ID for a loose note, a drawer entry with a trailing `^anchor`, a signed lead, a carried requirement, a section bullet, and a note with children |
| `SP62`–`SP69` | bracketed inline fields are dropped from the title, alias, and minted ID for a loose note (date, spaced datetime, `created_at` companion with children), a drawer entry with mid-text fields and a trailing `^anchor`, an `^anchor` before fields, a carried requirement, and a section bullet; a fields-only bullet refuses as `split_not_splittable` |
| `SP70`–`SP74` | the optional `now` birth minute: a cursor split, a count split sharing one minute, a carried requirement branch (stub, NOTES, and `moves` unchanged), section bullets routed to `## Tasks`, and a `now` on another day than `today` (no companion) |
| `SP75`–`SP77` | a carried requirement's `[>]` stub keeps its valid `[created_at::]` birth minute (depth 1 with moved descendants that keep theirs, and a nested req whose `^anchor` becomes the ID); an invalid field stays off both the stub and the new task |
| `SP78`–`SP79` | the answer refused as `split_managed_line`, and skipped by a count split that leaves it with its details on the original task |
| `SP80`–`SP83`, `SP90` | cross-note IDs: `renamed_block_ids` lists each rename as `{destination_path, old_block_id, new_block_id}` (absent means none), the links that follow, minted IDs that keep clear of travelling rows and of the owner's own note, and a fenced ID that is not in use |
| `SP91`–`SP93` | an AGENT LOG header and a detail of its entry refused, and count leaving the log on the owner |
| `SP84`–`SP89` | `split_duplicate_id` for a selected row, a nested row in another case, a cross-note split, and an `^anchor` before inline fields; a fenced repeat and a repeat among rows that stay are fine |

## Selection kinds

`cursor {line}`, `count {line, count}`, `lines {from, to}`, `nth {picks}`,
`match {texts}`, and `section {title}`. Requirement candidates nest, so
`cursor` and `lines` pick the innermost candidate holding each line, and
`count` walks siblings under one structural parent. `nth` picks are 1-based ordinals
among the owner's splittable bullets as listed; the planner always writes
new tasks in document order. `match` texts are literal substrings; the
vectors pin the unique-match path, and the CLI owns the ambiguous and
missing refusals.
