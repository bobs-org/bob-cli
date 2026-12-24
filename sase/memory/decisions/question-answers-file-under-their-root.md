---
keyword: Question Answers File Under Their Task's Root
summary: >-
  A question's record stores one root link, taken from the task's root parent; a named or
  stored root wins over it, a complete question files on a bare close, and a root album
  has exactly one of area or root.
aliases:
  - question root
  - root field
  - values root
metadata:
  status: accepted
  decided: 2026-12-24
---

**Applies to.** `bob questions file` and `check`, the close rule, and answers in capture
drafts; root albums in bob-cli; the Answer Card, Area Cards, and Record walk in
bob-plugins; Bob Mac Capture; and the vault's `question` album.

**Claim.**

1. **The root comes from the task.** A record stores one link, `root: "[[bob]]"`. It is the
   task's [[glossary:root-parent]], found by the rule that already groups its time: the
   note a `[root:: NOTE]` field names, or else the note the task lives in, followed up to
   the root. An archived question has the same root as before.
2. **A name wins, then the record.** Bob files under the root you name, or else the one the
   record has, or else the task's. Filing again never moves a record, even after its
   project moved. Only naming another root does.
3. **No usable root, no guess.** An inbox, or a note in no area or project, gives no root.
   Bob says why and asks for one.
4. **Complete means done.** A bare `!note:id` files the answer and finishes the question in
   one write when nothing is missing. Every other way to finish it still refuses, two
   questions at once still refuse, and agents still never file.
5. **One of two fields.** A [[glossary:root-album]] has exactly one of a required `area`
   (`values: area`) or a required `root` (`values: root`), and walks by it. Area Cards count
   a `root` record under the nearest area at or above its root.

**Why.** A topic had to be picked, and often invented and described, before a question could
close. The task already says where it belongs, so the pick repeated what Bob knew. Two
fields that say the same thing can also disagree, so one link replaces both. Rejected
alternatives:

- **Keep topics and create one for each root.** It fills the list this removes, and every
  record would need a second change later.
- **Drop `topic` and keep `area`.** Almost every answer lands in one `dev` pile.
- **Keep `area` and add `root` as an ordinary link.** The fallback if the field kind had
  been too big. It stores two fields for one fact, and Bob cannot check, walk, or group by
  a plain link.
- **Let `values: area` take projects.** It loosens `podcasts` and `quotes`, and a field
  called `area` would hold a project.
- **File under an inbox.** Nobody looks for an answer there.
- **Keep topic filing beside this until the album switches.** Two filing paths in three
  repositories, one of them only for the days in between (`filing_gap = pause`).

**Cost.** Subjects finer than a project are gone, with the topic names, emoji, and pages. A
project with `root: true`, named by `[root:: NOTE]` on the task, stands in for one. A bob
older than `values: root` holds the album, so every computer is updated before the album
switches, and an updated one files nothing until then. The CLI, the form's JSON, and the
capture grammar (63) break.

**Reopens when.** Bryan keeps naming another root than the task's, or one root grows too
large to find an answer in.

**Evidence.** Approved plan `plan:202612/question_root_field.md` (epic `bob-cli-15o.1`,
`filing_gap = pause`, `skip_ready_card = no`);
`research:202612/question_album_root_field/question_album_root_field__final.md` (option D);
bob-cli `b36229fa8` (the field kind), `29cfb2e66` (walk, index, and slices) and
`ee3c154d4` (the bare close); `docs/questions.md`, `docs/records.md`,
`tests/cli/question_filing.rs`, `tests/cli/question_bare_close.rs`.

Supersedes in part [[decisions:questions-file-before-done]], whose cost was a topic for
every question, and [[decisions:root-albums-hang-from-vault-root]], which required `area`
on every root album.
