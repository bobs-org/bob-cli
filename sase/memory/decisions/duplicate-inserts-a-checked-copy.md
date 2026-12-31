---
keyword: Duplicate Inserts A Checked Copy
aliases:
  - duplicate task card
  - command-d duplicate
  - copy a saved task into the draft
summary:
  Mac Capture's Command-D shows the Go To task list (Command-X for closed) and inserts
  one copy that bob has checked; the rest of the draft never changes, and Similar tasks
  leaves the original out.
metadata:
  scope: project
  status: accepted
  decided: 2026-12-30
---

*Accepted · project*

**Applies to.** `bob capture-draft --task-ref --at`, `bob capture-related --exclude`, and
Bob Mac Capture's Duplicate card.

**Claim.** Copying a saved task into the draft is a second verb on the Go To task list,
not a new picker.

- `⌘D` or **Edit → Duplicate Task…** shows the same rows, ranking and selection as Go To ·
  Tasks. It opens in Open scope, and `⌘X` switches to closed tasks. `⌘D` and `⌃F` turn one
  verb into the other.
- Return inserts one copy as one undoable insertion below the item at the end of the
  selection. The rest of the draft never changes, and no key on the card captures.
- bob builds and places the copy. It reads the draft before and after, and refuses unless
  the copy is the only new task and every other item keeps its meaning. The app checks that
  the reply is a pure insertion into the exact text it sent, or changes nothing.
- The copy is a new task: IDs, dates, managed links, logs and subtasks stay behind, and
  bob's notices say what was left out.
- The original stays out of the Similar tasks band while its copy is in the draft.

**Why.** Bryan asked for an easy way to duplicate a task from the capture panel. A shared
list means nothing new to learn, and one warm list serves both verbs. A task's raw text is
not valid capture text: in a dry run of all 729 open tasks, 49 did not come back as they
were, and a copied note that ends in `@work` would have moved the whole new task without a
word. Only bob knows that grammar, so bob checks every copy. Without the exclusion, every
unedited copy would show **Same title**.

Rejected alternatives:

- **Only the Copy card, then `⌘V`.** From the panel it means leaving, finding the task and
  coming back.
- **A typed marker such as `%d`.** It adds grammar for something that is gone from the draft
  a moment later.
- **An extra key that copies from Go To.** Go To promises never to change the draft.
- **Write the copy to the vault at once.** It makes two tasks with the same title and no
  chance to edit first.
- **Saved templates.** They suit tasks that are known to repeat, not one just thought of.
- **Paste the task's text in the app.** The app would need its own idea of the capture
  grammar ([[decisions:mac-capture-is-a-thin-client]]).

**Cost.** Return waits for one `bob` process of at most 3 seconds. Some drafts refuse a
copy, such as templates and drafts with an unfinished `@@` home. The app follows undo and
redo to keep the exclusions right.

**Reopens when.** Copies are often refused in ordinary drafts, or a copy should keep the
original's note and type.

Evidence: `research:202612/duplicate_task_from_capture_panel.md`;
`plan:202612/duplicate_task_from_capture_panel.md`; epic `bob-cli-1au.1`;
bob-cli `13d76bf76`; `docs/capture.md` ("Place the copy in a draft", "Task picker scope").

Supersedes in part [[decisions:task-pickers-toggle-closed-with-cmd-x]]: its list of
eligible pickers. The rest of that record stands.

Links [[decisions:similar-tasks-are-a-settled-heads-up]].
