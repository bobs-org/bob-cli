---
keyword: Bank Row
aliases:
  - "bank row"
  - "transaction row"
---

One posted transaction or deposit as a top-level checkbox line under a day
heading in a [[bank-month-note]] (`- [x] $13.71 Smashburger [cat:: dining]`).
`[ ]` means waiting and `[x]` means acknowledged. Typed rows start ticked;
`bob bank import` writes the rest unchecked, once. Bob later makes only three
bounded row edits: ticking a waiting row (`ack`), appending `^bank-<hex>` to a
typed row it matched (`import`), or inserting/upgrading a `[[<home>#^<flag-id>|⚑]]`
link (`flag`), leaving every other row token and child bullet byte-identical.
Ctrl+Enter on a waiting row opens the Category card, which ticks it and files
`[cat:: key]` in one gesture, while `!` marks or unmarks the row for flagging
without advancing; in the editor, `Alt+M` marks rows and `Alt+F` flags them
into an ordinary `#task` whose open/done/cancelled status resolves at read time
with zero rewrites back to `bank/YYYY-MM.md`
([[decisions:flagged-bank-rows-link-to-flag-tasks]]). The card stays open on
the next waiting row. A bank row never carries `#task`, so it is never a task,
and it is never a record note. An optional ` — note` tail carries Bryan's note,
and Space on the Category card writes it without leaving the row. `bob bank
check` lints every row. See `docs/bank.md`.
