---
metadata:
  status: superseded-in-part
  superseded_by:
    - decisions:capture-type-expansion-types-the-lead
    - decisions:type-accelerators-claim-one-letter
    - decisions:route-scopes-expand-unique-word-boundary-matches
    - decisions:task-tags-expand-unique-matches
  requested: project
  aliases:
    - configured type prefix expansion
    - capture auto apply
    - unique type prefix completion
summary: >-
  Bob may auto-apply only a visible, parser-safe unique prefix of one
  configured type; the Mac applies that proposal after one typed character.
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

The Mac is a [[decisions:mac-capture-is-a-thin-client]]: it applies Bob's
replacement after one live typed character, as its own undo group, when draft,
caret, and generation still match. Expansion is marker-only. Backspace peels
to Bob's `peel` and reopens the menu; ⌘Z restores the literal typed text;
neither re-expands. Tab on the armed state inserts the row's type lead or is
consumed; a Return within ~350 ms of the expansion, including a Return held
while Bob answers, acts as that Tab. Remaining `=`/`x=` name letters are
absorbed case-insensitively; `#` absorbs one trailing Space and no letters.
Each menu row underlines Bob's `accelerator` prefix. Hidden configured types
block uniqueness per [[decisions:theme-hide-is-recent-only]] and are never
the expansion target.

Superseded in part: the lead clause (marker-only expansion, Tab-for-lead,
Return grace, and the rejected expand-with-lead) is retired by
[[decisions:capture-type-expansion-types-the-lead]]. The prefix-only target
clause and shortest-prefix `accelerator` clause are retired by
[[decisions:type-accelerators-claim-one-letter]]. The "only for
`task_type`, `pomodoro_start_name`, and `pomodoro_past_name`" clause no longer
covers configured `@<digit>` route scopes, which expand under the sibling
[[decisions:route-scopes-expand-unique-word-boundary-matches]]. Nor does it cover
the `task_tag` context, whose `%o:` tags expand under
[[decisions:task-tags-expand-unique-matches]].

Existing Pomodoro-name selection keeps its established prefix fallback when
no `auto_apply` proposal applies. This decision does not require an exact
commit to select an existing session.

**Why.** Configured type prefixes can select a row without making an
ambiguous or parser-invalid edit. Bob already owns the configured vocabulary,
Today-name collisions, candidate visibility, replacement spelling, and
capture parser, so the proposal uses those same facts and lets clients treat
it as a hint. Keeping the fields additive and optional lets older clients
continue to show the menu. The Mac applies those bytes; it does not decide
eligibility.

Rejected alternatives:

- **Auto-applying any fuzzy match.** Substring matches and ambiguous prefixes
  do not prove the user's intended configured type.
- **Expanding quoted or escaped text.** Those spellings communicate literal
  input and must keep their exact-name behavior.
- **Making prefix expansion a new session-selection rule.** Existing
  selection fallback remains in force when completion cannot prove a unique
  configured prefix.
- **Moving candidate matching or parsing into each client / client-side row
  counting.** Clients would risk different results from Bob's configured
  types, Today blockers, or grammar. Visible-row count is not uniqueness.
- **The rewrite lane.** Expansion is a completion apply, not a
  `capture-rewrite`, so a failed or stale rewrite cannot leave a prefix in
  the draft.
- **Expand-with-lead.** Applying the type and its title word in one step
  would skip the marker-only expansion and the Tab-for-lead reflex.
- **Letter absorption on `#`.** Prose follows the type marker, so remaining
  name letters must type into the title.

**Cost.** Clients that want the shortcut must consume `auto_apply` and
`accelerator`; clients that ignore them retain the existing picker. Completion
performs an editor reparse only for visible configured rows in the three
eligible contexts. Vocabulary drift changes which prefixes expand.

**Reopens when.** Bryan wants different eligible contexts, ambiguity rules, or
client behavior for configured type expansion.

Evidence: `plan:202612/capture_type_unique_prefix_expansion.md`;
`research:202612/capture_type_auto_apply/capture_type_auto_apply.md`;
`docs/capture.md`; this epic's commits.
