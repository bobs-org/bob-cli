---
title: "Ask a question and keep the answer"
description: "Capture a question as a task, let yourself or an agent answer it, and close it so the answer is filed as a record you can find again."
tags:
  - CLI
  - Obsidian
  - macOS
---

# Ask a question and keep the answer

Some tasks are really questions, and what you want to keep is the answer. Give such a
task the type `QUESTION`. Bob then holds it open until its answer is filed as a record,
under a topic, with links both ways.

Use it for answers you will want again. A question that won't matter next week is an
ordinary task.

## Before you start

You need three things:

- **The switch.** Add the type and the block to
  [Bob's config](../reference/configuration.md):

    ```yaml
    types:
      QUESTION: auto
    questions:
      type: QUESTION
      album: question
    ```

- **The album.** `question.md` is an [album](../records.md#creating-an-album) with the
  fields `topic`, `area`, `ask`, and `answer`. See [the record](../questions.md#the-record)
  for what each one holds.
- **The same Bob everywhere.** Update `bob` and the plugins on every computer first. An
  older `bob` closes a question without asking.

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

Close the question as you would any task, then confirm its answer and its topic.

### In Obsidian

Press `Ctrl+Enter` on the question. The
[Answer Card](../reference/plugins/question-tasks.md#answer-card) opens with the answer and
a suggested topic. Read it and press `Enter`. `Esc` keeps the question open.

### In a terminal or Mac Capture

Write the topic under the task. Add `- answer:: …` too if there is no answer yet, or to
replace the one that is there:

```bash
bob capture '!work:port
- topic:: gateway'
```

```text { .no-copy title="Output" }
✓ completed [ ] → [x] Which port does the gateway use?  work.md ^port
  answer filed as question/which_port_does_the_gateway_use.md · Gateway
```

### A new topic

A topic you don't have yet needs one sentence that says what it covers. The card asks for
it. In a draft, write `- topic:: "Gateway" — How devices reach Bob.`

## 4. Find it again

Open `question.md`. Its index lists every record under its topic. The task links to its
record with `❓ record`, and the record links back to the task.

When you learn more, edit the record: it is the living copy. If you reopen the question
and close it again, Bob updates the same record.

## If it goes wrong

- **The answer stopped mattering.** Cancel the question. That needs no answer and files nothing.
- **It closed without asking.** This happens on a phone, or when you click a checkbox in
  Tasks or Dataview results. Run `bob questions check`. It lists every finished question
  without a record, with the command that files it.
- **"A question becomes Done only after its answer is filed."** You closed it from a
  command, or together with other tasks. Close the question on its own, or run the command
  that Bob printed.
- **The topic can't be created.** The question sits in an inbox, so Bob can't tell which
  area the topic belongs to. Pick a topic that exists, or move the question first.
- **Another note has the record's filename.** Give the record a title of its own, on the
  card or with `- title:: …`.

## Related

- [Question tasks](../questions.md)
- [Question tasks in Obsidian](../reference/plugins/question-tasks.md)
- [`bob questions` CLI](../reference/cli/questions.md)
- [Finish a task before an agent gets it](finish-a-task-before-an-agent.md)
- [Albums and record notes](../records.md)
