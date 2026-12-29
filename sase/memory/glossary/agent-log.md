---
keyword: Agent Log
aliases:
  - agent log
origin: requested
scope: project
---

The `🤖 **AGENT LOG**` section at the end of a task (last in Zone 8, Logs). It lists
the task's earlier agent runs, newest first, one entry per run or swarm. An entry keeps
the result, agent note link, summary (or reason), check, evidence, run details (mode,
duration, and last progress when stopped or failed), missed edits if any, and the exact
[[sase-block]] that ran. `d` on the Agent Card (**Log run**), **Run again** (`n`) on
the Task Card, and `bob agents drop --log` write it when `agents.run_log` is on. The 🤖
link on the task line is the current run and is never in the log. A logged SASE block
can't launch, and agents don't see the log in their task text. Not the [[work-log]],
which records Bryan's own work. See `docs/task-anatomy.md#agent-log` and
[[decisions:agent-log-keeps-earlier-runs]].
