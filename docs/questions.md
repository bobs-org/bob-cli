# Question tasks

A question task holds one answer, and it becomes Done only after that answer is
filed as a record. This page is the contract. If the code and this page disagree,
fix this page first, in the same change.

Question tasks are being built in steps. Bob can tell which tasks are questions
today, and naming a Pomodoro never changes a question's type. Answering, filing
and the close rule are not available yet.

## The switch

```yaml
questions:
  type: QUESTION
  album: question
```

| Key | Rule |
| --- | --- |
| `questions.type` | One [task type](task-types.md) name. |
| `questions.album` | The note name of the [album](records.md#albums) that keeps answers, without `.md`. |

Both keys are required. Without the block, no task is a question task and every
type behaves as it does today.

Add the type under `types:` too. Bob warns when it is missing there, or when the
block is broken, in `bob types list` and in captures that read task types. A broken
`album` does not stop Bob from protecting the type.

## What counts as a question task

A `#task` whose *effective* type is `questions.type`. The type can come from the
task's own field, its note's default, or `plan.default_type`
([how Bob picks a type](task-types.md#precedence-and-inheritance)). Done and cancelled
questions still count.

These never count, whatever their type is:

- recurring tasks
- Event Tasks
- reading tasks
- `^prj` lines
- `#gtd` checklist rows

A `?` in the title means nothing.

Every part of Bob asks one function, `is_question_task` in
`src/native/questions.rs`.

## The type is protected

Naming a Pomodoro normally [retypes](task-types.md#named-captures-merge-or-retype)
the tasks linked under it. For a question, the Pomodoro's name grows instead:

| You do this | An ordinary task | A question |
| --- | --- | --- |
| Link it with `^dev:pair#build`, creating BUILD | Becomes BUILD | Stays; the entry is `BUILD + QUESTION` |
| Link it into an existing BUILD | Stays; the name grows | Stays; the name grows |
| Name or rename its entry BUILD | Becomes BUILD | Stays; the entry is `BUILD + QUESTION` |
| Put it under MEET, or name its entry MEET | Becomes MEET | Stays under MEET, and Bob warns |

MEET names never grow, so a question under MEET is an accepted mismatch.
`bob task reconcile` leaves the pair alone, and `bob plan` does not report it.

Ordinary tasks in the same entry still take the name you typed, never the type a
question added to it.

Afterwards the name follows its links as usual. If a question is the only task
under `BUILD + QUESTION`, `bob task reconcile` may
[drop BUILD](task-types.md#routing-agreement-landing-placement-relocation) from the
name. The question keeps its type.

Only an explicit change ends a question: `#fix` on the task, or the Task Card.
`bob types rename` refuses to rename the question type (`config_reference`). Change
`questions.type` first.

## In Obsidian

The protection covers every gesture that names a Pomodoro: linking a task, moving
or splitting bullets, renaming, and retargeting a successor. The picker shows the
grown name before you press Enter.

A question that moves to another note takes its type along. When only the old
note's default made it a question, the move writes `[type:: QUESTION]` on the task.

An open question with an answer shows an `ANSWERED` pill after its title. It is
ready to close.

Obsidian on a phone or tablet can't read Bob's config, so it treats a question as any
other task.
