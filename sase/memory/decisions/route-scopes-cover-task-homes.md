---
keyword: Route Scopes Cover Task Homes
aliases:
  - task-home route scopes
  - leaf root project area scopes
  - continuation-less overtype
summary:
  Route-scope kinds leaf, root, project, and area filter capture's task homes by
  HomeResolver role (4|5) or note type (6|7), with row detail; every scoped row
  without a continuation overtypes after a prefix or segment match.
metadata:
  status: superseded-in-part
  decided: 2026-12-10
  superseded_by: decisions:vault-root-file-is-configured
---

*Accepted · project*

**Applies to.** bob-cli `capture-complete` under a configured `@<digit>` route
scope ([[glossary:route-scope]]) whose kind is `leaf`, `root`, `project`, or
`area`, the overtype of every rule-B scoped proposal, and Bob Mac Capture,
which renders and applies what bob returns. Matching, uniqueness, peel, and
accelerators otherwise stay
[[decisions:route-scopes-expand-unique-word-boundary-matches]].

**Claim.** Four more config-only kinds share the route-scope overlay, with no
new sigil and no grammar bump. Each filters the warm `capture-targets` area,
project, and inbox rows, so terminal projects stay out. `leaf` lists open
project notes whose Stats root parent is another note. `root` lists area notes
at any depth plus open project notes that are their own root parent
(`root: true`, top-level, or orphan). `project` lists every open project note.
`area` lists every area note. Digits 4|5 split the task homes by role, and 6|7
split them by type, so `leaf ⊆ project`, `area ⊆ root`, and every home appears
in exactly one role menu and one type menu. Membership classifies the row's
note, never its presentation: inbox area notes are in `root` and `area`, and
the exact path `root.md` is never a row. Roles come from `HomeResolver` over an
index built once per request from the snapshot the inventory scan already
loaded (no body reads, no second root algorithm); a task's `[root::]` field
never changes a note's role. Accepting a home row inserts the bare stem with
no continuation. Scoped home rows add `breadcrumb`, `summary`, `status`, and
`role`; `route_scope` adds `description`, `broader`, and `legend`. Under
`route_scope_expand: unique`, home rows expand by rule B; the destination
proof is a plain `@stem` route span with no new need or diagnostic. Every
scoped row with no continuation (notebook and the four home kinds) reports
`overtype` as the stem's letters after the matched query, for a stem-prefix
and a segment match alike (a segment match continues after the leftmost
segment that starts with the query). Album and prose rows, which continue into
a menu, keep `null`. A digit-led query is never an accelerator.

**Why.** Rulings D1–D7 of the research report. Four digits, not two (D1):
Bryan asked for the four-way split twice, and the measured worked queries
show each digit changing an outcome (`@5bob` fires while `@6bob` is a 5-row
menu, `@7job` fires while `@5job` is a menu). One short noun per slug (D2)
parallels `album`/`notebook`/`prose`. One Root Note meaning and one Route Scope
strand (D3, D4) keep the vocabulary single. Overtype widens (D5) because 33 of
38 live leaves start with `sase_`, so almost every `@4`/`@6` expansion is a
segment match, and a fast-typed `@4monitor` otherwise becomes
`@sase_monitoritor`, which capture silently files into a brand-new note;
absorption is per-character equality, so it never eats text that differs.
`HomeResolver` (D6) keeps roles equal to Stats and keep-moving by
construction, where the easy `kind == project && parent_is_project` misses
`root: true`, orphans, inbox parents, and canonical link resolution. Inboxes
are areas (D7): a filter named "Areas" that hid five area notes would lie.

**Cost.** Two overlapping menus per home ask Bryan to learn the role/type
mnemonic. The role pass runs on `@4`, `@5`, and `@6` (about 0.7 ms per request
over 63 homes). A config naming a kind an older bob does not know leaves that
digit unreserved, so `@4foo` mints `4foo.md` until every host upgrades. With
4–7 configured, a route literally named `4x`…`7x` is reachable only through
`--route`. A within-stem ambiguity (`set` on `sase_set_settings`) absorbs
after the leftmost segment, which can stop absorbing early.

**Reopens when.** Stats changes what a root parent is; frecency ranking lands
in scoped menus; Bryan wants more task-home kinds, titles or summaries to
match, or the filter stored in the draft.

Evidence: `plan:202612/task_home_route_scopes_1.md` (phases `home-scopes` and
`home-expand`, decisions `segment_overtype`, `home_row_detail`, and
`memory_home_scope_decision`);
`research:202612/task_home_route_scopes/task_home_route_scopes__final.md`
(rulings D1–D8, worked queries); `docs/capture.md` "Route scopes" and "Route
scope expansion"; epic `bob-cli-wm` commits `2459b827` (kinds, roles, domains,
row detail) and the `bob-cli-wm.2` home-expand commit (overtype, home
expansion, a live worked-query re-measure that matched the report in every
cell).

Superseded in part: the excluded vault-root path is no longer hard-coded to
`root.md`; route scopes exclude the exact top-level file named by
`vault.root_file` (default `root`, Bryan's `life`). See
[[decisions:vault-root-file-is-configured]].
