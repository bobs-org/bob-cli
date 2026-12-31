---
title: "Ask a question and keep the answer"
description: "Capture a question as a task, let yourself or an agent answer it, and close it by filing the answer as a record or declining a record."
tags:
  - CLI
  - Obsidian
  - macOS
---

# Ask a question and keep the answer

Some tasks are really questions, and what you want to keep is the answer. Give such a
task the type `QUESTION`. Bob then holds it open until you either file its answer as a
record, under the area or project you asked it in with links both ways, or choose to
close it without a record.

Use it for answers you expect to want again. A question that won't matter next week is an
ordinary task — and if an answer turns out to be one-off after you read it, you can
[skip the record](#without-a-record) without cancelling the question.

## Before you start

You need three things:

- **The same Bob everywhere.** Update `bob` and the plugins on every computer first. An
  older `bob` closes a question without asking.
- **The album.** Add the [answer album frontmatter](../questions.md#answer-album)
  to `question.md` beside the [vault root](../reference/vault-format.md#vault-root).
- **The switch.** Add the type and the block to
  [Bob's config](../reference/configuration.md):

    ```yaml
    types:
      QUESTION: auto
    questions:
      type: QUESTION
      album: question
    ```

In Obsidian, turn on **Bob Ledger Tools**, **Bob Navigation Hotkeys**, and **Task Status
Cycler**.

## 1. Ask

Capture the question with `#question`. A block ID, here `^port`, gives it a short name:

```bash
bob capture '@work^port Which port does the gateway use? #question'
```

It is a normal task. It has a lane, you can schedule it, and it shows up in your review.
To turn a task you already have into a question, set its type on the
[Task Card](../reference/plugins/task-card.md).

## 2. Answer

Anyone can answer while the question is open. The answer is one line on the task, with
optional details beneath it.

| Who | How |
| --- | --- |
| An agent | Hand the question over with `#agent`, like any other task. Its instructions tell it to answer with `sase bob answer` |
| You, early | `bob questions answer work:port 'Port 8080.' -n 'Only on the tailnet.'` |
| You, while closing | Skip this step and type the answer in step 3 |

An agent's answer carries its name. It never closes the question: that is your call.

To see what is waiting for you, list the open questions. Answered ones come first:

```bash
bob questions
```

```text { .no-copy title="Output" }
1 open question · 1 answered
  ● answered    Which port does the gateway use?
                → Port 8080. (+1 detail)
                  🤖 athena.k3 · 2026-12-23 06:16
                work:port · today
```

In Obsidian, an open question that has an answer ends with an `ANSWERED` pill.

## 3. Close it

Close the question as you would any task. Bob files the answer under the root of the
question's note, so there is nothing to pick.

### In Obsidian

Press `Ctrl+Enter` on the question. The
[Answer Card](../reference/plugins/question-tasks.md#answer-card) opens at once with the
answer and loads where it will be filed. Read it and press `Enter` to file the record and
close the question. Press `Ctrl+D` to close it without a record, or `Esc` to keep it open.

### In a terminal or Mac Capture

Name the task. An answer that is there already is filed, and the question is done:

```bash
bob capture '!work:port'
```

```text { .no-copy title="Output" }
✓ completed [ ] → [x] Which port does the gateway use?  work.md ^port
  answer filed as question/which_port_does_the_gateway_use.md · Work
```

To write the answer as you close, or to replace the one that is there, put it under the
task:

```bash
bob capture '!work:port
- answer:: Port 8080.'
```

### Without a record {#without-a-record}

Skip the record when you got your answer — or decided it needs none — and it isn't worth
a permanent note in `question.md` (for example, a one-off lookup, an obvious answer, or
something already documented elsewhere). Unlike cancelling, closing without a record marks
the question Done and keeps its answer on the task with `· ❓ no record`.

- **In Obsidian:** press `Ctrl+D` on the
  [Answer Card](../reference/plugins/question-tasks.md#no-record).
- **In Mac Capture:** press `Control-D` (with the caret at the end of a line) or click
  **No record** on the [question preview](../reference/mac-capture/question-answers.md#no-record).
- **In a capture draft or terminal:** add `- record:: no` under `!work:port`, with or
  without `- answer::` and detail bullets:

    ```bash
    bob capture '!work:port
    - record:: no'
    ```

    Or mark the task first with `bob questions decline work:port`, then close it as usual.

No answer is required to decline a record, and declining is never the default — `Enter`
still files. If you change your mind later, run `bob questions file work:port`: the new
record link replaces `❓ no record`. A question that already has a record cannot be
declined.

### Under another root

A question you asked in one project can be about another. Add `- root:: NOTE` under the
task, with the name of an area or a root project. If Bob can't tell where a question
belongs, because it sits in an inbox, it asks you for that line.

## 4. Find it again

Open `question.md`. Its index lists every record under its area or project. The task links to its
record with `❓ record`, and the record links back to the task.

When you learn more, edit the record: it is the living copy. If you reopen the question
and close it again, Bob updates the same record.

## If it goes wrong

- **The question stopped mattering.** Cancel the question. That needs no answer and files
  nothing. If you did answer it and only want to skip the album entry,
  [close it without a record](#without-a-record) instead.
- **It closed without asking.** This happens on a phone, or when you click a checkbox in
  Tasks or Dataview results. Run `bob questions check`. It lists every finished question
  that is neither filed nor declined, with commands to file it or decline its record.
- **"A question becomes Done only after its answer is filed or its record is declined."** You closed it from a
  command, or together with other tasks. Close the question on its own, or run the command
  that Bob printed.
- **Bob asks for a root.** The question sits in an inbox, or in a note with no area or
  project above it. Name one with `- root:: …`, or move the question first.
- **"It has not been switched to `root` yet."** Your question album still files by topic.
  The question stays open and keeps its answer until the album has a `root` field.
- **Another note has the record's filename.** Give the record a title of its own, on the
  card or with `- title:: …`.

## Related

- [Question tasks](../questions.md)
- [Question tasks in Obsidian](../reference/plugins/question-tasks.md)
- [Question answers in Mac Capture](../reference/mac-capture/question-answers.md)
- [`bob questions` CLI](../reference/cli/questions.md)
- [Finish a task before an agent gets it](finish-a-task-before-an-agent.md)
- [Albums and record notes](../records.md)
