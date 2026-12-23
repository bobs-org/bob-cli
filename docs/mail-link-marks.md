# Mail link marks

This guide is the authoritative display contract for Gmail receipt chips and
reply signals on task lines, and for the Gmail task count in the status bar and
in Bob Mac Capture.
The JavaScript mirror lives in bob-ledger-tools:
`src/142i-mail-link-marks.js` (pure core),
`src/142q-gmail-task-wires.js` (which mail notes a row is wired to),
`src/142l-mail-archive-receipts.js` (archive-chip models and cached-list fold),
`src/271e-plugin-mail-link-marks.js` (Live Preview, refresh, and toggle),
`src/271f-plugin-mail-link-marks-reading.js` (rendered views),
`src/142k-gmail-open-hint.js` (open-hint core) plus
`src/271i-plugin-gmail-open-hint.js` (open-hint Live Preview chip),
`src/142j-no-reply-pills.js` plus `src/264b-plugin-no-reply-pills.js` (the
no-reply pill, through the task-tag-marks machinery), and
`src/295a-gmail-tasks-model.js` through `src/295e-gmail-tasks-actions.js` (the
Gmail task indicator). The "Also: \<who\>
replied" tooltip pip is part of the blocked-reason tooltip in
`src/142c-block-marks-model.js`. Tests run the conformance vectors below
verbatim. Ledger Tools adds no API namespace; it uses Bob Mail's optional
`api.mailArchive` cache when available.

All signals are display-only. They read the linked mail note's frontmatter
through the metadata cache (`turn`, `turn_since`, `who`) and never write.
Without the plugin the vault looks exactly as it does today.

## What you see

A task whose mail note says the ball is in Bryan's court wears a quiet reply
badge after the mail link, or at the end of the row when the link is in a child
bullet. A Ready row whose `#awaiting_reply` hold is due
or overdue replaces that tag with a muted no-reply pill. A row still held
`[?]` for another reason after they reply adds one tooltip line on the
blocked-reason mark. With the cursor on a line where Meta+Enter will open
an email (a Gmail Task row, a line-borne mail link, a child hop, or a link-only
Task Link hop to a Gmail Task), a muted `⌘↵ Gmail` chip sits at the end of that
line. On desktop, the status bar counts the email tasks that need a look.

```text
they replied
  stored:   - [ ] #task [[mail/…|✉️ Lease renewal · Ada]] [fresh:: 2026-11-05] [unblocked:: 2026-11-09]
  rendered: [ ] ✉️ Lease renewal · Ada ↩ Ada · 2h                              TICKLER

nudge due (no reply)
  stored:   - [ ] #task #awaiting_reply [[…|✉️ Lease renewal · Ada]] [scheduled:: 2026-11-10]
  rendered: [ ] ✉️ Lease renewal · Ada   ✈ no reply since Sat, Nov 7            TICKLER

still blocked, they replied
  stored:   - [?] #task [[…|✉️ Lease renewal · Ada]] [dependsOn:: x]
  tooltip:  Blocked · after … · Also: Ada replied
```

## Principles

- **Display-only.** Nothing is written. Frontmatter on the mail note is
  the only extra input, read through the metadata cache, never from disk
  during render.
- **Truthful or neutral.** A badge or pill appears only when the linked
  note is a mail note (`type: [[mail]]` or a string `gmail_thread_id`) and
  the turn facts prove the case. Unresolved links, missing cache, unknown
  turn, and thrown errors show no signal and no warning.
