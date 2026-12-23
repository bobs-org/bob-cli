---
keyword: Agent Walk Counts Waiting Tasks
summary: The `a` count is the open tasks whose agent waits on Bryan, exactly the stops `]a` makes; both clients read one rule and the walk only moves the cursor.
aliases:
  - a attention
  - agent attention
metadata:
  status: accepted
  decided: 2026-12-22
---

**Applies to.** bob-cli `bob walks` (`agent_walk`); the bob-ledger-tools
`api.agentWalk` queue, `a` push, and `a` footer; the bob-navigation-hotkeys `]a` keys
and selector (`api.walkMode` v10 and later); Bob Mac Capture's idle-agenda `a` mark.

**Claim.**

1. **`a` counts tasks Bryan can land on.** `counts.tasks` is the number of open `#task`
   lines whose own line links an agent in `needs_you`, `failed`, `review`, or
   `review_thin`. `]a` visits exactly those tasks. A task counts once, under its most
   urgent agent; one agent linked from two open tasks counts twice.
2. **Only a waiting agent counts.** Every other state is ignored, `running`, `held`, and
   `declined` included. So are superseded notes and returned runs with a pending
   `change_request`.
3. **The hue is the first occupied group:** needs you (accent), failed (red), review
   (green). Bob owns the label, `Agents: 1 needs you · 1 failed · 3 to review`.
4. **One rule, two engines.** Bob computes the fact for the CLI and Mac Capture. The
   plugin computes it live from Obsidian's indexes. Vectors A1–A16 pin both, including
   the winning link and the order.
5. **`a` rides the independent walks refresh.** It is a top-level `agent_walk` object in
   the `bob walks` report, and the `walks` array stays exactly `s`, `w`, `b`.
6. **Movement stays explicit.** The walk never writes, never answers an agent, and never
   advances by itself.

**Why.** Bryan's 2026-12-21 request: an agent walk like the other bracket walks, with
`a` highlighted and counted in Obsidian and the capture panel when agent-assigned tasks
need attention. Rejected alternatives:

- **Count agent notes.** When this was planned, only 5 of 20 Review or Failed notes were
  linked from an open task. The rest have no task to land on, so the count would promise
  stops `]a` cannot make.
- **Count held or running agents.** They are not waiting on Bryan, so the mark would stay
  lit with nothing to answer.
- **Count declined runs.** Bryan answered no to this in the plan review.
- **Advance after an answer.** [[decisions:answering-advances-the-walk]] stays a `]s`
  behavior; here clearing a task never moves the cursor.
- **Put `a` in `bob capture-pomodoros --tasks`.** It needs a whole-vault scan, and the
  agenda must not wait for one.
- **Count in Swift.** That breaks [[decisions:mac-capture-is-a-thin-client]].

**Cost.** Two engines must stay equal. Mac Capture can briefly lag Obsidian while it
holds cached marks. A waiting agent linked from no open task never lights `a`.

Evidence: approved plan `plan:202612/agent_walk.md` (epic `bob-cli-12d.1`); bob-cli
`37688262`, bob-plugins `b8c710d0` and `589d0912`, and bob-mac-capture `96bdece6`, with
green macOS CI run `51136353851` on `e1c70167`, which contains it; vectors A1–A16 in
`docs/walks.md`, backed by `tests/fixtures/walks/agent-attention.json`.

**Reopens when.** The agent states change, Bryan wants waiting agents without an open
task in the walk, or the walk gains an action beyond moving the cursor.

Partly supersedes [[decisions:idle-capture-mirrors-walk-attention]]: it retires only the
mark list and order in claim 2, which now also has `a`.
