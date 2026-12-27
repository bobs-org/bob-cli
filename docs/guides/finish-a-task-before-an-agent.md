---
title: "Finish a task before an agent gets it"
description: "Mark what is still open in a task with TODO:, find it again from the count, and answer when Bob asks before arming #agent."
tags:
  - CLI
  - Obsidian
  - macOS
---

# Finish a task before an agent gets it

A task can look ready while it still needs a name, a choice, or a missing
detail from you. Write each of those as a `TODO:`. Bob counts them wherever the
task appears, and asks before you hand the task to an agent with some left.

## Before you start

You need an open task. The commands below find it by its note and block ID, here
`^login` in `work.md`. In Obsidian, turn on **Bob Ledger Tools** for the marks and
**Bob Navigation Hotkeys** for the question.

## 1. Mark what is still open

Write `TODO:` where the answer belongs: in the task's title, a note, a
requirement, or its SASE recipe. Put a name in parentheses to say whose it is.

```markdown
- [ ] #task Fix the login redirect ^login
	- TODO: check why it fails on staging
	- TODO(bryan): choose the timeout
```

The capitals and the colon matter. `todo:` and `TODO check staging` are ordinary
text. From a terminal or Mac Capture, add the same notes to a stored task:

```bash
bob capture '@work+login
- TODO: check why it fails on staging
- TODO(bryan): choose the timeout'
```

In Obsidian, each marker turns gold and the task line ends with `TODO 2`.

## 2. Go back to what is left

The count stays on the task when you fold it, and it follows links to the task in
other notes. Click the `TODO 2` on the task line to unfold the task and land on the
first marker. Hover over any count to read the TODOs.

In a terminal, list them with:

```bash
bob agents requests -t work:login
```

## 3. Settle each one

Replace the marker with the answer. The count drops as you type, and disappears
with the last TODO.

```markdown
- [ ] #task Fix the login redirect ^login
	- Staging drops the return URL
	- Use a 30-second timeout
```

To give up on a requirement, [drop it](../task-requirements.md); its TODOs then
stop counting. To mention a TODO without adding one, put it in backticks:
`` `TODO: x` ``.

## 4. Hand over the task

Add `#agent` from the [Task Card](../reference/plugins/task-card.md#agent) in Obsidian,
or capture it:

```bash
bob capture '@work+login %o:agent'
```

With no TODO left, Bob adds the tag and links the task in today's note, so you don't
link it yourself:

```text { .no-copy title="Output" }
✓ tagged  work.md
  added #agent to `@work+login`
  - [*] #task Fix the login redirect [fresh:: 2026-12-22] #agent ^login
  🍅 linked under FIX                        plan 11 → 12 of 13
```

A Blocked task keeps its date and prerequisites, and gets its link when the agent
starts. [Today links](../agents.md#today) has the whole rule.

With TODOs left, Bob lists what is open and writes nothing yet:

```text { .no-copy title="Output" }
bob capture: this capture arms #agent on a task with 2 TODOs; finish them, or pass --agent-todos with the preview digest

⚠  Arm #agent with 2 TODOs?
      work.md · Fix the login redirect

      TODO: check why it fails on staging
      TODO(bryan): choose the timeout

      Arming keeps the TODOs in the task.

      Nothing was written.

      Confirm with: bob capture --agent-todos '75ee4a96e3ad' --bob-dir '/home/me/bob' -- '@work+login %o:agent'
```

| Where | Go back and finish | Send it anyway |
| --- | --- | --- |
| Obsidian | `Esc` or **Keep untagged** | `y` or **Arm anyway** |
| Mac Capture | `Esc` or **Keep untagged** | `Y` or **Arm anyway** |
| Terminal | Do nothing | Run the `Confirm with:` command |

`Enter` never sends the task. If you send it anyway, the TODOs stay in the task.
The agent is told how many there are, and to say how it resolved them.

An agent also needs a task with a block ID, outside your inboxes. Capture
[asks for what is missing](../capture.md#agent-homes) before it asks about TODOs. The
Task Card makes the block ID itself, and dims `#agent` until an inbox task has moved.

Bob asks about TODOs the same way when you reopen a closed `#agent` task, or turn a bullet that
already says `#agent` into a task.

## If it goes wrong

- **A TODO isn't counted.** Check the capitals and the colon. Closed tasks, checked
  items, code, and quotes don't count, and a nested task keeps its own count. See
  [what text counts](../task-todos.md#scope).
- **Nothing asked, and the task shows `⚠ TODO 2`.** You typed `#agent` yourself, or
  added the TODO afterwards. Bob never interrupts typing. The request is live: remove
  the tag if the task isn't ready. Today's note gets its link when an agent picks the
  task up.
- **The confirm command is refused.** The TODOs changed since Bob asked. Read the new
  list and run the command printed with it.
- **There are no marks in Obsidian.** Run **Toggle task TODO marks** from the command
  palette. Bob still asks while the marks are off.

## Related

- [Task TODOs](../task-todos.md)
- [Task TODO marks in Obsidian](../reference/plugins/task-todo-marks.md)
- [Agent requests](../agents.md#requests) and [Today links](../agents.md#today)
- [Capture a task from anywhere on your Mac](capture-from-your-mac.md)
