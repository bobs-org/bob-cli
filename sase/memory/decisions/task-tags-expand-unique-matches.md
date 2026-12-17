---
keyword: Task Tags Expand Unique Matches
aliases:
  - tag expansion
  - task tag auto apply
  - percent o expansion
summary:
  "In the `task_tag` context a typed `%o:` name auto-applies once it proves one tag over
  the full catalog (claimed letter, else unique name prefix, else unique `_`/`-`/`/`
  segment) and Bob's reparse proves the edit; no trailing space, overtype absorbs."
metadata:
  status: superseded-in-part
  decided: 2026-12-15
  superseded_by:
    - decisions:capture-tags-existing-tasks
---

**Applies to.** bob-cli `capture-complete` in the `task_tag` context (the TAGS menu of
[[decisions:capture-percent-o-tags-tasks]]), and Bob Mac Capture, which applies the
proposal per [[decisions:mac-capture-is-a-thin-client]]. Type, Pomodoro-name, and
route-scope expansion keep their own records.

**Claim.** Bob may add the additive `auto_apply` proposal to the TAGS menu when the
typed name proves one tag over the **full** catalog, asked in order: a claimed
accelerator letter wins outright (and never reaches another tag, even while its own tag
is disabled); else the one name that starts with the query; else, only when no name
starts with it, the one `_`-, `-`-, or `/`-delimited segment that does. Two name
prefixes keep the menu, and substrings never count. Unlisted reserved built-ins and
disabled rows compete but are never the target. Bob proposes only when the caret ends
the token, the query is nonempty, unquoted, and unescaped, the target is a listed,
enabled row whose replacement changes the draft, the query is not already the whole
name (exact names stay a menu with nothing selected, so Return submits), and the
reparse keeps the item's mode, adds no diagnostic, leaves no `task_tag` need, and names
the target. Tags have no lead and no trailing space; `peel` is the token minus its last
character; `overtype` carries the rest of the name after the matched prefix or segment,
so `%o:a` → `%o:agent`, then `_p` → `%o:agent_plan`, and typing a name in full needs no
Backspace. Each enabled row's `accelerator` is its claimed letter or the shortest query
that proves it; disabled rows and tags only their whole name identifies carry none.
Expansion never submits, and commit still checks the exact name.

**Why.** The tag vocabulary is small, closed, and config-owned, so every tag is
reachable in one or two keys after `\o;` on the seed catalog (`a`, `p`, `r`, `of`, `on`,
`h`). Bob already owns the catalog, the resolver's disabled reasons, and the parser, so
it proves uniqueness and the edit the way the type and route-scope rules do; a visible
row count or client-side matching is never the proof. Rejected alternatives:

- **One tier set like rule B** (prefix and segment counted together). It would make
  `h` ambiguous whenever any tag has an `h…` segment; a unique name prefix is the
  stronger signal, so it is asked first.
- **Falling through to segments past two name prefixes.** `plan` would expand to
  `#agent_plan` while `plan_a` and `plan_b` also start with it.
- **Expanding an exact name to its canonical case.** Nothing is left to type, and
  commit writes the canonical spelling anyway.
- **Per-row reparse for accelerators.** It would cost one parse per catalog row per
  keystroke; the resolver already disables the rows a reparse would reject, so
  accelerators stay catalog facts and only the proposal reparses.
- **A trailing space.** Several tags compose on one line and Return should submit, so
  the tag ends the token.

**Cost.** Vocabulary drift changes which queries expand (adding `hint` turns `h` back
into a menu), failing safe to the menu, and the underline shows the change. A claimed
letter costs the other tags that letter. Completion runs one in-memory reparse for a
proposal, with no vault reads.

**Reopens when.** Bryan wants fuzzy or substring expansion, expansion that submits,
recent unconfigured tags as targets, or tags on existing tasks.

**Evidence.** `plan:202612/percent_o_tag_family.md` (phase `tag-expansion`, decision
`memory_decision_records`); `research:202612/percent_o_tag_family/percent_o_tag_family__final.md`;
`docs/capture.md` "Tag expansion"; the `bob-cli-yz.5` expansion commit.

Superseded in part by [[decisions:capture-tags-existing-tasks]]: on a marker-only explicit @route+id existing-task tag edit, expanding the first tag transitions the reparse mode from task_toggle to task_tag rather than keeping task_toggle.
