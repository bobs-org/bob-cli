---
keyword: Books Are Read Chapter By Chapter In A Book Project
aliases:
  - books as chaptered projects
  - book project
  - chapter tasks
  - chapter chain
summary:
  "A books reference is read through one book_<id> project whose ^prj is its only
  reading task, with one chained #chapter task per readable unit; the reference
  note's Chapters catalog is a stored projection with painted state, and finishing
  is explicit."
metadata:
  status: accepted
  decided: 2026-12-09
---

*Accepted · project*

**Applies to.** bob-cli (`bob ref create`, scan intake, capture jobs, Keep,
Highlights sync, overwrite, and `bob ref list` / `show` / `find` / `today` /
`reparent` / `rename` / `doctor`), bob-plugins (the Ref Card Chapters cabinet, the
Reading Board, the chapter mark, and Cmd+Enter), Bob Mac Capture's Refs queue, and
every `ref_type: books` reference in the Bob vault. Papers, blogs, podcasts, and
chats keep one reading task.

**Claim.** A `books` reference is read through one [[glossary:book-project]],
`book_<id>.md` at the vault root, whose `^prj` (`#task #prj #ref`) is the book's only
reading task, with one [[glossary:chapter-task]] per readable unit.

- Readable units are numbered chapters plus substantive unnumbered units
  (introduction through appendix). Parts and front and back matter never get tasks.
- Each chapter depends only on the previous one, so exactly one chapter is open and
  unblocked. The `^prj` never depends on its chapters; book-level holds live on the
  `^prj`. Chapters never carry `#ref`.
- The reference note carries a stored, bob-owned `## Chapters` catalog of links.
  Read, current, and blocked state is painted at render time and never stored.
- Finishing is explicit: no writer closes the `^prj` or links the next chapter. The
  next chapter is offered, and the `^prj` resurfaces when no chapter is open.
- With no confident outline, the book is filed with zero chapters and one recovery
  warning. `-W/--whole-book` keeps the classic single reading task. Scans never adopt
  classic, legacy, or finished books.

**Why.** A chapter is a Pomodoro-sized unit of reading; a whole book is not. The
chain keeps the walk calm (one counted Ready row per book; the rest are Blocked and
out of the walk, freshness, and the Ready cap) and restores the zorg-era per-chapter
tracking on machinery the vault already trusts: Depends-On chains, successor offers,
project cancel, and property-card cabinets. The `book_<id>` name follows the book,
which is the stable identity, rather than its movable parent. No Bob project
auto-closes, and skipped chapters make "the last chapter" ambiguous, so finishing
stays explicit. Rejected alternatives:

- **Chapter reqs under one reading task.** Requirements never walk, block, or link.
- **Chapter tasks in the parent note or the reference note.** The parent fills with
  rows that have no lifecycle; the reference note must hold no open tasks.
- **`#ref` on every chapter, or per-chapter references.** The reference index allows
  one open owner per reference; per-chapter references multiply identity edge cases.
- **A whole-book task beside the `^prj`.** Double tracking.
- **Chapters created lazily on close, or a `sequential: true` project flag.** A new
  close-time writer in two engines, or a second blocking mechanism every engine must
  learn, with no forward visibility.
- **A `^prj` that depends on its last chapter, or auto-closing the book.** The first
  blocks every resident, deadlocking the book; the second exists nowhere else in Bob.
- **Stored state glyphs or progress counts.** Stale projections.
- **Parsing printed contents pages.** Fragile; fail open instead.

**Cost.** Book branches in birth, overwrite, reparent, rename, `bob ref today`, the
reference index, and the plugin surfaces; a classifier that can misjudge an outline
(bounded by fail-open and the `-c FILE -f overwrite` recovery); one more vault-root
note per book, sharing the `book_` prefix with the zorg-era `book_ideas.md` (a
collision refuses); reading time grouped under each book in Stats; and a `bob ref
today` JSON break, since `task.block_id` names the current chapter.

**Reopens when.** Bryan wants chapters for another reference type or an EPUB source,
wants the book to finish automatically, or finds most books read out of order so the
chain costs more than it saves.

Evidence: research report
`research:202612/books_as_chaptered_projects/books_as_chaptered_projects__final.md`
(Verdict, §3 requirement adjustments, §9 rejected alternatives, §10 defaults); plan
`plan:202612/books_as_chaptered_projects.md` and its reviewer decisions
(`finishing = explicit`, `project_stem = book_prefix`, `unnumbered_units = yes`);
epic `bob-cli-wa`. bob-cli `fdebac21` (outline), `ee390ecd` (settled birth),
`fc1d5a4c` (reading state and `bob ref today`), `c255a752` (catalog upkeep),
`67ca1eaf` and `4aeec603` (overwrite promotion), `054ed7cc` (reparent and rename);
bob-plugins `72e83cbe`, `8e1970cd`, and `02bf9dcf` (Chapters cabinet, chapter mark,
source opening); `docs/books.md`.

Links [[decisions:projects-block-from-prj-line]] (why the `^prj` never depends on its
chapters), [[decisions:unblocked-tasks-are-offered]] (the next chapter is offered),
[[decisions:capture-link-drops-blocking-deps]] (the skip-ahead), and
[[decisions:cabinets-absorb-catalogs-at-render-time]] (the stored catalog and its
cabinet).
