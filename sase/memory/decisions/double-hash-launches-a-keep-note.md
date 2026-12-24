---
keyword: Double Hash Launches A Keep Note
summary: >-
  In a Keep note, `##` at a line's end or beside another `#word`, or the label `#`,
  asks for an agent; the first `#+name` splits task from recipe, label macros join the
  recipe, and an unclear `##` asks on the title.
aliases:
  - double hash trigger
  - Keep label macros
metadata:
  status: accepted
  decided: 2026-12-24
---

**Applies to.** The Keep tags that `bob gkeep list`, `pull`, `sync` and `status` read:
`src/native/gkeep/tags.rs` is their only reader.

**Claim.**

1. **`##` says whether an agent runs.** The Keep label `#` or `##` always counts. Keep
   names a label after its hashtag without the first `#`. `#sase` is ordinary text.
2. **A typed tag counts by its place.** It is the last word on its line, or it stands
   beside another `#word`. That holds for `##`, `#@machine` and repeats of `#+name`. The
   first `#+name` always counts. Nothing in a closed code fence is a tag.
3. **An unclear `##` asks.** One that opens a line without a `#+name` is a heading. Any
   other one that does not count is the title problem `apart` when the note has a `#+name`
   and nothing else asks for an agent. Nothing starts until the note is clear.
4. **The first typed `#+name` splits the note.** The text before it is the task and the
   text after it is the recipe. Tags that count are cut from both, and everything else is
   copied exactly. When `#+name` is only a label, all the text is the task.
5. **Macros reach the recipe from anywhere they were meant.** One typed in a row with a
   tag in front of `#+name`, and a label shaped like a macro name, go to the recipe's
   front, behind a leading `+project`. Bob checks the shape only, never SASE's list.
6. **`##name` asks too.** In the recipe, beside the tags, or as the label `#name`, it is
   the problem `double_hash`, `Write #grill, not ##grill`.
7. **The two minutes start at Keep's later time,** `edited` or `updated`, because a new
   label need not be an edit.

**Why.** Bryan types these notes on a phone and wanted a trigger that is quick there and
works as a label. His macros sit between `#+name` and `##`, so the old tag group would have
taken the whole note as the task and sent an empty recipe. A launch cannot be taken back, so
whatever could mean two things asks instead of starting. Rejected alternatives:

- **Count `##` anywhere.** A pasted `## Goals` heading would start an agent.
- **Count only the label.** A typed `##` that Keep made no label of would do nothing.
- **Leave label macros on the `🏷` line.** The agent would start without them, silently.
- **Copy `##grill` as text.** SASE runs no macro for it, and nobody would notice.
- **Keep `#sase` as a second spelling.** Two triggers need two sets of rules and messages.

**Cost.** `Explain ##` at the end of a line starts an agent when a later line has a
`#+name`. On a note for an agent, any label shaped like a macro name becomes one, `errands`
too. A shorter trigger makes it easier to forget that some projects have public beads. A
Bob from before `##` files such a note as an ordinary task and archives it.

**Evidence.** `plan:202612/keep_double_hash_trigger.md` (bead `bob-cli-15x`,
`label_macros = yes`, `ask_unclear = yes`, `ask_double_hash = yes`, `drop_sase = yes`,
`record_rules = yes`);
`research:202612/keep_double_hash_launch_trigger/keep_double_hash_launch_trigger__final.md`;
the table test in `src/native/gkeep/tags.rs`;
`a_typed_tag_and_a_label_start_the_same_agent` in `tests/cli/gkeep_drill.rs`;
`docs/gkeep.md`.

**Reopens when.** A note starts an agent that Bryan did not ask for, Keep turns out not to
report a new label in `updated`, or an ordinary label keeps turning into a macro.

Supersedes in part [[decisions:keep-notes-launch-one-agent]]: claim 1, that tags count as a
group, and the tag `#sase` in claim 2. Its claims 3 to 7 stand. The recipe stays opaque, as
in [[decisions:task-owned-sase-blocks]].
