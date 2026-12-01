---
metadata:
  requested: project
  aliases:
    - configured type prefix expansion
    - capture auto apply
    - unique type prefix completion
summary: >-
  Bob may auto-apply only a visible, parser-safe unique prefix of one
  configured type in task-type and Pomodoro name completion.
---

# Capture Expands Unique Type Prefixes

**Applies to.** bob-cli, bob-plugins, Bob Mac Capture, the Bob vault.

**Claim.** Capture completion may offer an additive `auto_apply` proposal only
for `task_type`, `pomodoro_start_name`, and `pomodoro_past_name` when a
nonempty, unquoted, unescaped, single-component query is a unique prefix of
one configured type. Hidden configured types count as competitors and cannot
be selected. The proposed target must be visible in the current response,
not refused or hidden, and applying its existing replacement must preserve
the item's editor mode and add no diagnostic. `task_type` prefixes that
overlap reserved clock tags stay ambiguous. A different selectable Today
Pomodoro name that shares a Pomodoro-name prefix also blocks that prefix;
running-session utilities and rows requiring a name do not. A proposal is
omitted when applying the replacement would not change the draft. Per-row
`accelerator` values identify the shortest prefix that passes the same gates.
The additive proposal carries the target row index, peel text and caret, and
Pomodoro `overtype` where relevant; the JSON schema and capture grammar do not
change.

Existing Pomodoro-name selection keeps its established prefix fallback when
no `auto_apply` proposal applies. This decision does not require an exact
commit to select an existing session.

**Why.** Configured type prefixes can select a row without making an
ambiguous or parser-invalid edit. Bob already owns the configured vocabulary,
Today-name collisions, candidate visibility, replacement spelling, and
capture parser, so the proposal uses those same facts and lets clients treat
it as a hint. Keeping the fields additive and optional lets older clients
continue to show the menu.

Rejected alternatives:

- **Auto-applying any fuzzy match.** Substring matches and ambiguous prefixes
  do not prove the user's intended configured type.
- **Expanding quoted or escaped text.** Those spellings communicate literal
  input and must keep their exact-name behavior.
- **Making prefix expansion a new session-selection rule.** Existing
  selection fallback remains in force when completion cannot prove a unique
  configured prefix.
- **Moving candidate matching or parsing into each client.** Clients would
  risk different results from Bob's configured types, Today blockers, or
  grammar.

**Cost.** Clients that want the shortcut must consume `auto_apply` and
`accelerator`; clients that ignore them retain the existing picker. Completion
performs an editor reparse only for visible configured rows in the three
eligible contexts.

**Reopens when.** Bryan wants different eligible contexts, ambiguity rules, or
client behavior for configured type expansion.

Evidence: `plan:202612/capture_type_unique_prefix_expansion.md`;
`docs/capture.md`; this phase's commit.
