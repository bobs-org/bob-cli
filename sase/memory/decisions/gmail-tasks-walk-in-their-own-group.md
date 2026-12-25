---
keyword: Gmail Tasks Walk In Their Own Group
summary: Due email tasks walk in GMAIL, after PRE and before NEW; the group only regroups, answers follow the row's base group, and the status-bar envelope stays as it was.
aliases:
  - GMAIL group
  - gmail review group
  - ten-group walk
metadata:
  status: superseded-in-part
  decided: 2026-12-22
  superseded_by: decisions:review-walks-in-its-own-group
---

**Applies to.** bob-cli `bob freshness` (schema 17 and later) and `bob walks`; the
bob-ledger-tools review queue and footer (freshness namespace v15 and later); the
bob-navigation-hotkeys review keys; Bob Mac Capture's idle-agenda `s` mark.

**Claim.**

1. **The walk has ten groups:** PRE → GMAIL → NEW → PROJECTS → PENDING → NEXT →
   RECURRING → TICKLER → ROTTEN → POST. GMAIL is a commitment group. It follows PRE
   because the PRE chores read and import mail.
2. **GMAIL regroups; it never adds.** A row's group under the older rules is its base
   group. A row moves only when its base group is NEW, PENDING, NEXT, TICKLER or ROTTEN
   and the envelope would count it. So every due Ready email task moves, stale ones
   included, and a due Next or In Progress one moves only for a newer reply. PRE, POST,
   PROJECTS and RECURRING rows never move. What is due, and the total, do not change.
3. **Answers follow the base group.** Keep counting, decay, lane release and the Alt+P
   chip act as if the row had not moved. Only its place, label and color come from GMAIL.
4. **The envelope stays.** One rule decides both, so every GMAIL row is in the
   envelope's count. The envelope also counts email tasks the walk skips or keeps in
   another group.
5. **GMAIL shares NEW's red.** In the Obsidian footer a small envelope tells them apart.

**Why.** Bryan asked for a review group for email tasks. They were scattered over NEW,
TICKLER, ROTTEN and the lanes. The plan review included stale email tasks, because the
envelope already counts them, and moved a lane task only for a reply: a reply is news,
while the daily lane check is about the commitment. Rejected alternatives:

- **A separate Gmail walk.** The request was for a group in the morning review, walked
  before NEW.
- **A config switch.** With no due email task the group does not appear, so there is
  nothing to turn off.
- **New due rules for replies.** They would change what is due and the daily total. A
  reply already makes a held task due through
  [[decisions:gmail-reply-wait-is-a-tagged-hold]].
- **A ninth hue.** Every other color in the bar already has a meaning.

**Cost.** Two engines must agree on mail facts as well as task lines. A replied lane
task answered in GMAIL is outside the PENDING and NEXT keep rate. GMAIL and the envelope
can show different counts; `docs/mail-link-marks.md` lists the cases.

Evidence: approved plan `plan:202612/gmail_review_group.md` (epic `bob-cli-13d.1`,
`stale = gmail`, `lanes = replied`); bob-cli `78ffda25f`; bob-plugins `491886b7` and
`0d00aeff`; bob-mac-capture `790c7073`; vectors GM1–GM18 in `docs/freshness.md`, backed
by `tests/fixtures/freshness_gmail/vectors.json`.

**Reopens when.** Email tasks need answers of their own, or Bryan wants replies on
Blocked, snoozed or planned-today tasks in the walk.

Partly supersedes [[decisions:recurring-occurrences-walk-when-due]] and
[[decisions:review-attention-follows-the-walk]]: it retires only their list of nine
groups.

Superseded in part by [[decisions:review-walks-in-its-own-group]]: only the list of ten
groups is retired. The walk now has eleven, with REVIEW between PROJECTS and PENDING.
