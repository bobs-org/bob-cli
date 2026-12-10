---
keyword: Book Project
aliases:
  - "book prj"
  - "book project note"
---

The [[project-note]] that holds the reading of one `books` [[reference-note]]:
`book_<id>.md` at the vault root, where `<id>` is the reference id (so the name
follows the book, not its movable parent; a name collision refuses the birth). Its
[[project-task]] carries `#ref` and a first wikilink to the reference
(`- [ ] Read [[ref/books/<id>|<Title>]]! #task #prj #ref … ^prj`), which makes that `^prj` the book's only
[[reference-task]]. Its residents are the book's [[chapter-task]]s, chained in
reading order. A book is recognized by that shape, never by a frontmatter flag or the
filename. Bob births it whenever a `books` reference is filed (`bob ref create`, scan
intake, capture jobs, Keep, Mac capture) unless `-W/--whole-book` keeps the classic
single reading task; `-f overwrite` promotes a classic book's `^ref-<id>` task into
it. Its `task_type` is the reading type, `archive_keep: off` keeps closed chapters in
place as the reading journal, and its `^prj` wears `#hide` while chapters are open.
With no confident chapter source it is born with zero chapters, an unhidden `^prj`,
and one `-c FILE -f overwrite` recovery warning. The reference's `parent:` is the
book project, it embeds `![[book_<id>#^prj]]`, and its reading state derives from the
project (`book_chapters:<read>/<total>`). Book-level gestures are project gestures:
scheduling or adding prerequisites to the `^prj` holds every chapter; canceling it
abandons the book and cancels its open chapters (reopening restores them); closing
it, never automatic, marks the book read. `bob ref reparent` moves the project and
`bob ref rename` renames the reference/project pair. Not the reference note, a
classic book (one `^ref-<id>` task in a parent note), or a legacy zorg book. See
`docs/books.md` and [[decisions:books-are-read-chapter-by-chapter]].
