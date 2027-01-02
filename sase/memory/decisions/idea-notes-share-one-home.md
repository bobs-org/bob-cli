---
keyword: Idea Notes Share One Home
summary: >-
  An area or project note and its paired idea note share one home: reading follows the
  idea note's parent link, a background pass moves parked tasks from current state when
  both links agree, due tasks wait until answered or midnight, and project blocking,
  cancel, counts, block IDs, and capture lookup span the pair.
aliases:
  - idea notes
  - parked tasks note
  - one-home pair
metadata:
  status: accepted
  decided: 2026-12-31
---

**Applies to.** `bob-cli` (`idea_notes`, capture, project blocking and lifecycle, task
moves/merges/IDs, `bob tick`, typed settings), `bob-plugins` (project rules, labels and
pickers, Area/Project/Idea Cards, settings editor), Bob Mac Capture (through bob's
capture and picker JSON), and the vault.

**Claim.**

1. **One home across two notes.** An area or project note (the owner) may opt into a
   companion [[glossary:idea-note]] with one frontmatter wikilink
   (`idea_note: "[[<name>]]"`), paired with `type: "[[idea_note]]"` and
   `parent: "[[<owner>]]"` on the idea note. The idea note is storage, never a home: its
   tasks take home, area, [[glossary:root-parent]], clock (`offclock`,
   `offclock_types`), [[glossary:task-type]], Stats, and `task_refresh` from the owner.
   The Ready cap stays per-file on the owner's main note
   ([[decisions:note-ready-cap-counts-the-lane]]), and lane grouping and `done/`
   archiving continue to skip idea notes ([[decisions:lane-sections-follow-the-lanes]]).
2. **Asymmetric trust keeps half-broken pairs harmless.** Readers derive ownership in
   one step from the idea note's `parent:`, so deleting `idea_note:` never orphans
   tasks. Going from owner to idea note follows `idea_note:` directly with no vault scan
   ([[decisions:capture-keystrokes-have-latency-budgets]]) and accepts only a target
   typed `idea_note` that points back. Moving requires a sound two-way pair.
3. **Project rules span the pair.** A project's residents include open tasks in its
   paired idea note: project blocking tags and recovers them, `^prj` cannot depend on
   its own parked task, project cancel and reopen cascade across both notes, open-task
   counts and the non-empty check cover both notes, and successor and keep-moving offers
   span the pair.
4. **Shared identity and owner-routed writes.** Both notes share one case-insensitive
   block-ID space so a move across the pair never renames an ID. `@owner+id` and
   `owner:id` resolve across both notes (refusing an ID present in both); pickers and
   walks list parked tasks under the owner as `owner › ideas`. Capturing new content
   into an idea note, `bob task move`, and `bob ref reparent` into an idea note are
   refused and point to the owner.
5. **One background pass places tasks by current state.** `bob ideas sync` (run every
   15 minutes by `bob tick` with `--settle 10m` on the single moving machine, following
   [[decisions:servers-queue-note-writes]]) is the only automatic mover; interactive
   gestures never move tasks during review
   ([[decisions:walk-landings-take-half-a-second]]). First match wins for each top-level
   task (moved whole): (a) `^prj`, recurring, `#agent`, and `#ref` tasks stay in the
   main note (preserving [[decisions:reference-parent-is-projected-eagerly]]); (b)
   Blocked with one valid priority moves to the idea note; (c) already in the idea note,
   Ready, scheduled for today, and not stamped fresh today stays under `Due today` until
   answered or the day ends (`due_tasks = wait`); (d) everything else, closed and
   canceled tasks included, goes home. The mover reads status and never writes it
   ([[decisions:task-status-is-derived]], [[decisions:task-lanes-are-sticky]]), writes
   destinations before deleting sources so interrupted runs finish safely, and halts
   above its 25-move brake unless overridden or run through `enable`/`disable`.
6. **Thin, honest UI surfaces.** Area and Project Cards show one Ideas row backed by
   Obsidian's Tasks data (never spawning `bob`, never showing zeros before Tasks loads),
   the idea note gets a small `IDEAS` card, and the `=` settings editor exposes
   `idea_note` through `bob ideas enable`/`disable` with a preview
   ([[decisions:card-editors-cover-authored-type-fields]],
   [[decisions:mac-capture-is-a-thin-client]]).

Contract details, reason codes, JSON schemas, and commands live in `docs/idea-notes.md`.

