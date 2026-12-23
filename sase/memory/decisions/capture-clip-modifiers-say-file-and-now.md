---
keyword: Capture Clip Modifiers Say File And Now
summary:
  "`!` files the clipboard text as a linked note and `*` reads the clipboard while you
  type: bullets when they capture exactly what `%c` would, otherwise a saved clip that
  never falls back to a live read."
aliases:
  - clip modifiers
  - "%c! and %c*"
  - saved clip
  - pinned clip
  - expand clip now
metadata:
  status: accepted
  decided: 2026-12-22
---

**Applies to.** bob-cli capture, its `%` menu, `bob capture-rewrite`, and the saved-clip
store; Bob Mac Capture, which triggers the expansion and shows the result.

**Claim.**

1. **Two modifiers, one order: count, file, now.** `!` says how the clip is filed and `*`
   says when it is read, so `%c3!*` reads the last three clips now and files each one.
   The number stays a count.
2. **`!` files text.** Each value becomes a linked `file/clip-*.md` note with the text in
   a code fence. Its shape never matters: a short line, a list, or a copied path is text.
3. **`*` reads once, while Bryan types.** Bob writes bullets only for short text under a
   new task or note, and only when it can show that they capture exactly what `%c` would.
   Everything else becomes a saved clip, `%c:<name>`, on the same line.
4. **A star never becomes a live read at submit.** One that was not expanded refuses with
   `clip_not_expanded`. Only a typed star or the **Expand now** row reads the clipboard;
   paste, undo, and restoring a draft do not.
5. **A saved clip files its own values or refuses.** One that is missing, damaged, or
   whose attachment changed refuses the whole draft with `clip_pin_unavailable`. Bob never
   substitutes the live clipboard.
6. **Typing never writes the vault.** Saved clips live in Bob's private state folder.
   Only a capture writes notes and copies attachments.
7. **Placement is unchanged.** Every spelling lands, and refuses, where `%c` does under
   [[decisions:capture-clip-is-line-owned]].

**Why.** Bryan asked for both. In a bulk capture he loses track of the clipboard, because
`%c` reads it only at submit and every item gets the last thing copied. Short command
output also looks wrong as bullets. Bob owns the grammar, the read, and the edit, so the
Mac only applies them ([[decisions:mac-capture-is-a-thin-client]]). Rejected alternatives:

- **Always save a clip.** Safe, but short text could no longer be edited in the draft.
- **Always expand to bullets.** Copied text such as `ask bob @work` or `[ ] item` would
  turn into new markers, and a file path would lose its attachment.
- **Copy files into the vault at the star.** An abandoned draft would leave orphans.
- **Pick one history entry with `%c<N>`.** It would change what the number means, and an
  entry's position moves with every copy.

**Cost.**

- A saved clip's text stays on disk outside the vault for at least 30 days, readable
  only by Bryan's user. `docs/capture.md` says how to clear it.
- A saved clip belongs to one machine and holds an attachment's path and hash, not the
  file. A stashed draft can outlive it, and the clip must then be copied again.
- Bullets need a proof for each surface. Existing tasks, requirements, drawers, records,
  notebooks, and Work Logs get a saved clip even for short text.
- One more keystroke lane to keep within
  [[decisions:capture-keystrokes-have-latency-budgets]], and a key hold of up to two
  seconds in Mac Capture while Bob reads.

**Evidence.** `plan:202612/capture_clip_modifiers.md` (epic `bob-cli-13m.1`,
`file_body = fenced`); bob-cli `57785aaea` (`%c!`), `07495a37e` (saved-clip store),
`fe577bdf0` (`%c:<name>`), and `8d323e836` (`%c*`), grammars 55 to 57; bob-mac-capture
`7ea8cb49` and `8e0b92f7`, with green macOS CI runs `51252762604` and `51326259591`;
`docs/capture.md`; `docs/develop/capture-performance.md`. On the M1 Mac, star to bullets
measured p95 45.2 ms against the 50 ms budget (note 3 on `bob-cli-13m.1.6`).

**Reopens when.** Bryan wants bullets on a surface that gets a saved clip today, saved
clips that work on another machine or keep a copy of the file, a different lifetime for
them, or a way to pick one history entry.

Supersedes in part [[decisions:capture-clip-is-line-owned]]: only live sites share one
live read and one history read. A saved clip files the values it was saved with.
