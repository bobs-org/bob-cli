---
keyword: Capture Clip Lands On The Line It Is Typed On
aliases:
  - capture clip is line-owned
  - line-owned clip
  - line-owned %c
  - clip slot
summary:
  "`%c` files the clipboard beneath the line it is typed on, a bullet holding only
  `%c` is a slot the clip lines replace, and lines that write nothing refuse alike on
  every surface."
metadata:
  status: superseded-in-part
  decided: 2026-12-01
  superseded_by:
    - decisions:capture-clip-modifiers-say-file-and-now
---

**Applies to.** bob-cli capture and Bob Mac Capture (thin client: Bob computes every
clip placement and preview row; the Mac only renders them).

**Claim.** `%c` files the clipboard beneath the line it is typed on. A bullet that holds
only `%c` is a slot: the clipboard lines take its place, at its own depth and position,
with no wrapper and no nested children. `%c` and `%c<N>` sit at either edge of any
physical line under the same edge rule as the task directives. Clip lines nest under
their anchor after that anchor's own authored children. The anchor can be a new-task
parent line (into `- **Notes**` when requirements are present), an existing-task or
non-close link header, a note, requirement, drawer title, nested bullet, list or section
bullet, notebook note, project-note `## Tasks` row, or Pomodoro note. Each line takes
one `%c`, an item may hold many, and all sites share one live read and one history
read. The `%` family teaches three scopes: item directives (`%n` `%t` `%l`) shape the
whole item, `%c` (content) lands where you type it, and task directives (`%f` `%s` `%z`
`%p` `%o`) configure the task their line writes. A line that writes nothing refuses with
one coded, personalized sentence in the `%` menu, `capture-parse`, the dry-run preview,
and the commit. `%c<N>` stays a count (live value plus history, newest first), never a
history index.

**Why.** Item scope only looked line-placed. `directive::resolve` folded every `%c` into
one item slot, so multi-note items refused, a child-line `%c` silently landed under the
parent, a `- %c` bullet was dropped, and the surfaces disagreed, down to silent clip
loss on `@route+id [ ] text %c` (`bob-cli-so`). One line-owned rule covers every
context and matches [[decisions:capture-task-directives-are-line-owned]]. It is not the
spreading [[decisions:capture-bullets-mirror-the-task-block]] rejected: each `%c` puts
its clip exactly where it is typed. Rejected alternatives:

- A longer allowlist of contexts regrows the placement matrix and leaves no rule a user
  can hold in their head.
- A minimal interim (item-wide `%c` on exactly one child bullet) invites the two-bullet
  ask at once and keeps the mental-model split.
- The grammar-40 status quo already let the menu, parse, preview, and commit disagree
  and lose data.

**Cost.** One grammar-41 `feat(capture)!` break on the release train
([[decisions:bob-cli-releases-ride-a-daily-train]]): a child-line `%c` under a new task
moves from the parent to its own line, and `Fix thing %c` restores the old placement in
one edit. Making the `%` menu, `capture-parse`, the dry-run preview, and the commit
agree took one shared clip placement resolver behind every surface, plus exact Bob
preview rows the Mac renders instead of stitching.

**Reopens when.** Bryan wants history-slot indexing (a specific history entry per
bullet), names a home for a project draft's parent-line `%c`, or restores item scope for
`%c`.

**Evidence.** `research:202612/capture_clip_line_owned/capture_clip_line_owned.md`;
`plan:202612/capture_clip_line_owned.md` (epic `bob-cli-sr`); bob-cli `52db8a37`
(`feat(capture)!`, grammar 41), with `a1668b17` (shared clip placement resolver) and
`ee2dd35e` (exact preview rows). See also
[[decisions:existing-task-links-carry-notes]] and [[glossary:project-note-capture]].

Supersedes in part [[decisions:capture-bullets-mirror-the-task-block]] (multi-note items
no longer refuse `%c`) and [[decisions:capture-sigils-say-where-what-how]] (`%c` is no
longer an item-edge item directive).

Superseded in part: only live `%c` sites share one live read and one history read; a
saved clip (`%c:<name>`) files the values it was saved with — see
[[decisions:capture-clip-modifiers-say-file-and-now]].
