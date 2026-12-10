---
keyword: Chapter Task
aliases:
  - "chapter"
---

One `#task #chapter` resident of a [[book-project]] for one readable unit of the
book: a numbered chapter, or a substantive unnumbered unit (introduction, prologue,
preface, foreword, conclusion, epilogue, afterword, appendix). Parts, credits, front
and back matter, and publisher excerpts never get one. Its text is the title
verbatim plus ` · <length>` (whole minutes for audio, `N pp` for pages), it carries
`[type:: READ]` (the reading type), and its block ID is `^ch-NN` for a numbered
chapter or `^ch-<slug>` (`^ch-intro`, `^ch-afterword`) for an unnumbered one, with
`-2` on a collision. Each chapter after the first has a Depends-On line naming only
the previous chapter ([[task-dependency-link]]), so the first is born Ready, the rest
Blocked, and exactly one chapter is open and unblocked at a time. Closing a chapter
frees the next and offers it as a [[successor-offer]], never auto-linked; canceling a
chapter skips it, and skipped never counts as read. Reading out of order is a
capture link (which drops the chapter's own prerequisites), deleting its Depends-On
line, or filing with `-W`; an Obsidian link on a Blocked chapter raises the earlier
chapter instead. A chapter never carries `#ref`, so it is never the book's
[[reference-task]]; that is the project's `^prj`, which never depends on its
chapters. `bob ref today` targets the current chapter (In Progress or Next, else the
first open unblocked one). The reference note's bob-owned `## Chapters` catalog links
every chapter in reading order; read, up next, and blocked state is painted live and
never stored. Not a [[project-task]], an Audible chapter row or PDF outline entry, a
part, or an [[album-track]] chapter page. See `docs/books.md`.
