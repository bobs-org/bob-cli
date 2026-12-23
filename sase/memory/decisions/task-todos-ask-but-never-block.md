---
keyword: Task TODOs Ask But Never Block
summary: "`TODO:` with a colon, or a row that is only `TODO`, is an unfinished point; Bob derives the count from the text and asks before newly arming #agent, but a TODO never blocks, holds or changes a task."
aliases:
  - task TODO rule
  - ask but never block
  - agent TODO gate
metadata:
  status: accepted
  decided: 2026-12-22
---

**Applies to.** bob-cli's TODO detector, `bob agents requests`, and the commands that can
arm a task; the bob-ledger-tools, bob-sase, bob-navigation-hotkeys, task-status-cycler
and bob-mail plugins; Bob Mac Capture; the TODO line that sase-bob gives a worker.

**Claim.**

1. **A TODO is a colon or a stub.** Uppercase `TODO`, an optional `(owner)`, then `:`; or
   a requirement, note or checklist row that says only `TODO` or `TODO(owner)`. Only live,
   authored text of an open task counts, its valid `sase` recipe included.
   [[glossary:task-todo]] has the scope.
2. **The count is derived.** It is read from the text every time. Nothing is stored in the
   vault, and an unknown count shows nothing rather than zero.
3. **Bob asks once, then does as told.** A deliberate Bob write that newly arms a task
   with a TODO, by a tag, split, carry, promotion or reopen, asks before it writes. Only
   `y`, the button, or the digest of the report approves. The answer covers exactly the
   tasks and markers shown, and a changed marker asks again.
4. **A TODO changes nothing else.** It never moves a lane, status, freshness, walk or
   digest, and never stops a close or a dispatch. Typing, sync, recurrence and repairs are
   not interrupted; the pill and the requests report show the TODO instead.

**Why.** Bryan asked for a warning before `#agent` goes on a task with TODOs, and in
review he chose the colon rule. Tasks talk about TODOs: the wording of this feature's own
task counts 0 under the colon rule and 1 under a bare-word rule. False alarms would teach
him to press `y` without reading. Rejected alternatives:

- **A stored count.** It goes stale on every edit outside Bob, and a wrong zero on a link
  is worse than no number.
- **A `#todo` tag.** It is a second fact to keep true by hand, and it marks the task
  rather than the point that is open.
- **A Blocked lane.** An open question is not a dependency, and lanes move only for their
  own reasons ([[decisions:task-lanes-are-sticky]]).
- **A hard refusal.** Some TODOs are for the agent to settle. The worker is told the count
  and must say how it resolved them.

**Cost.** A TODO without its colon is missed. A hand-typed or synced tag is live before
anyone is asked. Rust and JavaScript each keep a detector, held together by shared
vectors.

Evidence: approved plan `plan:202612/task_todos_2.md` (epic `bob-cli-13p`,
`marker_rule = colon`); `research:202612/task_todos/task_todos.md`; bob-cli `d28bf06f2`,
`2633133b0` and `f5a613230`; bob-plugins `0561a9c9`, `994abc4d`, `8d758df8`, `8fee66db`
and `80edc3bb`; bob-mac-capture `35aa318b`; sase-bob `54fe24c`; `docs/task-todos.md`,
backed by `tests/fixtures/task_todos/`.

**Reopens when.** Agents often start on tasks whose TODOs needed Bryan, or the question is
approved so often that it no longer helps.
