# Dependent-move vectors

`vectors.json` is the source of truth for closing labels that move
dependents in bob-cli and bob-plugins (`docs/task-relations.md` §23
and `docs/task-dependencies.md` §14.17). bob-plugins copies this file
byte-for-byte. Edit bob-cli first; never hand-edit the copy.

Rule vectors pin the planner post-image: moves happen before the
close, and S is still open. Stay-and-free dependents keep their S
edge until the close frees them. Merge stays byte-identical in v1
and is not in this file.

The sections are:

| Section | Pins |
| --- | --- |
| `config` | YAML close-label parsing: string-or-mapping, `dependents: free\|move`, skipped mappings, first-wins, overlap drop, warning counts |
| `rule` | small vault graphs plus a gesture → `target_verdict`, moved, stayed (with reasons), MOVED lines, and post-image Depends-On / BLOCKS lines |
| `moved_line` | parse verdicts (`accepted`, `malformed`, `not-a-line`), formatter indent/CRLF, and slot placement |
| `copy` | every MD6 string with `{k} dependent(s)` expanded to `1 dependent` / `2 dependents` |

Each vector carries an MD id that points at the matching contract
row. When a behavior changes, update the contract and this file in
the same bob-cli change, then copy the file byte-for-byte to
bob-plugins.

## Planner post-image

`rule` expected lines are the graph after the move planner and before
the cancel or complete writer. S still has its open mark. A `blocks`
value of `null` means that task's BLOCKS line was dropped because it
became empty.

Stay reasons are the MD3 codes: `is_target`, `cycle`,
`project_internal`, `target_unavailable`, `malformed_line`,
`read_only`. Closed dependents are omitted, not stayed.

`MD-R11` leaves the minted `^id` and the rewritten lines to the
planner phase (`mint_block_id` from `docs/task-dependencies.md`
§11.7). `MD-R8` uses start/end fields as an Event Task stand-in.
`MD-R10` is the previous-daily fixture: run it with today =
2026-11-30 so `2026/20261129.md` is the previous daily note.
`MD-R-A`–`MD-R-E` are the vault research cases (Roost, WhisperFlow,
Write introduction, Real ID, Video). Case C is `is_target` under
MD3 (the only dependent of S is T); the true T-waits-on-D cycle is
`MD-R4`.

## Copy

MD6 writes `{k} dependent(s)` and says plurals follow the count.
These vectors expand that template: `1 dependent` / `2 dependents`,
and `waits` / `wait` or `is` / `are` where the verb agrees.
