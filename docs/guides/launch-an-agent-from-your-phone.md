---
title: "Launch an agent from your phone"
description: "Tag a Google Keep note to start a SASE agent on it, and follow the agent on the note's title."
tags:
  - CLI
---

# Launch an agent from your phone

This guide starts an agent from a Google Keep note. You type the task on your
phone and end it with tags. Bob files one task in your vault, an agent starts on
it, and the title of the note shows how far it has got.

## Before you start

Set up Keep with [Drain Google Keep into tasks](drain-google-keep.md). Then, on
the host that `agents.writer` names:

1. Set `gkeep.sync: on` in the [Bob config](../gkeep.md#configuration), on every
   machine. A pull on a machine where it is `off` files a tagged note as an
   ordinary task, and no agent starts on it.
2. Run `bob gkeep sync -q` every five minutes from that host's crontab.
3. Confirm that `bob gkeep doctor` shows its `sync` check as `ok`.

**Your note does not stay private.** Its text and pictures go into the project's
bead, and some projects have public beads. The same is true of `#agent` in
Obsidian. Check the project before you type anything you would not publish.

## 1. Tag the note

Write the task first. Then name its project, add the agent's instructions, and end
with `##`:

```text
Rotate the relay key
Last done in June.
#+tailnet #@apollo #plan Check the runbook first. ##
```

| Tag | Meaning |
| --- | --- |
| `##` | An agent does this |
| `#+tailnet` | The area or project the task belongs to: its file name or one of its `project_name_aliases` |
| `#@apollo` | The machine the agent runs on. Leave it out for the default one |

What comes before `#+tailnet` is the task: the first line names it, and the rest
become its notes. What comes after it is the agent's recipe, without the tags. Here
that is `#plan Check the runbook first.`

Put `##` at the end of a line or next to another `#word`. A line such as `## Goals` is
a heading and starts nothing. When Bob can't tell which one you mean, he asks on the
note's title. Write macros with one `#`, so `#plan` and not `##plan`.

**Keep labels work as well.** Keep makes one when you pick a hashtag from its list, and
names it without the first `#`:

| You type | Label in Keep |
| --- | --- |
| `##` | `#` |
| `#+tailnet` | `+tailnet` |
| `#@apollo` | `@apollo` |
| `#plan` | `plan` |

A tag counts whether it is in the text, a label, or both. A macro that is only a label
goes to the front of the recipe. If the project is only a label, the whole note is the
task.

## 2. Leave the note alone for two minutes

Bob takes a note when nothing in it has changed for two minutes, so it does not matter
that you type slowly. Add the `##` or its label last, when the rest is ready. Expect a
running agent about 15 minutes after you stop typing, and nearly 30 when the queue is
busy.

To hold a draft for longer, pin the note. Bob leaves a pinned note alone until you
unpin it. A note you share with somebody never starts an agent.

## 3. Read the title

| Title starts with | What happened |
| --- | --- |
| _(no mark)_ | Bob has not picked it up yet |
| `⏳ Queued Dec 23 20:02 —` | The task is filed, and the agent starts soon |
| `🤖 bob-cli-15k · Dec 23 20:14 —` | The agent started. ` @apollo` follows its name when it runs there |
| `⚠️ No project "bbo" —` | Nothing is filed. Fix the tags, and Bob tries again |
| `⚠️ Not launched: daily cap of 12 reached —` | The task is in Obsidian, with the reason under it |

One note starts one agent, ever. What you type after `⏳` does not reach the agent.
It is not lost: the next pull files it beside the first task as a `· revised` task,
and no agent starts on that one. To run the agent again, use redo in Obsidian.

You can delete a mark from the title. Bob does not put the same one back.

## 4. Clear the note

```bash
bob gkeep pull
```

A pull archives the notes whose agents have started, and says so. It does not import
them again. A note that is still waiting or queued stays in Keep.

## If it goes wrong

**The title has a `⚠️` about its tags.** Fix the note on your phone. The mark changes
two minutes after your last edit. [Tag problems](../gkeep.md#tag-problems) explains
each one.

**The title says `⚠️ Not launched`.** Fix the reason under the task in Obsidian. The
note gets its `🤖` if an agent takes the task after all.

**There is no mark after 30 minutes.** Look at the note first: pinned and shared notes
get none. Then run these on the `agents.writer` host:

```bash
bob gkeep doctor
bob gkeep sync -d
```

`doctor` says whether the sync runs at all, and `-d` shows what the next one would do
without doing it. After a reboot, run `bob gkeep list` there once in a terminal, so
that the Keep token is unlocked.

**You changed your mind about the agent.** Before `⏳`, remove `##` from the note, and
the label `#` if it has one. After `⏳`, close the task in Obsidian or remove its `#agent`.

**You want the task without the agent.** Get the note's `REF` from `bob gkeep list` and
import it by name:

```bash
bob gkeep pull -i REF
```

This files a waiting note as an ordinary task and archives it. It leaves a note alone
that is already queued.

## Related

- [Bob Gkeep: tags](../gkeep.md#tags) and [sync](../gkeep.md#sync)
- [Agent requests](../agents.md#requests)
- [Finish a task before an agent gets it](finish-a-task-before-an-agent.md)
- [File email from your phone](file-email-from-your-phone.md)
