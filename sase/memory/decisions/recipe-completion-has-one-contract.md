---
keyword: Recipe Completion Has One Contract
summary: >-
  Obsidian and Bob Mac Capture follow the same ten rules for `sase lsp` completion inside
  a recipe, held together by one byte-identical fixture: a bare `#` waits for a letter,
  `%` opens at once, and no visible rows means no keys taken.
aliases:
  - SASE completion contract
  - recipe completion rules
  - bare hash waits
metadata:
  status: accepted
  decided: 2026-12-22
---

**Applies to.** The `bob-sase` plugin in bob-plugins and `SaseCompletionRules` with
`SaseLspStore` in Bob Mac Capture, inside a focused, editable recipe payload with one
caret. The token is the run of non-whitespace before the caret on that line. A trigger is
a character the server advertises.

**Claim.** Both clients follow these ten rules.

1. **Typing opens it.** A typed character asks when its token holds a trigger. Deleting
   only refreshes an open session. Paste, undo, caret moves, preload and program edits
   never open it.
2. **A bare `#` waits, `%` opens at once.** `#` fetches silently and shows rows from the
   next letter. Every other trigger shows rows as soon as they arrive.
3. **Ctrl+Space asks anywhere,** even at a bare `#` or on an empty line.
4. **Requests say why.** Automatic ones send `triggerKind: 2` with the token's last
   trigger. Ctrl+Space sends `triggerKind: 1`.
5. **The list holds still.** Rows narrow in place while the token grows. Fresh rows
   replace them in server order, and a chosen row stays chosen if it survives.
6. **Only the chosen row is accepted,** against the current text and a current reply. An
   accept during a refresh waits at most 250 ms, then leaves the text alone. It never
   takes another row and never submits.
7. **Return is decided at keydown.** With no visible rows, Return, Tab and navigation
   belong to the host at once. If the selected row would change nothing, Return also goes
   to the host. Otherwise it accepts.
8. **Escape means it.** Escape or Ctrl+[ silences that token until the caret leaves it or
   Ctrl+Space asks again, as in [[decisions:q-and-ctrl-bracket-mirror-esc]].
9. **Whitespace closes it** and sends no completion request.
10. **A cold server catches up.** The latest eligible input is asked again once the server
    is ready, if it is still current. Typing never waits for startup.

The shared cases live in bob-plugins `scripts/fixtures/sase-completion-contract.json` and
bob-mac-capture `Tests/Fixtures/sase-completion-contract.json`. The two files are byte
for byte the same, and each client runs every case through its production decisions.
Change both files together.

The server alone decides which rows exist and what they insert. A client only narrows them
by the letters typed and never parses recipe syntax, which is
[[decisions:mac-capture-is-a-thin-client]] applied to `sase lsp`. Rule 5 is the "hold,
never blank" clause of [[decisions:capture-keystrokes-have-latency-budgets]].

**Why.** Bryan asked for completion "when a character is pressed after `#`" and "when `%`
is typed". Both clients already had completion, and each failed in its own way: Capture
hid every `%m:` value and could swallow Return with no rows on screen, while Obsidian
dropped the menu on each edit and missed anything typed before the server was ready.
Rejected alternatives:

- **Let each client keep its own rules.** That is how the two sets of defects arose.
- **Open on a bare `#`.** It is not what Bryan asked for, and it lists the whole catalog:
  117 rows on athena when this was planned.
- **Accept the row at the same position after a refresh.** The new list can hold a
  different row there.

**Cost.** A rule change lands in two repositories and two languages. The byte comparison
is a manual step, because no CI job sees both files. An older `sase lsp` still offers
nothing after a finished directive on the same line and lists files after prose, whatever
the clients do.

**Reopens when.** Bryan wants a bare `#` to open the menu, a third client needs recipe
completion, or one platform cannot follow a rule.

Evidence: approved plan `plan:202612/recipe_completion.md` (epic `bob-cli-133.1`,
`record_contract = yes`); the request on bead `bob-cli-133`; bob-plugins `88d01ee4`,
`9a94cb23` and `838d92cc`; bob-mac-capture `562830e3` and `f874cef9`; sase-core
`c93dba56`; fixture sha256 `e5633d3e27153d32`.
