---
origin: requested
scope: project
aliases:
  - flagged bank row groups
  - bank flag links
  - "|⚑"
summary: "Flagged bank rows carry bidirectional `[[<home>#^<id>|⚑]]` links to an ordinary unstamped NEW #task, with active flag status resolved at read time and zero rewrites back to bank/YYYY-MM.md."
---

**Applies to.** `bob-cli`, `bob-plugins` (`bob-ledger-tools`, `bob-navigation-hotkeys`),
and the Bob vault (`bank/YYYY-MM.md` and valid task homes).

**Claim.** Suspicious single or multi-row bank transaction groups are linked to an
ordinary unstamped Ready `#task` via one atomic guarded `bob bank flag` write:

- **Bidirectional wikilinks.** Each selected bank row receives
  `[[<home>#^<flag-id>|⚑]]` in its wikilink cluster before `— note` and `^bank-<hex>`
  (upgrading any bare `⚑` or `!!` in place while keeping every other token and child
  bullet byte-identical). The destination task carries `[created_at::]` /
  `[created::]` (no `[fresh::]`, no `#off`), an optional Zone-4 context note (`-n`),
  and a Zone-5 `- **Flagged rows**` drawer listing the selected rows chronologically
  ([[decisions:task-block-anatomy]], [[decisions:drawers-keep-their-names]],
  [[decisions:task-lines-carry-birth-and-close-minutes]],
  [[decisions:off-clock-follows-tag-then-note-default]]).
- **Morning review entry without a new tier.** Because the new task is an unstamped
  open Ready `#task`, it enters the `NEW` tier of the `]s` morning review
  automatically ([[decisions:ready-is-freshness-gated]],
  [[decisions:review-walk-is-tiered]]). Appending rows (`-a`) to a stamped Ready task
  clears `[fresh::]`/`[keeps::]` so it re-enters `NEW`, while `Next` `[*]` and
  `In Progress` `[/]` keep their sticky lanes ([[decisions:task-lanes-are-sticky]]).
- **Read-time resolution with zero close-time rewrites.** `bob bank list`, `report`,
  `check`, and Obsidian surfaces resolve `|⚑` links across active and `done/` notes
  with strictly bounded `O(distinct targets)` reads (never a vault-wide scan). Active
  `flagged` is true only for bare `⚑`/`!!` rows or rows with an `open` or `missing`
  flag task; closing (`[x]`) or cancelling (`[-]`) the flag task clears active
  `flagged` counts and settles live chips (`⚑ ✓` / `⚑ ✕`) with zero rewrites back to
  `bank/YYYY-MM.md` ([[decisions:project-cancel-takes-its-work]]).
- **Orthogonality and import guard.** Flagging stays orthogonal to `[ ]`/`[x]`
  acknowledgment and `[cat::]` filing; `bob bank import` excludes block links (`#^`) and
  flag links (`|⚑`) from repeat-merchant link learning so flagging one charge never
  propagates onto future imports.
- **UI contracts.** In `bank/YYYY-MM.md`, `Alt+M` (`KeyM`) stages a session mark basket
  across months and edits (and `!` toggles marks inside the Category Card without
  advancing), while `Alt+F` (`KeyF`, delegated from `bob-navigation-hotkeys` via
  `api.bank` v3) opens the Bank Flag Card defaulting to `cash.md`
  ([[decisions:bank-hub-is-path-canonical-never-area]]) and `+ New task` mode, warning
  on rows already linked to another open inquiry while refusing same-task duplicates,
  and honoring `Esc`/`Ctrl+[`/`q` close parity
  ([[decisions:q-and-ctrl-bracket-mirror-esc]]).

**Why.** Bank month notes are archival statement logs whose rows should not be churned
when an inquiry closes or cancels, yet suspicious charges need deterministic delivery
into the morning `]s` review and clear per-row status in `bank/YYYY-MM.md` and Month
Cards. Linking ordinary Ready `#task` blocks with `[[<home>#^<id>|⚑]]` reuses Bob's
existing task lifecycle, `bob task archive`, and `Ctrl+Shift+M` link rewrites without
inventing a new task type, a new `]s` review tier, or close-time bank-note mutations.

**Rejected alternatives.**

- **Editor trigger `Alt+Shift+F` or `gm`/`gF` vimrc mappings.** Rejected in favor of
  `Alt+F` paired with `Alt+M` and Category Card `!`, reusing macOS-safe `KeyF` capture
  and mirroring `Ctrl+Enter` delegation.
- **Remembering last-used destination home (`remember_last`).** Rejected in favor of
  fixed `cash` default (`bank.md` `parent`) so fast `Enter` stays deterministic while
  `kelly` and recent homes stay one `Tab` away.
- **Hard-refusing any already-flagged row (`hard_refuse`).** Rejected in favor of
  `warn_allow_second` (refusing same-task duplicates while warning and allowing a
  separate second inquiry).

**Cost.** `bob bank` read paths perform bounded per-target file probes/reads when rows
carry `|⚑` links; `bob bank flag` acquires the vault maintenance lock to edit both the
task home and touched `bank/YYYY-MM.md` notes atomically; and `task-link-marks`
suppresses `◯` on `|⚑` bank-row links while bank marks are active so live flag chips
render cleanly.

**Reopens when.** Flag inquiries need structured per-row resolution states beyond
`open`/`done`/`cancelled`/`missing`, or Bryan changes the `Alt+F` trigger, fixed `cash`
default, or `warn_allow_second` overlap policy.

**Evidence.** `research:202612/flagged_bank_row_groups/flagged_bank_row_groups__final.md`,
`plan:202612/flagged_bank_row_groups.md`, and epic `bob-cli-10y` accepted reviewer
decisions (`editor_trigger_key = alt_f`, `default_destination_home = fixed_cash`,
`overlap_policy = warn_allow_second`, `update_glossary_bank_row = yes`,
`add_flagged_bank_row_decision = yes`), implemented across `bob-cli` (`16d9ad36`,
`e66c7791`, `ba7af268`) and `bob-plugins` (`608784a7`, `302886fd`). See
[[glossary:bank-row]].
