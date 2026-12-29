---
keyword: Agent Log Keeps Earlier Runs
summary: >-
  A task keeps one live SASE block and any number of logged earlier runs in its Agent
  Log; a logged run counts only when log and agent note name each other, and the next
  run waits for the owning machine's settled stamp.
aliases:
  - agent log
  - logged runs
  - repeat runs
metadata:
  status: accepted
  decided: 2026-12-28
---

**Applies to.** `bob-cli` (`agent_log`, task anatomy/verbs/sync, `bob agents drop
--log`, `requests`, `update --log-settled`, and `residence`); `sase-bob` (cancel desk,
intake, previous-run linking and quoting); and `bob-plugins` (Agent Log marks, Agent
Card `d`, Task Card `n` and waiting stage).

**Claim.**

1. **One live recipe, any number of logged ones.** A task keeps one current agent run
   on its line and at most one live direct [[glossary:sase-block]] in Zone 4. Earlier
   runs live in `🤖 **AGENT LOG**` ([[glossary:agent-log]]), registered as a sixth
   managed log sitting last in Zone 8. Every task verb and sync merge treats it like a
   [[glossary:work-log]] (tidy, move, archive, split, merge, and recurrence; demote
   refuses with `demote_agent_log`; `bob logs` skips it). A logged SASE block is inert
   history: it cannot launch, never makes a task's recipe invalid, and never enters
   quoted task snapshots or TODO counts.
2. **The log and the agent note must name each other.** Dispatch claims save the exact
   SASE block and its `recipe` revision on the agent note. `bob agents drop --log`
   stamps `logged_at` and `logged_state` on the agent note first, then updates the task
   under one vault lock (adding the newest-first entry, removing this run's 🤖 link,
   and removing the task's `sase` block only when it matches the run and
   `--keep-recipe` is absent). `bob agents requests` reports a run in `logged_runs[]`
   only when the log entry and the agent note name each other and `logged_at` is set,
   so a hand-typed line unlocks nothing. An unsettled logged run whose entry was
   deleted is still reported with `entry: false`: it holds the next tag, but cannot
   stand in for the old 🤖 link. Logged agent notes follow their task on move, archive,
   and block-ID changes.
3. **The next run waits for the owner's settled stamp.** Only the run's owning machine
   (`dispatch_host`, [[decisions:machine-owns-agent-request]]) may stamp
   `log_settled_at` via `bob agents update --log-settled`, after canceling an open bead
   and stopping its agents or confirming none of a done/canceled bead's named agents is
   live; it then sets the note state to `dropped` while keeping `logged_state`,
   outcome, summary, and evidence. While any logged run of the task is unsettled, a new
   `#agent` tag waits without a warning row and names the run and machine — even if
   that machine is offline (`offline_owner = wait`). Once settled, the new tag needs no
   old 🤖 link on the task line, derives from the previous bead, and quotes its result
   in a `Previous Run` section when visibility allows (private runs are omitted from
   public beads).
4. **Surface controls and switch.** With `agents.run_log: true` (default `false`), `d`
   on the Agent Card reads **Log run** (or **Stop and log** with one in-card
   confirmation when agents may still work) for runs that started, and **Drop** for
   runs that never started (`log_label = log_run`); **Run again** (`n`) on the Task
   Card logs ended linked runs before launching ([[decisions:task-card-agent-stage]]).
   Reading the log format, saving recipes, and settling logged runs do not depend on
   the switch, and existing logs remain readable when it is off. Logging a run does not
   finish a task for `starts after` waits (`agent_logged`,
   [[decisions:agents-wait-on-their-tag]]).

**Why.** Running a second, different recipe on one task — such as research followed by
a plan or build — previously required copying the task or overwriting the old run's
link and losing history, while `d` left failed runs' beads open. Keeping one live run
and filing finished runs into a registered managed log preserves zero visual change for
single-run tasks, keeps old results and recipes out of the next agent's task text,
prevents overlapping agents by waiting on the owning machine's `log_settled_at` proof
(`dropped` alone proves nothing because older dropped runs kept open beads), and makes
every step crash-safe and idempotent.

**Rejected alternatives.**

- **Multiple live SASE blocks or parallel runs on one task.** Breaks single-recipe
  capture, Task Card editing, and per-task dispatch ownership.
- **Letting a new tag start immediately on `failed` or `dropped`, or after 24 hours
  while the old owner is offline (`offline_owner = start_after_day`).** Failed runs can
  still have live agents; only the owning machine can confirm they stopped.
- **Using the log line alone without bilateral note validation, or letting a deleted
  log line unlock the task.** A hand-typed line could bypass dispatch checks, and
  deleting an entry could launch beside still-running agents.
- **Adding a thirteenth `logged` agent-note state.** Three repositories share the
  twelve-state enum; sparse keys (`logged_at`, `logged_state`, `log_settled_at`) plus
  `dropped` preserve compatibility without growing the state machine.
- **Version handshakes between plugin, `bob`, and `sase-bob`.** One shared
  `agents.run_log` boolean coordinates rollout cleanly with fewer moving parts.
- **Calling `d` "Drop" everywhere (`log_label = drop`).** "Drop" sounds like discarding
  finished work rather than filing it.

**Cost.** One more managed log across Rust and plugin twins; four sparse agent-note
keys (`recipe`, `logged_at`, `logged_state`, `log_settled_at`) plus the saved recipe in
the managed region; an offline owning machine holds the next run until it returns; a
task with an Agent Log cannot be demoted.

**Reopens when.** Parallel runs or multiple live recipes on one task are needed, an
offline owner needs an explicit override, or Request changes should also log the
replaced run.

**Evidence.** `research:202612/obsidian_agent_log/obsidian_agent_log__final.md`;
`plan:202612/obsidian_agent_log.md` (epic `dev-35.1`, reviewer decisions
`log_label = log_run`, `offline_owner = wait`, `add_agent_log_term = yes`,
`record_log_decision = yes`, `link_sase_block_term = yes`); bob-cli commits `a754ce9f0`
(format), `c700874a2` (recipe and settle), `d3fa94f25` (`drop --log`), `74e19a01e`
(`logged_runs` and residence), `1e51de276`; sase-bob commits `957d0c5` (settle),
`aad76c6` (next run); bob-plugins commits `ff156faa` (Agent Log look), `aa9f398f`
(Agent Card and Run again); `docs/task-anatomy.md`, `docs/agents.md`,
`docs/guides/run-another-agent-on-the-same-task.md`, bob-plugins's Agent Log page,
and sase-bob's dispatch page. Builds on
[[decisions:task-log-entries-are-stamped-at-write]],
[[decisions:sync-merges-task-blocks]], [[decisions:machine-owns-agent-request]],
[[decisions:agents-wait-on-their-tag]], and [[decisions:task-card-agent-stage]].

Supersedes in part [[decisions:task-owned-sase-blocks]] (a task still owns at most one
live direct SASE block, while any number of earlier blocks may live inside its Agent
Log as inert history) and [[decisions:task-block-anatomy]] (the closed set of managed
logs gains a sixth kind, the Agent Log, sitting last in Zone 8).
