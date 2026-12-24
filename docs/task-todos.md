---
title: Task TODOs
description: What counts as an unfinished TODO in a Bob task, how it is shown, and when Bob asks before arming the task.
---

# Task TODOs

A TODO marks a point in a task that is still open: a name to pick, a choice to
make, a paragraph to write. This page says what counts as one, how each surface
shows it, and when Bob asks before it hands such a task to an agent.

Bob derives TODOs from the text every time. Nothing is stored in the vault. A
TODO never changes a task's lane, status, freshness, walk, or digest, and it
never stops a task from closing or being dispatched.

bob-cli owns the detector (`src/native/task_todos.rs`) and the
[shared vectors](#vectors). Every plugin twin copies those files byte for byte.
If an implementation disagrees with a vector, fix this page first in the same
change.

To put TODOs to work, start with
[Finish a task before an agent gets it](guides/finish-a-task-before-an-agent.md).

## What is a marker {#marker}

A marker is one of two things:

1. **A header.** Uppercase `TODO`, an optional `(owner)`, then `:`. The owner is
   one or more characters other than parentheses. The character before `TODO`
   must not be a letter, a digit, `_`, `#`, or `@`. The character after the
   colon must not be `:`.
2. **A stub row.** A requirement, note, or checklist row whose whole text is
   `TODO` or `TODO(owner)`, with at most one closing `.`, `!`, `?`, or `…`.

| Text | Marker? |
| --- | --- |
| `TODO: write the copy` | yes |
| `TODO(bryan): pick a host` | yes |
| `- [ ] TODO` | yes, a stub row |
| `- TODO(bryan)…` | yes, a stub row |
| `TODO: pick a host, TODO: name it` | two markers |
| `TODO write the copy`, `TODOs`, `todo:` | no |
| `@TODO: x`, `#TODO: x`, `TODO(): x`, `TODO:: x` | no |
| `` `TODO: x` `` | no; use backticks to mention a TODO without adding one |

The stub test ignores the bullet, checkbox, [note stamp](capture.md#task-note-stamps),
inline fields, comments, and block ID. It never applies to a task's title, to a
continuation line, or inside a recipe.

Letters and digits are Unicode classes, never a regex `\w`. Rust uses
`char::is_alphanumeric`; JavaScript uses `/[\p{Alphabetic}\p{N}]/u`.

## What text counts {#scope}

Bob counts markers in the live, authored text of a task. Roles come from
[task anatomy](task-anatomy.md) and requirement states from
[task requirements](task-requirements.md).

| Counts | Does not count |
| --- | --- |
| The task's own title | A nested `#task` and everything under it; it has its own count |
| Open requirements at any depth, and their notes | Dropped `[-]` or carried `[>]` requirements, with everything under them |
| Notes, whether loose, under a requirement, or in a drawer | The drawer's own title |
| Unchecked checklist rows | Checked or cancelled checklist rows, with everything under them |
| Continuation lines of any row that counts | The task's [answer](task-anatomy.md#answer), logs, managed link lines, Gmail wires, and Bob's `⚠️ AGENT:`, `⚠️ **GMAIL ROUTE:**`, and `⚠️ **KEEP ROUTE:**` rows, with everything under them |
| The payload of the task's one valid direct `sase` fence | Any other code fence, including one inside the recipe; quoted lines |

- A legacy tick `[x]` on a requirement meets only that requirement. Its own text
  and notes stop counting. A pending requirement beneath it still counts.
- A **closed task counts 0**. Its markers keep their spans so that a display can
  draw them faded.
- A `^prj` task counts only its own block, not the project note's `## Notes`
  section.
- A duplicate, unclosed, or otherwise invalid recipe counts 0. Bob reads the
  recipe as raw text and parses no SASE grammar.
- No size limit applies. A marker at the end of a long note counts.

### Inline exclusions {#exclusions}

Inside a line that counts, some text is skipped. The passes run in this order on
one physical line, and each sees the text that earlier passes left:

1. **Code spans, comments, and escapes**, left to right, whichever opens first.
   A code span closes at the next backtick run of the same length. `%%` and
   `<!-- -->` comments can continue on later lines. A backslash before ASCII
   punctuation makes that character ordinary text.
2. **The trailing block ID**, except in a recipe.
3. **Wikilinks and embeds**, whole, with their aliases.
4. **Markdown links and images**, whole, with balanced brackets and
   parentheses.
5. **Inline fields**, `[key:: value]` and `(key:: value)`.
6. **Struck text**, `~~like this~~`.
7. **URLs**, from the scheme to the next whitespace or angle bracket.

Anything left open stays ordinary text, except a comment, which hides the rest
of the note until it closes. Fences and frontmatter neither open nor close a
comment. A recipe has its own comments, which end with it.

A header's word, parentheses, and colon must all survive these passes.

## Records and spans {#records}

The detector returns one record per task, in document order: the task's `line`,
`block_id`, `count`, and `items`. A closed task has an empty `items` and puts its
markers in `faded`.

| Item field | Meaning |
| --- | --- |
| `kind` | `title`, `req`, `note`, `checklist`, or `sase-block`. A continuation line takes its row's kind |
| `line` | One-based line in the note |
| `header` | The marker as written: `TODO:`, `TODO(bryan):`, or a stub's `TODO` |
| `header_span` | Where the header sits |
| `body_span` | The text after the header, up to the next header or the end of the line, without the whitespace, comments, fields, and block ID around it |
| `paint_spans` | The parts of the body to warm: everything the exclusions left |
| `excerpt` | The body as plain text, at most 120 characters with a closing `…` |

Spans are half-open UTF-8 byte ranges in the raw line, without its line ending. A
recipe line keeps its indentation, so its spans need no mapping. An editor that
counts UTF-16 units converts them once per line.

The excerpt is for display. It is built from the body in this order:

1. Comments, fields, and struck text become a space.
2. A wikilink becomes its alias, or its last path segment without a `#` suffix. A
   Markdown link becomes its text.
3. Every `**`, `__`, `~~`, `==`, and backtick is removed, and whitespace collapses
   to single spaces.
4. A `*` or `_` left over at either end is trimmed.
5. Text over 120 characters keeps its first 119, without trailing whitespace, plus
   `…`. Characters are Unicode scalar values.

To compare two versions of a marker, compare the header and the whole body.

## What you see {#display}

- **In a task.** The header gets a bold navy-on-gold marker, and the painted parts
  of its body turn warm italic. The task line ends with a pill such as `TODO 2`.
  The pill always includes the word and stays visible when the task is folded.
- **On a link to the task.** The same pill
  [follows the link](task-link-marks.md#after-the-link), or sits in its chip.
- **In a Tasks query.** The task's row shows the task line's pill.
- **On an armed task.** The task line's own pill becomes `⚠ TODO 2`.
- **In the capture panel's agenda.** The same marks and pill, on task titles, notes,
  requirements, checklist rows, and recipe lines, and on the titles under
  **Later today**. The panel paints what
  [`bob capture-pomodoros --tasks`](capture.md#discovery-commands) finds.
- **In the JSON of `bob capture`.** The task text it returns, for a dry run and a real
  run, [has the same marks and counts](capture.md#preview-todos), as the note will
  have them.
- **In `bob agents requests`.** `TODO 2` follows the task's title.

A closed task, an unresolved link, a count of zero, and an unknown count all show
no pill. A stale number is worse than none. Markers in a closed task are drawn
faded.

Marks are display-only. They never replace text, change the line height, or add a
role to [task anatomy](task-anatomy.md).

## When Bob asks {#asks}

An open task whose own line carries a live `#agent` tag is **armed**: it is a
[request](agents.md#requests) that an agent may pick up. The tag matches in any
case and may be followed by closing punctuation. Blocked tasks are included. A tag
on a child line or in code, a near miss such as `#agents` or `#agent/x`, and a
retired spelling on its own arm nothing.

A deliberate Bob write **newly arms** a task when the task is armed afterwards and
was absent, closed, or untagged before. Bob asks once per gesture when any newly
armed task has a TODO.

| Gesture | Bob asks? |
| --- | --- |
| New task, first tag, split, requirement carry, or promotion that makes a live request | Yes, about the resulting task, its children, and its final recipe |
| Reopen a tagged task, including restore with `--reopen` | Yes; the request goes live again |
| Remove the tag, repeat it, change the recipe, or add a TODO on a task that is already armed | No |
| Move or rename an armed task, even if its ID changes | No. A move that also adds the tag asks |
| End the gesture closed or untagged, or resolve the last TODO before arming | No |
| Raw typing, sync, [putting back a change that sync set aside](conflicts.md), imports, automatic recurrence, or lifecycle repairs | No. The pill and the requests report still show it |

The question never blocks. Approving keeps the TODOs in the task, and declining
leaves the edit unapplied. In a batch, the count of tasks being armed includes the
ones without TODOs. One approval covers exactly that set of tasks and markers; a
new or changed marker needs a fresh look. Hard refusals, such as the
[signed-agent protections](agents.md), come first and are never replaced by this
question.

### Card wording {#wording}

Every surface prints the same strings. Counts of one drop the plural `s`.

| Gesture | Title, one task | Title, several | Consequence, one task | Safe choice | Affirmative |
| --- | --- | --- | --- | --- | --- |
| Arm | `Arm #agent with 2 TODOs?` | `Arm #agent on 3 tasks with 5 TODOs?` | `Arming keeps the TODOs in the task.` | `Keep untagged` | `Arm anyway` |
| Reopen | `Reopen #agent task with 2 TODOs?` | `Reopen 3 #agent tasks with 5 TODOs?` | `Reopening makes a live agent request and keeps the TODOs in the task.` | `Keep closed` | `Reopen anyway` |
| Split | `Split into an #agent task with 2 TODOs?` | `Split into 3 #agent tasks with 5 TODOs?` | `Splitting makes a live agent request and keeps the TODOs in the task.` | `Don't split` | `Split anyway` |
| Carry | `Carry into an #agent task with 2 TODOs?` | `Carry into 3 #agent tasks with 5 TODOs?` | `Carrying makes a live agent request and keeps the TODOs in the task.` | `Don't carry` | `Carry anyway` |
| Promote | `Promote to an #agent task with 2 TODOs?` | `Promote to 3 #agent tasks with 5 TODOs?` | `Promoting makes a live agent request and keeps the TODOs in the task.` | `Don't promote` | `Promote anyway` |

The number of tasks in a title is the number being armed. For several tasks the
consequence reads `makes live agent requests`, and it ends in `the tasks` when more
than one of them has a TODO.

The subtitle for one task is its note path and title, such as
`work.md · Pick a host`, with the title cut to 60 characters. For several tasks it
says how many have TODOs: `Both tasks have TODOs`, `All 3 tasks have TODOs`,
`2 of 5 tasks have TODOs`, or `1 of 4 tasks has a TODO`.

### Asking from a command {#confirm}

A command cannot show a card, so it asks with a digest. A dry run that would newly
arm a task with a TODO adds an `agent_todo` object to its JSON and prints the card.
The real run then changes nothing and exits 1 unless `-A, --agent-todos DIGEST`
matches. These commands ask this way:

| Command | When it asks |
| --- | --- |
| [`bob capture`](capture.md#confirming-agent-todos) | A capture arms a task, or drafts or links an armed one |
| [`bob task split`](task-split.md#3-command-line) | A tagged bullet or requirement becomes a task |
| [`bob task restore --reopen`](task-archive.md#restore) | A selected tagged task comes back open |
| [`bob projects reopen`](projects.md#commands) | The tagged `^prj` task comes back open |
| [`bob bank flag`](bank.md#flag-todos) | The flag task is new and tagged, or an append adds the tag to its title |

```json
{
  "agent_todo": {
    "digest": "3f0c5a9be1d7",
    "total": 2,
    "armed_count": 1,
    "title": "Arm #agent with 2 TODOs?",
    "subtitle": "work.md · Ship it",
    "consequence": "Arming keeps the TODOs in the task.",
    "confirm": "bob capture --agent-todos '3f0c5a9be1d7' --bob-dir '/home/me/bob' -- '@work+ship %o:agent'",
    "tasks": [
      {
        "path": "work.md",
        "line": 12,
        "block_id": "ship",
        "title": "Ship it",
        "count": 2,
        "excerpts": ["TODO: pick a host", "TODO(bryan): name it"]
      }
    ]
  }
}
```

| Field | Meaning |
| --- | --- |
| `digest` | 12 hex characters that stand for exactly these tasks and markers |
| `total` | Markers in all newly armed tasks |
| `armed_count` | Every newly armed task, including the ones without a TODO |
| `title`, `subtitle`, `consequence` | The [card wording](#wording). A write that mixes gestures uses the Arm row |
| `confirm` | The command that repeats the write with every approval it needs. A command without a vault option starts with `BOB_DIR='…'` |
| `tasks[]` | The newly armed tasks that have a TODO, by path and line. `line` is one-based, in the note as the write leaves it. `block_id` can be null |
| `excerpts[]` | One per marker: its header, then its `excerpt` |

The object is absent when there is nothing to ask, and after a successful write.

| Code | Meaning |
| --- | --- |
| `agent_todo_confirmation_required` | No digest was given |
| `agent_todo_confirmation_mismatch` | The digest stands for other tasks or markers |

Both errors carry the current `agent_todo` object, so a caller can show what
changed. A digest with nothing to confirm is ignored. The code is in
`error.code`, and in `refusal.code` for `bob projects reopen`. An agent signature
is always checked first: `agent_request_refused` never carries `agent_todo`, and no
digest gets past it.

The digest covers every newly armed task in order, including the ones without a
TODO: the gesture, the note it ends up in, which existing task it is, its title,
and the kind, header, and whole body of each marker. A new task has no earlier
identity, so its digest covers the block ID its author gave it, or the task it is
split from.
It leaves out line numbers, block IDs that Bob generates, statuses, and the fields
that Bob stamps or rolls. A dry run from an earlier minute therefore still confirms
the write, and a change past the end of an excerpt does not.

## Requests JSON {#json}

Every request record of [`bob agents requests`](agents.md#requests) carries
`todo_count` and `todos[]`, including targeted reads of untagged and closed tasks.
A closed task has `0` and `[]`.

```json
{
  "todo_count": 2,
  "todos": [
    {"line": 13, "kind": "note", "header": "TODO:", "text": "good support for \"took panel\""},
    {"line": 14, "kind": "req", "header": "TODO(bryan):", "text": "pick the confirm copy"}
  ]
}
```

`text` is the item's `excerpt`. The fields are additive, so the envelope stays at
schema 3, and `digest`, `intent_digest`, and the recipe `revision` do not depend on
them.

## Other uses of the word {#other-uses}

Three older names have nothing to do with this feature:

- `TODO` is the Tasks plugin's status type for a [Ready](plan.md) task.
- The [Ready docs](plan.md) call the freshness-gated backlog the "visible TODO
  pool".
- [`bob prose`](prose.md) treats a section that holds only `TODO` or `TBD` as an
  empty stub.

## Vectors {#vectors}

The fixtures in `tests/fixtures/task_todos/` are authoritative, and a Rust test
runs every case:

- `vectors.json` (`TT1`–`TT40`) pins markers, scope, exclusions, spans, and counts.
- `card.json` (`TC1`–`TC25`) pins the [card wording](#wording).
- `arming.json` (`TR1`–`TR28`) pins which writes newly arm a task.
