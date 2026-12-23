---
keyword: Conflicts Stay Lit Until Answered
summary: >-
  A change that sync set aside stays red in Obsidian and Mac Capture until Bryan answers it or
  the change is back; removing an unlinked task stays quiet, and agents cannot answer.
aliases:
  - stay lit
  - conflict alarm
metadata:
  status: accepted
  decided: 2026-12-22
---

**Applies to.** `bob conflicts` and vault-sync notifications in bob-cli; the `bob-conflicts`
plugin; the menu-bar badge and idle-panel band in Bob Mac Capture.

**Claim.**

1. **A conflict is one change that sync set aside and that is still missing.** A linked task
   that vanished and a queued change that could not be made count too.
2. **It stays lit.** The footer chip, the note's banner, the menu-bar badge, and the
   idle-panel band stay red, and a notification returns every two hours. With nothing open and
   sync healthy, no surface shows a mark or a gap.
3. **Two things close it:** an answer, or the change itself being in the vault again. A block
   ID that is back proves nothing by itself.
4. **Defaults never take anything out.** A choice that replaces or deletes needs an explicit
   selection and a preview.
5. **Deliberate deletions stay quiet.** An open task that Bryan removed and that nothing links
   to goes to Recently removed for 14 days. It is never red.
6. **Agents may list conflicts but not answer or undo them.**
7. **A stopped sync is lit too,** even with nothing open, and cannot be dismissed.

Bob decides what counts, what each choice does, and what is written. The clients draw it, as
in [[decisions:mac-capture-is-a-thin-client]]. `]c` opens a card and is not a walk.

**Why.** Bryan lost tasks without noticing. He asked for automatic flagging, an alarm he cannot
overlook, and recovery in as few keys as possible. Rejected alternatives:

- **Light every removed task.** The loss guard had logged 31 removed tasks with no links left,
  and many were deliberate. Red marks for those would teach Bryan to ignore the alarm.
- **Notify once.** That is easy to miss, and nothing would show what is still lost.
- **Close a conflict when its block ID is back.** The task can return without its notes or
  with the lost edit still missing.
- **Let agents answer.** What sync set aside is Bryan's work, so he decides, as with
  `bob agents accept`.

**Cost.** A conflict that Bryan does not care about still needs one key. A task that was
removed by mistake and has no links is only found by looking in Recently removed.

**Reopens when.** Bryan starts to ignore the red marks, unlinked tasks turn out to be lost by
accident, or he wants agents to settle some kinds of conflict.

Evidence: approved plan `plan:202612/conflict_recovery.md` (epic `bob-cli-13q.1`,
`conflict_record = yes`); bob-cli `1870c8747` and `d9e410f80`; bob-plugins `aa14b614` and
`f53bdd0b`; bob-mac-capture `20db131b`; `docs/conflicts.md`.
