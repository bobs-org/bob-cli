---
keyword: Agent Walk
aliases:
  - a walk
  - agent bracket walk
summary: The ]a / [a bracket walk over open tasks whose agent is waiting on Bryan, most urgent group first (]A / [A).
---

The `a` bracket walk over open `#task` lines whose agent is waiting on Bryan: `[a` /
`]a` step through the tasks (wrapping), `[A` / `]A` jump to the first task of the
previous / next occupied group (cycling), and `[[` / `]]` and `[{` / `]}` repeat them
while `a` is the selected family in `[[ s t w a n b ]]`. A task is in the walk when its
**own line** links an agent note in one of three groups, in this order: `NEEDS YOU`
(`needs_you`, accent), `FAILED` (`failed`, red), and `REVIEW` (`review` and
`review_thin`, green). Within a group the newest `state_since` comes first, then task
path and line. Running, queued, held, and declined agents never qualify, and neither do
superseded notes or a returned run already sent back for changes.

It counts tasks, not agents. A task with several waiting agents counts once, under its
most urgent one (the later link wins a tie), and one agent linked from two open tasks
counts twice. Snoozed, scheduled, blocked, and `#hide` tasks count, because the agent
waits whatever day the task is planned for.

The selector shows that count beside the letter (`a5`, up to `a99+`) in the hue of the
first occupied group. `bob walks` reports it as `agent_walk`, and Mac Capture shows the
same number beside its `a` mark.

Like [[link-walk]] (`n`) and [[today-walk]] (`t`), `a` is strictly read-only and
navigation-only: it never writes a note, answers an agent, or advances by itself. A task
leaves the walk when it closes or its last waiting link clears, and the next `]a` then
lands on the first remaining task after it. The `a` panel of the [[walker-footer]] names the
task's agent and place in the walk. See
[[decisions:agent-walk-counts-waiting-tasks]], `docs/walks.md#a-agents`, and
`docs/reference/plugins/agent-walk.md`.
