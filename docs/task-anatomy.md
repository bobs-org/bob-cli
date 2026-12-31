---
title: Task anatomy
description: Reader contract for task-block roles, zones, note homes, and marks.
---

# Task anatomy

This page is the reader contract for every list line inside a `#task` block.
bob-cli owns the role model (`src/native/task_anatomy.rs`) and the
authoritative [TA vectors](#vectors). Plugin readers copy those vectors byte
for byte. If an implementation disagrees with a vector, fix this page first
in the same change.

Inside a task block, a row wears Obsidian's default dot if and only if Bob's
classifier calls it a note bullet. Every other row wears a purpose mark from
the same stroke family as the requirement diamond and the drawer tray. The
marks are display-only: bytes never change. Obsidian shows a note's stamp as
a shorthand (see [date marks](date-marks.md#stamps)); the stored bytes do not
change.

## Roles

A task block is a `#task` line plus every list line under it, down to the
next task boundary. A nested `#task` starts its own block. Every list line
in the block (outside fences, quotes, and frontmatter) gets exactly one
role. The vector strings are `role` / `kind`:

| Role / kind | Example bytes | Mark | Ink tier |
| --- | --- | --- | --- |
| `subtask` | `- [ ] … #task` | native checkbox (unchanged) | lane styling |
| `req` | `- [ ] text` (task or req child) | diamond family (unchanged) | owner hue |
| `drawer` | `- **Notes**` | tray, dashed when empty (unchanged) | owner hue, muted |
| `answer` | `🅰️ **ANSWER:** …` ([the answer](#answer)) | the letter A | answer |
| `sase-block` | ` ```sase … ``` ` or ` ```sase @machine … ``` ` (direct recipe fence) | paired angle brackets `< >` | sase-block |
| `note` | `- prose`, `- [[#^id\|stub]]`, `1. item` | **native dot (or number); the only dot** | native, untinted |
| `checklist` | a checkbox under a note or inside a drawer | native checkbox | native |
| `link`/`depends-on` | `⛓️ **DEPENDS ON:** …` | chain link | link-authored |
| `link`/`links` | `🪢 **LINKS:** …` (legacy `LINKS TO`) | outgoing diagonal arrow ↗ | link-authored |
| `link`/`blocks` | `🧱 **BLOCKS:** …` | two-course brick wall | link-generated |
| `link`/`linked-from` | `🪢 **LINKED FROM:** …` (legacy `BACKLINKS`) | incoming diagonal arrow ↙ | link-generated |
| `link`/`moved` | `🧱 **MOVED:** …` | reroute arrow ↪ | link-frozen |
| `link`/`subprojects` | `🧩 **Sub-projects:** …` (legacy) | two-branch fork | link-frozen |
| `wire` | direct `- [[mail/…\|✉️ …]]` | outline envelope | link-authored |
| `warning`/`agent` | `⚠️ AGENT: …` ([Bob's warnings](#warnings)) | triangle with an exclamation mark | warning |
| `warning`/`gmail-route` | `⚠️ **GMAIL ROUTE:** …` | triangle with an exclamation mark | warning |
| `warning`/`keep-route` | `⚠️ **KEEP ROUTE:** …` | triangle with an exclamation mark | warning |
| `log-header`/`cancel` | `❌ **CANCEL LOG**` (task or dropped req) | circle-slash ⊘ | log-header |
| `log-header`/`schedule` | `🗓️ **SCHEDULE LOG**` | calendar | log-header |
| `log-header`/`work` | `🛠️ **WORK LOG**` | wrench | log-header |
| `log-header`/`rotten` | `🥀 **ROTTEN LOG**` (also emoji-less, legacy case) | wilted stem | log-header |
| `log-header`/`reopen` | `📬 **REOPEN LOG**` | reopen loop ↺ | log-header |
| `log-header`/`agent` | `🤖 **AGENT LOG**` ([the Agent Log](#agent-log)) | line-drawn robot | log-header |
| `log-entry`/`<log kind>` | every row anywhere in a log subtree | one vertical timeline tick | log-entry (faintest) |

`link` rows also carry `origin`: `authored` (DEPENDS ON, LINKS), `generated`
(BLOCKS, LINKED FROM), `frozen` (MOVED), or `legacy` (Sub-projects). Every
row carries its `owner` (the nearest task line) and that owner's state
(`open`, `done`, `cancelled`). Depth is 1 for a direct child of the owner,
plus 1 per list-item ancestor.

Bob's project-cancel cascade entry (`📁 project canceled` /
`📁 parent project canceled`) is an ordinary Cancel Log row: no new row kind
and no registry change. See
[`docs/projects.md`](projects.md#cancelling-a-project).

Classification rules:

- A note bullet sits under a drawer, under a req (a req's notes stay with
  it; a req never gets its own Notes drawer), under another note, or
  directly under the task. On a req-owning task, a direct note that tidy has
  not filed yet is still a `note` and keeps the plain dot: no repair ink.
  Placement is a writer rule plus `bob task tidy`, never a typing-time
  validity nag.
- Nested `#task` subtasks may sit at the top level on any task. The
  "top-level only without reqs" rule applies to notes only.
- A split stub, a cross-note stub, and any note that merely contains a link
  stay `note`. The inline Task Link ring is unchanged, and no second ring is
  added.
- `wire` is the Gmail watch's direct link-only child. Pure classifiers
  cannot resolve notes, so they recognize the canonical writer form: one
  wikilink whose path sits under the Gmail folder (`gmail.folder`, default
  `mail`). A hand-written link the pure rule cannot see stays an honest
  `note`.
- A `warning` is a direct child of a task whose text starts with one of
  Bob's three markers, spelled exactly as in the table. The same text
  anywhere deeper is a `note`, and so is a near miss such as `⚠️ Careful`.
- A child of a managed link line, of a wire, or of a warning is classified as
  if it sat under a note.
- An `answer` is a direct child of a task whose text starts with 🅰, with or
  without its variation selector, and then `**ANSWER:**`. The same text
  anywhere deeper is a `note`. Rows beneath an answer are `note` or
  `checklist` rows, as they are under a note.
- A direct `sase` fence opener is a `sase-block` row at depth 1 with the
  owner's state; its body and closer lines get no row. Bullet and bare
  openers are equivalent, including empty fences, named machines
  (`sase @apollo`), and invalid candidates. Extra info after `sase` is
  still a SASE candidate. Deeper examples (under a req, note, drawer, or
  log), quoted fences, and other languages stay inert with their original
  parent.
- `__Title__`, ALL-CAPS prose, bold bullets deeper than a direct child, and
  malformed managed rows (for example `- 🗓️ SCHEDULE LOG` with no bold) are
  `note`.
- Column-zero bullets in a `^prj` note's `## Notes` section are not task
  children. They get no row and keep their native dot.
- Google-owned Event Task description bullets (buffer reasons, private-note
  prose, copied description) are `note`.

A note added after its task exists leads with `*YYYY-MM-DD HH:MM* — `. The lead
is note text: it changes neither the row's `note` role nor its dot. See
[Task-note stamps](capture.md#task-note-stamps) for which notes get one.

### The answer {#answer}

One managed bullet holds a task's answer, with optional details beneath it:

```markdown
- [/] #task How do I pair the gateway? [type:: QUESTION] ^pair
	- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 athena.k3* — Run the pair command. · [[question/pair|❓ record]]
		- Pairing is per device.
```

Bob recognizes these bytes on every task, whatever its type. The lead is a
[task-note stamp](capture.md#task-note-stamps); a lead with no signer means
Bryan wrote it.
[`bob questions answer`](questions.md#answering) writes it on a question task, and
[`bob questions file`](questions.md#filing) files it as a record and adds the link.
[`bob questions decline`](questions.md#declining) ends the bullet with a mark instead:

```markdown
	- 🅰️ **ANSWER:** *2026-12-22 19:30 · 🤖 athena.k3* — Run the pair command. · ❓ no record
	- 🅰️ **ANSWER:** *2026-12-30 14:05* · ❓ no record
```

The mark is the last thing on the row, after a `·`. Without that `·` the words are part
of the answer. A bullet has a link or a mark, and writing one replaces the other. The
second row has no answer text, so its lead has no dash. A lead alone is never read as text.

A task holds at most one answer. A second one is reported as
`duplicate_answer`. Tidy keeps both, and a writer that needs the answer
refuses until one is removed.

The answer belongs to its task, not to its notes:

| Operation | The answer |
| --- | --- |
| [First requirement, `bob task tidy`](task-requirements.md#3-task-block-layout-and-the-notes-drawer) | Stays in its own zone and is never filed into Notes |
| [Move](task-move.md), [archive, and restore](task-archive.md) | Travels byte for byte, and links to the task are repaired |
| [Split](task-split.md) | Is never offered and stays on the original task |
| [Merge](task-merge.md) | The target keeps its own; a source's answer is adopted or becomes a note |
| [Promotion to a project](projects.md) | Becomes a `## Notes` bullet |
| [A repeating task's next occurrence](recurring-tasks.md) | Stays with the closed occurrence |
| [Agent requests](agents.md) | Is left out of the snapshot and of `intent_digest` |
| [TODO counts](task-todos.md) | Never counts |

Where an answer becomes a note, only the `🅰️ **ANSWER:**` marker goes. The
stamp, text, record link or mark, and details stay.

### Bob's warnings {#warnings}

When Bob cannot do what a task asks, it says so on the task, in one row that
it writes, replaces, and removes itself:

```markdown
- [?] #task Water the plants #agent ^water
	- ⚠️ AGENT: the task is blocked (dep) · unblock it, or remove the tag
```

| Row | Written by |
| --- | --- |
| `⚠️ AGENT:` | [`bob agents refuse`](agents.md#refuse), when dispatch declines the task |
| `⚠️ **GMAIL ROUTE:**` | [Gmail sync](gmail.md), when a label names no note |
| `⚠️ **KEEP ROUTE:**` | [`bob gkeep pull`](gkeep.md), when a note's tags cannot be followed |

A warning is never a note. Tidy and the first-requirement scoop leave it in
its slot, split and Ctrl+] refuse it, merge and a repeating task's next
occurrence leave it on its own task, and agent requests and TODO counts leave
it out. Promotion to a project turns it into a `## Notes` bullet.

### The Agent Log {#agent-log}

A task's finished agent runs live in one log, newest first, with one entry per
agent:

````markdown
- [/] #task Pick an export format ^export
	- 🤖 **AGENT LOG**
		- *2026-12-28 14:25* — ✕ Failed · [[agents/2026/demo-2|demo-2]] · Tests failed in phase 2
			- **Run:** Plan · 41m · stopped at 2/4
			```sase
			#plan
			```
		- *2026-12-28 13:08* — ✓ Done · [[agents/2026/demo-1|demo-1]] · CSV keeps the dates.
			- **Check:** Open the two samples in the report.
			- **Evidence:** [Report ↗](https://example.org/report)
			- **Run:** Research · 24m
			```sase
			#research_swarm Compare both export formats.
			```
````

| Part | When it is there |
| --- | --- |
| Stamp, result, link to the [agent note](agents.md), one-line summary | Always. A run without a summary shows its reason, or nothing |
| `**Check:**` | The run said what to check |
| `**Evidence:**` | The run gave some. Items are joined by ` · `, each with its link if it has one |
| `**Run:**` | What is known of the mode, the duration, and, for a run that failed or was stopped, its last progress |
| `**Missed:**` | The run returned without some of your edits |
| The `sase` block | The run had a recipe. It keeps its machine. `Recipe not saved` stands here if Bob knows that the block on the task is not the one that ran |

The result is `✓ Done`, `◐ Partial`, `⊘ Declined`, `✕ Failed`, or `⊘ Stopped`.
What an agent wrote is [inert](agents.md#inert-text) and stays on one line.

A line under the header is an entry if it is
`*YYYY-MM-DD HH:MM* — RESULT · [[agents/…|NAME]]`, then nothing or
` · SUMMARY`. Bob skips every other line there, such as one you typed, and
never changes it.

**An entry is history.** Its `sase` block is never the task's recipe, does not
count as a second one, and cannot make the recipe invalid. Nothing in the log
is a task, a requirement, a [TODO](task-todos.md), or a tag, and its links do
not make the task an agent's.

| Operation | The Agent Log |
| --- | --- |
| [Tidy](task-requirements.md#32-violations-and-tidy) | Goes below every other log |
| [Move](task-move.md), [archive, and restore](task-archive.md) | Travels byte for byte, and the agent notes it links follow the task |
| [Split](task-split.md) | Is never offered and stays on the original task |
| [Merge](task-merge.md) | Stays on the source task |
| [Demotion](task-demote.md) | Refuses with `demote_agent_log` |
| [A repeating task's next occurrence](recurring-tasks.md) | Stays with the closed occurrence |
| [Agent requests](agents.md#requests) | Is left out of the snapshot. `logged_runs[]` lists [its runs](agents.md#request-logged-runs) |
| [Log phrases](log-recall.md) | Are never taken from it |
| [Vault sync](vault-git-sync.md) | Keeps the entries of both sides, and one entry per agent |

[`bob agents drop --log`](agents.md#drop-log) writes the entries, once `agents.run_log`
is on. Bob reads the format wherever it finds it, whatever that setting says. See
[Run another agent on the same task](guides/run-another-agent-on-the-same-task.md) for
the full workflow.

The registry is closed. A row the classifier does not recognize is a note,
so its dot stays honest. A new managed row needs a registry entry, shared
vectors, and a mark before any writer emits it.

## Zones and note homes

Direct children sit in eight writer zones. Zone order is a writer rule plus
`bob task tidy`, never a validity rule; authored order inside a zone
survives. The layout contract in [task requirements §3](task-requirements.md#3-task-block-layout-and-the-notes-drawer)
is authoritative. Summarized:

1. **Cancel Log.** First wherever a Cancel Log exists.
2. **Answer.** The answer bullet, if any, with its details.
3. **Managed links.** DEPENDS ON, BLOCKS, MOVED, LINKS, LINKED FROM, legacy
   Sub-projects.
4. **SASE block.** The single direct `sase` recipe fence, if any, with its
   exact fence extent.
5. **Requirements.** Each req moves with its whole subtree.
6. **Authored.** Loose notes, nested `#task` subtasks, direct Gmail
   wires, and Bob's warnings, in authored order. Tidy pins a wire or a warning
   to the slot it has.
7. **Drawers.** Notes first on every task, then the other drawers in
   authored order.
8. **Logs.** SCHEDULE, WORK, ROTTEN, REOPEN, in their existing relative
   order, then the [Agent Log](#agent-log), always last.

Notes have one home per task shape ([task requirements §3](task-requirements.md#3-task-block-layout-and-the-notes-drawer)):

- A non-project task with no reqs keeps implicit notes loose. They use the
  authored slot before the first drawer or trailing log, even when a Notes
  drawer already exists. An explicit `#notes` target still selects that
  drawer. The Obsidian headline and managed-line shortcut keeps its existing
  preference for an existing Notes drawer.
- A task that owns a req files direct notes into a `- **Notes**` drawer,
  born only when a note lands in it. The first-req scoop files existing
  loose notes in the same write. A drifted top-level note is still a
  `note`.
- A `^prj` task always uses the project note's `## Notes` section.
- A req's own notes stay under that req.

New task blocks are written in zone order. Capture into an existing task
inserts the new child at its slot and leaves other handwritten drift in place;
`bob task tidy` repairs drift on open tasks. Closed task history is not
rewritten.

## Marker grammar

**One stroke family.** Every new glyph is a `16×16` viewBox with
`fill="none"`, `stroke="black"`, `stroke-width="1.75"`, and round caps and
joins. It is drawn as a CSS mask in the same `0.95em` marker slot the tray
uses, so the rendered stroke is about `0.10em`. The look-e2e pins each
glyph's stroke within 5% of the diamond's.

**Identity by shape, never by color.** All new glyphs are monochrome. The
emoji they translate stay the only color in the block. The mark comes from
the classified kind, never from the line's bytes, so emoji-less legacy
headers still get their glyph.

**Hierarchy = actionability.** Loudness follows this order, asserted through
computed ink contrast: note dot ≈ req diamond ≈ answer ≈ warning > drawer tray >
link-authored > sase-block > log-header > link-generated > link-frozen >
log-entry. Log-entry now covers
the row text as well as its tick; links, inline code, and emoji keep their own
color. The answer uses `--text-normal` at full opacity, because it is what the
reader came for. A warning uses the same ink, because it asks the reader to
act. Every other new glyph uses
`--text-muted` or `--text-faint` plus an opacity tier, defined once as CSS
custom properties (`--bob-anatomy-ink-*`). They are never owner-hued: hue
stays reserved for structure (reqs, drawers).

**One identity per row.** On a non-caret line, the inline identity emoji is
suppressed at rest once the slot glyph shows it:

- Log headers: hide the leading emoji, its VS16, and the following space.
- Wire bullets: hide the alias's leading `✉️ `.
- Answers: hide the leading 🅰, its VS16, and the following space.
- Warnings: hide the leading `⚠️` and the following space.
- Chip widgets on link lines: hide the label emoji (`🪢 linked from`
  becomes `linked from`). Live Preview and Reading view draw the same
  quiet label.
- Raw managed link lines (no chip widget, for example legacy
  Sub-projects or chips toggled off): hide the leading emoji, as on log
  headers. A chip widget always wins the line, so the two never stack.
- SASE block openers: hide the fence run and `sase` info text at rest,
  showing `< >` in the slot. Fence body and closer lines carry no row and
  keep their fenced-code rendering.

Emoji show again on the caret line, in source mode, with the toggle off,
and with the plugin unloaded.

**Log headers read as archive labels.** The label text keeps its verbatim
bytes and becomes a small, tracked, medium-weight eyebrow in `--text-muted`
ink. The log glyph draws at `0.8em`, centered in the same `0.95em` marker
slot. A folded log header appends ` · n` (its direct entries) in tabular
numerals, matching the eyebrow. A log is drawn one typographic step below a
drawer: the header is smaller, lighter, and quieter, and its rows use muted
ink.

**Closed owners fade the whole gutter**, using the tray rule
(`grayscale(1)`, opacity `0.58`): a done or cancelled owner multiplies
each glyph's tier opacity by `0.58`, so the hierarchy survives the fade.
`done/` archives render faded and unmodified.

**Honest everywhere.** The caret line reveals the native marker and source,
as the tray does; the archive-label size and muted log-row ink stay steady.
Forced-colors uses `CanvasText`/`GrayText`. Reduced
motion is respected. There are no new focus stops. Glyphs are decorative:
the row text already names the row, so screen readers hear it once. Wrapped
text hangs under the text column, not under the glyph.

**One marker owner per row.** Req marks keep reqs and drawer marks keep
drawers. Anatomy marks own only `answer`, `link`, `wire`, `warning`,
`sase-block`, `log-header`, and `log-entry` rows, and never paint `note`, `checklist`, `subtask`,
`req`, or `drawer` rows.

**Toggle.** `Toggle task anatomy marks` (body class
`bob-task-anatomy-marks`, data key `taskAnatomyMarks`, default on, synced
to popouts). The existing req and drawer toggles stay untouched.

### Geometry

Every new glyph uses the stroke family above. LINKS and LINKED FROM are
bare mirror-image diagonal arrows (↗ out, ↙ in), with no frame. The log
row mark is the vertical tick, drawn at about `0.55em`. The table lists
the shipped SVG `d` values (a circle is a `<circle>` element).

| Mark | Path |
| --- | --- |
| Log-entry tick | `M8 4.6v6.8` |
| Answer A | `M3.5 13 8 3l4.5 10 M5.1 9.5h5.8` |
| SASE code brackets `< >` | `M6 3.5 1.5 8l4.5 4.5 M10 3.5l4.5 4.5L10 12.5` |
| LINKS ↗ | `M4 12 12 4 M6.2 4H12v5.8` |
| LINKED FROM ↙ | `M12 4 4 12 M4 6.2V12h5.8` |
| DEPENDS ON chain | `M6.5 9.5 9.5 6.5 M5.2 7.2 3.4 9a2.8 2.8 0 0 0 4 4l1.8-1.8 M10.8 8.8 12.6 7a2.8 2.8 0 0 0-4-4L6.8 4.8` |
| BLOCKS brick | `M2 4h12v8H2Z M2 8h12 M6 4v4 M10 8v4` |
| MOVED reroute | `M3 11.5V8a3 3 0 0 1 3-3h7 M10.2 2.3 13 5l-2.8 2.7` |
| Sub-projects fork | `M3.5 2.5v9h4.7 M3.5 5.5h4.7 M12.4 5.5a2.1 2.1 0 1 1-4.2 0a2.1 2.1 0 1 1 4.2 0 M12.4 11.5a2.1 2.1 0 1 1-4.2 0a2.1 2.1 0 1 1 4.2 0` |
| Wire envelope | `M2 4h12v8H2Z M2.3 4.3 8 8.7l5.7-4.4` |
| Warning triangle | `M8 2.6 14.2 13.2H1.8Z M8 6.6v3 M8 11.4v.1` |
| Cancel circle-slash | `<circle cx="8" cy="8" r="5.9"/><path d="M3.83 3.83l8.34 8.34"/>` |
| Schedule calendar | `M2.5 4.2h11v9.3h-11z M2.5 7.3h11 M5.3 2.2v3 M10.7 2.2v3` |
| Work wrench | `M10.8 2.4a3.4 3.4 0 0 0-3.9 4.5L3 10.8a1.5 1.5 0 1 0 2.1 2.1l3.9-3.9a3.4 3.4 0 0 0 4.5-3.9l-2 2-1.8-1.8Z` |
| Rotten wilted stem | `M8 13.8V7.2 M8 7.2C8 4.2 10.5 2.4 13.5 2.4c0 3.2-2.1 5.6-5.5 5.6 M8 8.8C5.4 8.8 3.2 7.2 2.5 4.8c2.4 0 4.5 1.2 5.5 4` |
| Reopen loop | `M3.2 5.5A5.6 5.6 0 1 1 2.7 9.8 M3.2 2.3v3.4h3.4` |

The ink tiers are CSS custom properties (`--bob-anatomy-ink-*` and
`--bob-anatomy-opacity-*`). Log typography uses these properties:

| Property | Value |
| --- | --- |
| `--bob-anatomy-log-label-size` | `0.76em` |
| `--bob-anatomy-log-label-weight` | `500` |
| `--bob-anatomy-log-label-tracking` | `0.06em` |
| `--bob-anatomy-log-label-rise` | `0.08em` |
| `--bob-anatomy-log-glyph-size` | `0.8em 0.8em` |
| `--bob-anatomy-ink-log-text` | `var(--text-muted)` |

The look-e2e asserts the ink order through
computed ink contrast against the pane, in light and dark themes:

| Tier | Rows | Ink | Opacity |
| --- | --- | --- | --- |
| answer | the answer bullet | `--text-normal` | `1` |
| warning | Bob's three warnings | `--text-normal` | `1` |
| link-authored | DEPENDS ON, LINKS, wire | `--text-muted` | `1` |
| sase-block | SASE recipe fence | `--text-muted` | `0.95` |
| log-header | every log header | `--text-muted` | `0.9` |
| link-generated | BLOCKS, LINKED FROM | `--text-muted` | `0.76` |
| link-frozen | MOVED, legacy Sub-projects | `--text-faint` | `0.9` |
| log-entry | every row in a log subtree | `--text-faint` | `0.72` |

In Reading view a chip-decorated link row keeps the list's own geometry
(its chips stay at `0.8em`), so its glyph sits in the same slot as every
other row.

Requirement diamonds and drawer trays keep the paths in
[task requirements §4](task-requirements.md#4-rendering) and
[task drawers](task-drawers.md).

## The dot guarantee

Inside a task block, Obsidian's default dot belongs to note bullets alone.
The edges of that guarantee:

- **Caret line.** The native marker and source return, as they do for trays.
- **Source mode.** Ordinary Markdown list markers.
- **Toggle off.** `Toggle task anatomy marks` restores native Markdown.
- **Plugins off.** A note bullet is an ordinary Markdown list item; managed
  rows show their source emoji and a native dot.
- **Unrecognized rows.** A row the classifier does not know keeps the
  native dot, so the gutter stays truthful.

## Vectors

`tests/fixtures/task_anatomy/vectors.json` (`TA1`–`TA44`) is the
authoritative role-model contract. bob-cli owns the file; plugins copy it
byte for byte. A Rust test runs every case. Cases cover the screenshot
task, every role in the table above, nested `#task` boundaries, fences,
quotes, frontmatter, CRLF, mixed indentation, done and cancelled owners,
answers, warnings, and their near misses, and the note-home edges (`^prj` `## Notes`, drifted top-level notes, Event
Task description bullets).
