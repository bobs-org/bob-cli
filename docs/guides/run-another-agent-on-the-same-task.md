---
title: "Run another agent on the same task"
description: "File a finished or failed agent run in the task's Agent Log, stop leftovers, and launch the next run with a new recipe."
tags:
  - CLI
  - Obsidian
---

# Run another agent on the same task

A task keeps one current agent run on its line and one live `sase` recipe. When a
run finishes or fails and you want a different recipe next — such as research
followed by a plan, or a build followed by a review — file the finished run in
the task's **Agent Log**, then launch the next one.

## Request changes, Run again, or Log run

| Action | Where | Use it when |
| --- | --- | --- |
| **Request changes** (`r`) | [Agent Card](../reference/plugins/agent-chips.md#agent-card) | You want the same job again with your feedback. The redo replaces the run and writes no Agent Log entry |
| **Run again** (`n`) | [Task Card Agent stage](../reference/plugins/task-card-agent-runs.md#run-again-log) | Every linked run is over and you want to pick a recipe and launch right away. Launching files each ended run in the Agent Log, keeps the recipe on the task, and adds `#agent` |
| **Log run** (`d`) | [Agent Card](../reference/plugins/agent-log.md#log-run) | You want to file a finished, declined, or failed run, stop any leftovers, and clear the task line without launching yet |

When a run never started (queued, held, or waiting for launch approval), `d`
stays **Drop** and writes no log entry. When a run may still be working (waiting
for your answer after it started, or unknown), `d` reads **Stop and log** and
asks once inside the card before stopping it. `d` is not offered while a run is
claimed, running, or accepted, or on a closed task.

## Before you start

Every machine that runs Bob or SASE dispatch on your vault needs a current `bob`,
`sase-bob`, and Obsidian plugins. Turn the feature on in
`~/.config/bob/config.yml` alongside the card switches:

```yaml
agents:
  run_log: true
agent_card:
  actions: true
  delegate: true
```

To turn the feature off again, set `agents.run_log: false` (or remove the key) in
`~/.config/bob/config.yml`. Existing Agent Logs stay readable and keep folding
when `agents.run_log` is off; `d` simply acts as **Drop** again.

For design background, see the
[study on running several agents on one task](https://github.com/bugyi-life/dev--research/blob/main/202612/obsidian_agent_log/obsidian_agent_log.md).

## 1. File the run in the Agent Log

Open the run's [Agent Card](../reference/plugins/agent-chips.md#agent-card) and
press `d` (**Log run**).

- **Unsaved edits save first.** Obsidian saves every open editor of the task's
  note before calling `bob`. If saving fails, nothing changes and a notice says
  so.
- **Runs that may still be working ask first.** On **Stop and log**, the card
  asks `Stop <run> on <machine> and log it?`. Press `Enter` to confirm or `Esc`
  to go back.
- **What changes on the task.** The run's 🤖 link leaves the task line, a new
  entry lands at the top of `🤖 **AGENT LOG**`, and the log folds unless you
  already had it open. If the task's `sase` block matches the run, it moves into
  the log; if you already edited the recipe for your next draft, your new recipe
  stays untouched. Task status, dates, and today's note links do not change.

From a terminal, the same step is:

```bash
bob agents drop -a demo-2 --log
```

Pass `-k` (`--keep-recipe`) to keep the task's `sase` block on the task even
when it matches the run. Agents cannot run `bob agents drop`.

## 2. Write the next recipe and launch

Press `a` on the [Task Card](../reference/plugins/task-card.md#agent) to open
the composer, pick the next workflow, extras, model, or machine (or press `e` to
edit the `sase` block in the note), and press `Enter` to add `#agent`.

To combine steps 1 and 2 when every linked run has ended, open the Task Card's
[Agent stage](../reference/plugins/task-card-agent-runs.md#run-again-log) and
press `n` (**Run again**). Pressing `Enter` files each ended linked run in the
Agent Log (keeping the recipe on the task), then writes the recipe and `#agent`.
Pressing `Esc` changes nothing. An accepted run is not filed, and a run waiting
on your answer must be stopped with `d` in its Agent Card first.

## 3. Let the next run start

Once the previous run has settled, dispatch claims `#agent`, opens a new bead
with a `derives-from` link to the previous bead, and quotes the previous run's
outcome, summary, check, and evidence in a **Previous Run** section.

If the new bead may be public and the previous run is not known to be public,
dispatch omits the link and the quote and launches anyway. The Agent Log itself
never enters the next agent's task text.

## What an entry keeps

Entries sit newest first under `🤖 **AGENT LOG**` at the end of the task:

````markdown
- [/] #task Compare export formats [[agents/2026/demo-3|🤖 demo-3]] ^export
	```sase
	#plan Build the CSV export.
	```
	- Keep the reader's local time.
	- 🤖 **AGENT LOG**
		- *2026-12-28 14:25* — ✕ Failed · [[agents/2026/demo-2|demo-2]] · Tests failed in phase 2
			- **Run:** Plan · 41m · stopped at 2/4
			```sase
			#plan
			```
		- *2026-12-28 13:08* — ✓ Done · [[agents/2026/demo-1|demo-1]] · CSV keeps the dates. JSON keeps time zones.
			- **Check:** Open the two samples in the report.
			- **Evidence:** [Report ↗](https://example.org/report) · [Samples ↗](https://example.org/samples)
			- **Run:** Research · 24m
			```sase
			#research_swarm Compare both export formats.
			```
````

| Part | When it appears |
| --- | --- |
| Timestamp, result, agent note link, one-line summary | Always. A run without a summary shows its reason, or nothing. Result is `✓ Done`, `◐ Partial`, `⊘ Declined`, `✕ Failed`, or `⊘ Stopped` |
| `**Check:**` | The run returned a verification check |
| `**Evidence:**` | The run returned evidence; every item stays, with its link |
| `**Run:**` | Known mode, duration, and — for a failed or stopped run — its last progress |
| `**Missed:**` | The run returned without some of your edits |
| The `sase` block | The exact block that ran, with its machine. Reads `Recipe not saved` if Bob knows the task's block changed before saved blocks were recorded |

Folded, the log is one quiet line showing the run count. Agent-authored text
stays inert on one line, logged `sase` blocks are history and cannot launch, and
agents never see the Agent Log in their task text. Model, host, size, IDs, and
timeline stay on the linked agent note.

## What happens to a failed run

Logging a failed run — or confirming **Stop and log** on a run that may still be
working — stamps `logged_at` and `logged_state` on the agent note and asks the
run's owning machine (`dispatch_host`) to finish it:

- **Open bead.** Dispatch cancels the bead (`run logged in Bob`) and SASE stops
  its agents.
- **Done or closed bead.** Dispatch keeps the bead's result and waits until none
  of its named agents (the worker, swarm members, or epic phases and land agent)
  is live.

While stopping is under way, the logged link wears `◌ stopping` (or
`◌ Stopping on builder`). Once nothing is left, the owning machine marks the
agent note `dropped` and stamps `log_settled_at`, keeping the run's outcome,
summary, and evidence intact.

## What a waiting tag means

If you add `#agent` before a logged run has settled, dispatch holds the tag on
the task line with no warning row so a new agent never starts beside leftover
work.

- In Obsidian, the Agent stage reads `◌ Waiting for demo-2 to stop on builder`,
  and the `#agent` tooltip reads `Waits for demo-2 to stop on builder`.
- In a terminal, `sase bob dispatch status`, `sase bob scan --dry-run`, and
  `sase bob preview` print `waiting for demo-2 to stop on builder`.

If the old run's owning machine is offline, the tag waits and names that machine
for as long as it is off. Only that machine can confirm its agents have stopped;
once it comes back and settles the run, dispatch picks up the waiting tag.

Deleting an entry from the Agent Log while its run is still stopping does not
release the wait, though the stage cannot name the deleted entry; a deleted
entry also cannot stand in for the old 🤖 link. If another task links to this
task with `starts after`, logging a run does not finish the task — the other
task keeps waiting with `Its last run was logged`.

## If it goes wrong

- **`d` says Drop instead of Log run.** Check that `agents.run_log: true` is set
  in `~/.config/bob/config.yml`. Runs that never started (queued, held, or
  waiting for launch approval) always stay **Drop**.
- **`d` or `bob agents drop --log` was interrupted.** Press `d` again, or re-run
  the command. Bob finishes with the first timestamp and never adds a duplicate
  entry.
- **Obsidian says it could not save the note.** Nothing was written. Resolve the
  editor save error and press `d` again.
- **`Run again` says `Logged, but not launched`.** The note on screen was behind
  the file on disk after logging. Press `Enter` again to launch.
- **A tag keeps waiting on a machine.** Confirm that machine is online and
  running dispatch, then run `sase bob doctor` there. If a logged run's bead
  cannot be found, `doctor` reports it under `dispatch.logged_runs`.

## Related

- [Agent notes: logged runs](../agents.md#logged) and [`bob agents drop --log`](../agents.md#drop-log)
- [Task anatomy: the Agent Log](../task-anatomy.md#agent-log)
- [Agent Log in Obsidian](../reference/plugins/agent-log.md)
- [Task agents on the Task Card](../reference/plugins/task-card-agent-runs.md)
- [Finish a task before an agent gets it](finish-a-task-before-an-agent.md)
