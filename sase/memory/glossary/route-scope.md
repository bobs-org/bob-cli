---
keyword: Route Scope
aliases:
  - "scope digit"
---

A configured `@<digit>` token in an ordinary [[capture]] route slot that narrows the
route menu to one note kind. `capture.route_scopes` maps single digits `1`–`9` to
`album`, `notebook`, or `prose`; with `1: album`, `@1` lists only [[album-note]]
routes, a notebook digit lists only [[notebook]] routes, and a prose digit lists only
root [[prose-note]] routes (accepting one inserts `stem#` and opens its section menu).
A digit is a scope only when it is configured and the next character is not a digit,
so `@10` and `@2024` stay ordinary routes; `@@`, `x@2`, and `@route:id` are never
scopes. A scope is not a destination: `bob capture` refuses an unresolved one
(`route_scope_unresolved`) with zero writes, so pick a row from its menu, or use
`--route` for a literal digit-leading route. With `capture.route_scope_expand:
unique`, a query that word-boundary matches exactly one stem expands at once (`@1z` →
`@sase_blog_zettel/`), per [[decisions:route-scopes-expand-unique-word-boundary-matches]].
Typing `.` at an empty item start reaches a scope through the existing
[[capture-alias]] (`.1z`). See bob-cli `docs/capture.md` "Route scopes".
