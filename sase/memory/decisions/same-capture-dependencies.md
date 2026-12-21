---
summary: >-
  Same-capture dependencies use draft-local previous or named task references, a
  draft-aware picker, settled previews, and one vault graph snapshot per capture.
---

aka same-capture dependencies, draft-local task references, capture dependency picker

**Applies to.** bob-cli, Bob Mac Capture, and the capture JSON contract.

**Claim.** Bulk capture can connect tasks created in the same draft with `&-` for the
previous task or `&^id` for a named task; `*-`, `*^id`, `~-`, `~^id`, `~~-`, and
`~~^id` use the same draft-local target model. Named targets can point forward or
backward, and a trailing `^id` names a standalone task. Bare `&^` remains an
incomplete picker query; the previous-task token is `-`, so no prefix of a named `^id`
reference changes meaning. Picking an unnamed non-adjacent task splices a suggested ID
into that draft task and the reference into the current item as one undoable edit.
Draft-local references never fall back to disk. Capture stores only the existing
ordinary dependency and relation links. Tasks born in the capture are not fresh-stamped
by `*` or dependency drops, earlier preview cards show the final batch state, and
dependency graph reads share one vault snapshot per capture. Bob Mac Capture renders
Bob's parse, completion, and preview contracts and submits the whole draft in one call
([[decisions:mac-capture-is-a-thin-client]]).

**Why.** Same-day task dependencies are common, and most dependents wait on one
prerequisite. A previous-task token avoids invented IDs for linear chains; named IDs
cover fan-in and non-adjacent references. Using `-` keeps every prefix of `&^id` draft
local and unambiguous. The draft-aware picker can name an unnamed task without a modal
confirmation because the text is still unsaved and one native undo reverses the splice.
All four relation sigils share one resolver and picker. Draft scope keeps capture
fail-closed and leaves the vault format unchanged, where the managed Depends-On line
remains the source of truth ([[decisions:task-deps-are-depends-on-links]]).

**Cost.** The capture grammar and JSON contract grow, the Mac client must render Bob's
new draft spans and candidate edits, and forward references require staged identity
reservation plus a second execution pass. Dependency previews and cycle checks must
use the settled staged batch while preserving one vault snapshot for graph input.

**Reopens when.** A draft-local reference can silently bind to another task, capture
falls back to an on-disk target, the managed dependency or relation storage format
changes, the picker splice cannot remain one undoable edit, or the Mac client must
interpret capture syntax itself.

**Evidence.** Epic `bob-cli-11x`, plan `plan:202612/same_capture_dependencies.md`,
including its accepted reviewer decisions and research baseline
`research:202612/same_capture_dependencies/same_capture_dependencies__final.md`.
