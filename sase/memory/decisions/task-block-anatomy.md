---
keyword: A Task Block Has One Anatomy, And Only Notes Wear The Dot
aliases:
  - task anatomy
  - task block anatomy
  - six zones
  - dot means note
summary:
  "Every list line under a #task has one bob-classified role from a closed set (subtask,
  req, drawer, managed link, wire, log, note); direct children sit in six writer zones;
  notes have one home per task shape; and only note bullets wear Obsidian's default dot."
metadata:
  status: superseded-in-part
  decided: 2026-12-01
  superseded_by:
    - decisions:task-owned-sase-blocks
    - decisions:agent-log-keeps-earlier-runs
---

**Applies to.** bob-cli, bob-plugins, Bob Mac Capture, and the vault.

**Claim.** A task block is a `#task` line and every list line beneath it down to the
next task boundary. Each list line has exactly one role, decided once by bob's
classifier (`src/native/task_anatomy.rs` over `task_children`, `task_reqs`, and the
drawer recognizer) and copied by every plugin reader through shared vectors. The roles
are closed:

1. **Subtask** — a nested `#task` checkbox; it carries its own lane, freshness, and ID
   and starts a fresh block.
2. **Requirement** — any other checkbox child of the task or of a req, at any depth; met
   or moot with its owner, never ticked
   ([[decisions:task-reqs-are-met-with-their-task]]).
3. **Drawer** — a direct child whose whole title is bold; it holds notes, keeps its name
   verbatim, and is identified case-folded ([[decisions:drawers-keep-their-names]]).
4. **Managed link line** — one line per kind, never a list of bullets: the authored
   `⛓️ DEPENDS ON:`, which is the dependency source of truth
   ([[decisions:task-deps-are-depends-on-links]]), and `🪢 LINKS:`; their generated
   mirrors `🧱 BLOCKS:` and `🪢 LINKED FROM:`; frozen `🧱 MOVED:`; legacy
   `🧩 Sub-projects:`.
5. **Gmail wire** — a direct link-only bullet to a saved mail note; it watches the
   thread and must stay a direct child
   ([[decisions:gmail-reply-wait-is-a-tagged-hold]]).
6. **Managed log** — a Cancel, Schedule, Work, Rotten, or Reopen header and every row
   beneath it: append-only, newest-first, minute-stamped history that moves byte for
   byte ([[decisions:task-log-entries-are-stamped-at-write]],
   [[decisions:rotten-keeps-are-logged]]).
7. **Note bullet** — everything else: authored prose ([[glossary:note-bullet]]). A
   checkbox inside note content or a drawer is a plain checklist, never a req.

The registry is closed: an unrecognized row is a note, and a new managed row needs a
registry entry, shared vectors, and a mark before any writer emits it.

Direct children sit in six zones: Cancel Log; managed links, Depends-On first;
requirements, each with its whole subtree; authored rows (notes, wires, subtasks);
drawers, Notes first; logs. Zone order is a writer rule plus `bob task tidy`, never a
validity rule, and authored order inside a zone survives. Notes have one home per task
shape: loose under a task with no reqs (implicitly its Notes); a `- **Notes**` drawer
born with its first note once the task owns a req; the project note's `## Notes` section
for a `^prj` task. A req's own notes stay under the req.

Every surface speaks this anatomy. Capture bullets mirror the block they write
([[decisions:capture-bullets-mirror-the-task-block]],
[[decisions:existing-task-links-carry-notes]]); a notebook body is note bullets
([[decisions:notebook-routes-write-notes]]); promotion maps the block one level out
(outer reqs become `## Tasks` rows, drawers H2 sections, notes `## Notes`) and reversal
restores it; split, merge, move, and promotion carry notes and logs byte for byte.

The display grammar is identity by shape, state by fill and ink: a checkbox for a
subtask, a diamond for a requirement, a tray for a drawer, a monochrome stroke glyph for
each managed link line, wire, and log header (its emoji translated into the same stroke
family and hidden at rest), one faint timeline tick for every log row, and Obsidian's
default dot for note bullets only. Marks are display-only: bytes never change, the caret
line shows source, unrecognized rows keep the dot, plugins-off is plain Markdown, and
clients draw from bob's classification, never from bytes
([[decisions:mac-capture-is-a-thin-client]]).

**Why.** In December 2026 about 86% of the dotted rows under live tasks were not notes
(log rows, log headers, managed link lines), so the dot meant "some line" and history
drowned prose, though `docs/task-requirements.md` §4 already promised "a dot for a
note". Split-brain readers had corrupted blocks: tidy filed Gmail's REOPEN LOG and the
thread-watch wire into Notes because the classifier did not know them (`bob-cli-rt`,
`bob-cli-sn`). One Rust authority whose vectors every plugin twin copies is the cure.
The zones and note homes already held on disk: tidy found 0 repairs across 609 open
tasks on 2026-12-01.

**Rejected alternatives.**

- **Dots on managed rows (the status quo).** The dot carried no information.
- **The raw emoji promoted into the marker slot.** Multicolor bitmaps shout over the
  stroke marks and cannot follow themes or forced colors.
- **Hiding the dot with no replacement.** Emoji-less legacy headers go bare and the text
  column misaligns.
- **Callout, card, or container wrappers; zone washes, rails, or brackets.** They
  rewrite bytes or fight the outliner and caret reveal.
- **Per-renderer pattern matching.** It drifts; REOPEN LOG proved it.
- **A Notes header on every task.** Drawers would stop being nonempty by construction.
- **Repair-colored marks on a drifted top-level note.** Placement is a tidy rule, not a
  typing-time nag.
- **Per-entry icons inside logs.** The header names the log; rows need the quietest
  mark.
- **Every link-only bullet as a note.** Tidy would scoop the Gmail wire and silently end
  its watch.

**Cost.** A glyph library and emoji-suppression decorations to maintain in Live Preview
and Reading view; every new child kind needs a registry entry, vectors in Rust and each
plugin twin, and a glyph before a writer emits it; plugins-off, GitHub, and mobile still
show plain dots and emoji.

**Reopens when.** A new managed row cannot fit the role model; Bryan wants notes
interleaved beside reqs on req-owning tasks; Obsidian's list-marker DOM stops being
stylable; or daily use shows the glyphs too loud or too quiet to earn their keep.

**Evidence.** `research:202612/task_anatomy_marks/task_anatomy_marks.md`;
`plan:202612/task_anatomy_marks.md`; bob-cli `ca6cc4f1` (classifier-gaps), `48f51a6b`
(anatomy-contract) commits; bob-plugins `6ed82c08` (classifier-twins), `c239fe98`
(anatomy-forest), `b3c3bfc3` (log-marks), `38f5880c` (link-marks) commits;
`docs/task-anatomy.md`; `docs/task-requirements.md` §3–§4;
`tests/fixtures/task_anatomy/vectors.json`; beads `bob-cli-rt`, `bob-cli-sn`.

Superseded in part by [[decisions:task-owned-sase-blocks]]: direct children now sit in seven writer zones, with a task's single direct SASE block in Zone 3 between managed links and requirements; the roles, note homes, and dot rule otherwise stand.

Superseded in part by [[decisions:agent-log-keeps-earlier-runs]]: the closed set of managed logs gains a sixth kind, the Agent Log (`🤖 **AGENT LOG**`), sitting last in Zone 8; the remaining roles, note homes, and dot rule stand.
