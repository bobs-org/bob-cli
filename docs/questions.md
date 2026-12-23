# Question tasks

A question task holds one answer, and it becomes Done only after that answer is
filed as a record. This page is the contract. If the code and this page disagree,
fix this page first, in the same change.

Question tasks are being built in steps. Today Bob can tell which tasks are
questions, protect their type, list them, and write their answers. Filing an answer
as a record and the close rule are not available yet.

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

## The answer

A question holds its answer in one managed bullet, with optional details beneath it:

```markdown
- [/] #task How do I pair the gateway? [type:: QUESTION] ^pair
	- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 athena.k3* — Run the pair command.
		- Pairing is per device.
```

[Task anatomy](task-anatomy.md#answer) owns the bullet's bytes, its place in the task,
and what moves, merges, and splits do with it. The lead says when the answer was
written and which agent wrote it. **No agent name means Bryan wrote it.**

A question is in one of four states:

| State | Meaning |
| --- | --- |
| `unanswered` | No answer bullet, or an empty one |
| `answered` | One answer |
| `filed` | One answer whose `[[…\|❓ record]]` link reaches an existing record in `questions.album`. A record with a matching title is not enough |
| `duplicate_answer` | Two or more answer bullets. Bob cannot tell which one counts, so remove all but one |

The state says nothing about the checkbox. An answered question stays open until it
is closed.

### The answer digest {#digest}

Every answer has a digest: `sha256:` and 64 hex digits over the lead, the text, and the
details. Any edit to those changes it. Filing the answer, moving the task, or
indenting it differently does not.

## Listing questions {#list}

`bob questions` runs `bob questions list`. It is read-only and shows every open
question in the vault, answered ones first and then the longest waiting:

```text
2 open questions · 1 answered
  ● answered    How do I pair the gateway?
                → Run the pair command. (+1 detail)
                  🤖 athena.k3 · 2026-12-22 19:30
                sase_bob:pair · 3d
  ○ unanswered  Which port does it use?
                sase_bob:port · 2d
```

A question counts as open in every lane except Done and Cancelled. Its age is the days
since its `created` date. A note Bob cannot read becomes a warning, not a failure.

`-t LOCATOR` shows one question in any lane, with its full answer and digest. Locators
are the ones [`bob agents requests -t`](agents.md#requests) takes: `note:block-id`,
`[[note#^block-id]]`, or a stable key (`path#^block-id`, `path@hex8[~N]`).

## Writing an answer {#answering}

```bash
bob questions answer sase_bob:pair 'Run `bob pair` on athena.' -n 'Pairing is per device.'
```

`TEXT` is the answer, in one line. Each `-n`/`--note` adds one detail beneath it. Put
`--` before a `TEXT` that starts with `-`; a note needs no such help.

- **Only an open question can be answered.** The command never closes, reopens, or
  otherwise changes the task line.
- **An agent's answer is signed.** The name comes from `agent.name_env`, as it does for
  [notes in records](records.md#agent-signed-notes). If that name is set but unusable, Bob
  refuses. An unsigned answer would say that Bryan wrote it.
- **Repeating an answer changes nothing.** The same text and details give
  `unchanged`, whoever sends them, and the first time and name stay.
- **Replacing an answer needs its digest.** Read the answer first, then pass its digest
  with `-r`/`--replace`. The first 12 hex digits are enough, with or without `sha256:`.
  The new answer replaces the text, the details, the time, and the name. A link to a
  filed record stays.
- **An agent never replaces Bryan's answer**, even with the right digest. Bryan can
  replace any answer.
- **No text is lost.** Bob holds the vault lock, checks that the note has not changed,
  and replaces the file in one step. If the note was saved in between, Bob starts again
  from the new text. The command never syncs or commits.

### What stays as typed

Links, embeds, URLs, and code spans stay exactly as written. Everything else that
Obsidian or Bob would act on becomes plain text:

| In the answer | Becomes |
| --- | --- |
| A tag, `#agent` | `\#agent` |
| An inline field or a trailing block ID | Escaped, so it reads the same and does nothing |
| A comment opener, `<!--` | `&lt;!--` |
| A detail that starts like a checkbox, list item, heading, or drawer | Escaped text |
| `[[x\|❓ record]]` | `[[x]]`: only filing marks an answer as filed |

### Refusals {#refusals}

A refusal writes nothing and says what to do next. With `-f json` it prints
`{"ok":false,"schema_version":1,"error":{"code","message"}}`.

| Code | Exit | Cause |
| --- | --- | --- |
| `questions_off` | 2 | There is no `questions:` block |
| `config_invalid` | 2 | The `questions:` or `types:` config is broken |
| `invalid_locator`, `task_not_found`, `ambiguous_note`, `ambiguous_task`, `not_a_task` | 2 | The locator does not name one task, [as in `bob agents`](agents.md#json) |
| `not_a_question` | 2 | The task has another type, or [never counts](#what-counts-as-a-question-task) |
| `task_closed` | 2 | The question is Done or Cancelled |
| `invalid_answer` | 2 | The answer or a `--note` is empty or has more than one line |
| `invalid_digest` | 2 | `--replace` is not 12 to 64 hex digits |
| `answer_exists` | 2 | A different answer is there and `--replace` was not given |
| `answer_unsigned` | 2 | An agent tried to replace an answer Bryan wrote |
| `answer_holds_task` | 2 | A task sits beneath the answer to replace |
| `duplicate_answer` | 2 | The question has more than one answer |
| `agent_name_invalid`, `agent_config_invalid` | 2 | Bob cannot tell which agent is answering |
| `digest_mismatch` | 3 | The answer changed, or was removed, after it was read |
| `stale_note` | 1 | The note kept changing while Bob was writing |
| `lock_busy` | 1 | The vault lock stayed held |
| `vault_missing` | 2 | The vault directory does not exist |
| `io_error` | 1 | A read or write failed |

`answer_exists` does not print the digest. Whoever replaces an answer must read it
first.

### Without the block

`bob questions` says that questions are off and exits 0, with `"enabled": false` in
JSON. `bob questions list -t` and `bob questions answer` refuse with `questions_off`.

## JSON {#json}

All of these use `schema_version: 1`.

| Command | Fields |
| --- | --- |
| `bob questions list -f json` | `enabled`, `count`, `answered`, `questions[]`, `warnings[]` |
| `bob questions list -t LOCATOR -f json` | `question` |
| `bob questions answer … -f json` | `changed`, `action` (`answered`, `replaced`, or `unchanged`), `question` |

Each question has:

| Key | Meaning |
| --- | --- |
| `locator`, `block_id` | Stable task key, and the block ID or null |
| `title` | The title without tags, fields, and agent links |
| `note`, `line` | Vault-relative note path and one-based line |
| `lane` | Lane word, as in [`bob agents requests`](agents.md#requests) |
| `created` | `YYYY-MM-DDTHH:MM`, only the date when no minute is known, or null |
| `age_days` | Whole days since `created`, or null |
| `state` | [The question's state](#the-answer) |
| `answer` | Null for `unanswered` and `duplicate_answer`. Otherwise `text`, `details[]` (`{depth, text}`), `stamp`, `signer` (null means Bryan), `digest`, and `record` (the filed record's path, or null) |

### In agent requests {#requests}

Each [`bob agents requests`](agents.md#requests) record has a `question` object, or null
when the task is not a question. It holds `state`, `signer`, `stamp`, and `digest`, and
**never the answer's text**: requests feed bead pages, and those can be public. A broken
`questions:` block gives one warning and null.
