---
title: "Acknowledge bank transactions"
description: "File a week of bank rows in two minutes: Monday's QFX import, the Category card walk, the mid-week glance, and account status."
tags:
  - CLI
  - Obsidian
---

# Acknowledge bank transactions

Bank tracking is one Monday chore. Download the QFX, run one import, then
file each waiting row with one key: Ctrl+Enter opens the Category card, a
single key files the row's category, and the cursor lands on the next
waiting row. A week of transactions takes about two minutes.

Exact grammar, totals, and findings live in [Bank](../bank.md).

## Before you start

Install the CLI, point it at the vault, and enable **Bob Ledger Tools**.
`bank.md` already holds the `bank:` block and a `view: queue` card. The
default account is Wells Fargo checking.

## 1. Download and import on Monday

Open the weekly **Bank** chore and follow its Wells Fargo link (Download
Account Activity sign-on). Pick Checking and Quicken (QFX), keep the
default dates (at least 14 days back, so the overlap heals a skipped
week), and run one command on the Mac:

```bash
bob bank import -D ~/Downloads/*.qfx
```

`-D` deletes each download after the whole batch is recorded. The QFX
holds the full account number, so deletion is the point: no PII stays on
disk, and a refused or failed import keeps every file. It also works
from Command Mode: Enter previews the diffs and the would-delete list,
and Ctrl+Enter imports and deletes.

```text { .no-copy title="Output" }
~/Downloads/Checking1.qfx · checking · 2026-11-01–2026-11-14
  New 4 · matched 0 · seen 0 · ambiguous 0 · before start 0
  Out $279.24 · In +$2,500.00
Accounts:
  WF Checking · unverified
Affected: .bob/bank/mac.jsonl, bank/2026-11.md
Committed bank: import 4 rows (checking) (93af45072163384ce068c0f4d998408c9f7ff5d0)
Sync: pre ok, post ok
Deleted ~/Downloads/Checking1.qfx
Next: file the 4 waiting rows in bank/2026-11.md — ]b walks them oldest first, Ctrl+Enter files each (or bob bank to list them).
```

Import writes new rows unchecked, matches typed rows by account, exact
cents, and a short date window, and commits once. It ends by naming the
walk. A second import of the same file is a no-op. `-d` prints the exact
diffs without writing.

In last week's note, write one line: what surprised you?

## 2. File each waiting row with one key

In the month note, `]b` jumps to the oldest waiting row (`[b` takes the
newest), and each `]b` steps to the next one. Ctrl+Enter on a waiting row
opens the Category card.
Bob's suggestion is highlighted: ↵ (or a second Ctrl+Enter) accepts it, a
letter picks another category, `-` files the row with no category, and
Esc cancels. If none of the tiles fit, `+` (or unshifted `=`) opens a New
category stage: type a Label, optionally a Group and Key, and Enter to add
it and file this row. Esc closes the stage without adding. Each filing
ticks the row and writes `[cat:: key]` in one undo step. The card stays
open on the next waiting row, so the next key files it, and Esc leaves the
cursor there. After the last row, a notice reports the session (rows, time,
and accepted / picked / no-category counts) and names any other months that
still hold waiting rows.

To remember why you bought something, press Space on the card. A note
line opens under the payee: type the reason and press Enter. The note
lands in the row's `— note` tail as its own undo step, and the card stays
on the same row, still waiting, so the next key files it. Space on a row
with a note edits it, and an empty Enter removes it. Esc backs out without
writing. A note with links or fields stays a hand edit on the row. The
end-of-walk notice also counts notes.

Ctrl+Enter on a ticked row only unticks it: no card, no jump.
**Bank: set category** opens the same card on any row later without
touching its checkbox, so a correction never disturbs the tick; there `-`
(or Delete) removes the category. **Bank: note this row** opens only the
note line.

To investigate a suspicious charge or group of charges without losing
your filing rhythm:

- Inside the Category card, press `!` to mark or unmark the current row
  while staying on it, then file it as usual. When the walk finishes
  with marked rows, press Enter on the summary screen to flag them.
- In any `bank/YYYY-MM.md` note, press `Alt+M` to toggle a row mark
  (or a Visual selection / Vim `N<Alt+M>` count), and `Alt+Shift+M` to
  clear marks. Marks stay in memory across months and edits with an
  amber gutter rail and a floating staging pill.
