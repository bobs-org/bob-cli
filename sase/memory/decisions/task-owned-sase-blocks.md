---
keyword: A Task Owns At Most One SASE Block, In Zone 3
aliases:
  - sase block zone
  - seven zones
  - task-owned sase fence
summary: >-
  Direct children sit in seven writer zones, with a task's single direct SASE
  recipe fence in Zone 3 between managed links and requirements; writers emit a
  bare tab-indented `sase` fence, and signed agents cannot edit it.
metadata:
  status: superseded-in-part
  decided: 2026-12-20
  superseded_by:
    - decisions:machine-owns-agent-request
    - decisions:questions-file-before-done
    - decisions:agent-log-keeps-earlier-runs
---

**Applies to.** bob-cli writers and readers; bob-plugins and Bob Mac Capture draw from
bob's classification.

**Claim.** Direct children of a `#task` sit in seven writer zones: Cancel Log; managed
links, Depends-On first; **SASE block**; requirements, each with its whole subtree;
authored rows (notes, wires, subtasks); drawers, Notes first; logs. Zone order is a
writer rule plus `bob task tidy`, never a validity rule, and authored order inside a
zone survives.

The closed role set gains one direct fenced role: `sase-block`
(`TaskChildKind::SaseBlock`, `AnatomyRole::SaseBlock`) at depth 1. Only the opener line
gets a row; body and closer lines get none. Bullet and bare openers are equivalent,
including empty and invalid candidates. The block is the opener through its matching
closer, and it moves as one unit. A task owns at most one direct SASE block. Fences at
depth ≥ 2 (under a req, note, drawer, or log) stay inert prose, and fenced content never
yields tasks, reqs, links, or drawers.

The mark is the paired angle brackets `< >` monochrome stroke glyph in the shared stroke
family (`16×16` viewBox, `fill="none"`, `stroke="black"`, `stroke-width="1.75"`, round
caps and joins). Path: `M6 3.5 1.5 8l4.5 4.5 M10 3.5l4.5 4.5L10 12.5`. The `sase-block`
ink tier is `--text-muted` at opacity `0.95`. At rest the opener hides the fence run and
`sase` info text, showing `< >` in the slot. Marks stay display-only.

Writers emit a bare child-indented fence with lowercase `sase` and a dynamic fence
length of at least three backticks, longer than any run in the payload that could close
it. A direct-child bullet fence is read tolerantly and normalized by `bob task tidy`.
Empty blocks are omitted. Conflicting or unclosed candidates refuse writes with
`sase_invalid` and write nothing. `bob-cli` treats the payload as opaque UTF-8: it
imports no SASE code, excludes the fence from quoted note snapshots, and reports it on
`bob agents requests` (schema 2) as `sase_block` with an exact `sha256:` revision over
the payload bytes. Duplicate, unclosed, or ambiguously indented direct blocks report
`invalid`. Bob owns the recipe envelope; the payload stays opaque, so clients render
the spans Bob returns ([[decisions:mac-capture-is-a-thin-client]]).

`bob task move` and `archive` carry the block byte for byte. `split` never offers it as
a candidate (`split_managed_line`) and leaves it on the original task. `merge` into a
task keeps the target's recipe or adopts one source recipe in Zone 3, coalesces
byte-identical payloads, refuses distinct payloads (`merge_sase_block_conflict`) or
invalid ownership (`merge_sase_block_invalid`) before any write, and leaves source
recipes on tombstones. Drawer and section destinations never receive a recipe. Signed
agents (`agent.name_env`) cannot create, edit, or remove the block.

Only note bullets keep Obsidian's default dot. The three note homes are unchanged: loose
under a task with no reqs; a `- **Notes**` drawer born with its first note once the task
owns a req; the project note's `## Notes` section for a `^prj` task. A req's own notes
stay under the req.

**Why.** A reusable SASE launch recipe has to live on the task it describes, survive
move, split, merge, and archive, and stay out of quoted snapshots, without growing a
second config dialect or treating ordinary notes as executable prompt. Zone 3 keeps
dependencies first and the recipe visible above long requirement checklists. The bare
tab-indented fence matches the shipped `bob-copy` / `bob-run` block-fence idiom, and
tolerant read plus tidy normalization forgives a hand-typed `- ```sase` bullet. One
Rust classifier whose vectors every plugin twin copies is the same cure
[[decisions:task-block-anatomy]] already applied to managed rows.

**Rejected alternatives.**

- **The list-bullet `- ```sase` as the canonical form.** CommonMark closing-fence bugs
  and mixed `\t  ` indentation in a tab-indented vault; it also breaks the
  `bob-copy` / `bob-run` bare-fence precedent.
- **Placement after requirements or in a drawer.** The recipe would hide below long
  checklists, and tidy or first-req scoop would file it into Notes.
- **YAML drawers or inline fields (`- **SASE**`, `[sase_model::]`).** A second config
  dialect, forfeit of `sase-macro-lsp` completion, and a parallel schema translator in
  bob-cli or sase-bob.
- **Sidecar prompt files linked from the task.** They drift across move, split, merge,
  and archive, and they make a one-line `%m:@xlarge #plan` tweak heavyweight.
- **Treating the whole task body as unquoted SASE prompt.** Quoted literal data —
  code snippets, headings, `%` text, `@mentions`, `$(...)` inside notes — would become
  executable.

**Cost.** A new registry role, shared vectors, and glyph every plugin twin must
mirror; canonical tidy rewrites bullet fences to the bare form; requests schema 2
carries `sase_block` beside `snapshot`.

**Reopens when.** A task needs more than one recipe; Bryan wants the recipe somewhere
other than Zone 3; or CommonMark or Obsidian fence handling breaks the bare form.

**Evidence.** `plan:202612/bob_cli_sase_blocks.md`;
`research:202612/sase_macro_code_blocks/sase_macro_code_blocks__final.md`;
`docs/task-anatomy.md`; `docs/task-requirements.md` §3; `docs/task-move.md`;
`docs/task-archive.md`; `docs/task-split.md`; `docs/task-merge.md`; `docs/agents.md`;
`tests/fixtures/task_anatomy/vectors.json`;
`tests/fixtures/task_reqs/{vectors,layout,writes}.json`;
`src/native/note_tasks/sase_blocks/tests.rs`; `tests/cli/task_move.rs`;
`tests/cli/task_split.rs`; `tests/cli/task_merge.rs`; bob-cli `51269616`
(index fenced content), `1222a218` (keep fenced Markdown out of discovery),
`cb750e25` (protect during signed writes), `a3ca2218` (requests schema 2),
`f2d47949` (Zone 3 child), `6458194c` (bare fences and tidy), `1a1354a9`
(preserve across transfers), `0ef4e323` (merge).

Supersedes in part [[decisions:task-block-anatomy]]: direct children now sit in seven
writer zones, with a task's single direct SASE block in Zone 3 between managed links
and requirements; the roles, note homes, and dot rule otherwise stand.

Superseded in part by [[decisions:machine-owns-agent-request]]: the request record now reports machine ownership and uses schema 3. SASE block placement, opaque payload handling, and the remaining writer rules stay.

Superseded in part by [[decisions:questions-file-before-done]]: direct children now sit in eight writer zones. The answer bullet has its own zone right after the Cancel Log, so the SASE block sits in Zone 4, still between managed links and requirements. Every other clause stays.

Superseded in part by [[decisions:agent-log-keeps-earlier-runs]]: a task still owns at most one live direct SASE block, while any number of earlier blocks may live inside its Agent Log as inert history. Every other clause stays.
