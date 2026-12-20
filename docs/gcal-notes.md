# Private event notes

A private event note is a description of a Google Calendar event that only Bob
reads. Write the same `@route`, `#off`/`#on`, `-30 Drive there`, and prose
lines you would put in Google, and they beat Google's description on that
event's Event Task, field by field. Google keeps the time, the title, and the
📅/📹/📍 links. Bob never writes the note to Google.

The note is keyed by the event's Google identity, so you can write it weeks
before the daily note (and the Event Task) exists. Sync applies it when it
writes the row. Any event qualifies: events you own, locked guest events, and
invitations still awaiting a reply or answered Maybe. A note never changes
inclusion, never RSVPs, and never creates a row.

Saving any nonempty private note also acknowledges that event for the
external-event review queue. Clearing or replacing the text later does not
erase that historical acknowledgement; a nonempty series note covers future
instances as well. See [External event acknowledgements](gcal-acks.md).

List, show, preview, write, clear, editor, and Google-description adoption are
available in `bob gcal note`. Bob Mac Capture ships an
[Event notes](reference/mac-capture/event-notes.md) surface for the
same contract: open any capture draft with Command-E and pick the event.

## Contents

- [Model](#model)
- [Grammar](#grammar)
- [Precedence](#precedence)
- [Storage](#storage)
- [Ownership](#ownership)
- [Reliability](#reliability)
- [Command](#command)
- [When a note lands](#when-a-note-lands)
- [JSON](#json)

## Model

The object is the private event note, not the Event Task. The row is only the
note's projection: byte-for-byte the row the same lines would produce in a
Google description. There is no provenance glyph in the vault.

Two scopes ship:

- **This event** (`scope: event`) keys on `{calendar_id, event_id}`. A
  recurring instance's id already embeds its original start.
- **All events** (`scope: series`) keys on `{calendar_id, series}`, where
  `series` is Google's `recurringEventId`.

Use the configured calendar id, as `gcal.row` does. Never key by title, date,
path, or block id.

`gcal.description: off` hides note bullets too: one kill switch. Note
directives still apply, just as Google's do. `sync -F` keeps notes and
reapplies them. Notes are never pruned silently.

## Grammar

A note's canonical text is description grammar, parsed by the **plain-text**
tokenizer (never the HTML sniffing path):

```text
@body
-30 I need to walk home from the park
Bring the stroller
```

- **Directive line** (`@route`, `#off`, `#on`, `-N`, `+M`, `-0`/`+0`): sets
  the root, the clock tag, and the buffers. `-0`/`+0` explicitly clear a side
  that Google's description set.
- **Reason line** (`-30 …`, `+15 …`): sets one side and writes its `↤`/`↦`
  bullet.
- **Any other line** is prose and becomes a bullet, with the same inert
  escaping Google bullets get.

Canonical text holds the directive line first. It uses canonical spellings:
`#off`, `#on`, ASCII `-`, no `m` suffix, and the resolved route name. The
reason lines follow, before then after, then the prose lines in input order.
Directive lines never render, so the reordering is invisible in the vault.

Text after a reason token stays part of that reason, including `@` and `#`
words. Bob warns when prose starts with a bare `@` or a sign-and-number token
that is not a valid buffer (for example `+30min`); write a complete route or
the canonical buffer token instead. Option-like words such as `-d` also warn
inside a reason, so move command options before the event query when needed.

## Precedence

Each field takes the first layer that sets it:

| Field | 1 | 2 | 3 | then (unchanged) |
| --- | --- | --- | --- | --- |
| Root | ✎ this event | ✎ all events | learned series memory | title `@route`, description `@route`, colour, calendar, default |
| Clock tag (`#off`/`#on`) | ✎ this event | ✎ all events | Google title or description tag | root walk, then on-clock |
| Before buffer | ✎ this event | ✎ all events | Google description | none |
| After buffer | ✎ this event | ✎ all events | Google description | none |
| Reason, per side | travels with the winning value | | | |
| Prose bullets | ✎ this event lines, then ✎ all events lines, then Google's copied lines | | | |

A layer _sets_ a field as follows:

- root: it has a route
- clock: it has `#off` or `#on`
- a side: it has a directive or reason value for that side, `0` included

If a note sets a side without a reason, Google's reason for that side is
dropped, not inherited. Within one layer, today's description rules hold:
`#on` beats off, and the first value per side wins.

Note roots use source kind `note` / `series_note`, ranked first. They behave
like a title `@route` for rerouting: an untouched `[root::]` follows a
note-derived root, while your `[root::]` edit wins and is reported once
(`kept_root`). A note route that no longer validates is a warning and falls
through to the next candidate. When a note route wins and the title ends in a
resolvable `@route` token, that token is still stripped from the displayed
title. Source labels are `✎ @family` (this event) and `✎ all events @abby`
(series).

The description block order is:

1. `↤` reason, then `↦` reason
2. note prose (event scope, then series)
3. Google's copied lines, capped by `gcal.description_lines`
4. the overflow line

Note reasons and prose never count toward the cap. For an oversized Google
description, the block is the reasons, the note prose, then the existing
fallback bullet.

## Storage

Notes live in the existing per-host journal, `.bob/gcal/<host>.jsonl`
(union-merged and already tracked). Any host may append a note. Only the
`gcal.writer` host applies notes, through sync.

The acknowledgement fold also keeps note history: once a note record for an
event or series has held nonempty text, later clears do not make those events
unacknowledged. This evidence is read from the existing note records; saving
a note does not append a separate ack record. See
[External event acknowledgements](gcal-acks.md#precedence).

```json
{
  "v": 1,
  "ts": "2026-11-09T18:02:11-05:00",
  "host": "athena",
  "kind": "gcal.note",
  "account": "you@example.com",
  "key": { "calendar_id": "primary", "event_id": "st49ogf0k0jiciob1ebgj1aupo" },
  "scope": "event",
  "via": "note",
  "text": "@family\n-30 Drive to Deerwood\n+15 Drive home",
  "seen": {
    "title": "Deerwood. Christmas breakfast",
    "start": "2026-12-13T10:00:00-05:00",
    "ical_uid": "…",
    "original_start": null
  }
}
```

- **Fold.** Last writer wins, ordered by `(ts, host, path, line)` exactly like
  series roots. `text: ""` is a clear. The fold remembers that a key was
  cleared, as opposed to never noted. Records are append-only.
- **Write source.** New records, including clears, carry `via`. Card writes
  and undos in the `bob gcal note -e` walk use `browse`. Other human `bob gcal note`
  writes use `note`. Notes written during `bob gcal ack` use `ack`.
  Any `-f json` write uses `json`. Readers
  ignore this field, so earlier records work unchanged. The source stays
  in the journal.
- **Malformed.** Text larger than 2048 bytes, an unknown scope, or a missing
  key part makes the record malformed.
- **Account guard.** A note whose `account` differs from the snapshot's
  resolved account is never applied.
- **`seen`** is for display and repair only. Never use it to move a note to
  another event.
- **Compatibility.** `load_state` skips `gcal.note`: it does not fold it as an
  occurrence or move `newest`. `malformed_count` accepts a valid note.
  `sync -F` resets day state only; notes survive.

Note text never appears in `bob gcal list` or `bob gcal sync` JSON, which
carry only summaries (`scope`, `fields`, `bullet_lines`). Only `bob gcal note`
itself and `sync -d` diffs show the words. `bob gcal list` also sets
`fragile_directives: true` and prints a ⚑ hint when a task you don't organize
still carries Bob lines only in the organizer's description; `-A` adopts
those lines.

## Ownership

No new ownership rule. The note is layered over the description before
rendering. The row then follows the unchanged rule: it follows while
untouched, your edit wins, and the edit is reported once. A note written after
the row exists therefore behaves like a Google-side description change.

See [Who owns each part of a row](gcal.md#who-owns-each-part-of-a-row) in
[Bob Gcal](gcal.md): the Owner column for `[root::]`, `[buffer::]`,
`#off`/`#on`, and the description bullets is "your private note, then Google,
until you edit it".

## Reliability

Every `gcal.row` a private note shaped carries `note: {hash, fields}`: the
short hash of the applied canonical note texts and the subset of
`root`, `clock`, `before`, `after`, and `bullets` the note contributed. The
field is absent otherwise. When the journal reports malformed gcal lines and
the current fold holds neither a live note nor a deliberate clear for that
key, sync holds the row: it skips span, root, and description updates, carries
the journal record forward unchanged, and warns on every run while the
condition lasts (`held …: its private note could not be read (N malformed
gcal journal lines) · bob gcal doctor`). A deliberate clear is never held.
When `kept_description` fires and the journaled note hash differs from the
fresh one, sync reports `kept your edited description bullets; your private
note changed` instead of the Google wording.

## Command

```text
bob gcal note [-A|--adopt] [-a|--all] [-b|--bob-dir DIR] [-C|--calendar ID] [-c|--clear]
              [-D|--day DAY] [-d|--dry-run] [-e|--edit] [-f|--format human|json] [-h|--help] [-i|--event-id ID] [-l|--list] [-s|--scope event|series]
              [QUERY...] [[--] TEXT...]
```

The option pre-pass runs before clap, so `-30`, `-30m`, and `+15` are never
read as flags, and `bob gcal note deerwood -c` still works. Tokens that are
this command's options are honored anywhere before the first `--`. A token
matching `^[-−–+]\d` is never an option. After `--`, every token is TEXT
verbatim. The positional words before TEXT form QUERY; TEXT starts at the
first directive token (`@word`, `#off`, `#on`, a deprecated off alias, or
`±N[m]`) or after `--`. An unknown option-like token is a clap usage error
(exit 2).

Modes:

- Bare `bob gcal note`, or `-l`: list notes. On a human TTY the listing ends
  with a dim `edit: bob gcal note -e` hint.
- `-l -a`: list every upcoming event, noted or not. This is the Mac picker
  source.
- `-l QUERY`: filter the listing.
- QUERY without TEXT: show the event, effective note fields, time rail, and
  the row preview.
- QUERY with TEXT, or `-i … -- TEXT`: normalize, validate, preview, and save
  the private note. TEXT words are joined with spaces; use a quoted argument
  or `--` for multiline input.
- `-d`: validate and preview without saving. With no TEXT, it previews the
  selected scope's current note.
- `-c`: append a deliberate clear for the selected scope. Recurring events
  offer only scopes that currently have a note.
- `-A`: adopt the Google description's directive and buffer-reason lines as a
  Bob-only note, including bare `-N`/`+M` and explicit `-0`/`+0`. The adopted
  text goes through normal route validation and the usual preview/save path;
  prose and Google-owned bullets are not copied. If the chosen scope already
  has a note, the command exits 2 and tells you to edit it with `-e`. Combining `-A -e`
  opens an editor prefilled with the adopted Google lines. On success the
  save receipt names the resulting root and landing day.
- `-e` with no QUERY, `-i`, or URL on a TTY: open a day-grouped numbered
  picker of today's events (ended ones dimmed) and the next 6 days, then a
  `Later notes` group of later noted events in the 90-day window. `-D DAY`
  limits events to that day and `-a` lists every eligible event in the window.
  Orphan notes appear last. `-C` narrows both events and orphans by calendar.
  Type words to filter titles and renumber the list.
  Enter a number to [open that occurrence's card](#browse-event-cards).
  Empty Return repeats the prompt. At the list, `q` or EOF quits (exit 0).
  Off a TTY, supply a selector and TEXT to write a note. The picker needs a
  terminal and `-e -l` is a usage error.
- `-e` with a selector: open the selected scope's current note in `$VISUAL`,
  then `$EDITOR`, then `vi`. A TTY is required (`BOB_GCAL_ASSUME_TTY`
  counts); off a TTY the command exits 2 and hints to pass TEXT instead. The
  git-style scissors line
  `------------------------ >8 ------------------------` and everything below
  it are dropped before validation and save. Only the selected scope's text
  appears above the line. Below it, check the event identity, the other
  scope on repeats, inherited directives, effective root, clock and buffers,
  Google's description summary, valid routes for the day, and syntax help.
  An edit equal to the saved note writes nothing
  (`✓ Unchanged · nothing was saved`). Emptying a new note cancels. Emptying
  an existing note asks you to confirm the selected scope (EOF is no).
  Validation errors print and ask `Edit again? [Y/n]`; `n` exits 2 and saves
  nothing.

Bob checks the selected scope again before appending. If a local writer
changed it while you were editing, Bob shows your unsaved draft and asks
whether to reopen it. Answer `y` to see the draft above the scissors and the
latest saved text below. Edit the draft to include the changes you want.
Return, `n`, or EOF leaves the newer note alone. Off a TTY and in JSON, a
conflict exits 1 with the draft in the error. Changes to the other scope
do not block a save. Cross-host merges still use last writer wins.

When a note has no `@route` and a prose line starts with a valid route name
alone or followed by a directive (for example, `love`, `love -30 Drive`, or
`job #off`), Bob warns that the name could be a route. On a human TTY, Bob
asks “love is a route · save it as @love? [Y/n/e]”: Return or `y` saves
the rewritten route, `n` saves the text as prose, and `e` opens the editor
with the draft. `q` or EOF cancels. Off a TTY and in JSON, Bob does not ask
or rewrite the note; the warning is returned and the text remains prose.

After a save or clear, the human receipt names the scope, resulting root, and
day the note lands. A changed root shows the previous root; an unchanged root
shows the prose bullet count and root source. The receipt also reports the
sync result, including when another writer host must apply it later. A
clear names the cleared scope and any fields the other note still supplies.
If sync keeps your edited bullets for that occurrence, the receipt says so.
Check the row's buffers and clock when sync reports a retained row edit.

Exit status is 0 on success, including `q` or EOF at the `-e` list, 1 on
gog or network failure, 2 on usage or setup errors, no match, an ambiguous
match off a TTY, a missing scope off a TTY, or an invalid one-shot note,
and 130 on Ctrl-C. Saving identical canonical text
reports `unchanged` and appends no journal record. Saving or clearing on the
writer host immediately syncs an existing rendered day; a sync failure leaves
the note saved. The human receipt gives a `bob gcal sync -D DAY` command
for the affected days.

### Browse event cards

Run `bob gcal note -e` to revisit any event, including one you already
acknowledged. Choose its number and press Return. The card shows the time
rail, the effective root and clock, and a dim **lands as** preview of the
Event Task. Under **✎**, check the scope and the saved note before editing.
The other scope's text appears dimmed for reference.

One-off events use **This event**. On repeats, `-s` selects the opening
scope. If you omit it and only one scope has a note, that scope opens.
When both or neither have notes, choose **This event** (Return) or
**All events**. Press a card key directly, without a trailing Return.

| Key | Action |
| --- | --- |
| Return, `e` | Edit the selected scope above the scissors. Emptying an existing note asks before clearing. |
| `n` | Append one line to this scope. Empty input leaves the note alone. If a different route conflicts with the saved one, use the editor to choose which to keep. |
| `c` | Clear the displayed note. Only `y` or `yes` confirms. |
| `S` | Switch between this occurrence and the whole series. |
| `a` | Acknowledge an unreviewed invitation at the displayed scope. |
| `A` | Adopt the organizer's directive and buffer-reason lines when the card offers them and the scope is empty. |
| `o` | Open the event link in Google Calendar. |
| `j`, Down / `k`, Up | Move to the next or previous row in the filtered list. |
| `?` | Show the available keys for this card. |
| `q`, Esc, Ctrl-[ | Return to the list. |
| Ctrl-C | Exit with status 130. Earlier saves stand. |

After a save, clear, or acknowledgement, read the receipt and choose again
from the refreshed list. Bob keeps your title filter and reapplies local
notes and acknowledgements to the same calendar results. A series change
can add or remove rows under **Later notes**. The list refresh makes no
new Google request. The usual writer-host sync still applies.

**Undo from the list.** When the prompt offers `u undo`, type `u` and
press Return. Bob restores the previous text for the exact event or series
you changed, even if the row disappeared or you changed the filter. Undo
uses the same guarded write and appends a journal record. If another writer
has changed that scope, Bob leaves the newer note alone. Only the last
note save or clear in this walk can be undone. Quitting forgets the undo.

Undoing a first note clears its text. The event
[stays reviewed](gcal-acks.md) because the journal still records the earlier
note. An explicit `a` acknowledgement is a separate action and stays in place.

**Orphan notes.** The final **Orphans** group holds notes for missing,
cancelled, declined, or otherwise ineligible events. Bob checks for them
once when the walk opens, using the [same lookup limit as the list](#event-selection).
The walk can open with only orphans. Use the same title filter, row numbers,
and navigation keys. The card shows the saved text, scope, calendar, key,
and reason. There is no time rail or editor. Press `c` and confirm to clear
the note by its stored key. Enter `u` at the list to restore it, even after
clearing the last row. Neither action has an event to sync.

### Event selection

Selecting the event fetches from today's local midnight to +90 days, per
configured calendar, with all pages. `-D DAY` narrows the window to one day,
past days included. Eligible events are timed, busy, under-24-hour events of
type `default` or `fromGmail`, answered Yes, Maybe, or awaiting a reply.
Matching requires every QUERY word in the displayed title; an exact title
ranks first, then a prefix, then a contains, then soonest first. Recurring
instances of one series group into one candidate. A pasted Google Calendar
URL with `eid=` is base64url-decoded to the event id and looked up across
the configured calendars (`-C` pins the calendar); when no calendar holds
the id, the command falls back to a title search with a warning. `-i ID`
uses the same lookup. Zero matches exit 2 with a hint; several matches open
a numbered picker on a TTY and exit 2 off a TTY with candidates. A recurring
match asks This event / All events on a TTY and needs `-s` off a TTY; `-s
series` on a one-off event exits 2.

List shows `✎ N private notes · next 90 days`, one row per noted event with
its scope (`this event` / `all events`), root hue, buffer, and status
(`waiting for Yes`, `waiting for your reply`, `lands Sun Dec 13`, `on
today's note`). With `-a` the header counts both (`✎ N private notes ·
M events · next 90 days`) and unnoted rows show scope `—`. Notes outside
the window are looked up by id (newest first, capped at 25 lookups);
past events are hidden, while cancelled, declined, or not-found
events show `⚠ no longer on your calendar` with the one-line clear command.
Show prints the current canonical note lines plus the effective root,
buffer, and clock. It also shows the time rail and the exact Event Task row
and bullets that sync will write.

## When a note lands

| You save the note… | Result |
| --- | --- |
| Before that day's note exists | It is saved now and lands when the day's note syncs |
| On an event awaiting your reply | It waits until you answer Yes |
| On an event answered Maybe | It waits until Yes, unless `gcal.tentative: task` makes it a task |
| On today's task and the writer host | The command immediately runs sync and reports `↻ applied to …` |
| On another host or without a rendered daily note | It reports that the note is saved and when or where sync can apply it |
| After the row has been edited | Your edit wins; sync reports the kept edit |

For a series note, the message names the series and reports the selected
occurrence's current status.

## JSON

Every event object in list, show, candidates, and write outputs:

```json
{
  "calendar_id": "primary",
  "calendar_name": "Bryan",
  "event_id": "st49…",
  "series_id": null,
  "recurring": false,
  "title": "Deerwood. Christmas breakfast",
  "day": "2026-12-13",
  "start": "2026-12-13T10:00:00-05:00",
  "end": "2026-12-13T12:00:00-05:00",
  "time": "10:00-12:00",
  "answer": "yes",
  "organizer": { "name": "Kelly", "self": false },
  "url": "https://www.google.com/calendar/event?eid=…",
  "lands": "task",
  "note": null
}
```

`lands` is `task`, `context`, `waiting_reply`, or `waiting_maybe`. `note`
holds a summary in listings
(`scope`, `root` with `value` and `hue`, `buffer`, `clock`,
`bullet_lines`) and never holds text. Show mode adds `note.text` and
`note.lines` and carries `action: "show"`. Both show and write responses
include `effective`: root, explicit clock, buffer minutes and winning reason
display text, contributed fields, and meeting and occupied bounds. A reason is
`null` when none wins, including an explicit zero buffer. Writes add their
canonical `note.text`, typed `note.lines`, preview path, row, bullets, and
status. Their `spans` are half-open UTF-8 byte offsets into `input.text`.
Kinds are `route`, `clock`, `buffer`, `reason_sign`, `reason`, `prose`,
`separator`, and `invalid`. A `buffer` span covers its complete `-30` or
`+15` token; when it starts a reason line, the nested `reason_sign` span
covers just the sign and `reason` covers the text after the token. Clock
directives use the single `clock` kind for both `#off` and `#on`. Invalid
input returns `ok: false`, `error`, and ranged `errors` without saving. An
`invalid` span covers each offending token. Each error has `start`, `end`,
`kind`, `message`, and `suggestions`; route errors include nearby route names
in `suggestions` and in the message when matches are available, while other
errors use an empty list.

`status.state` is `preview`, `unchanged`, `waiting_note`, `applied`,
`saved_elsewhere`, `waiting_reply`, `waiting_maybe`, `context`,
`sync_failed`, or `cleared`. `preview` is used for a successful dry run, while
`unchanged` means the canonical note already matches the saved note and no
journal record was appended. `cleared` is used only for by-key clears when
no loadable event remains (a genuine orphan or a live bare master with no
occurrence in the window): the series or event tombstone is saved and there
is no day to sync. A live series cleared by its master id through an
occurrence reuses the normal clear path, so its `status.state` is `applied`,
`saved_elsewhere`, `waiting_note`, or another honest write status — never
`cleared` claiming the event is gone.
Listings never carry note text. The list document is
`{schema_version, ok, window: {from, to, start, end}, notes|events, orphans, warnings}`:
`events` for `-l -a`, `notes` otherwise — the key names the mode, not the
rows, so an empty window or an all-noted window still follows the mode. Orphans carry
`calendar_id`, `event_id`, `series_id`, `scope`, `title`, and `reason`.
