---
keyword: Route Scopes Expand Unique Word-Boundary Matches
aliases:
  - route scope expansion
  - rule b
  - scoped route auto apply
summary:
  With route_scope_expand unique, a configured @<digit> scope query auto-applies
  only when it word-boundary matches exactly one stem of the scope's full domain
  and Bob's reparse proves the destination; no lead, notebook-only overtype.
metadata:
  status: superseded-in-part
  superseded_by:
    - decisions:route-scopes-cover-task-homes
  decided: 2026-12-10
---

*Accepted · project*

**Applies to.** bob-cli `capture-complete` in the `route` context under a
configured `@<digit>` route scope ([[glossary:route-scope]]), and Bob Mac
Capture, which applies the proposal. Type and Pomodoro-name expansion keep
[[decisions:capture-expands-unique-type-prefixes]] unchanged.

**Claim.** With `capture.route_scope_expand: unique`, Bob may add the existing
additive `auto_apply` proposal to a scoped route menu (rule B). A query
*matches* a row when, ignoring case, it is a prefix of the stem (the route
without a trailing `/`) or of one of its `_`- or `-`-delimited segments;
substring rows are listed but never count. Bob proposes a row only when the
caret ends the scope token, the query after the digit is nonempty, unquoted,
and unescaped, exactly one stem in the scope's full pre-filter domain matches
(visible rows never prove uniqueness, and an exact stem that also starts
another stem stays a menu), and reparsing the draft with the row's
replacement proves the destination: no `route_scope` remains, the route
resolves to that row in its kind's form (album `record_route` on `dir/`,
notebook note route, prose route plus `#`), and nothing is gained beyond that
destination's next step (record title, note, or section). This destination
proof replaces the type rule's mode-equality check, because a scope changes
the item's mode on purpose. `peel` is the scope token minus its last
character; there is no lead; `overtype` is set only on notebook rows reached
by a stem prefix, since album and prose rows open a menu that the next
letters filter. Each scoped row may carry `accelerator`, the shortest
rule-B query that selects only it. The Mac reuses the type expansion's arm,
peel, undo, and Return-grace reflexes per
[[decisions:mac-capture-is-a-thin-client]].

**Why.** A digit already cuts `@sa`'s 38 mixed matches to 8 albums, 38
notebooks, or 2 prose notes, where one or two characters are usually unique.
Measured on the live vault, a tiered rule (fire on the best-ranked tier)
misfired 12 times among notebooks; substring-anywhere had no misfires but more
competitors, so it needed more keys; prefix-only cannot reach
`sase_blog_zettel` from `@1z` (or `.1z`, which reaches the scope through the
item-start dot alias). Rule B keeps the type rule's guarantees: Bob proves
uniqueness over the whole domain and the parser proves the edit, so a
visible-row count or client matching is never the proof.

**Cost.** Vocabulary drift changes which queries expand: a new album starting
with `p` steals a one-key shortcut, failing safe to the menu, and the
accelerator underline shows the change. Accelerators share one destination
proof per menu, so a row-specific parse failure can leave a hint whose query
then shows the menu instead of expanding. The proposal reads the one selected
album or notebook to build the reparse policy.

Superseded in part: the overtype clause (`overtype` set only on notebook rows
reached by a stem prefix) is retired by
[[decisions:route-scopes-cover-task-homes]], which sets it on every scoped row
without a continuation, for stem-prefix and segment matches alike.

**Reopens when.** Bryan wants titles or summaries to match, fuzzy or
subsequence matching, expansion without the opt-in setting, or scopes in more
positions (`@@`, transfer, `@route:id`).

Evidence: `plan:202612/capture_digit_route_scopes.md` (phase `scope-expand`,
decision `memory_scope_decision_record`);
`research:202612/capture_digit_route_scopes/capture_digit_route_scopes__final.md`;
`docs/capture.md` "Route scope expansion"; epic `bob-cli-we` commits `983b5134`
(scoped menus) and the `bob-cli-we.4` expansion commit.
