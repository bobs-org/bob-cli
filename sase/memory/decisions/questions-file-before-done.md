---
keyword: Questions File Their Answer Before Done
summary: >-
  A QUESTION task becomes Done only after its one answer bullet is filed as a linked
  record; agents answer but never file or close, naming never retypes a question, and the
  answer is an eighth writer zone.
aliases:
  - file before Done
  - question close rule
  - answer zone
  - eight zones
metadata:
  status: superseded-in-part
  decided: 2026-12-22
  superseded_by: decisions:question-answers-file-under-their-root
---

**Applies to.** Every bob-cli command that can finish a task, including capture and
`bob agents accept`; the bob-ledger-tools, bob-navigation-hotkeys, task-status-cycler,
block-id-prompt and bob-sase plugins; Bob Mac Capture; sase-bob; the vault's `question`
album.

**Claim.**

1. **Filed, then Done.** A [[glossary:question-task]] becomes Done only when its answer
   bullet links to an existing record in `questions.album`. A matching title never counts.
   No option skips this. Cancel, merge and duplicate need no answer and file nothing.
2. **Agents answer, Bryan files.** An agent writes the answer bullet. It never picks the
   topic, files the record or closes the task, and it never replaces an answer Bryan
   wrote.
3. **One question, one record.** Closing a reopened question updates its record. The
   record links back from its body, because archiving repairs body links but not ordinary
   frontmatter.
4. **The type is protected.** Naming a Pomodoro never changes a question's type: the name
   grows to hold it, and under MEET the task keeps its type with a warning. Only an
   explicit type edit ends a question. This is an exception inside
   [[decisions:open-pomodoro-names-follow-task-links]].
5. **The answer has its own zone.** A task's direct children sit in eight writer zones,
   with the one answer bullet second, right after the Cancel Log. It is a managed row with
   its own mark, as [[decisions:task-block-anatomy]] requires, and it stays out of request
   snapshots and `intent_digest`.
6. **Off by default.** Without a `questions:` block no task is a question.

**Why.** Bryan asks many questions and could not find the answers again. In December 2026,
71 of his 959 saved agent chats had a question for a title, each with its answer inside a
long document, and a question task that an agent had researched was Done with no answer on
it. A record holds one line that can be found by topic. The type had to be protected
because a retype dropped the rule without a trace: `^dev:pair#build` turned a question into
a `BUILD` task. Rejected alternatives:

- **"Close without saving."** It breaks the one rule and adds a second button to every
  close. A throwaway question is an ordinary task, or is cancelled.
- **Open questions kept straight in the album.** Records have no lanes, schedule, review
  walk or `#agent`, so nothing pushes them toward an answer.
- **Agents create the record.** Unreviewed answers would reach the permanent album.
- **A `#question` tag beside the work type.** In capture a free-standing `#` means a type,
  so the tag would need its own grammar and would read like a type without being one.
- **Only better titles and search for saved chats.** Useful, but the answer would still
  be inside a long document.

**Cost.** Every question needs a topic to close. Obsidian on a phone and checkboxes in
Tasks or Dataview results still close a question without asking; `bob questions check`
finds those later. An older `bob` ignores the rule, so every machine is updated before the
block is turned on. A new command that can finish a task must call the shared check.

**Reopens when.** Bryan cancels questions he has an answer for, or after a month he has
not gone back to the records. In the second case, drop the required topic first.

Evidence: approved plan `plan:202612/question_tasks.md` (epic `bob-cli-13r.1`,
`close_without_saving = no`);
`research:202612/question_tasks_answer_then_file/question_tasks_answer_then_file__final.md`;
bob-cli `91f434ce9`, `94c80dd40`, `01b2dac20`, `37394e1d7`, `f52633638` and `9425a709c`;
bob-plugins `89887cad`, `b8d4bdcd` and `d3570220`; sase-bob `68e4516` and `0f256d0`;
`docs/questions.md`, `docs/task-anatomy.md`, `tests/cli/question_closing.rs`.

Supersedes in part [[decisions:task-owned-sase-blocks]]: direct children now sit in eight
writer zones, with the answer bullet second and the SASE block fourth.

Superseded in part: a question no longer needs a topic to close, and records have none. An
answer files under its task's root, and a complete question files on a bare close; see
[[decisions:question-answers-file-under-their-root]].

Superseded in part: Bryan may also close a question without filing a record, marking its
answer bullet `· ❓ no record` (with or without answer text); agents still never file,
decline, or close, and filing remains the default (`plan:202612/fast_question_close.md`,
`docs/questions.md#declining`).
