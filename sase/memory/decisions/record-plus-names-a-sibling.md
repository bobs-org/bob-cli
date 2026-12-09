---
keyword: On A Record Note, `+` Names A Sibling Record
aliases:
  - record plus names a sibling
  - record-plus-names-a-sibling
  - plus stem record ref
summary:
  "On record note text, `+stem` names a sibling record in the same album and expands
  to `[[album/stem|Title]]`; non-ref `+` tokens stay prose and `+album/stem` is refused."
metadata:
  status: accepted
  decided: 2026-12-09
---

**Applies to.** bob-cli capture (`capture-parse`, `capture --dry-run`, commit) on
claimed record items. Bob Mac Capture is a thin client: it renders the spans, links,
and refusals Bob computes. Completion and rewrite of `+` on record notes are a later
phase.

**Claim.** On [[glossary:record-note]] text — first-level and nested note bullets, lines
inside bold groups, and an update's parent-line text after the route — a left-boundary
`+` plus a maximal Unicode letter/digit/`_`/`-` stem that contains at least one letter
or `_` names a sibling [[glossary:record-note]] in the same album. Capture resolves
that stem against one album `FolderIndex` snapshot (exact, case-folded) and writes
`[[<album_dir>/<stem>|<Title>]]` using the shared `alias_text` sanitizer. Digit-leading
stems such as `+787_coffee` count. A create title refuses `record_ref_in_title`. Field
values stay opaque. Glued forms (`C++`, `a+b`, `Ctrl+C`, `A+`, `++x`), numeric tokens
(`+1`, `+5`, `+1.5`), a lone `+`, `+$5`, escapes (`\+stem`), and `+` inside code,
comments, wikilink interiors, link destinations, autolinks, or URLs stay prose.
`+album/stem` refuses `record_ref_cross_album` and stays reserved. Unknown, ambiguous,
and self stems refuse the whole batch; a same-draft create is unknown. Dry-run and
commit share bytes. This extends [[decisions:capture-sigils-say-where-what-how]]: `+`
on a record note names a sibling record, while `+` on a task remains the parent
selector.

**Why.** Record notes already needed a same-album link without a full wikilink, and
`refuse_record_markers` treated every `+token` as a task selector. Exact-or-refuse
against one snapshot keeps the write from dangling when a menu row goes stale, and
keeps task `+query` and record `+stem` from sharing a resolver. Rejected alternatives:

- Resolving `+album/stem` across albums (cross_album_ref = resolve) would load a second
  folder on the parse path and mix albums in the Links cabinet.
- Refusing numeric `+1` as `record_marker_unsupported` (plus_non_ref = refuse) would
  keep today's false positive on scores and counts.
- Overlaying uncommitted same-draft creates would let a later item link a file that
  a later-item failure then rolls back.

**Cost.** Grammar 44 is additive (`decisions:bob-cli-releases-ride-a-daily-train`):
`+stem` in record note text that previously refused as `record_marker_unsupported` now
resolves or refuses with a record-ref code. Task drafts still open zero album files.
Completion, the comma alias, and `record_tag` stay on the next phase.

**Reopens when.** Bryan wants cross-album `+album/stem`, numeric stems as refs, or
same-draft creates to resolve.

**Evidence.** `plan:202612/record_ref_plus_and_sections.md` (phase `record-ref-grammar`,
epic `bob-cli-wc`); selected branches `plus_non_ref = prose`, `cross_album_ref = refuse`,
`memory_record_capture = yes`. See also [[glossary:record-link]] and
[[glossary:record-note]].