- **One wire rule for replies.** The reply badge and the status-bar count
  ask the same question of the same [wires](#which-mail-notes-a-row-is-wired-to),
  so the count never includes a reply the row does not show.
- **One lookup for the row's own link.** The no-reply pill and the tooltip pip
  read `who`, `turn`, and `turn_since` from the first mail wikilink on the
  row itself. They do not follow child bullets.
- **The chip shows exactly where the keymap is live.** The `⌘↵ Gmail`
  chip appears iff the cursor line's Cmd+Enter press will open an email,
  driven by one shared availability predicate.
- **Reversible.** The session toggle `toggle-mail-link-marks` restores
  today's look for the badge. The no-reply pill follows Toggle task tag
  marks. The pip follows Toggle blocked-reason marks.

## Which mail notes a row is wired to

A `#task` row is wired to a mail note by either of these, in this order:

1. a wikilink on the row itself, left to right;
2. a direct child bullet that holds nothing but one wikilink, top to bottom.

A note linked twice is one wire. Embeds, inline code, struck links, prose
mentions, nested bullets, checkbox children, and fenced lines never wire. A bare
`[[name]]` that could mean more than one note wires none of them.

This is the [Mail Close Card](mail-close-card.md) predicate, and both run the
`P-*` vectors in `tests/fixtures/mail_close/vectors.json`. One case is stricter
here: a struck link on the row itself does not wire, although
`bob gmail sync` still watches its thread.

## Reply badge

The badge sits after the mail link that has the reply: `↩ <who> · <age>`, for
example `↩ Ada · 2h`. `<who>` is the mail note's `who`, first line, trimmed, with
`::` folded to `:`. It is omitted when unknown (`↩ 2h`). `<age>` is the
elapsed time from `turn_since` to now: `now`, `Nm`, `Nh`, or `Nd`.

It shows when **all** of these hold:

1. The line is a checkbox row with an exact `#task` tag.
2. One of its [wires](#which-mail-notes-a-row-is-wired-to) is a mail note whose
   `turn` is `yours` (their move or a bounce, so the ball is in Bryan's
   court).
3. `turn_since` is later than the task's `[fresh::]` date. A same-day tie
   counts when `[unblocked:: today]` is on the line, matching the walk's
   `fresh ≤ unblocked ≤ today` tie rule. A task with no `[fresh::]` shows
   the badge whenever `turn: yours`.
4. The session toggle is on.

A row shows at most one badge, for the first wire that meets rules 2 and 3. A
quiet first link no longer hides a reply on the second.

The badge disappears after the next freshness stamp (a `[fresh::]` on or
after `turn_since`'s calendar date, with no same-day `[unblocked:: today]`
tie). `turn: theirs`, a missing mail note, and a cold cache show nothing.

Host:
`span.bob-mail-reply-badge[role=img][aria-label][data-tooltip-position=top]`,
text content exactly the badge label. No `title` attribute. Listener-free
DOM builder. Gate: `body.bob-mail-link-marks`.

Live Preview: a zero-width `Decoration.widget`, `side: 1`. A link on the row
puts it at that link's closing `]]`; a child bullet puts it at the end of the
task row, before any archive chip. The cursor on the link reveals the raw
`[[…]]`; the badge stays put. Reading view inserts the host after the link's
`a.internal-link`, or at the end of the row's own text above its nested list.
It finds each row's source line from the item's `data-line`, because the
section text Obsidian supplies is the whole note.

## Archive receipt chip

A closed Gmail Task row gets `⤓ archived <day>` for each directly linked
mail note with at least one active archive receipt. The task must be a
quote-aware `#task` row with status `x`, `X`, or `-`. A receipt can be linked
on that row or on one of its direct link-only child bullets. Nested note
content, plain mentions, embeds, code, open rows, and unknown rows never
qualify.

The note must be a mail note with an exact `gmail_account` and
`gmail_thread_id`. Its Bob-owned `gmail_archived` timestamp must match the
newest active receipt Bob reports for that note. The chip date uses the
timestamp's recorded calendar date; it does not convert that instant across
time zones. If a task links several mail notes, each note gets its own chip.
If one note has several active receipts, its tooltip lists each receipt's
archive time, exact saved-message count, and label separately. It never adds
those counts together. The tooltip also says how to move the mail back to the
Inbox.

Ledger Tools reads the complete offline `bob gmail list -a -f json` snapshot
through one coalesced in-memory cache. It prefers Bob Mail's shared
`api.mailArchive` cache when available and otherwise keeps its own cache.
Relevant mail-note or journal changes, completed sync or undo, and view
activation revalidate the snapshot; activation reuses a snapshot settled
within the last minute instead of re-running the scan. Rendering a row never
starts a process or contacts Gmail. Unavailable or older Bob data shows no chip; it is never
reconstructed from note cards, labels, or task text. Both Live Preview and
Reading view use listener-free text nodes and the `toggle-mail-link-marks`
gate.

Live Preview places the chip group at the end of the task line. Reading view
places it at the end of the corresponding task row. Its host is
`span.bob-mail-archive-chip[role=img][aria-label][data-tooltip-position=top]`;
the label is its text content and the tooltip is an accessible text
attribute. The renderer never inserts HTML or edits task text.

## No-reply pill

On a Ready (`[ ]`) row with an exact `#awaiting_reply` token and a
canonical `[scheduled::]` of today or earlier, the tag pill is replaced
with a muted `✈ no reply since <Sat, Nov 7>`, using the mail note's
`turn_since` calendar date through `freshnessShortDate`. With no
`turn_since` it reads `✈ no reply yet`. The pill is the overdue signal.

It does not fire on `[?]` rows (the hollow plane already says waiting),
on a future scheduled date, on a near-miss such as `#awaiting_reply_old`,
or on a tag inside inline code. Tasks query results keep the native
`#awaiting_reply` pill: CSS cannot know `turn_since`, and no JavaScript
touches Tasks' DOM.

The pill rides Toggle task tag marks (`body.bob-task-tag-marks`) and
uses the same reveal-on-click as the `#task` glyph: the cursor or a click
exposes the raw `#awaiting_reply` for editing.

## Also-replied tooltip pip

A row still held `[?]` for another reason (`dep`, `prj`, a date) after a
reply — the mail note has `turn: yours`, and `#awaiting_reply` is gone —
appends one tooltip line: `Also: <who> replied`. With no `who` it reads
`Also: replied`. The line never contains `::`. It is omitted when the
awaiting reason is still live (that case already has
`Also awaiting reply from <who> · nudge …`).

## Gmail open hint

A muted `⌘↵ Gmail` capsule at the end of the cursor's line shows exactly
where the vault's Meta+Enter Gmail gesture will act: `⌘↵ Gmail` on macOS,
`M-↵ Gmail` elsewhere (honest vim notation off-Mac). The cursor revealing
the raw `[[…]]` text does not move the chip.

It shows when **all** of these hold:

1. The line can open an email: the first non-embedded `[[mail/…]]`
   wikilink in the cursor line's own text resolves to a mail note whose
   `gmail_url` passes `mailIsGmailUrl` (links inside fenced or inline
   code never count; first mail link wins), the cursor line is a
   checkbox task row with no mail link of its own and one of its direct
   link-only child bullets resolves to such a mail note (first such child
   wins), or the cursor line is a plain link-only `[[note#^id]]` Task Link
   bullet whose target task row is a Gmail Task row (exactly one hop, no
   recursion; embeds and struck links stay excluded; multi-link rows stay
   excluded under `link_only`). Task status does not matter. The whole-note
   fallback (inside a mail note, any line opens that note's email) is
   keymap-only and never shows the chip.
2. The cursor head is on the line (updates on `selectionSet` as well as
   doc/viewport changes). The chip does not track vim mode.
3. bob-mail is enabled and its delivery path is live (`mailGmailOpenKeymap = 1`,
   set when the vim mapping registers or the navigation dispatcher path is
   reachable; with bob-mail disabled the chip stays absent).
4. The existing mail-link-marks gate is on
   (`body.bob-mail-link-marks`, command `toggle-mail-link-marks`).
5. No Highlights target claims the line (nav `api.highlightsCue`); ⌘↵ would
   open or explain Highlights first.

When the reply badge and the chip share a line, the badge keeps its place
at the link's closing `]]`; the chip sits at end of line.

Host:
`span.bob-gmail-open-hint[role=img][aria-label="Cmd+Enter opens this email in Gmail"][data-tooltip-position=top]`,
interface font `0.8em`, muted ink, quiet capsule exactly like the
no-reply pill (`color-mix` of `--text-muted` at 12%,
`border-radius: 999px`, `padding: 0.05em 0.45em`),
`margin-inline-start: 0.35em`, `user-select: none`, listener-free DOM,
never changes line height. Hidden by
`body:not(.bob-mail-link-marks)`. Live Preview only.

## Gmail task indicator

On desktop, a small `bob-gmail-tasks` item sits in the status bar between the
review footer and the Keep item. It has up to two pills:

```text
(✉ 2)›(◇ 1)      ✉ sealed envelope: new or replied
                 ◇ stands in for an opened envelope: due again
```

An **email task** is an open `#task` row (`[ ]`, `[*]`, `[/]`, `[?]`) with at
least one [wire](#which-mail-notes-a-row-is-wired-to).

| Count | An email task is in it when |
| --- | --- |
| **New or replied** | its [freshness state](freshness.md) is `new`, or the reply badge rule fires for any of its wires |
| **Due again** | it is not in the first count, and its freshness state is `resurfaced` or `rotten` |

- A task counts once, however many threads it is wired to. Two tasks on one
  thread count twice. The two counts are never added together.
- Closed rows, `#hide` rows, fenced and frontmatter lines, and notes whose path
  contains `_conflicts` or `_templates` never count.
- Next and In Progress rows count only for a reply. Being due for their daily
  lane review does not light the pill.
- Blocked rows count only for a reply too. A follow-up whose date has come is
  due again once `bob task reconcile` returns it to Ready.
- The words are "new", "replied", and "due again". Bob records decisions, not
  reads, so opening an email clears nothing and Gmail's own unread label plays
  no part. Confirming, holding, or closing the task clears it.

**Where the facts come from.** The published freshness memo, the mail notes'
cached frontmatter, and a small index of child bullets read through the vault's
cache. Counting makes no Gmail call, starts no process, polls nothing, and
writes nothing.

**Outside Obsidian.** [`bob walks`](walks.md#gmail-tasks) reports the same two
counts and the same tooltip from a scan of the vault's files. Bob Mac Capture draws
them as two read-only pills at the end of its idle agenda's title row.

**Order and copy.** New or replied lists the oldest `turn_since` first, then
created date, then path and line. Due again follows the `]s` walk. Each pill's
tooltip has a summary line, up to three tasks, and `+N more`:

```text
4 new or replied email tasks        3 email tasks due again
↩ Ada · 9d — job                    Follow-up due · Ada — house
New · Bo — job                      Returned today · Bo — house
↩ Cy · 2d — job                     Stale 2d · Bo — house
+1 more
```

Screen readers hear only the summary line. Sender names are drawn as text.

| Situation | What shows |
| --- | --- |
| Tasks or Today is not ready, or the first child-bullet reads are still out | nothing |
| Both counts are zero | nothing, and the gap closes |
| Facts are being rebuilt | the last complete counts, never a partial total |
| A recount fails after an earlier success | a muted `✉ –` named "Email task count unavailable" |

**Actions.** Clicking a pill goes to its first task, and clicking again goes to
the next one and wraps. Right-click offers **Go to oldest new or replied task**,
**Go to first task due again**, and **Hide until restart**.
`go-to-next-gmail-task` steps through both lists and works while the item is
hidden; `toggle-gmail-task-indicator` lasts for the session.

Before moving, the click finds the row again in the live note by its block ID,
or else by its exact text, and checks that it still belongs to that list. If it
does not, nothing moves and a Notice says "Gmail tasks changed — try again".
A missing note shows a Notice and creates nothing. No action stamps freshness,
changes a lane, advances the `]s` walk, or opens Gmail.

**The GMAIL review group.** The morning walk's
[GMAIL group](freshness.md#4-evaluation) uses the same wires, reply rule, order, and
words as the envelopes. It holds the email tasks that the walk visits, so every GMAIL
row is in one of the two counts. The counts can be larger, because they also include
two kinds of email task that GMAIL does not hold:

- A row the walk skips: one that is Blocked, planned for today, snoozed, recurring
  before its date, or in a daily note, and has a reply.
- A row that walks in PRE, POST, PROJECTS, or RECURRING, which keeps its own group.

**Known limit.** `[fresh::]` holds only a date. A reply that arrives later on
the day a Next or In Progress task was confirmed therefore stays dark, on the
badge and the pill alike, until that lane's next review. Ready and held rows do
not have this gap, because the sync marks them `[unblocked:: today]`.

## Anatomy and look

- Reply badge: interface font, `0.8em`, muted ink
  (`color-mix` of `--text-muted` toward `--text-normal`), no pill
  background at rest, `margin-inline-start: 0.35em`,
  `user-select: none`, `cursor: default`. It never changes line height.
- No-reply pill: interface font, `0.8em`, muted ink, a quiet capsule
  (`color-mix` of `--text-muted` at 12% on transparent),
  `border-radius: 999px`, `padding: 0.05em 0.45em`.
- Gmail open hint: interface font, `0.8em`, muted ink, a quiet capsule
  (`color-mix` of `--text-muted` at 12% on transparent),
  `border-radius: 999px`, `padding: 0.05em 0.45em`,
  `margin-inline-start: 0.35em`, `user-select: none`. Never changes line
  height.
- Gmail task indicator: Keep's pill geometry at `12px`, never flexing. New or
  replied is Lucide `mail` on a 15% `--color-red` wash with a 30% border. Due
  again is Lucide `mail-open` in `--color-orange` with a dashed 45% border and
  no wash. A faint chevron joins the two only when both show. A changed count
  fades in over 240ms, unless reduced motion is on.
- Toggles: `body:not(.bob-mail-link-marks) .bob-mail-reply-badge { display: none; }`.
  The no-reply pill is gone when task tag marks are off. The open hint is
  gone when mail link marks are off.

## Conformance vectors

Today is Sat 2026-11-07. `A` is `[[mail/2026/261107_lease_renewal|✉️ Lease renewal · Ada]]`.
The linked note has `type: [[mail]]`, `who: Ada`, unless a row says otherwise.
`now` is `2026-11-07T16:00:00` when an age is asserted.

**ML — reply badge.**

| #   | Line / mail facts                                                                                         | Expected                          |
| --- | --------------------------------------------------------------------------------------------------------- | --------------------------------- |
| ML1 | `- [ ] #task A`, `turn: yours`, `turn_since: 2026-11-07T14:00:00`, no `[fresh::]`                          | `↩ Ada · 2h`                      |
| ML2 | ML1 plus `[fresh:: 2026-11-05]`                                                                           | `↩ Ada · 2h`                      |
| ML3 | ML1 plus `[fresh:: 2026-11-07] [unblocked:: 2026-11-07]`                                                   | `↩ Ada · 2h` (same-day tie)       |
| ML4 | ML1 plus `[fresh:: 2026-11-07]`, no `[unblocked::]`                                                        | none                              |
| ML5 | ML1 plus `[fresh:: 2026-11-07]`, `turn_since: 2026-11-06T18:00:00`                                         | none (stamped after the reply)    |
| ML6 | ML1 with `turn: theirs`                                                                                   | none                              |
| ML7 | `- [ ] #task No mail link`                                                                                | none                              |
| ML8 | ML1, toggle off                                                                                           | none                              |
| ML9 | ML1 with empty `who`                                                                                      | `↩ 2h`                            |
| ML10 | ``- [ ] #task `[[mail/x]]` ``, `turn: yours`                                                              | none (inline code)                |
| ML11 | `- [ ] #task Reply` with a direct link-only child `- A`, facts as ML1                                     | `↩ Ada · 2h` at the end of the task row |
| ML12 | `- [ ] #task C then A today`; `C` is a mail note with `turn: theirs`                                      | `↩ Ada · 2h` after `A`            |
| ML13 | `- [ ] #task B A` plus child `- A`; `B` is `who: Bo`, `turn: yours`, `turn_since: 2026-11-05T16:00:00`     | one badge, `↩ Bo · 2d`, after `B` |
| ML14 | `- [ ] #task C` plus child `- A`                                                                          | `↩ Ada · 2h` at the end of the task row |
| ML15 | `A` only in a checkbox child, a nested bullet, a prose child, a struck child, or an embedded child        | none                              |
| ML16 | `A` struck on the row, only in a fenced child, or on a row tagged `#tasks`                                | none                              |
| ML17 | `[[lease]]` where two mail notes are named `lease`                                                       | none (ambiguous)                  |

**AR — Gmail archive receipt chip.** `R` is a ready cache row for the exact
linked note/account/thread with one owned receipt at
`2026-11-13T08:15:00-05:00`, one saved message, and label `bob/closed`.
The note's `gmail_archived` value matches that timestamp.

| # | Line / receipt facts | Expected |
| --- | --- | --- |
| AR1 | `- [x] #task A`, `R` | `⤓ archived Fri, Nov 13` |
| AR2 | `- [X] #task A`, `R` | same chip |
| AR3 | `- [-] #task A`, `R` | same chip |
| AR4 | `- [ ] #task A`, `R` | none (open task) |
| AR5 | `- [?] #task A`, `R` | none (unknown task) |
| AR6 | `- [x] #task A`, no exact `#task` token | none |
| AR7 | `- [x] Mention [[mail/…]]`, no `#task` token | none |
| AR8 | `- [x] #task` with a direct link-only child `- A`, `R` | same chip on the task row |
| AR9 | Mail link only in a nested child or prose bullet | none |
| AR10 | `R` with an empty active receipt list (restored/let-go) | none |
| AR11 | Note timestamp differs from newest active receipt | none |
| AR12 | Two active receipts on one note | one chip; tooltip lists each exact count and label separately |
| AR13 | Two linked archived mail notes | one chip per exact linked note |
| AR14 | `R` unavailable or from an older Bob | none, without a guessed count or label |
| AR15 | Label contains `<script>` | text in the tooltip; no HTML element |

The cached list path is coalesced and invalidated on mail metadata/journal
changes, sync/undo completion, and view activation. Row painting makes no
process call. `recent_archive.count = 1` after a successful daily-note sync
shows `⤓ Bob archived 1 Gmail thread since yesterday — tasks you closed.`;
repeating that sync for the same daily note on the same local day shows no
second notice. Missing, empty, or malformed `recent_archive` data shows no
notice.

**NR — no-reply pill.**

| #   | Line / mail facts                                                                      | Expected                            |
| --- | -------------------------------------------------------------------------------------- | ----------------------------------- |
| NR1 | `- [ ] #task #awaiting_reply A [scheduled:: 2026-11-07]`, `turn_since: 2026-11-04T09:00` | `✈ no reply since Wed, Nov 4`      |
| NR2 | NR1 with no `turn_since`                                                               | `✈ no reply yet`                    |
| NR3 | `- [?] #task #awaiting_reply A [scheduled:: 2026-11-10]`                               | none (the plane owns `[?]`)         |
| NR4 | `- [ ] #task A [scheduled:: 2026-11-05]`                                               | none (no tag)                       |
| NR5 | `- [ ] #task #awaiting_reply A [scheduled:: 2026-11-10]`                               | none (still in the future)          |
| NR6 | `- [x] #task #awaiting_reply A [scheduled:: 2026-11-05]`                               | none (closed)                       |
| NR7 | `- [ ] #task #awaiting_reply_old A [scheduled:: 2026-11-05]`                           | none                                |
| NR8 | NR1, Toggle task tag marks off                                                         | native `#awaiting_reply` pill       |

**AP — Also-replied pip.**

| #   | Line / mail facts                                                                 | Expected tooltip contains      |
| --- | --------------------------------------------------------------------------------- | ------------------------------ |
| AP1 | `- [?] #task A [dependsOn:: x]`, `turn: yours`, `who: Ada`                        | `Also: Ada replied`            |
| AP2 | `- [?] #task #awaiting_reply A [scheduled:: 2026-11-10] [dependsOn:: x]`           | no `replied` (awaiting is live)|
| AP3 | AP1 with `turn: theirs`                                                           | no `replied`                   |
| AP4 | AP1 with empty `who`                                                              | `Also: replied`                |

**GO — Gmail open hint.**

Today Sat 2026-11-07, `A` =
`[[mail/2026/261107_lease_renewal|✉️ Lease renewal · Ada]]` resolving to a
mail note with a valid `gmail_url`; cursor on the stated line; gate on;
bob-mail capability on.

| #   | Line / condition                                              | Expected        |
| --- | ------------------------------------------------------------- | --------------- |
| GO1 | `- [ ] #task A` cursor on line                                | chip            |
| GO2 | same, cursor on another line                                  | none            |
| GO3 | task row, mail link on direct link-only child; cursor on task | chip; cursor on child row: chip |
| GO4 | mail link in a plain log bullet                               | chip            |
| GO5 | `A` inside inline/fenced code                                 | none            |
| GO6 | linked note lacks `gmail_url`                                 | none            |
| GO7 | bob-mail disabled or capability absent                        | none            |
| GO8 | gate toggle off                                               | none            |
| GO9 | `- [x] #task A`                                               | chip (status-independent) |
| GO10 | a line inside a mail note body                               | none            |
| GO11 | reading view                                                 | none            |
| GO12 | link-only `[[job#^abc123]]` Task Link to a Gmail Task row    | chip            |
| GO13 | Task Link row with two block links                           | none (`link_only`) |
| GO14 | `![[job#^abc123]]` embed or `~~[[job#^abc123]]~~` struck     | none            |
| GO15 | Task Link to a non-Gmail task row                            | none            |
| GO16 | Task Link to a task row with a link-only child mail bullet   | chip (hop-then-child-hop) |
| GO18 | Highlights target claims the line (`api.highlightsCue`)      | none |

**GI — Gmail task indicator.**

Today is Sat 2026-11-07 and `A` links Ada's thread. "Their turn" is
`turn: theirs`; "replied" is `turn: yours` at the stated time. The stamp is
`[fresh::]`.

| #   | Task                                                                        | Expected                       |
| --- | --------------------------------------------------------------------------- | ------------------------------ |
| GI1 | Unconfirmed Ready task, either turn                                         | new or replied                 |
| GI2 | Replied Nov 5, stamped Oct 20, so also past its interval                    | new or replied, not also due   |
| GI3 | Replied and stamped today, with `[unblocked:: 2026-11-07]`                   | new or replied                 |
| GI4 | GI3 without the marker                                                      | dark (the known limit)         |
| GI5 | Replied, stamped and marked `[unblocked::]` on Nov 6, seen on Nov 7         | due again                      |
| GI6 | Ready again: `#awaiting_reply` scheduled Nov 6 and stamped Nov 4; or a deferral due today | due again           |
| GI7 | Their turn, stamped Oct 29                                                  | due again                      |
| GI8 | `[?]` held to Nov 20 and stamped Nov 4, replied Nov 5                       | new or replied                 |
| GI9 | `[?]` with a future hold, or with no newer reply                            | dark                           |
| GI10 | `[*]` or `[/]` due only for its daily review                               | dark                           |
| GI11 | `A` in a direct link-only child, numbered or not; a `*`, `+`, or `1.` task row | counted                    |
| GI12 | `A` in a checkbox child, a nested bullet, or a prose child                 | dark                           |
| GI13 | One task wired to two threads                                              | 1                              |
| GI14 | Two tasks wired to one thread                                              | 2                              |
| GI15 | Closed row, `_conflicts` or `_templates` path, `#hide` or `#HiDe/sub`, `#tasks`, a struck link, fenced, or frontmatter | dark |
| GI16 | Five new or replied tasks                                                  | oldest turn first, then created date, path, and line; three lines and `+2 more` |
| GI17 | One replied task and four due again                                        | both pills; due again in `]s` order, `+1 more` |
| GI18 | A mail note with no `who`                                                  | `New — job`, `↩ 2d — job`, `Stale 2d — job`; `↩ — job` with no `turn_since` either |
| GI19 | `[*]` or `[/]`, replied Nov 5, stamped Nov 4                               | new or replied, with no lane in the line |
| GI20 | Unstamped tasks planned for today, snoozed, or in a daily note             | dark; new or replied once there is a reply |

Verification: ML, NR, and AP are covered by
`scripts/test-ledger-tools-mail-link-marks.cjs` and
`scripts/test-ledger-tools-no-reply-pills.cjs` in bob-plugins, GO by
`scripts/test-ledger-tools-gmail-open-hint.cjs`, plus the block-marks
tooltip tests. GI lives in `tests/fixtures/walks/gmail-tasks.json`, which
`tests/cli/walks.rs` runs through `bob walks` and
`scripts/test-ledger-tools-gmail-tasks.cjs` runs through the live indicator from a
byte-identical copy. That script also covers the shared `P-*` wire vectors, and
`scripts/preview-walker-footer.cjs` the pill's look. The daily-note Gmail sync
trigger is covered by
`scripts/test-ledger-tools-gcal-events.cjs`; AR and the morning notice are
covered by the corresponding archive-chip and Gmail-sync Node suites.
