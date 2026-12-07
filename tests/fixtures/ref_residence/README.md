# Ref-residence vectors

`vectors.json` is the cross-language contract for the residence rule:
every writer that moves a reading task updates the reference note's
frontmatter `parent:` and managed embed in one write batch
(`docs/task-move.md` § "Reading tasks drag their reference along" and
`docs/highlights-ref-sync.md` § "Every mover writes the projection").
bob-cli owns this file; the plugin twin consumes the same file and must
never hand-edit a copy.

Each case pins the pure text rule
(`src/native/ref_residence.rs::apply_residence_text`): the reference
note before, the moved destination-postimage task line, the new
residence route, and the expected outcome.

- `outcome: updated` pins the whole rewritten note byte-for-byte in
  `note_after`, plus `parent_before` (null when the key was missing),
  `parent_after`, `embed_before`/`embed_after` (null when the slot was
  empty), and `embed_updated`.
- `outcome: skipped` pins `reason` (`not_reading_task`,
  `embed_disagree`, `list_parent`, `ambiguous_parent`,
  `unclosed_frontmatter`). The note is byte-identical.
- `outcome: unchanged` pins that the note already agreed with the
  residence on both the `parent:` value (after alias/fragment
  normalization) and the managed embed.

The plan-level gates — the destination is a root residence, exactly one
open claimant owns the ref (via `ref_tasks::select_for_ref`), and the
embed confirms the moved block — live in Rust tests
(`src/native/task_move/tests.rs`), not in this file: they need a whole
vault, while the JavaScript twin reimplements only this pure rule beside
`planTaskMoveAcrossFiles`.

When a behavior changes, update the contract docs and this file in the
same bob-cli change, then mirror the file byte-for-byte to bob-plugins.
