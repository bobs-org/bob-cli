---
keyword: SASE Block
aliases:
  - sase block
  - sase fence
  - sase code block
origin: requested
scope: project
---

A task-owned fenced code block with info string `sase`, sitting as a direct child of a
`#task` in Zone 4 (after managed links, before any [[task-requirement]]). It
holds the reusable SASE launch recipe for that task: an optional leading project
override (`+project`), directives (`%m:`, `%e:`, `%q:`), macros and macro swarms
(`#plan`, `#research_swarm`, `#commit`, `#pr:`), `{{ bead_id }}` Jinja
expressions, and framing instructions. The task's title, requirements, and notes stay
quoted literal data. Bob writes the block as a bare tab-indented fence with lowercase
`sase` and a fence run longer than any inside the payload. A hand-typed `- ```sase`
bullet fence reads the same way, and `bob task tidy` normalizes it.

A task owns at most one direct SASE block. A logged block inside an [[agent-log]] is
history and does not count toward the one block that a task may own. `bob-cli` treats
its payload as opaque UTF-8.
It imports no SASE code and excludes the fence from quoted note snapshots.
`bob agents requests` (schema 3) reports the block as `sase_block` with an exact
`sha256:` revision over the payload bytes, and reports its owning [[machine]] separately
in `machine` (`name`, `source`, `known`, `owner`, `owned`). A named configured machine
owns that request; an unaddressed request belongs to `agents.writer`. An unknown
explicit machine falls back to that default so only the default host writes its
refusal row. The revision is never whitespace-normalized and also feeds the request
digests. A duplicate or unclosed direct block reports `invalid`. Bob carries the payload
byte for byte through `bob task tidy`, `move`, and `archive`. On `split`, the block
stays on the original task. On `merge`, the target keeps or adopts one recipe, and
distinct payloads refuse. Bob refuses any signed agent
(`agent.name_env`) that tries to add, edit, or remove the block. A SASE block without
`#agent` is an inert draft that creates no bead and launches nothing. `bob agents bind`
consumes `#agent` on claim and keeps the SASE block intact for inspection and redos.

In [[capture]], a trailing `%sase: <text>` writes a single-line SASE block, and a child
`sase` fence writes a multi-line block. `%sase!` clears an existing block on an explicit
open `@route+id` target. `%o:agent` placed before the recipe arms the task in the same
write. `bob capture-parse` reports the payload as `sase_block_payload` byte spans.
`bob capture --dry-run` reports the target's `existing_sase_block` and `inferred_route`.
Clients edit recipes through these contracts without learning SASE grammar.

Not an ordinary fenced code block inside a [[note-bullet]] or [[task-drawer]] (depth ≥ 2
stays inert prose), not the `#agent` trigger tag, and not a [[copy-chip]] or
[[command-chip]].
