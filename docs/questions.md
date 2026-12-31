# Question tasks

A question task holds one answer. It becomes Done only after that answer is filed as
a record, or after you say that it needs none. This page is the contract. If the code and this page disagree,
fix this page first, in the same change. To start using questions, follow
[Ask a question and keep the answer](guides/ask-a-question.md).

Every `bob` command that can finish a task follows [the close rule](#closing), and so do
the closing gestures [in Obsidian](#in-obsidian).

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
type behaves like any other.

**Update every computer first.** The block changes nothing in an older `bob` or in
older plugins, so they close a question without asking. Update both everywhere, then add
the block.

Add the type under `types:` too. Bob warns when it is missing there, or when the
block is broken, in `bob types list` and in captures that read task types. A broken
`album` does not stop Bob from protecting the type.

### Answer album

With `album: question`, Bob reads `question.md` beside the
[vault root](reference/vault-format.md#vault-root) and files records in `question/`.
The album needs three single-value fields. The [root field](records.md#root-fields)
identifies the area or root project. The text fields `ask` and `answer` hold the
question and its answer. This frontmatter defines all three (set `parent` to your
configured vault root; `"[[root]]"` is the default).

```yaml
---
parent: "[[root]]"
type: "[[album]]"
title: Questions
record:
  noun: question
  label: Question
  dated_notes: true
  fields:
    root:
      label: Root
      description: The area or root project the question belongs to.
      values: root
      required: true
    ask:
      label: Question
      description: What the task asks.
      required: true
    answer:
      label: Answer
      description: The accepted answer.
---
```

[Creating an album](records.md#creating-an-album) with `root` as the parent
generates an `area` field. For a new question album, replace that field
with the `root` definition above and add `ask` and `answer`. A
[root album](records.md#root-albums) cannot use both `area` and `root`.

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

Moving a question to another note keeps it a question. When only the old note's default
made it one, and the new note would not, the move writes `[type:: QUESTION]` on the task.
That covers its subtasks too, and every way to move a task: `bob task move`, capture, and
Obsidian. A task with a type of its own keeps it, and nothing else on the line changes.

Only an explicit change ends a question: `#fix` on the task, or the Task Card.
`bob types rename` refuses to rename the question type (`config_reference`). Change
`questions.type` first.

## In Obsidian

The protection covers every gesture that names a Pomodoro: linking a task, moving
or splitting bullets, renaming, and retargeting a successor. The picker shows the
grown name before you press Enter.

An open question with an answer shows an `ANSWERED` pill after its title. It is
ready to close.

Closing a question opens the Answer Card, which shows the [form](#form) and files the
answer. The task becomes Done after that. Leaving the card keeps the task open and
changes nothing. A gesture that closes several tasks refuses while one of them is a
question that is not filed. [Closing a question](https://bobs-org.github.io/reference/plugins/question-tasks/#closing)
lists the gestures.

Two ways around the rule remain. `bob questions check` [finds these questions](#check)
later:

- Obsidian on a phone or tablet can't read Bob's config or run `bob`. It treats a
  question as any other task, and closes it with a notice.
- A checkbox in Tasks or Dataview results closes a question without asking.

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

A question is in one of five states:

| State | Meaning |
| --- | --- |
| `unanswered` | No answer bullet, or an empty one |
| `answered` | One answer |
| `filed` | One answer whose `[[…\|❓ record]]` link reaches an existing record in `questions.album`. A record with a matching title is not enough |
| `declined` | One answer bullet that ends in `· ❓ no record`, with or without text. You [declined its record](#declining) |
| `duplicate_answer` | Two or more answer bullets. Bob cannot tell which one counts, so remove all but one |

A `filed` or `declined` question is **settled**: it may become Done. If a bullet has both
the mark and a link that reaches a record, it is `filed`.

The state says nothing about the checkbox. An answered or settled question stays open
until you [close it](#closing).

### The answer digest {#digest}

Every answer has a digest: `sha256:` and 64 hex digits over the lead, the text, and the
details. Any edit to those changes it. Filing the answer, declining its record, moving
the task, or indenting it differently does not.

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
`[[note#^block-id]]`, or a stable key (`path#^block-id`, `path@hex8[~N]`). A question
that is not in a live note is looked up in the `done/` archive.

Like [`bob agents`](agents.md#queued-reads), all `bob questions` commands see the notes
with every queued change already in them. Line numbers count the lines of the file as it
is now.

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
- **Agents that SASE starts on a question** run `sase bob answer`. It calls this command,
  then reports the work as returned. The report never holds the answer.
- **Repeating an answer changes nothing.** The same text and details give
  `unchanged`, whoever sends them, and the first time and name stay.
- **Replacing an answer needs its digest.** Read the answer first, then pass its digest
  with `-r`/`--replace`. The first 12 hex digits are enough, with or without `sha256:`.
  The new answer replaces the text, the details, the time, and the name. A link to a
  filed record stays. The mark of a [declined record](#declining) goes, because it was
  about the old answer.
- **An agent never replaces Bryan's answer**, even with the right digest. Bryan can
  replace any answer.
- **No text is lost.** Bob holds the vault lock, checks that the note has not changed,
  and replaces the file in one step. If the note was saved in between, Bob starts again
  from the new text. The command never syncs or commits.
- **An answer never waits in the note queue.** On a [server](agents.md#queued), the claim
  of a question and its new block ID can wait there while the Mac sleeps. The answer goes
  straight into the note, without the queued ID, and joins the claim when the Mac syncs.
  An agent can use the ID it was given at once, and the same call still says `unchanged`
  afterwards.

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
| `· ❓ no record` at the end | `❓ no record`: only declining marks an answer that way |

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
| `note_queue_pending` | 1 | The queued change that gives the task this block ID is [held or cannot be made yet](agents.md#queued-waits). See `bob conflicts` |
| `stale_note` | 1 | The note kept changing while Bob was writing |
| `lock_busy` | 1 | The vault lock stayed held |
| `vault_missing` | 2 | The vault directory does not exist |
| `io_error` | 1 | A read or write failed |

`answer_exists` does not print the digest. Whoever replaces an answer must read it
first.

## Filing an answer {#filing}

```bash
bob questions file sase_bob:pair -d                  # show the form, write nothing
bob questions file sase_bob:pair                     # file the answer that is there
bob questions file sase_bob:port -a 'Port 8080.' -n 'Only on the tailnet.'
bob questions file sase_bob:port -a 'Port 8080.' -r dev    # under another root
```

Filing turns a question's answer into a record in `questions.album` and links the two
both ways. One write changes all of it: the record, the album's index, the walk lines of
the neighbouring records, and the answer bullet. **If any file cannot
be written, every file stays as it was.** The album's
[track pages](records.md#album-tracks) are not part of the write; `bob albums sync`
refreshes them as usual.

| Option | Meaning |
| --- | --- |
| `-a`/`--answer` | The answer, in one line. Without it, Bob files the answer on the task |
| `-n`/`--note` | One more detail; repeat it for more. [Inert text](#what-stays-as-typed), like any answer |
| `-r`/`--root` | The [root](#root) to file under, by note name, title, or link. Without it, Bob uses the record's or the task's own |
| `-T`/`--title` | The new record's title. The default is the question |
| `-e`/`--expect` | Refuse unless the task's answer has this [digest](#digest). `none` means the task has no answer |
| `-g`/`--guard` | Refuse unless the root and the record are the ones a dry run showed ([the guard](#guard)) |
| `-l`/`--leave-note` | Write everything except the question's note, and return [that change](#note-edit) |
| `-d`/`--dry-run` | Return [the form](#form) and write nothing |

- **The checkbox stays as it is.** Filing never closes or reopens a task. It works on a
  Done question, in the `done/` archive too, because that is how a missing record is
  repaired. It refuses a cancelled one.
- **Agents cannot file** (`agent_refused`). Filing means Bryan accepts the answer.
- **Filing twice leaves one record.** The second call reports `unchanged`, or updates
  the record when something is new.
- **A declined question can still be filed**, open or Done. The record link replaces the
  mark.
- A question without a block ID gets one, so that its record can link to it. While a
  [queued change](agents.md#queued) is to give it one, filing refuses with
  `note_queue_pending`; file it after the next sync.
- The command holds the vault lock and never syncs or commits. If a note was saved in
  between, Bob starts again from the new text.

### The record

```markdown
---
title: "How do I pair the gateway?"
root: "[[sase]]"
ask: "How do I pair the gateway?"
answer: "Run `bob pair` on athena."
---

## Notes

- *2026-12-22 08:15 · 🤖 athena.k3* — Answers [[sase_bob#^pair]].
  - Pairing is per device.
  - *2026-12-22 19:30* — Phones need a new code each time.
```

The album needs three fields: `root` (`values: root`), `ask`, and `answer` (text). If one
is missing or has another kind, filing refuses with `question_album_invalid` and names
it. `title` and `ask` are the question without its tags, fields, links, and block ID.

An album that still has a `topic` field and no `root` is refused too: it has not been
switched to `root` yet. Until it is, questions stay open and keep their answers.

Under `## Notes`, one bullet links back to the task, and the answer's details sit beneath
it, as they do on the task. Notes you add to the record yourself are bullets beside it.

The `Answers` bullet has the time and the name that the answer has on the task. An answer
you give while filing, or one without a time, gets the time of the filing. A detail shows
its own time and name only when they differ from that bullet's: in the example, Bryan
added the second detail while filing an agent's answer. The record's `created` field keeps
the time of the first filing.

On the task, the answer gains a `· [[question/how_do_i_pair_the_gateway|❓ record]]`
link and keeps its time and name. A new `--answer` replaces the text and is Bryan's,
with the current time. A detail added beneath an answer that stays carries its own time.

### Filing again {#updates}

The link on the answer says which record belongs to a question. If that link was lost,
Bob looks for the record in the album whose notes say `Answers [[…]]` for this task. A
matching title is never enough.

- **The record is the living copy.** If its answer and the task's differ, the form
  starts from the record's and reports both. A real run refuses with `answer_differs`
  until `--answer` says which text to keep.
- An `ask`, title, or note you edited in the record stays. Only the answer, a root you
  name, and details the record does not have yet are written.
- A new detail goes beneath the `Answers` bullet, after the last row there. That bullet and
  every other one in the record stay as they are, and a detail found anywhere in the record
  is not written again. If you turned the `Answers` bullet into a note of your own, new details go below
  your notes instead, each with its own time and name.
- The record stays under its [root](#root), even when the question or its project has moved
  since. Only `--root` moves it.
- If an unrelated note already has the filename, Bob names it and asks for `--title`.

## The root {#root}

Every record is filed under one root: an area, or a project that is
[its own root parent](pomodoro-homes.md#r2-root-parent). Bob picks the first of these that it
can use:

1. The root you name.
2. The root the record already has, if its note is still an area or a project.
3. The task's own root parent: the note its `[root:: NOTE]` field names, or else the note
   it lives in, followed up to the root. A question in the `done/` archive has the same
   root it had before.

So a question in `sase_bob.md`, a project under `sase`, is filed under `[[sase]]`, and
nobody has to say so.

Some questions have no root that a record can store. Their note is an
[inbox](projects.md#inbox-routing), or it is in no area or project. The form then reports
`root` as missing and says why in `root_problem`, and `--root` names one. The
[field's own rules](records.md#root-fields) say which notes it takes.

## The form {#form}

`bob questions file LOCATOR -d -f json` returns a `form`. Obsidian and capture show the
same one. It takes every option of a real run, so a client sends what was typed so far
and gets back what is still missing. A form with something missing exits 0.

| Key | Meaning |
| --- | --- |
| `ready` | Nothing is missing: the same call without `-d` files the answer |
| `missing[]` | `answer`, `root`, `title` |
| `answer` | Null, or `text`, `source`, `stamp`, `signer`, and `details[]` as this filing would leave them. `source` is `input`, `task`, or `record`. `stamp` is null for text that is new on the task |
| `difference` | Null, or the two texts: `task` and `record` |
| `root` | The [root](#root) this call files under, or null: `link`, `note`, `title`, and `source`. `source` is `input`, `record`, or `task` |
| `root_problem` | Null, or one sentence that says why the task's own root cannot be used. It is null when the call has another root |
| `roots[]` | Every open root in [root order](records.md#root-fields): `link`, `note`, `title`, `kind` (`area` or `project`), `area` (the title of the nearest area, or null), and `records` (how many) |
| `record` | `action` (`create` or `update`), `title`, `path`, `taken_by`, and `markdown`. `path` is null and `taken_by` names the note while the filename is taken. `markdown` is the whole record once the form is ready |
| `files[]` | `path` and `action` of every file the write changes. Empty while something is missing, and when nothing would change |

To protect an answer that arrives while the form is open, send the digest of the question's answer back with `--expect`.

### The guard {#guard}

A dry run also returns a `guard`, a string that stands for the root and the record its
form shows, with the record's whole text. Send it back with `--guard`, and the write
refuses with `form_changed` when it would use another root, or when the record was
created, moved, or edited in between. It checks this under the vault lock. The guard
does not cover the answer, which `--expect` protects, so typing another answer does not
change it. `--root` and `--title` do.

### A change Obsidian makes {#note-edit}

Obsidian has the question's note open, so it makes the change there itself. With
`--leave-note`, Bob writes the record, the album, and the neighbouring records in one
write. It returns the change to the question's note as `note_edit`, and the note stays
as it is. If the note changes while Bob is writing, Bob starts again from the new text.

| Key | Meaning |
| --- | --- |
| `path` | Vault-relative path of the note |
| `line` | One-based line where both sides start: the task |
| `before[]` | The task and everything beneath it, as Bob read them |
| `after[]` | The same block after the change |

Lines come without their line endings. A client puts `after` in place of `before` only
when the note still has exactly those lines, and otherwise asks again. `note_edit` is null
when the note needs no change.

- **The question stays `answered` until the client makes the change.** If it never does,
  the next filing finds the record by its `Answers [[…]]` link and returns the change
  again. It does not write a second record.
- **The question needs a block ID in its file**, because the record links to it. Without
  one, a real run refuses with `block_id_required`. A dry run with `--leave-note` returns
  `id_edit`, a change of the same shape that adds the ID. Make that change, save the note,
  and use the new ID. `id_edit` is null when the question has an ID, and `note_edit` is
  null while it has none.

## Declining a record {#declining}

```bash
bob questions decline sase_bob:pair          # close it without a record
bob questions decline sase_bob:pair -d       # show the change, write nothing
bob questions decline sase_bob:port -a 'Port 8080.'
```

Not every answer is worth a record. Declining says so on the task, where the record link
would be, and the question may then become Done:

```markdown
- [/] #task How do I pair the gateway? [type:: QUESTION] ^pair
	- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 athena.k3* — Run the pair command. · ❓ no record
```

| Option | Meaning |
| --- | --- |
| `-a`/`--answer` | The answer, in one line. It replaces the one on the task and is Bryan's, as when [filing](#filing) |
| `-n`/`--note` | One more detail; repeat it for more |
| `-e`/`--expect` | Refuse unless the task's answer has this [digest](#digest). `none` means the task has no answer |
| `-d`/`--dry-run` | Return the change and write nothing |

- **Only the question's note changes**, in one write under the vault lock. The checkbox
  stays as it is, and it works on a Done question, in the `done/` archive too.
- **No answer is needed.** A question without one gets a bullet with the time and the
  mark: `- 🅰️ **ANSWER:** *2026-12-30 14:05* · ❓ no record`. It is `declined`, but nothing
  counts it as answered: its `answer` is null, and `--expect none` matches it.
- **The choice belongs to one answer.** Sending the same answer again keeps the mark, and
  [replacing it](#answering) drops the mark. The mark moves and is archived with the
  answer.
- **A question that has a record is refused** with `answer_filed`, which names the record.
  That includes a record that only says `Answers [[…]]`, because filing was interrupted or
  the link was lost. Close the question as it is, or file it again to repair the link. A
  link to a record that no longer exists holds nothing up, and the mark replaces it.
- **Neither a root nor a working album is needed**, only a readable `questions:` block.
- **Agents cannot decline** (`agent_refused`). Whether an answer is kept is Bryan's choice.
- **You can change your mind.** `bob questions file` still files the answer.

The JSON has a [`note_edit`](#note-edit), with or without `-d`. It is null when the
question already says exactly this. Obsidian uses `-d` and makes the change itself.

## Closing a question {#closing}

A question becomes Done only after it is settled: its answer is filed, or its record is
[declined](#declining). `!note:block-id`, on a line of its own in a capture, files the
answer and closes the question in one write when [the form](#form) of an open question
misses nothing:

```text
$ bob capture '!sase_bob:pair'
✓ completed [/] → [x] How do I pair the gateway?  sase_bob.md ^pair
  answer filed as question/how_do_i_pair_the_gateway.md · SASE
```

So an answered question needs nothing more, as long as its note has a [root](#root). In
every other case, a command that would finish a question that is not settled refuses with
`question_answer_required` and changes no file:

```text
$ bob capture '!sase_bob:port'
bob capture: a question becomes Done only after its answer is filed or its record is declined; do that first, or cancel the question
  Which port does it use? (sase_bob.md) has no answer: bob questions file 'sase_bob:port' -a ANSWER
  or add to the draft, under `!sase_bob:port`:
    - answer:: ANSWER
  or close it without a record: add `- record:: no` under `!sase_bob:port`
```

The printed command asks for just what is missing, in capitals: `-a ANSWER`, `-r ROOT`
when the task's own root cannot be used, and `-T TITLE` when another note has the
filename. Without any of them, it runs as it stands. The last line is there only when one
question can be [declined](#declining). When no bullet in the draft can do it, as with a
counted close, it prints `bob questions decline LOCATOR` instead.

File the answer and run the same command again, or [answer it in the draft](#drafts).

- **Only a task the draft names by itself is filed.** A complete question still refuses
  when a counted close, a parent, a relation, a successor offer, or `bob agents accept`
  would finish it. You may not have read its answer.
- **One at a time.** A draft that would finish two unfiled questions refuses, even when
  both are complete.
- **A question that is already filed just closes.** Its record stays as you left it.
- **A declined question just closes too**, by every command below, and nothing is filed.
- Finishing a question also finishes eligible reports linked `closed after` it when
  [close-after labels](task-relations.md#25-close-after-labels) are enabled.
- An agent is refused, because [agents cannot file](#filing).
- **No option of these commands skips the rule.** To close a question without a record,
  [decline it](#declining) first, or in the draft with [`- record:: no`](#draft-decline).
  When a question no longer matters, cancel it, merge it,
  or mark it as a duplicate. None of those needs an answer, and an answer that is already
  there stays.
- **One refusal covers the whole run.** It names every question the command would
  finish, with its note, and nothing is written until all of them are settled.
- A subtask that closes with its parent is checked too.
- A record written in the same run counts as filed.
- A question that was already Done is not checked again.
- Moving a question does not free it, in the same draft or in an earlier run. It
  [takes its type along](#what-counts-as-a-question-task).
- A question the draft creates cannot be finished in that draft.
- When the album cannot hold an answer, the refusal says what is wrong with it.
- When `questions.type` can be read but the rest of the block is broken, Bob cannot tell
  what is filed. It refuses every question until the config is fixed.

### Answering in a draft {#drafts}

One capture can file the answer, or decline its record, and finish the question. When something is missing, or to
change the answer, write bullets under `!note:block-id`:

```text
!sase_bob:pair
- answer:: Run the pair command on athena, then paste the code into settings.
- root:: dev
- Pairing is per device.
```

| Bullet | Same as this [filing](#filing) option |
| --- | --- |
| `- answer:: TEXT` | `--answer`. Leave it out to file the answer that is on the task; a written one replaces it |
| `- root:: dev` | `--root`. Leave it out to file under the task's own [root](#root) |
| `- title:: TEXT` | `--title`, for when another note has the filename |
| `- record:: no` | None. It closes the question [without a record](#draft-decline) |
| `- TEXT` | `--note`, one detail |

- **One write does both.** The record, the album, the answer, and the checkbox change
  together, or nothing does. `-T` works as usual, and so do other items in the draft.
- **Only a saved question takes bullets.** Under any other task, or with questions off,
  capture refuses them with `invalid_task_complete`, as it always has.
- **One draft answers one question.** A second one is refused.
- The bullets are plain text. An unknown `key::`, a field written twice, an indented
  bullet, and `%c` are refused with `invalid_question_answer`. So is `topic::`, which
  answers no longer have. A blank field counts as not given.
- An agent cannot answer this way, because [agents cannot file](#filing) or decline.

When the answer was filed, with bullets or [without](#closing), the result has a
`question_filed` object: `action` (`filed`, `updated`, or `unchanged`), the
[form](#form), and [`decline_edit`](#draft-edit). A dry run has it too. `form.answer.source` is `input` only when the draft
wrote the answer. Otherwise a client can show the text before it files.

[Completion](capture.md#completing-tasks-with) offers the field names, after `root::`
the open roots with their record counts, and after `record::` the word `no`. `record` is
not offered for a filed answer or beside a filled root or title. They are ordinary `record_field` and
`record_value` menus. The field menu marks `root` as required only when the task's own root
cannot be used; otherwise `current` names the note it would use.

#### Closing without a record {#draft-decline}

```text
!sase_bob:pair
- record:: no
```

This [declines the record](#declining) and closes the question in one write. The answer on
the task stays, and nothing is filed. No answer is needed.

- `- answer:: TEXT` and plain bullets still go on the task, as with
  `bob questions decline -a` and `-n`.
- **`no` is the only value.** Any other one is refused with `invalid_question_answer`. So is
  a filled `root::` or `title::` beside it, because only a record would use them.
- `record::no`, without the space, means the same.
- **It never files instead.** When declining is refused, for a question that has a record or
  for an agent, capture refuses with `question_answer_required` and changes no file.
  `form_error` has [the reason](#filing-refusals), such as `answer_filed`.

The result, and that of a dry run, has a `question_declined` object: `action` (`declined`,
or `unchanged` when the task says so already) and `answer`, the
[form's `answer`](#form) as it stays on the task, or null when there is none.

#### The edit for the draft {#draft-edit}

When something is missing, a dry run returns `question_close.draft_edit`. Bob writes
the bullets, so that a client only has to apply them:

| Key | Meaning |
| --- | --- |
| `replacement_range` | `start` and `end`, the bytes of the draft to replace |
| `replacement` | The missing bullets, blank unless Bob has text to start from: the record's answer when it differs from the task's |
| `cursor_after` | Where the caret goes: the first field to fill in, as a byte offset after the edit |

Applied to `!mac_inbox:pair`, which has no answer and sits in an inbox, with `|` for the
caret:

```text
!mac_inbox:pair
- answer:: |
- root:: 
```

It is null unless exactly one question is missing something and a `!note:block-id` item
of the draft finishes it. It is never a [rewrite](capture.md#bob-capture-rewrite): capture
applies those by itself, but this one changes what the draft says, so a client applies
it only when asked. A plain run refuses and prints the same bullets.

**`decline_edit` closes the question without a record instead.** It has the same three
keys and adds `- record:: no`, with the caret after it. It is in `question_close`, and in
`question_filed` for an answer that is about to be filed. Blank fields go, and every other
line stays. It is null unless all of this holds:

- The question has no record, and it can be [declined](#declining).
- Exactly one `!note:block-id` item of the draft names it, and no other item has answer
  bullets.
- The draft has no filled `root::` or `title::` for it. Bob never drops what somebody wrote.

### What a dry run shows {#question-close}

A dry run succeeds. When the real run would refuse, its JSON has a `question_close`
object; otherwise the key is absent.

| Key | Meaning |
| --- | --- |
| `questions[]` | Each question that is not settled, with [the usual keys](#json) and `fix`, the command that files its answer. `fix` is null for a question that is not saved yet |
| `form` | [The form](#form) that `bob questions file LOCATOR -d` returns, when there is exactly one question. Otherwise null |
| `form_error` | Null, or the `code` and `message` that say why one question has no form: a [filing refusal](#filing-refusals), `config_invalid`, or `question_not_saved` |
| `draft_edit` | Null, or the [change to the draft](#draft-edit) that adds what is missing |
| `decline_edit` | Null, or the [change to the draft](#draft-edit) that closes the question without a record |

A refusal carries the same object: `bob capture` puts `question_close` next to `code`,
and `bob task relate` puts it in `error.details`. `bob agents accept` has no dry run and
returns only the message.

### Every command that finishes tasks {#writers}

These can finish a question, so they follow the rule:

| Command | How it finishes a task | Refusal exits |
| --- | --- | --- |
| `bob capture` | [`!note:id`](capture.md#completing-tasks-with), with or without `--took` or an [answer](#drafts). It files a complete answer instead of refusing, and `- record:: no` declines it | 1 |
| `bob capture` | A Pomodoro close or a past session that completes its links: `x!`, `x!1`, `5x!1`, `x==!1` | 1 |
| `bob capture` | A relation whose label completes the task | 1 |
| `bob capture` | A successor offer marked Done with `-x` | 1 |
| `bob task relate` | A label that completes the task | 1 |
| `bob agents accept` | [Accepting](agents.md#accept) a run completes its task | 2 |

These also write Done, or move tasks that are Done, and cannot finish a question:

| Command | Why |
| --- | --- |
| Closing a recurring task | Recurring tasks [never count](#what-counts-as-a-question-task) |
| `bob gcal sync` and `bob task reconcile` | They finish only Event Tasks |
| Highlights, reference, and book syncs | They finish only reading tasks |
| `bob projects sync`, and a project finished from capture | They finish only `^prj` lines |
| Merging and cancelling, one task or a whole project | They write Cancelled, not Done |
| Moving, archiving, restoring, splitting, and tidying | They keep the checkbox or open it again |
| Gmail and Google Keep syncs, and new captured tasks | They only create or reopen tasks |
| `bob questions file` and `decline` | They never touch the checkbox |
| `bob vault-sync` | It only brings in a close made on another device. `bob questions check` finds one that was never settled |
| `bob conflicts` | It only puts back a version that was already saved on another device, as `bob vault-sync` does, and `bob questions check` finds a close that was never settled |

A new command that can finish a task calls `unfiled_closes` in
`src/native/questions/close.rs` before it writes, and gets a row here.

## Checking questions {#check}

`bob questions check` reads every question, archived ones included, and lists what needs
repair, each with the command that repairs it:

```text
1 problem
  ! How do I pair the gateway?
    it is done, but its answer was never filed
    dev.md:12
    fix bob questions file 'dev:pair'
    or  bob questions decline 'dev:pair'
```

| Code | Problem |
| --- | --- |
| `missing_record` | The question is Done, and its answer was neither filed nor declined. It was closed on a phone, in query results, or by hand, or before the rule. Unless a record already says that it answers this question, a second command [declines the record](#declining) instead |
| `broken_record_link` | The answer's record link reaches no record in `questions.album` |
| `duplicate_answer` | The question has two or more answers. The command opens the note; keep one |

Words in capitals are yours to fill in; a command without any runs as it stands. When the
album cannot hold an answer, no filing can work, and `warnings[]` says why. Declining
still does. A cancelled or declined question needs no record. The command is read-only. It exits 1 when it finds a problem and 0 when it finds none.

## Filing and declining refusals {#filing-refusals}

`bob questions file` and `bob questions decline` use the [codes above](#refusals), with `--expect` in place of
`--replace`, and these:

| Code | Exit | Cause |
| --- | --- | --- |
| `agent_refused` | 2 | An agent ran it, with or without `-d` |
| `answer_filed` | 2 | `decline`: the question already has a record |
| `block_id_required` | 2 | `--leave-note`, and the question has [no block ID in its file](#note-edit) |
| `form_changed` | 3 | The root or the record is not the one `--guard` stands for |
| `form_incomplete` | 2 | An answer, a root, or a title with letters or digits is missing |
| `note_queue_pending` | 1 | The question gets its block ID from a change that is still queued or held. A dry run refuses too |
| `answer_differs` | 2 | The task and its record give different answers |
| `title_taken` | 2 | An unrelated note has the record's filename |
| `title_fixed` | 2 | `--title` differs from the title of the record that is already filed |
| `invalid_title` | 2 | `--title` is empty or has more than one line |
| `record_root_missing`, `record_root_inbox_forbidden`, `record_root_not_root`, `record_root_invalid` | 2 | `--root` names a note that [a root field](records.md#root-fields) does not take |
| `question_album_invalid` | 2 | `questions.album` is not an album that can hold an answer, or it still files by topic |
| `task_in_album` | 2 | The question sits in a record whose walk line this filing also rewrites |

## Without the block

`bob questions` and `bob questions check` say that questions are off and exit 0, with
`"enabled": false` in JSON. `bob questions list -t`, `bob questions answer`,
`bob questions decline`, and `bob questions file` refuse with `questions_off`. Every task closes as it did before.

## JSON {#json}

All of these use `schema_version: 1`.

| Command | Fields |
| --- | --- |
| `bob questions list -f json` | `enabled`, `count`, `answered`, `questions[]`, `warnings[]` |
| `bob questions list -t LOCATOR -f json` | `question` |
| `bob questions answer … -f json` | `changed`, `action` (`answered`, `replaced`, or `unchanged`), `question` |
| `bob questions decline … -f json` | `dry_run`, `changed`, `action` (`declined` or `unchanged`), `question` as it is now, and [`note_edit`](#note-edit) or null. With `-d` nothing is written, so `question` is still the old one |
| `bob questions file … -d -f json` | `dry_run: true`, `question`, [`form`](#form), [`guard`](#guard). With `-l` also [`note_edit` and `id_edit`](#note-edit) |
| `bob questions file … -f json` | `dry_run: false`, `changed`, `action` (`filed`, `updated`, or `unchanged`), `question` as it is now, the `form` that was filed, and its `guard`. With `-l` also [`note_edit`](#note-edit) |
| `bob questions check -f json` | `enabled`, `count`, `problems[]`, `warnings[]` |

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
| `answer` | Null for `unanswered`, `duplicate_answer`, and a `declined` question without text or details. Otherwise `text`, `details[]` (`{depth, text}`), `stamp`, `signer` (null means Bryan), `digest`, and `record` (the filed record's path, or null) |

Each problem has a `code`, a `message`, a `fix`, a `decline` (the command that declines
the record, or null when that would not repair it), and the question's `locator`,
`block_id`, `title`, `note`, `line`, and `lane`.

### In agent requests {#requests}

Each [`bob agents requests`](agents.md#requests) record has a `question` object, or null
when the task is not a question. It holds `state`, `signer`, `stamp`, and `digest`, and
**never the answer's text**: requests feed bead pages, and those can be public. A broken
`questions:` block gives one warning and null.

## Related

- [Ask a question and keep the answer](guides/ask-a-question.md)
- [Question tasks in Obsidian](reference/plugins/question-tasks.md)
- [Task types](task-types.md)
- [Task anatomy](task-anatomy.md#answer)
- [Albums and record notes](records.md)
- [Completing tasks with `!`](capture.md#completing-tasks-with)
- [`bob questions` CLI](reference/cli/questions.md)
