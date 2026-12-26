---
aka:
  - agent stage
  - task card agent
  - delegate stage
summary: "`a` on the Task Card opens one Agent stage that follows the task's state; a digit selects, only Enter launches, and recipes come from shared Bob config."
---

# The Task Card Has One Agent Stage, And Only Enter Launches

*Requested · project*

**Applies to.** bob-plugins (Bob Navigation Hotkeys, with Bob Ledger Tools and Bob
SASE behind it), the shared Bob config, and `sase bob preview`.

**Claim.** `a` on the Task Card opens the Agent stage for one task or one Task Link
target. It replaces Delegate and `d`. The stage has no state of its own. It shows the
face that fits the task: a composer for a task without an agent, the same composer with
a waiting line once `#agent` is on the task, and a run panel when the task has an agent
link.

- **A digit selects a workflow. Only `Enter` launches.** `Enter` during the check queues
  one launch, and any change cancels it.
- **`a` always lands in the stage.** With one agent it opens the run panel, and `Enter`
  there opens the Agent Card. The Agent Card keeps every verb on a run: answer, accept,
  request changes and drop. The panel only opens it, edits the next recipe, takes back a
  request or starts a new run.
- **Recipes are configuration.** `agent_card.recipes`, `extras` and `models` in
  `~/.config/bob/config.yml` fill the composer. Without them it offers Do, Plan and
  Research. A bad row is skipped and named.
- **Every open starts from the task's own text**, or from the default workflow when it
  has none. A recipe the parts can't rebuild stays selectable **As written**.
- **The stage paints from local data first.** The one `sase bob preview` runs after the
  paint, is only an early warning, and any unknown answer blocks. Dispatch keeps the
  last word.

**Why.** Launching costs an agent run, so one key owns it, and the exact text is on
screen before it is pressed. Most real recipes are a workflow plus a few extras, a model
and a machine, which a list in code could not offer. About 40 open tasks had an agent
when this was planned, and Delegate refused all of them. One key that always lands in the
same place answers both "start one" and "how is it going".

**Rejected alternatives.**

- **A fixed list in the plugin.** It fell behind how recipes are really written, and each
  new macro would need a plugin release.
- **A digit that launches at once.** Extras would have to be toggled first, and a slip
  would start an agent.
- **`a` straight to the Agent Card for a single agent.** The same key would land in two
  places, and editing the next recipe would be a second trip.
- **Accept and answer buttons in the stage.** A second place to settle a run would need
  the Agent Card's guards twice, and the two would drift.
- **Choices that stick between tasks.** An extra left on from the last task would launch
  on this one unnoticed.

**Cost.** Recipes live outside the plugin, so a recipe's configured `mode` can disagree
with what dispatch works out, and the stage can only estimate until the text is saved.
Launching for another machine needs a sase-bob that reports `modes[mode].arming`.
Reviewing a run takes `a` and then `Enter`.

**Reopens when.** Bryan wants a one-key launch or a direct jump to the Agent Card,
`sase bob preview` can check unsaved text, or launching several tasks at once is needed.

**Evidence.** `plan:202612/task_card_agent_stage.md` with its reviewer answers
`digit_keys = select`, `single_agent = panel` and `decision_record = yes`; epic
`bob-cli-17y.1`; bob-plugins commits `532a4b7f`, `10bf9738`, `d0d7759e` and `6f56d96a`;
the Agent section of that repo's Task Card page and its
`scripts/obsidian-task-card-agent-e2e.cjs`. It builds on
[[decisions:task-owned-sase-blocks]], [[decisions:machine-owns-agent-request]],
[[decisions:task-todos-ask-but-never-block]] and
[[decisions:recipe-completion-has-one-contract]]. Tags stay on `g`
([[decisions:task-card-tags-toggle-catalog]]).
