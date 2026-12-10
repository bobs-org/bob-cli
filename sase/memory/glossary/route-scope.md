---
keyword: Route Scope
aliases:
  - "capture type filter"
  - "digit scope"
  - "scope digit"
---

A configured `@<digit>` token in an ordinary [[capture]] route slot that narrows the
route menu to one kind of destination; it is not a [[task-type]] lead (`#fix`), and it
never creates a project or note. Digits live only in config: `capture.route_scopes`
maps `1`–`9` to a closed set of seven kinds. The note kinds `album`, `notebook`, and
`prose` list [[album-note]], [[notebook]], and vault-root [[prose-note]] routes; the
task-home kinds `leaf`, `root`, `project`, and `area` list open [[leaf-project]]s, open
[[root-note]]s, open [[project-note]]s, and [[area-note]]s (inboxes included). With the
conventional `1`–`7` mapping, `@1`–`@3` and `@4`–`@7` differ only in their domains:
`@4`|`@5` split the task homes by role and `@6`|`@7` split them by type, so each home
sits in exactly one menu of each pair. A digit is a scope only when it is configured
and the next character is not a digit, so `@10` and `@2024` stay ordinary routes; `@@`,
`x@2`, and `@route:id` are never scopes. The parser reports a `route_scope` span with
`needs: ["route"]`. A scope is not a destination: `bob capture` refuses an unresolved
one (`route_scope_unresolved`) with zero writes, so pick a row from its menu, or use
`--route` for a literal digit-leading route. Rows match by rule B: a query matches when
it prefixes the stem or one of its `_`/`-` segments, and uniqueness counts the scope's
full domain, not the visible rows. Expansion is opt-in: with
`capture.route_scope_expand: unique`, Bob may expand a provably unique match at once
(`@1z` → `@sase_blog_zettel/`), per
[[decisions:route-scopes-expand-unique-word-boundary-matches]]. Bob owns the grammar,
domains, matching, and expansion; Bob Mac Capture is a thin client that renders what
`bob capture-complete` returns. Typing `.` at an empty item start reaches a scope
through the existing [[capture-alias]] (`.1z`). See bob-cli `docs/capture.md` "Route
scopes".