**Why.** Large notes accumulated dozens of parked tasks (`sase.md` held 88 in 112 KB and
`bob.md` held 73 in 84 KB, while the next largest notes held 19–26), burying live work
and slowing editor passes. Moving parked tasks out halved those notes (rehearsal:
`sase.md` 1,218 to 629 lines, `bob.md` 943 to 334 lines) and cut real Obsidian typing,
indexing, and Alt+P latencies (`sase`: typing 119 to 78 ms, indexed 370 to 272 ms,
Alt+P 315 to 228 ms; `bob`: typing 99 to 71 ms, indexed 318 to 253 ms, Alt+P 280 to
221 ms), whereas earlier archiving of closed tasks saved far less. Treating the pair as
one home before moving anything keeps blocking, cancel, counts, pickers, links, and
capture truthful without making the user track which file currently holds a task.

Rejected alternatives:

- **Move on the keypress (priority roll or unblock).** The plugin mover reads every note
  in the vault (~10,000 files) per move, breaking the half-second review walk budget and
  one-step undo, and gesture-based moves would miss hand edits, synced edits, and future
  writers.
- **Send due tasks home immediately (`due_tasks = go_home`).** Replaying 1,643 `sase.md`
  and 2,235 `bob.md` commits produced ~611 moves and ~603 cross-note link rewrites vs
  ~116 moves and ~109 rewrites when waiting on the due day, because 256 of 288 trips
  home ended with the task parked again within three days.
- **Skip P1 tasks by default.** Waiting on the due day removes more churn while still
  emptying the main note.
- **Reuse a `[[notebook]]` (like the old `sase_ideas.md`) or place idea notes in a
  subfolder (`ideas/`, `later/`).** Notebooks never hold `#task` checkboxes
  ([[decisions:notebook-routes-write-notes]]), so the old `sase_ideas` notebook is
  renamed in Obsidian first (`old_notebook = rename`); a subfolder would let a stray
  `@sase_ideas` capture create a second top-level file.
- **Move reading (`#ref`), `#agent`, recurring, or `^prj` tasks.** Other contracts
  depend on their residence — notably, a reference note's `parent:` must match its
  reading task's note ([[decisions:reference-parent-is-projected-eagerly]]).
- **Speed up the editor, archive sooner, or fold Blocked instead.** Optimizing the settle
  and anatomy passes helped (30.7 to 15.4 ms on `sase`), but left the main note crowded
  and growing with every roll's log entry.

**Cost.** Tasks lag 15–25 minutes behind a priority or unblock change until the
10-minute settle window and 15-minute `bob tick` pass run (unless `bob ideas sync` runs
by hand). Each move rewrites links in other notes, and a task returning home lands under
`## Tasks` without restoring its prior subheading. Ownership lookup must stay aligned
across Rust (`src/native/idea_notes/`) and the `bob-plugins` JavaScript twin via shared
conformance vectors (`tests/fixtures/idea_notes/vectors.json`). Because vault sync
merges per file ([[decisions:sync-merges-task-blocks]]), a server edit arriving after
the moving machine relocated a task leaves the edited old copy beside the moved one
(`in_both_notes` in `bob ideas check` and an open conflict in `bob conflicts`) for
manual reconciliation; nothing is lost. Whole-vault commands (`bob plan`, `bob walks`,
`bob freshness list`, `bob task reconcile`) gain no speed from splitting.

**Reopens when.** Bryan wants `#ref`, `#agent`, or recurring tasks parked too;
cross-note sync merge should apply a concurrent edit to the partner note instead of
opening a conflict; a note needs multiple idea notes or a per-priority threshold; a
returning task must restore its previous section heading; or background lag proves
disruptive once interactive moves fit the review budget.

**Evidence.** `plan:202612/idea_notes.md` (with reviewer decisions `due_tasks = wait`,
`no_gain = carry_on`, `old_notebook = rename`, `idea_note_strand = yes`,
`related_memory = yes`), `plan:202612/idea_notes_locate.md`,
`plan:202701/idea_notes_mover.md`;
`research:202612/idea_notes_for_parked_tasks/idea_notes_for_parked_tasks__final.md`;
`docs/idea-notes.md`, `docs/guides/keep-parked-tasks-in-an-idea-note.md`,
`tests/fixtures/idea_notes/vectors.json`, `src/native/idea_notes/`; epic bead
`bob-cli-1bq.1` (sponsoring bead `bob-cli-1bq`); bob-cli `7211db531` (pair),
`a65784419` (blocking), `bef91be7e` (locate), `ac3f16561` (gates), `65532f75f`
(lifecycle), `3d9c40b61` (pickers), `5bdc7df5e` (mover), `43b3eedd9` (enable/tick),
`4ae435d30` (settings), `35b77aca5` (drills/guide); bob-plugins `42f138cd`
(profile/settle), `ad97b492` (project rules), `d5729b69` (labels/settings reader),
`3ca3b662` (card row and idea card), `9e2d4476` (settings editor), `2bf13175`
(post-landing profile).

Extends [[decisions:projects-block-from-prj-line]],
[[decisions:subprojects-inherit-project-blocking]], and
[[decisions:project-cancel-takes-its-work]] across a paired idea note without changing
their rules for single-note projects.
