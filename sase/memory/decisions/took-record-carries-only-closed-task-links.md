---
keyword: A Took Record Carries Only The Closed Task's Links
aliases:
  - took identity scope
  - identity-scoped past record
  - took record scope
summary: >-
  A `-T/--took` record writes a fresh closed Pomodoro holding only the closed
  task's dedicated link and child notes, leaving sibling links, prose, and the
  placeholder intact unless emptied.
metadata:
  status: accepted
  decided: 2026-12-18
---

**Applies to.** `bob-cli` capture (`-T/--took`, `past_record` offer, and the
identity-scoped past record engine), `task_complete` retirement overrides, and
clients selecting from `past_record`.

**Claim.** A Took record never reuses the source untimed placeholder the way `x=NAME`
does. Instead, `bob capture -T/--took` plans placement with the shared `x=` past
planner (preflight, overlap guards, `!` trims, clock pins, and chronological insert),
names the new closed row from the closed task's effective type via `settle_closed`
(falling back to the placeholder's name, gated by
[[decisions:pomodoro-names-are-configured-types]] for explicit answer names),
and moves only that resolved `(vault-relative path, block ID)` identity's dedicated
link bullet plus its own child notes into the fresh row in canonical struck form
(`🍅 ~~[[…]]~~`). Sibling links, sibling notes, prose bullets, and the source
placeholder remain in place; the placeholder is removed only when that operation
emptied it ([[decisions:consumption-keeps-notes-and-recorded-time]]). Every other
completed identity in the same capture keeps normal retirement rules and can never
land in the new row. `bob task reconcile` passes no override and stays byte-identical.

This deliberately scopes closes by task identity rather than placeholder reuse:
[[decisions:named-clock-pins-record-their-placeholder]] continues to govern `x=`
clock pins unchanged (because a clock pin's placement suffix says *when*, not *what*),
whereas a Took close already knows *what* task closed and records only that identity.

**Why.** In the 63-day vault git census, 62% of exact-flow placeholders held sibling
links beside the closed task. Reusing the placeholder (the `x=NAME` rule) falsely
credited those sibling links as worked in the new session, and disposable-vault write
experiments showed that `x=NAME` placeholder reuse also dragged unrelated prose notes
(such as "for later") under the placeholder into completed history. Client-composed
positional drafts (`x=NAME<n>=!<k>`) additionally go stale whenever the lineup shifts
between preview and commit, and `x=` completes write date-only completions without
`[closed_at::]` minutes ([[decisions:task-lines-carry-birth-and-close-minutes]]).
Selecting by resolved task identity eliminates positional drift, protects siblings
and prose, and keeps `bob` as the sole ledger writer.

Rejected alternatives:

- **Reuse the source placeholder like `x=NAME`.** Credits sibling links (62% of real
  cases) and moves unrelated placeholder prose into history.
- **Compile a client-side `x=NAME<n>=!<k>` draft.** Positional indices go stale
  between preview and commit, inherit placeholder reuse, and skip `[closed_at::]`.
- **Append a second link via `x=<n> @note:id`.** Leaves the original unstruck link
  stranded under the placeholder and duplicates the link.

**Cost.** `retire_completed_links_with_override` and the reconcile structural planner
accept an optional per-identity destination override used solely by `-T/--took`; the
engine re-verifies eligibility and fresh coordinates at commit over staged text.

**Reopens when.** Batch multi-task Took closes introduce an explicit multi-identity
selection set, or `x=` placeholder semantics themselves change.

**Evidence.** `research:202612/ctrl_enter_took_card/ctrl_enter_took_card__final.md`
(§2 62% sibling-link census; §3 12 disposable-vault write experiments demonstrating
sibling credit and prose drag), `plan:202612/took_card.md`,
`plan:202612/took_record_engine.md`, and epic `bob-cli-109`. See also
[[decisions:closing-a-planned-task-asks-how-long-it-took]] and
[[decisions:named-clock-pins-record-their-placeholder]].
