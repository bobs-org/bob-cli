---
keyword: Capture Percent O Tags Tasks
aliases:
  - percent o tag directive
  - task tag directive
  - task tag catalog
summary:
  "One line-owned `%o:<tag>` directive writes tags from one closed, ordered catalog onto
  new tasks in typed order; the five reserved built-ins always parse, and bare `%o` and
  `%a` retire with rewrites (grammar 50)."
metadata:
  status: superseded-in-part
  decided: 2026-12-15
  superseded_by:
    - decisions:capture-tags-existing-tasks
---

**Applies to.** bob-cli capture and Bob Mac Capture (thin client; the Mac learns no tag
vocabulary).

**Claim.** Capture tags a task through one line-owned task directive, `%o:<tag>`, at
either edge of its line, resolved against one closed, ordered task-tag catalog. The name
matches ignoring ASCII case and Bob writes the catalog spelling. The five reserved
built-ins (`agent`, `agent_plan`, `agent_research`, `off`, `on`) always parse; the
built-in default adds `hide`. Tags Bob's own writers own (`#task`, `#prj`, `#ref`, …)
and the deprecated clock spellings are never catalog names. v1 is new-task only. Tags
are written after the task title in typed order, byte-identical to hand-typed trailing
tags. A task takes at most one tag per group (clock, agent), checked against the line's
typed tags too; ungrouped tags conflict only with themselves. Bare `%o` and `%a` are
retired with rewrites: bare `%o` is incomplete (one-click `%o:off`), and `%a` refuses
with `%o:agent`. Malformed spellings refuse with rewrites, never silent aliases.

**Why.** The per-tag pattern had cost about 3.3k lines for two tags, each with its own
kind, policy, splice, span, and menu row, and it had already drifted: the Mac never
painted `agent_request`. Ten `%` letters were claimed, and `#hide`, `#agent_plan`,
`#agent_research`, and `#on` had no gesture. A closed vocabulary turns a silent
`#agnet` into a parse-time refusal with a near-name rewrite. `%a` never shipped in a
release, so retiring it broke no released contract. Rejected alternatives:

- **Per-tag letters.** The letters run out, and each tag copies the whole stack again.
- **Overloading edge `#`.** Free edge `#` is the type sigil with one-key expansion, so
  `#hide` would collide with type machinery.
- **`%#tag`.** A shifted chord, a zsh glob, and it breaks the `%` menu filter.
- **Glued `%otag`.** Unreadable; it now refuses with a `%o:<tag>` rewrite.
- **Free-form or vault-scraped tags.** Typos become permanent tags, the vault tag cloud
  is structural noise, and per-keystroke vault reads would break
  `decisions:capture-keystrokes-have-latency-budgets`.
- **Keeping bare `%o` as `#off`.** Every tag gesture passes through `%o`, so a hurried
  Return on the way to `%o:agent` would silently write `#off`; `#off` muscle memory was
  near zero because `offclock: true` note defaults carry routine off-clock work.

**Cost.** Grammar 50 (`feat(capture)!`), and off-clock now takes 4–5 keys
(`%o:off`) instead of 2. The bare-`%o` transition rewrite stays until a later train
drops it.

**Reopens when.** Capture should tag existing tasks (`@route:id %o:agent`), which needs
its own record and the guarded task-edit path, or a second consumer of the tag
vocabulary appears.

**Evidence.** `plan:202612/percent_o_tag_family.md`;
`plan:202612/percent_o_grammar_50.md`;
`research:202612/percent_o_tag_family/percent_o_tag_family__final.md`; bob-cli
`485f2589f` (`feat(capture)!`, grammar 50), with `4f3a34d05` (catalog plumbing) and
`ab27442d4` (coverage and the misplaced-tag guard).

Supersedes in part [[decisions:capture-percent-o-writes-off]]: bare `%o` no longer
writes `#off`; its new-task-only and existing-clock-tag clauses stand.

Superseded in part by [[decisions:capture-tags-existing-tasks]]: the new-task-only restriction has a guarded explicit-plus-target exception.