- Press `Alt+F` (on marked rows, or directly on a single row with no
  marks) to open the **Bank Flag Card**: review or edit the title, pick
  a destination home (`cash.md` by default, or `kelly.md` / another area
  or project), optionally press `Ctrl+Tab` to append to an existing open
  flag task, add a context note, and press Enter (or Shift+Enter to jump
  to the new task). Bob writes bidirectional `|⚑` links into an
  unstamped `NEW` morning-review `#task` so the inquiry surfaces in your
  next `]s` review. Completing (`[x]`) or cancelling (`[-]`) that task
  settles the chip (`⚑ ✓` / `⚑ ✕`) and clears active flagged counts
  automatically without rewriting `bank/YYYY-MM.md`.

Row basics: `$` is required, `+` is money in, `⚑` or `!!` marks a manual
flag (upgraded to a `[[<home>#^<id>|⚑]]` task link when flagged), and
`—` or `--` starts a note. `[cat:: cash]` is an ATM; an `[acct:: cash]`
row traces where that cash went and never counts in Out.

## 3. Glance mid-week (optional)

Typing a row still acknowledges it. Open today's heading and type each
posted row ticked; in a bank month note, Enter after a row continues with
`- [x] $`. Typed rows match the next import by account, cents, and date.
Completing the chore with nothing new is the record; do not write a fake
`$0.00` row.

```bash
bob bank ensure -D today
```

```text { .no-copy title="Output" }
Created heading Thu Nov 12 in bank/2026-11.md
bank/2026-11.md:12
```

In Obsidian, **Bank: open today** runs the same ensure and parks the
cursor on that line. Type:

```markdown
- [x] $6.45 Corner Cafe [cat:: coffee]
```

Today's daily note keeps its quiet chip,
`🏦 out $17.96 · in +$0.00`. A click ensures that day and jumps there.

## 4. Catch up after a lapse

Import fills the days you skipped. Bulk paths stay tick-only and never set
a category: acknowledge a whole day with `bob bank ack -D YYYY-MM-DD` or
**Bank: acknowledge this day**, or click waiting checkboxes. Then walk the
rows with `]b` — `]B` / `[B` jump whole days, which covers the multi-month
catch-up — and fix stragglers with **Bank: set category**. Then:

```bash
bob bank check
bob bank list -F
bob bank report
```

A deleted imported row stays deleted until you restore it on purpose:

```bash
bob bank import -F
```

## 5. Edit the categories

`bank.categories` in `bank.md` is an ordered map from key to emoji label.
A value is either a scalar or a mapping with a hotkey, a group, and a
hidden flag:

```yaml
categories:
  coffee: { label: ☕ Coffee, hotkey: c, group: Everyday }
  kids: { label: 🧸 Kids, hidden: true }
  transit: 🚆 Transit
```

Hotkeys are one character in `a-z0-9` (`q` always cancels the card).
Groups name the card's sections. A hidden category stays valid on rows, in
`check`, and in totals, but is never offered. Built-ins always exist
(`income` i, `refund` r, `transfer` t, `cash` a, under Money moves) and may
be overridden. Renames are free while no row carries a category, and new
rules stay rare: after one filing, learning suggests the repeat.

## 6. Read the status chips

| Status | Meaning |
| --- | --- |
| `balanced` | Coverage, presence, and the bank's ledger balance all hold |
| `delta` | The reconstructed ledger disagrees; `check` lists missing or edited rows |
| `gap` | QFX windows have a hole from `start` through the latest balance date |
| `stale` | The last QFX balance is older than `stale_after` (10 days) |
| `unverified` | No QFX ledger balance yet, including CSV-only |
| `untracked` | A `cash` account |

`bob bank` never says you are caught up while an account is stale, has a
gap, or shows a Δ.

## If it goes wrong

`bob bank check` names every finding. A malformed QFX refuses the whole
batch (exit 2) and writes nothing. Possible twins are listed; delete one,
bob never merges. An ignored `.bob/bank/<host>.jsonl` is refused until
`!/.bob/bank/*.jsonl` is on the vault `.gitignore` allowlist. If the card
opens restricted (Enter, Space, and Esc only), update the plugins and retry:
Ctrl+Enter keeps its plain tick in the meantime.

## Related

- [Bank](../bank.md)
- [bob bank](../reference/cli/bank.md)
- [Bob Ledger Tools](../reference/plugins/bob-ledger-tools.md)
- [Vault Git sync](../vault-git-sync.md)
