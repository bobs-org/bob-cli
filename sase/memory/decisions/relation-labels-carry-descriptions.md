---
keyword: Relation Labels Carry Descriptions
summary: >-
  A new reusable relation label needs one sentence saying what it means before its first
  use; one-off labels need none, older gaps only warn, and the sentence never changes what
  bob does.
aliases:
  - label description
  - label sentence
  - undescribed label
metadata:
  status: accepted
  decided: 2026-12-24
---

**Applies to.** `bob relations`, `bob capture` with its dry run, and `bob task relate` in
bob-cli; the relation card in Bob Mac Capture; the label stage, label hovers and Relation
labels manager in bob-plugins.

**Claim.**

1. **A new reusable label carries one sentence.** Both apps ask for it when the label is
   named. `bob capture` and `bob task relate` refuse a new label without one, and write
   nothing. A label is new when no link uses it, it is not hidden, and `config.yml` gives
   it no effect.
2. **One-off labels are exempt.** A label typed with `||`, or hidden, needs no sentence.
3. **Older gaps warn.** A label already in use, or with an effect in `config.yml`, keeps
   working without a sentence. If bob cannot read the evidence, the label goes through
   with a warning.
4. **Prose never changes behaviour.** The sentence says what the label means. Bob's badges
   say what it does. Search, ranking and effects ignore the sentence.
5. **The sentence lives in the label journal,** as a `relation_label.describe` event. The
   last one wins. A rename moves it, and a reversed rename drops it, because it would then
   describe the wrong direction. An inverse has none of its own. `recurred from` and
   `recurred to` have fixed text in the code.
6. **It shows where a label is chosen, and on hover where one is read.** Bob never writes
   it into a note.

**Why.** Six of the ten visible labels close the task they are written on, and nothing on
screen said which label fits. The mistakes in the vault's history were half-typed or
backwards wording, such as `supersedes` for `superseded by`. One sentence, asked for once,
settles that when the label is picked. Rejected alternatives:

- **Sentences in `config.yml`.** A parser that does not know the key skips the whole entry,
  so a machine with an older bob would stop closing tasks. Neither app can write there.
- **A closed vocabulary,** as task types have. It ends one-offs, and naming a label in the
  moment, which Bryan does.
- **A page for each label.** That is a second place to look and to maintain, for one
  sentence.
- **Refusing old labels too.** Missing prose would become lost work.
- **Only warning about new ones.** Agents and typed drafts would never supply the sentence.

**Cost.** Naming a label takes one more question, or one command first when a draft is typed
or an agent writes it. A bob older than the event reports it as a malformed line. The
refusal broke `bob capture` and `bob task relate` for callers that invent labels.

**Reopens when.** The question is mostly dodged with one-offs, or answered with junk. Then
turn the refusal back into a warning and keep the display.

**Evidence.** Approved plan `plan:202612/described_relation_labels.md` (epic
`bob-cli-15m.1`, `new_label_rule = refuse`, `sentences = drafted`);
`research:202612/described_relation_labels/described_relation_labels__final.md`; bob-cli
`abfa8a940` (the event and the command) and `a34896292` (capture); `docs/task-relations.md`
RV11; `tests/fixtures/relation_labels/vectors.json`;
`tests/cli/capture/relation_label_descriptions.rs`.

Supersedes in part [[decisions:relation-label-prefs-live-in-per-host-journal]]: its list of
event kinds and its rename rule. The precedent is
[[decisions:album-choices-carry-descriptions]]. Hiding is unchanged, as in
[[decisions:relation-label-hide-is-suggestions-only]].
