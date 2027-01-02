---
web: true
description:
  Accepted architecture and policy decisions for bob-cli, bob-plugins, Bob Mac Capture,
  and the Bob vault — the choice, its rejected alternatives, and what would reopen it.
roster: list
roster_label: DECISIONS
strand_noun: decision
roster_loading: on_demand
roster_read_when:
  - "before writing or revising a SASE plan (any agent using `/sase_plan`); cite each
    decision that governs the plan as `decisions:<keyword>`"
  - "when performing research, to find decisions related to the question before
    recommending anything"
  - "before changing governed behavior when no plan cites the decision: capture,
    walk/review, tasks/lanes/decay, gcal/meetings, refs, themes/relations, releases,
    or Mac Capture"
---

# Decisions

Accepted architecture and policy decisions spanning bob-cli, bob-plugins, Bob Mac
Capture, and the Bob vault. Records are rules once read: before writing or revising a
SASE plan, read the roster with `sase memory read roster:decisions -r "<why>"` and cite
each governing decision as `decisions:<keyword>`; before changing governed behavior
directly — capture, walk/review, tasks/lanes/decay, gcal/meetings, refs,
themes/relations, releases, or Mac Capture — consult the roster first when no plan
cites the decision. Each record states where it applies, the claim, why it beat the
credible alternatives, what it costs, and what would reopen it. A record is not a
design doc, runbook, command contract, or keymap — those live in `docs/` and each
repo's README. Records cite checkable evidence (a commit, doc, plan, or research ref);
when no source records the reason, ask Bryan rather than infer one. A record is
immutable once accepted: if course changes, write a new record and mark the old one
with `metadata.status` plus `superseded_by` and a `[[...]]` back-link, never edited in
place.

<!-- sase:strands -->

1. **#now Is A User-Owned Weekly Bet, Never A Status** (`now-tag-is-user-owned`)
   - _[superseded by `task-lanes-are-sticky`, `today-is-read-from-the-ledger`]_ Only
     Bryan's explicit gestures add or remove #now; no automation infers, adds, or strips
     it. It never changes task status or feeds Next, and it stays a tag, never an inline
     field.
2. **A Jump Successor Lands Last And Parks The Walk** (`successor-jump-parks-the-walk`)
   - Ctrl+J pins at most one successor offer per card. After every write lands, Bob
     focuses that task; a pinned close from a ]s landing parks the walk at the closed
     row's neighbour instead of advancing.
3. **A Notebook Route Writes Notes; `@@` Stays Draft-Wide**
   (`notebook-routes-write-notes`) - Notebooks hold only note bullets; on a notebook
   route the existing `@nb` forms write notes, `@@` stays draft-wide, `@parent^id@ %n`
   creates a notebook, and bob owns each `## Notebooks` catalog's content.
4. **A Pomodoro Theme Is One Name Component** (`pomodoro-theme-is-one-component`)
   - A theme is one + component of a Pomodoro's — NAME tail, keyed by
     normalize_component, with the catalog derived from canonical daily notes.
5. **A Reference's Parent Is Projected Eagerly From Its Reading Task**
   (`reference-parent-is-projected-eagerly`) - A v2 reference lives where its reading
   task lives: every Bob writer that moves the reading task updates the task, the
   managed embed, and frontmatter parent: in one write batch; reference-side parent
   changes go through bob ref reparent, and the scan is a loud backstop.
6. **A Task Block Has One Anatomy, And Only Notes Wear The Dot** (`task-block-anatomy`)
   - _[partly superseded by `decisions:task-owned-sase-blocks`,
     `decisions:agent-log-keeps-earlier-runs`]_ Every list line under a #task has one
     bob-classified role from a closed set (subtask, req, drawer, managed link, wire,
     log, note); direct children sit in six writer zones; notes have one home per task
     shape; and only note bullets wear Obsidian's default dot.
7. **A Task Move Never Advances The Walk** (`task-move-never-advances-the-walk`)
   - Ctrl+Shift+M never advances the ]s walk, even from a landed row: it follows the
     moved task to its destination note and parks the walk, so the next ]s / [s resumes
     at the moved row's walk neighbour.
8. **A Task Owns At Most One SASE Block, In Zone 3** (`task-owned-sase-blocks`)
   - _[partly superseded by `decisions:machine-owns-agent-request`,
     `decisions:questions-file-before-done`, `decisions:agent-log-keeps-earlier-runs`]_
     Direct children sit in seven writer zones, with a task's single direct SASE recipe
     fence in Zone 3 between managed links and requirements; writers emit a bare
     tab-indented `sase` fence, and signed agents cannot edit it.
9. **A Took Record Carries Only The Closed Task's Links**
   (`took-record-carries-only-closed-task-links`) - A `-T/--took` record writes a fresh
   closed Pomodoro holding only the closed task's dedicated link and child notes,
   leaving sibling links, prose, and the placeholder intact unless emptied.
10. **Active Task Statuses Are Derived, Not Authored** (`task-status-is-derived`)
    - _[partly superseded by `task-lanes-are-sticky`, `task-deps-are-depends-on-links`,
      `projects-block-from-prj-line`]_ Today's Pomodoro ledger drives Next and In
      Progress; open dependencies and future scheduled dates drive Blocked. bob
      task-status-hooks reconciles them, so writers change those inputs, never just the
      checkbox.
11. **Adds To Today Leave In Any Order** (`adds-to-today-leave-in-any-order`)
    - bob capture-split lets a capture that only adds its own task, link, or note to
      today's note leave before another one that only adds; it refuses when either may
      change a session, a link, or a linked task, or when a later item can tell the
      order.
12. **Agent Log Keeps Earlier Runs** (`agent-log-keeps-earlier-runs`)
    - A task keeps one live SASE block and any number of logged earlier runs in its
      Agent Log; a logged run counts only when log and agent note name each other, and
      the next run waits for the owning machine's settled stamp.
13. **Agent Tasks Land In Today** (`agent-tasks-land-in-today`)
    - Bob links an agent's task into today when `#agent` is added and again at pickup,
      at most once a day; Capture adds `#agent` only to a task with a block ID outside
      the inboxes.
14. **Agent Walk Counts Waiting Tasks** (`agent-walk-counts-waiting-tasks`)
    - The `a` count is the open tasks whose agent waits on Bryan, exactly the stops `]a`
      makes; both clients read one rule and the walk only moves the cursor.
15. **Agents Wait On Their Tag** (`agents-wait-on-their-tag`)
    - A task that waits for another keeps its unclaimed `#agent` tag, with no agent
      behind it, and only bob-cli says when it may start.
16. **Album Choice Field Rules** (`album-choice-field-rules`)
    - Single-value Choices entries materialize rules set/require and always_sets into
      record YAML; capture fills omitted targets and updates cascade or lock them.
17. **Album Choices Carry Descriptions** (`album-choices-carry-descriptions`)
    - _[partly superseded by `decisions:album-fields-carry-descriptions`]_ Album choices
      carry definitions; missing legacy descriptions remain warnings.
18. **Album Editor Reorders Stay Among Siblings Structure Changes Are Explicit**
    (`album-editor-reorders-stay-among-siblings-structure-changes-are-explicit`) -
    Reordering stays within sibling groups; changing a parent is explicit.
19. **Album Fields Carry Descriptions** (`album-fields-carry-descriptions`)
    - Every album field carries a description; legacy gaps warn without holding the
      album.
20. **Album Subtracks Nest By Choice Parent** (`album-subtracks-nest-by-choice-parent`)
    - Choice parents define one recursive outline shared by tracks, record order,
      indexes, and PDF editions.
21. **Album Tracks Are Stored Projections** (`album-tracks-are-stored-projections`)
    - Stored, Bob-owned, read-only album projections have one writer: bob albums sync.
22. **Alt+N Answers From Due Rows** (`alt-n-answers-from-due-rows`)
    - Alt+N answers from the ]s landing or from any due walk row (same note and line
      text in the pre-write queue), advancing once to that row's walk successor;
      PRE/POST and RECURRING still stay, and every other answer key stays landing-gated.
23. **An Empty Capture Draft Shows Today's Ledger Agenda**
    (`idle-capture-shows-ledger-agenda`) - _[partly superseded by
    `decisions:idle-capture-mirrors-walk-attention`,
    `decisions:idle-capture-shows-day-ribbon`]_ An empty capture draft shows bob's
    `capture-pomodoros --tasks` agenda (Now, Next, Later), cached in app memory and
    revalidated on filtered vault events and show; folds go farthest-first (logs,
    one-line, one-row, name strip) below a fixed eye line; the app never reads the
    vault.
24. **Answering A Walk Landing Advances The Walk** (`answering-advances-the-walk`)
    - _[partly superseded by `task-move-never-advances-the-walk`,
      `alt-n-answers-from-due-rows`, `ctrl-enter-leaves-pre`,
      `successor-jump-parks-the-walk`]_ A gesture that started on the row ]s just landed
      on, and whose committed write takes that row out of today's walk, advances the
      walk exactly once to the next remaining review item: Ctrl+Enter close, Ctrl+Alt+F,
      Alt+N, the Ctrl+Shift+Enter link, a resolving Task Card commit, and Ctrl+Shift+M.
      Alt+F is the one stay answer; Ctrl+Enter never crosses the PRE/POST boundary; a
      short gesture lock swallows double presses; every walk landing records a <C-o>
      jump.
25. **Areas Hang From The Vault Root** (`areas-hang-from-the-vault-root`)
    - _[partly superseded by `decisions:vault-root-file-is-configured`]_ The top-level
      areas take `parent: "[[root]]"`; the exact path root.md is the area-graph sentinel
      and hosts the bob-owned root `## Areas` catalog, and area.md is only the Area type
      note.
26. **Awaiting A Gmail Reply Is A Tagged Schedule Hold**
    (`gmail-reply-wait-is-a-tagged-hold`) - A watched Gmail send holds its open tasks
    with exact #awaiting_reply plus one scheduled nudge date; a reply or bounce lifts
    that hold, and an eligible Ready row resurfaces through [unblocked::] after the hold
    date is gone.
27. **Bank Hub Is Path Canonical Never Area** (`bank-hub-is-path-canonical-never-area`)
    - The untyped, taskless bank.md hub is identified by path and excluded from the Area
      graph.
28. **Bare Start Fits Before Next Event** (`bare-start-fits-before-next-event`)
    - An uncounted fresh start fits before the next event when its default 25 minutes
      would run into it.
29. **Bob Cli Releases Ride A Daily Train** (`bob-cli-releases-ride-a-daily-train`)
    - _[partly superseded by `release-bumps-merge-back`, `mac-bob-comes-from-ci-builds`
      ]_ bob-cli ships only through the scheduled release train, at most one version per
      New York day after full CI on the exact SHA, with no release PR; agents never edit
      the Cargo.toml version or CHANGELOG.md and mark CLI or JSON contract breaks with
      !.
30. **Bob Gcal Is Read Only And Proposes Once**
    (`bob-gcal-is-read-only-and-proposes-once`) - _[partly superseded by
    `decisions:gcal-root-follows-google-until-edited`,
    `decisions:meet-filing-follows-google-until-edited`,
    `decisions:gcal-force-resets-the-day`]_ Google Calendar stays read-only; Bob writes
    each row and link once, updates only untouched Google spans, tombstones deletions,
    and cancels only untouched tasks.
31. **Bob Mac Capture Is A Thin Client Of bob** (`mac-capture-is-a-thin-client`)
    - _[partly superseded by `decisions:one-item-leaves-through-bobs-split`]_ Bob Mac
      Capture never parses capture grammar, computes previews, or writes the vault; it
      runs bob, renders the spans, candidates, and previews bob returns, and submits
      each draft as one bob capture call.
32. **Bob Owns Recurring Occurrence Spawn** (`bob-owns-recurring-occurrence-spawn`)
    - Bob's managed close paths own recurring occurrence spawn, carry each eligible
      recipe, retain the closed occurrence's record, and chain selected occurrences.
33. **Bob Reads Capacity From The Gateway** (`bob-reads-capacity-from-the-gateway`)
    - _[partly superseded by `decisions:capacity-days-are-measured-by-sase`]_ bob reads
      each machine's SASE gateway route `GET /api/v1/capacity`; SASE alone decides what
      capacity means, and one allowed Tailscale login opens only that route.
34. **Books Are Read Chapter By Chapter In A Book Project**
    (`books-are-read-chapter-by-chapter`) - A books reference is read through one
    book_<id> project whose ^prj is its only reading task, with one chained #chapter
    task per readable unit; the reference note's Chapters catalog is a stored projection
    with painted state, and finishing is explicit.
35. **Buffer Reasons Ride The Description Bullets**
    (`buffer-reasons-ride-description-bullets`) - A -N reason / +M reason line sets that
    side's buffer and writes one labelled reason bullet at the top of the Google-owned
    description block.
36. **Cabinets Absorb Catalogs At Render Time**
    (`cabinets-absorb-catalogs-at-render-time`) - Property-card cabinets render
    bob-owned catalogs at render time: the stored callouts stay byte-for-byte bob's, and
    nothing hides without a working cabinet.
37. **Calendar Events Are Daily Note Event Tasks**
    (`calendar-events-are-daily-note-event-tasks`) - _[partly superseded by
    `decisions:synced-meetings-link-by-phase`]_ Synced calendar events live in their
    daily note's Events section with root attribution and one appended MEET.
38. **Capacity Days Are Measured By SASE** (`capacity-days-are-measured-by-sase`)
    - Each machine's SASE measures its own capacity days and the gateway serves them;
      bob combines the machines, notes store a percent and never units, and a day
      without every always-on machine stays blank.
39. **Capacity Glance Shows Room** (`capacity-glance-shows-room`)
    - _[partly superseded by `decisions:capacity-stays-out-of-the-footer`,
      `decisions:capacity-pacing-picks-at-capture`]_ A machine's glance number is how
      many default agents it could start now, not its usage; a reading that cannot be
      trusted shows `–` or `!`, never room and never zero.
40. **Capacity Pacing Picks At Capture** (`capacity-pacing-picks-at-capture`)
    - _[partly superseded by `waiting-agents-pick-late`]_ For `%sase:auto`, bob picks
      the machine once, when the capture is saved, and writes its real name; room comes
      before percentage free, and the queue counts only when all are full.
41. **Capacity Stays Out Of The Obsidian Footer** (`capacity-stays-out-of-the-footer`)
    - Obsidian's status bar shows no machine capacity; Bob Mac Capture's menu bar item
      is the one that is always visible, and Obsidian shows room only where a machine is
      chosen.
42. **Capture Bullets Mirror The Task Block** (`capture-bullets-mirror-the-task-block`)
    - _[partly superseded by `decisions:task-reqs-are-met-with-their-task`,
      `decisions:existing-task-links-carry-notes`, `decisions:drawers-keep-their-names`,
      `decisions:capture-clip-is-line-owned`,
      `decisions:capture-notes-nest-at-any-depth`]_ A first-level capture bullet is its
      task's child: ALL-CAPS with notes is a drawer, a leading # names one, and
      note-less @file+id files each bullet as a note.
43. **Capture Clip Lands On The Line It Is Typed On** (`capture-clip-is-line-owned`)
    - _[partly superseded by `decisions:capture-clip-modifiers-say-file-and-now`]_ `%c`
      files the clipboard beneath the line it is typed on, a bullet holding only `%c` is
      a slot the clip lines replace, and lines that write nothing refuse alike on every
      surface.
44. **Capture Clip Modifiers Say File And Now**
    (`capture-clip-modifiers-say-file-and-now`) - `!` files the clipboard text as a
    linked note and `*` reads the clipboard while you type: bullets when they capture
    exactly what `%c` would, otherwise a saved clip that never falls back to a live
    read.
45. **Capture Edits A Task's SASE Block Through An Explicit Plus Target**
    (`capture-edits-sase-blocks`) - _[partly superseded by
    `decisions:machine-owns-agent-request`, `decisions:capture-notes-carry-task-edits`,
    `decisions:agent-tasks-land-in-today`]_ A marker-only `@route+id` item may set,
    replace, or clear the task's SASE block, optionally arming `#agent` with `%o:agent`;
    grammar 52.
46. **Capture Expands Unique Type Prefixes** (`capture-expands-unique-type-prefixes`)
    - _[partly superseded by `decisions:capture-type-expansion-types-the-lead`,
      `decisions:type-accelerators-claim-one-letter`,
      `decisions:route-scopes-expand-unique-word-boundary-matches`,
      `decisions:task-tags-expand-unique-matches`]_ Bob may auto-apply only a visible,
      parser-safe unique prefix of one configured type; the Mac applies that proposal
      after one typed character.
47. **Capture Keystrokes Have Latency Budgets**
    (`capture-keystrokes-have-latency-budgets`) - Every capture-panel keystroke lane has
    a frozen Mac p95 budget; nothing per keystroke scales with the vault or with tasks
    times lines, caches are patched never deleted, the panel holds never blanks, and
    every capture change states its lane cost with bench before and after.
48. **Capture Links A Dependency-Blocked Task By Dropping Its Prerequisites**
    (`capture-link-drops-blocking-deps`) - Typing an existing-task capture link on a
    task Blocked only by its own open prerequisites drops those links and then performs
    the gesture; plugins keep today's consumption.
49. **Capture Notes Carry Task Edits** (`capture-notes-carry-task-edits`)
    - _[partly superseded by `decisions:agent-tasks-land-in-today`]_ One `@route+id`
      item may tag a task or edit its recipe and file notes for it, writing exactly what
      two items would or nothing; grammar 59.
50. **Capture Notes Nest At Any Depth** (`capture-notes-nest-at-any-depth`)
    - A capture bullet may sit at most one level below the bullet above it, at any
      depth, wherever capture files notes; hosts that give levels a meaning keep their
      own depth.
51. **Capture Panel Leans Toward Obsidian's Task Marks**
    (`capture-leans-toward-obsidian-marks`) - Daily Task Link marks in Obsidian default
    to appearing in Bob Mac Capture too, computed by Bob in `marks` in the same order
    and shape unless `catalog.json` records a surface exception.
52. **Capture Percent O Tags Tasks** (`capture-percent-o-tags-tasks`)
    - _[partly superseded by `decisions:capture-tags-existing-tasks`]_ One line-owned
      `%o:<tag>` directive writes tags from one closed, ordered catalog onto new tasks
      in typed order; the five reserved built-ins always parse, and bare `%o` and `%a`
      retire with rewrites (grammar 50).
53. **Capture Percent O Writes Off** (`capture-percent-o-writes-off`)
    - _[partly superseded by `decisions:capture-percent-o-tags-tasks`,
      `decisions:capture-tags-existing-tasks`]_ %o writes canonical #off onto the new
      task its line creates.
54. **Capture Reserves Clock Tags** (`capture-reserves-clock-tags`)
    - _[partly superseded by `decisions:capture-percent-o-writes-off`]_ Free clock tags
      at capture item edges are task tags, not types.
55. **Capture Sigils Say Where What How** (`capture-sigils-say-where-what-how`)
    - _[partly superseded by `decisions:capture-reserves-clock-tags`,
      `decisions:capture-bullets-mirror-the-task-block`,
      `decisions:notebook-routes-write-notes`,
      `decisions:capture-task-directives-are-line-owned`,
      `decisions:capture-clip-is-line-owned`]_ '@' says where, glued '#' names a place
      and free '#' a type, '%' says how.
56. **Capture Star Blocks Existing Tasks** (`capture-star-blocks-existing-tasks`)
    - Capture `*` makes the new task a prerequisite of an existing task.
57. **Capture Tags Existing Tasks** (`capture-tags-existing-tasks`)
    - _[partly superseded by `decisions:capture-edits-sase-blocks`,
      `decisions:capture-notes-carry-task-edits`, `decisions:agent-tasks-land-in-today`
      ]_ `%o:<tag>` may add tags to one open task through an explicit marker-only
      `@route+id` target; group conflicts refuse instead of replacing stored tags.
58. **Capture Task Directives Are Line-Owned**
    (`capture-task-directives-are-line-owned`) - Schedule, snooze, and priority are
    line-owned `%s` / `%z` / `%p` task directives at either line edge; trailing `s:` /
    `z:` / `$` (and `p:`) refuse with teaching rewrites, and out-of-range `$` stays
    prose.
59. **Capture Type Expansion Types The Lead** (`capture-type-expansion-types-the-lead`)
    - A unique-prefix type expansion applies Bob's lead immediately and keeps submit
      keys consumed while that lead remains untouched.
60. **Card Editors Cover Authored Type-Specific Fields**
    (`card-editors-cover-authored-type-fields`) - Every authored type-specific key of a
    property-card species is edited from that species' `=` editor through a typed bob
    op; derived, identity, and migration keys stay read-only; a new key ships with its
    editor or a filed deferral. Enforced by the coverage parity test.
61. **Close Selections List Explicitly** (`close-selections-list-explicitly`)
    - Any numeric close list selects explicit scope; Event Tasks keep clock outcomes.
62. **Closed-After Links Close the Waiting Task**
    (`closed-after-links-close-the-waiting-task`) - _[partly superseded by
    `decisions:question-reports-close-with-their-question`]_ Finishing a task in Bob
    also finishes every open task whose `closed after` links are now all met, unless
    closing it needs Bryan; agent reports for non-question tasks get that label by
    default.
63. **Closing A Planned Task Asks How Long It Took**
    (`closing-a-planned-task-asks-how-long-it-took`) - _[partly superseded by
    `decisions:took-card-opens-while-a-timer-runs`]_ Closing a non-exempt task linked
    under today's untimed Pomodoro placeholder with no running timer asks how long it
    took before writing; Enter records 5m, clean digits commit at once, 0 consumes
    without a session, Esc cancels, and Obsidian supports same-day take-back.
64. **Code Copy Reads bob's Render-Time Catalog**
    (`code-copy-reads-render-time-catalog`) - bob records code blocks and page anchors
    during PDF rendering, and serves the catalog through bob ref code; clients present
    those bytes and never extract code from the PDF text layer or re-parse Markdown at
    read time.
65. **Conflicts Stay Lit Until Answered** (`conflicts-stay-lit-until-answered`)
    - A change that sync set aside stays red in Obsidian and Mac Capture until Bryan
      answers it or the change is back; removing an unlinked task stays quiet, and
      agents cannot answer.
66. **Consumption Keeps Notes And Recorded Time**
    (`consumption-keeps-notes-and-recorded-time`) - Consuming Task Links keeps notes,
    removes only emptied entries, matches resolved identities, and retains closed
    recorded time.
67. **Ctrl+Enter Carries The Last PRE Chore Into The Next Group**
    (`ctrl-enter-leaves-pre`) - _[partly superseded by `successor-jump-parks-the-walk`]_
    On the last PRE row the walk landed on, Ctrl+Enter completes the chore and lands
    where ]s would. A short guard swallows a repeated rapid press. A wrap back to a
    skipped chore still stays, and lane rows still never step onto POST.
68. **Decay Decisions Are Available Immediately**
    (`decay-decisions-are-available-immediately`) - Gesture-triggered approved-decay
    cards are available as soon as compatible plugins are installed; there is no
    calendar gate, replacement date, or counting-only period.
69. **Decision Rules Are Read At Planning Time**
    (`decision-rules-are-read-at-planning-time`) - Decision records bind at planning
    time, not on every turn: planners read the decisions roster with
    `sase memory read roster:decisions` and cite governing records, researchers consult
    it before recommending, and unplanned changes in governed domains consult it first.
    The roster loads on demand so the 77-record catalog no longer rides along in every
    agent bundle.
70. **Demote Moves, Merge Retires** (`demote-moves-merge-retires`)
    - Demotion moves the task's words and IDs back to a requirement or note. Merging
      into a task leaves the IDs on the cancelled original.
71. **Double Hash Launches A Keep Note** (`double-hash-launches-a-keep-note`)
    - In a Keep note, `##` at a line's end or beside another `#word`, or the label `#`,
      asks for an agent; the first `#+name` splits task from recipe, label macros join
      the recipe, and an unclear `##` asks on the title.
72. **Drawers Keep Their Real Names** (`drawers-keep-their-names`)
    - Drawer titles stay verbatim in bold; ALL-CAPS is no longer structure.
73. **Duplicate Inserts A Checked Copy** (`duplicate-inserts-a-checked-copy`)
    - Mac Capture's Command-D shows the Go To task list (Command-X for closed) and
      inserts one copy that bob has checked; the rest of the draft never changes, and
      Similar tasks leaves the original out.
74. **Empty Gap Bullets Track Unnoted Gaps** (`empty-gap-bullets-track-unnoted-gaps`)
    - Bob stores childless pin-only bullets for settled noteworthy gaps without changing
      ledger-derived measures.
75. **Ended Off-Clock Events Settle Into Closed Sessions**
    (`ended-off-clock-events-settle`) - _[partly superseded by
    `decisions:settled-events-fill-their-buffers`]_ Reconcile settles ended off-clock
    Event Tasks left under an unstarted placeholder into closed sessions and completes
    their task rows.
76. **ended-synced-meetings-are-born-done** (`ended-synced-meetings-are-born-done`)
    - _[partly superseded by `decisions:meet-filing-follows-google-until-edited`]_ Event
      Tasks first synced after their buffered span ends are born `[x]` with the note-day
      completion date and a struck 🍅 link under their closed MEET.
77. **Event Buffers Widen The Occupied Span** (`event-buffers-widen-the-span`)
    - _[partly superseded by `decisions:buffer-reasons-ride-description-bullets`,
      `decisions:private-event-notes-beat-google-per-field`]_ The buffered span is what
      the event occupies; the meeting span is when the meeting happens.
78. **Event Task Links Close By The Clock** (`event-task-links-close-by-the-clock`)
    - Timed closes classify same-day Event Task links by meeting and session clocks;
      explicit picks win, except not-started events stay out of wildcard completion and
      parking.
79. **Existing Task Links Carry Notes** (`existing-task-links-carry-notes`)
    - Non-close existing-task links can also file authored child bullets as notes.
80. **Filing A Task Goes Through Bob** (`filing-a-task-goes-through-bob`)
    - _[partly superseded by `decisions:demote-moves-merge-retires`]_ On Ctrl+Shift+M a
      move stays in the plugin and is instant; every other destination goes through
      `bob task merge`. Filing parks the review, and new destinations rank after moves.
81. **Flagged Bank Rows Link To Flag Tasks** (`flagged-bank-rows-link-to-flag-tasks`)
    - Flagged bank rows carry bidirectional `[[<home>#^<id>|⚑]]` links to an ordinary
      unstamped NEW #task, with active flag status resolved at read time and zero
      rewrites back to bank/YYYY-MM.md.
82. **Fresh Confirms At Birth** (`fresh-confirms-at-birth`)
    - Capture `%f` stamps a new task fresh Next and `%f0` stamps it fresh Ready P0 at
      birth; both refuse other return answers, and derived Blocked wins with the stamp
      kept.
83. **Gap Fill Tokens Pin The Clock** (`gap-fill-tokens-pin-the-clock`)
    - _[partly superseded by `decisions:named-clock-pins-record-their-placeholder`]_
      Clock-pinned x= fill tokens identify a whole gap without renumbering.
84. **Gap Notes Are Pin Keyed Annotations** (`gap-notes-are-pin-keyed-annotations`)
    - _[partly superseded by `decisions:gap-notes-follow-their-stretch`,
      `decisions:empty-gap-bullets-track-unnoted-gaps`]_ Gap Notes store pin+phrase
      annotations, joined to ledger gaps at read time.
85. **Gap Notes Follow Their Stretch** (`gap-notes-follow-their-stretch`)
    - A Gap Note's time is where its stretch starts; covered pins follow the rest of
      their stretch.
86. **Gap Time Is Read From The Ledger** (`gap-time-is-read-from-the-ledger`)
    - _[partly superseded by `decisions:empty-gap-bullets-track-unnoted-gaps`]_ Bob
      computes span, tracked union, Gap Time, and coverage at read time.
87. **Gcal Force Resets The Day** (`gcal-force-resets-the-day`)
    - A replaced Events section holds; only an explicit forced sync restores that day's
      rows.
88. **Gcal Root Follows Google Until Edited** (`gcal-root-follows-google-until-edited`)
    - _[partly superseded by `decisions:private-event-notes-beat-google-per-field`]_ An
      Event Task's [root::] follows Google's chosen root until Bryan edits it; his edits
      always win and are reported once on conflict.
89. **Gmail Tasks Walk In Their Own Group** (`gmail-tasks-walk-in-their-own-group`)
    - _[partly superseded by `decisions:review-walks-in-its-own-group`]_ Due email tasks
      walk in GMAIL, after PRE and before NEW; the group only regroups, answers follow
      the row's base group, and the status-bar envelope stays as it was.
90. **Hidden Walk Marks Refresh On Show** (`hidden-walk-marks-refresh-on-show`)
    - Hidden-panel walk attention refresh is lazy — vault events while hidden only mark
      the marks dirty; the next show refreshes.
91. **Hiding A Theme Removes It From Recent Only** (`theme-hide-is-recent-only`)
    - Hiding a theme removes it from Recent suggestion rows only; today, Stats, colors,
      and typing the name stay unchanged, and using it never unhides it.
92. **Idea Notes Share One Home** (`idea-notes-share-one-home`)
    - An area or project note and its paired idea note share one home: reading follows
      the idea note's parent link, a background pass moves parked tasks from current
      state when both links agree, due tasks wait until answered or midnight, and
      project blocking, cancel, counts, block IDs, and capture lookup span the pair.
93. **Idle Capture Mirrors Walk Attention** (`idle-capture-mirrors-walk-attention`)
    - _[partly superseded by `decisions:review-attention-follows-the-walk`,
      `decisions:w-count-reads-lane-excess`,
      `decisions:hidden-walk-marks-refresh-on-show`,
      `decisions:today-walk-follows-the-badge`,
      `decisions:agent-walk-counts-waiting-tasks`]_ Today's Bob walk attention appears
      as s/w/b marks in the idle agenda title row, from an independent `bob walks`
      refresh lane.
94. **Idle Capture Shows The Day Ribbon** (`idle-capture-shows-day-ribbon`)
    - _[partly superseded by `decisions:start-now-shows-the-gap-it-brackets`]_ The empty
      capture panel paints Bob's live day ribbon from the agenda result.
95. **Interactive Note Surfaces Ask Before A Route Name Becomes Prose**
    (`interactive-note-surfaces-ask-before-a-route-name-becomes-prose`) - Interactive
    gcal note writes ask before a valid route name becomes prose; non-interactive writes
    warn without rewriting it.
96. **Keep Notes Launch One Agent** (`keep-notes-launch-one-agent`)
    - _[partly superseded by `decisions:double-hash-launches-a-keep-note`,
      `decisions:macros-make-a-keep-recipe`]_ A Google Keep note whose tags
97. **Lane Sections Follow The Lanes** (`lane-sections-follow-the-lanes`)
    - With `plan.split_lane_sections` on, area and project notes keep Review, In
      Progress, and Next tasks under separate headings; only a task's place is stored,
      and an agent Bob cannot read never moves it out of Review.
98. **Mac Bob Comes From Ci Builds** (`mac-bob-comes-from-ci-builds`)
    - On Apple silicon, just install downloads a bob that CI built from master out of
      the rolling mac-builds prerelease; those per-commit builds are not versions, and a
      failed download stops instead of compiling.
99. **Machine Is Known By Its Row** (`machine-is-known-by-its-row`)
    - A computer is the `agents.machines` row whose name is its hostname or whose
      `hosts` list has it; Bob compares and stamps the row's name, and `host` stays the
      real hostname.
100. **Machine Owns Agent Request** (`machine-owns-agent-request`)
     - _[partly superseded by `decisions:machine-is-known-by-its-row`]_ A task's machine
       selects one owner for request reporting and dispatch writes.
101. **Macros Make A Keep Recipe** (`macros-make-a-keep-recipe`)
     - In a Keep note without `##`, a macro right after the typed `#+name` still makes a
       `sase` block and starts no agent; every block from Keep names its machine, by
       default the `agents.writer` row.
102. **meet-filing-follows-google-until-edited**
     (`meet-filing-follows-google-until-edited`) - _[partly superseded by
     `decisions:past-day-sync-closes-bob-filed-meetings`]_ Google time or parsed buffer
     moves refile an Event Task under a new MEET when its existing filing remains
     Bob-owned; edited filing stays put.
103. **Named Clock Pins Record Their Placeholder**
     (`named-clock-pins-record-their-placeholder`) - Named clock pins reuse matching
     open untimed Pomodoro placeholders.
104. **Nested IDs Are Obsidian Block IDs** (`nested-ids-are-obsidian-block-ids`)
     - A trailing `^id` addresses one nested row. It is unique across the note, ignoring
       case, and gives the row no task status.
105. **Next And Pending Are Sticky Lanes; Only Blocked Is Derived**
     (`task-lanes-are-sticky`) - _[partly superseded by `projects-block-from-prj-line`,
     `task-decay-is-one-ladder`, `review-is-read-from-the-agent`,
     `decisions:pending-badge-says-wip`]_ Linking raises Ready to Next and an =x close
     sets In Progress (PENDING); no unlink, hooks run, or capture drop lowers them; only
     Alt+N release returns a task to Ready; Blocked stays derived.
106. **Next Keeps Ask For An Optional Rotten Log Reason**
     (`next-keeps-ask-an-optional-rotten-reason`) - _[partly superseded by
     `task-decay-is-one-ladder`, `task-log-entries-are-stamped-at-write`]_ Alt+F and
     Ctrl+Alt+F on a Next task ask why it stays; a nonblank reason writes a Rotten Log
     entry, while blank Enter stamps without logging or changing the keep streak.
107. **Note Ready Cap Counts The Lane** (`note-ready-cap-counts-the-lane`)
     - The per-note soft cap (plan.max_ready_per_note, default 5; ready_cap: N|off)
       counts each area/project note's whole Ready lane by residence, whatever its
       freshness.
108. **Note Snapshots Freeze the Print Source Set**
     (`note-snapshots-freeze-the-print-source-set`) - Keep the print source set before
     rendering a reading copy. An album, its tracks and its records share one history.
109. **Obsidian Snippets Use Warm Snipstop Snapshots**
     (`obsidian-snippets-use-warm-snipstop-snapshots`) - Obsidian expands snippets only
     from a warm strict-validated --scope obsidian snapshot at Prec.high below
     bob-ledger-tools, with no keystroke subprocesses and last-good retention on reload
     failure.
110. **Off-Clock Follows Tag Then Note Default**
     (`off-clock-follows-tag-then-note-default`) - _[partly superseded by
     `decisions:off-clock-note-defaults-filter-by-task-type`]_ A task's clock is #on,
     then #off (or a deprecated alias), then the nearest area/project offclock default
     on its root walk, then on-clock; writers stamp that effective clock and closed rows
     stay frozen.
111. **Off-Clock Note Defaults Filter By Task Type**
     (`off-clock-note-defaults-filter-by-task-type`) - Nearest area or project notes can
     filter off-clock time by effective task type; the list wins over a same-note
     boolean.
112. **Off-Clock Pomodoros Are Recorded And Counted Apart**
     (`off-clock-pomodoros-count-apart`) - _[partly superseded by
     `decisions:off-clock-follows-tag-then-note-default`]_ A timed row with [off:: Nm]
     records off-clock minutes; separate clock views keep those minutes out of Worked
     metrics.
113. **On A Record Note, `+` Names A Sibling Record** (`record-plus-names-a-sibling`)
     - On record note text, `+stem` names a sibling record in the same album and expands
       to `[[album/stem|Title]]`; non-ref `+` tokens stay prose and `+album/stem` is
       refused.
114. **One Item Leaves Through Bob's Split** (`one-item-leaves-through-bobs-split`)
     - _[partly superseded by `decisions:adds-to-today-leave-in-any-order`]_ bob alone
       splits a bulk draft at the caret and proves both standalone drafts preserve
       meaning; Mac Capture submits the isolated item through its normal single-item
       path and restores the rest on confirmed success, refusing linked or
       order-dependent splits.
115. **Open PDF Writes Are Coordinated** (`open-pdf-writes-are-coordinated`)
     - bob writes Highlights PDFs only through bounded .forMerging file coordination
       around the whole per-PDF write, holding when uncertain or while you read; never
       UI automation, never .forReplacing.
116. **Open Pomodoro Names Follow Task Links** (`open-pomodoro-names-follow-task-links`)
     - Every live Task Link under one of today's open, typed Pomodoros agrees with its
       entry's name; writers, the close settle, and bob task reconcile enforce it, and
       reconcile never writes task fields.
117. **Past Day Sync Closes Bob Filed Meetings**
     (`past-day-sync-closes-bob-filed-meetings`) - Past-day sync closes eligible
     untouched Bob-filed Event Tasks, with safe-shape rules for running and unlinked
     rows.
118. **Placement Facts Live On The Record** (`placement-facts-live-on-the-record`)
     - A beat's role, host, cue, and order are record fields that survive every status
       change, and generated lists follow them; the post keeps no second copy.
119. **Pomodoro Names Are Configured Types** (`pomodoro-names-are-configured-types`)
     - When a valid types vocabulary is configured, user-authored writes mint or rename
       a Pomodoro name only if every plus-separated component is a type.
120. **Private Event Notes Beat Google Per Field**
     (`private-event-notes-beat-google-per-field`) - A private event note is
     vault-stored Bob-only description text keyed by the Google event; it beats Google
     per field, and the row keeps one ownership rule.
121. **Project Cancel Takes Its Work** (`project-cancel-takes-its-work`)
     - Canceling an open ^prj takes its open resident tasks and open sub-projects with
       it, each logging a 📁 Cancel Log entry; reopening restores every untouched row.
122. **Projects Block Their Tasks From The ^prj Line** (`projects-block-from-prj-line`)
     - _[partly superseded by `decisions:subprojects-inherit-project-blocking`,
       `decisions:capture-link-drops-blocking-deps`]_ A project's prerequisites and date
       live on its ^prj task; while that line is Blocked, every open resident is Blocked
       and tagged #prj_is_blocked, and Blocked tasks keep no Task Links under today's
       open Pomodoros.
123. **Prose Albums Bind One Authored Note** (`prose-albums-bind-one-authored-note`)
     - An album's prose block binds it one way to one author-owned prose note; bob reads
       that note for alignment and writes nothing into it.
124. **Prose Notes Are Owned Prose** (`prose-notes-are-owned-prose`)
     - Prose notes are author-owned writing; legacy type and CLI spellings stay aliases.
125. **Prose Snapshots Are Archive-First** (`prose-snapshots-are-archive-first`)
     - A version's exact text is kept write-once under .bob before anything is printed;
       reading copies are optional and printed from the kept text, and bob writes
       nothing into the note.
126. **q-and-ctrl-bracket-mirror-esc** (`q-and-ctrl-bracket-mirror-esc`)
     - Every Bob panel that Esc closes or backs out of also does so with q and Ctrl+[,
       through Esc's own dispatch and regardless of focus; q types only in the panel's
       text controls, Ctrl+[ never does, and no panel binds q to anything else.
127. **Question Answers File Under Their Task's Root**
     (`question-answers-file-under-their-root`) - A question's record stores one root
     link, taken from the task's root parent; a named or stored root wins over it, a
     complete question files on a bare close, and a root album has exactly one of area
     or root.
128. **Question Reports Close With Their Question**
     (`question-reports-close-with-their-question`) - `bob ref create -R` applies
     `highlights.report_task_relation` (`closed after`) to question tasks under the same
     conditions as other tasks, so a question's report finishes with its question.
129. **Questions File Their Answer Before Done** (`questions-file-before-done`)
     - _[partly superseded by `decisions:question-answers-file-under-their-root`]_ A
       QUESTION task becomes Done only after its one answer bullet is filed as a linked
       record; agents answer but never file or close, naming never retypes a question,
       and the answer is an eighth writer zone.
130. **Queued Claims Land On Edited Tasks** (`queued-claims-land-on-edited-tasks`)
     - A queued claim goes onto its task as it is by then, whatever was edited; anchors
       and refusals are still held when the task asks for something else.
131. **READY Is Freshness-Gated With NEW and ROTTEN Review**
     (`ready-is-freshness-gated`) - _[partly superseded by
     `note-ready-cap-counts-the-lane`, `review-walk-is-tiered`,
     `rotten-keeps-use-priority-decay`, `unblocked-tasks-resurface-as-ticklers`]_ READY
     is the freshness-gated confirmed/exempt backlog (visible TODO pool minus NEW and
     ROTTEN buckets) with TODAY → NEW → PENDING → NEXT → READY sections and
     NEW/PENDING/NEXT/READY/BLOCKED/ROTTEN/TODAY chips; review clears NEW then ROTTEN;
     no tags, fields, or status changes store review state.
132. **Recipe Completion Has One Contract** (`recipe-completion-has-one-contract`)
     - Obsidian and Bob Mac Capture follow the same ten rules for `sase lsp` completion
       inside a recipe, held together by one byte-identical fixture: a bare `#` waits
       for a letter, `%` opens at once, and no visible rows means no keys taken.
133. **Record Section Bullets Select Record H2s**
     (`record-section-bullets-select-record-h2s`) - Record section bullets select or
     create matching H2s and share one resolver across capture surfaces.
134. **Recurring Occurrences Walk When Due** (`recurring-occurrences-walk-when-due`)
     - _[partly superseded by `decisions:bob-owns-recurring-occurrence-spawn`,
       `decisions:gmail-tasks-walk-in-their-own-group`,
       `decisions:ref-tasks-walk-after-review`]_ The ]s walk is PRE → NEW → PROJECTS →
       PENDING → NEXT → RECURRING → TICKLER → ROTTEN → POST; due recurring occurrences
       walk in RECURRING (never stamped); schema 13 retired REFERENCES so refs use
       ordinary groups; a ^prj walks in PROJECTS only when it lacks #hide.
135. **Ref Rename Keeps Identity** (`ref-rename-keeps-identity`)
     - _[superseded by `decisions:reference-renames-keep-identity`]_ Ref renames change
       bundle paths while preserving reference and task identity.
136. **Ref Tasks Walk After Review** (`ref-tasks-walk-after-review`)
     - _[partly superseded by `decisions:question-reports-close-with-their-question`]_
       Due reading tasks (`#ref` or exact `^ref`) walk in REF, after REVIEW and before
       PENDING, stale ones included; the group only regroups, answers follow the row's
       base group, and a Done answer passes over likely closing reports once.
137. **Reference Ids Follow File Stems** (`reference-ids-follow-file-stems`)
     - A reference id follows its note stem, with a numbered suffix only to avoid
       duplicate ids across ref/.
138. **Reference Renames Keep Identity** (`reference-renames-keep-identity`)
     - _[partly superseded by `decisions:reference-ids-follow-file-stems`]_ Renaming
       eligible references moves their bundle paths and inbound links while preserving
       reference and reading-task identity.
139. **Reference Sources Are Preserved Write-Once**
     (`reference-sources-are-preserved-write-once`) - bob preserves render-input
     Markdown and its derived code catalog in a hidden, content-addressed .bob store;
     source bytes are write-once and reference notes carry a note-local source_markdown
     pointer.
140. **References Are Ingested At Birth** (`references-are-ingested-at-birth`)
     - _[partly superseded by `decisions:servers-queue-note-writes`]_ The creating host
       files each reference under the maintenance and scan locks, queues locally when
       unsafe, and leaves annotation sync to the Mac.
141. **Relation Card Tab Accepts Ctrl-D Hides**
     (`relation-card-tab-accepts-ctrl-d-hides`) - _[partly superseded by
     `decisions:relation-equals-alias-and-flips`]_ Ctrl+N/P navigate the relation card
     without touching the query, Tab accepts or completes the top match, selection is by
     key, and Ctrl+D hides what Return would insert.
142. **Relation Equals Alias And Flips** (`relation-equals-alias-and-flips`)
     - `=` is the only relation alias for `~` under Bob's Links To gate; a glued `~`/`=`
       flips a complete relation token; `~`/`=` flip direction in the editor, picker,
       and label card; a fast `==` types one literal `=`.
143. **Relation Label Hide Is Suggestions-Only**
     (`relation-label-hide-is-suggestions-only`) - Hiding a relation label removes it
     from suggestions only; LINKS text, mirrors, chips, counts, and typed use stay
     unchanged, and using it never unhides it.
144. **Relation Label Prefs Live In A Per-Host Journal**
     (`relation-label-prefs-live-in-per-host-journal`) - _[partly superseded by
     `decisions:relation-labels-carry-descriptions`]_ Relation label hide, unhide, and
     rename events live in vault-synced .bob/relations/<host>.jsonl; fold is
     last-writer-wins and bob is the only writer.
145. **Relation Label Rename Rewrites History**
     (`relation-label-rename-rewrites-history`) - bob relations rename rewrites matching
     label spans everywhere, including done/ and the previous daily note, in one
     previewed transaction and one revertable commit.
146. **Relation Labels Carry Descriptions** (`relation-labels-carry-descriptions`)
     - A new reusable relation label needs one sentence saying what it means before its
       first use; one-off labels need none, older gaps only warn, and the sentence never
       changes what bob does.
147. **Release Bumps Merge Back** (`release-bumps-merge-back`)
     - The train tags the bump commit on the exact CI-tested SHA and merges it into a
       moved master; fast-forward when master did not move; conflicts fail closed.
148. **Requirements Carry Their Birth Minute Only When It Is News**
     (`requirements-carry-their-birth-minute`) - A req added after its task's creation
     session carries one trailing [created_at::] minute, written only through one
     witness gate and shown as a quiet + date mark; reqs born with their task stay
     plain, and the field never enters titles, row keys, or JSON text.
149. **Review Attention Follows The ]s Walk** (`review-attention-follows-the-walk`)
     - _[partly superseded by `decisions:gmail-tasks-walk-in-their-own-group`]_ The `s`
       mark is on exactly when `]s` has a row to land on, wearing the hue of the group
       `]s` enters first; PRE and POST share cyan as bookends and the Mac `s` count
       reads the walk total.
150. **Review Is Read From The Agent** (`review-is-read-from-the-agent`)
     - _[partly superseded by `decisions:lane-sections-follow-the-lanes`]_ REVIEW is the
       `[/]` tasks whose linked agent waits on Bryan, computed when Bob reads the agent
       note; it is never a stored checkbox, tag, or field, and PENDING is the rest.
151. **Review Tasks Do Not Decay** (`review-tasks-do-not-decay`)
     - A `[/]` task in REVIEW never decides: its due keep only stamps, holds the streak,
       asks and logs nothing, and never opens the decay card; Next and Ready still
       decay.
152. **Review Walk Is Tiered With Daily Lane Review** (`review-walk-is-tiered`)
     - _[partly superseded by `recurring-occurrences-walk-when-due`]_ The ]s walk visits
       one shared queue in explicit tiers PRE → NEW → PROJECTS → PENDING → NEXT →
       TICKLER → REFERENCES → ROTTEN → POST; #gtd #pre/#post checklist rows resolve only
       by completion; Pending and Next come due daily under pending_interval /
       next_interval (default 1, false walks that lane off); tiers never feed buckets or
       chips; upkeep outside the lanes counts the budget; stamps stay and the seed never
       re-runs.
153. **Review Walks In Its Own Group** (`review-walks-in-its-own-group`)
     - _[partly superseded by `decisions:ref-tasks-walk-after-review`,
       `decisions:review-tasks-do-not-decay`]_ Due `[/]` tasks whose agent waits on
       Bryan walk in REVIEW, after PROJECTS and before PENDING; the group only regroups
       PENDING rows, and answers follow the row's base group.
154. **Root Albums Hang From Vault Root** (`root-albums-hang-from-vault-root`)
     - _[partly superseded by `decisions:question-answers-file-under-their-root`,
       `decisions:vault-root-file-is-configured`]_ A vault-root album parent requires a
       scalar area field; Area Cards paint slices at render time, and an omitted walk_by
       groups by area.
155. **Rotten Keeps Are Logged** (`rotten-keeps-are-logged`)
     - _[partly superseded by `next-keeps-ask-an-optional-rotten-reason`,
       `task-decay-is-one-ladder`, `task-log-entries-are-stamped-at-write`]_ Every
       counted keep — Alt+F/Ctrl+Alt+F on an exact due Ready ROTTEN or scheduled TICKLER
       row, or the decay card's Keep — asks an optional reason and writes one dated 🥀
       ROTTEN LOG entry with the stamp; the entry count is display-only history, never a
       field or a decay input.
156. **Rotten Keeps Decay Through The Priority Ladder**
     (`rotten-keeps-use-priority-decay`) - _[partly superseded by
     `decay-decisions-are-available-immediately`,
     `unblocked-tasks-resurface-as-ticklers`, `rotten-keeps-are-logged`,
     `task-decay-is-one-ladder`]_ Repeated due-Ready keeps earn an explicit approved
     decision that enters the existing priority ladder; nothing decays silently and
     freshness itself still never changes priority or schedule.
157. **Route Scopes Cover Task Homes** (`route-scopes-cover-task-homes`)
     - _[partly superseded by `decisions:vault-root-file-is-configured`]_ Route-scope
       kinds leaf, root, project, and area filter capture's task homes by HomeResolver
       role (4|5) or note type (6|7), with row detail; every scoped row without a
       continuation overtypes after a prefix or segment match.
158. **Route Scopes Expand Unique Word-Boundary Matches**
     (`route-scopes-expand-unique-word-boundary-matches`) - _[partly superseded by
     `decisions:route-scopes-cover-task-homes`]_ With route_scope_expand unique, a
     configured @<digit> scope query auto-applies only when it word-boundary matches
     exactly one stem of the scope's full domain and Bob's reparse proves the
     destination; no lead, notebook-only overtype.
159. **Same Capture Dependencies** (`same-capture-dependencies`)
     - Same-capture dependencies use draft-local previous or named task references, a
       draft-aware picker, settled previews, and one vault graph snapshot per capture.
160. **Servers Queue Note Writes** (`servers-queue-note-writes`)
     - Servers queue dispatch and reading-task changes to notes, and vault-sync on the
       one enrolled machine makes them; a queued change never turns into a direct write.
161. **Settled Events Fill Their Buffers** (`settled-events-fill-their-buffers`)
     - Reconcile settles ended off-clock Event Tasks over their buffered spans.
162. **Similar Tasks Are A Settled Heads-Up** (`similar-tasks-are-a-settled-heads-up`)
     - Capture shows a "Similar tasks" band only after typing settles and only when a
       match clears bob's calibrated bars; every row action is an explicit draft edit
       and Return never changes.
163. **Snapshots Top the Cabinet Stack** (`snapshots-top-the-cabinet-stack`)
     - Snapshots sits first on every eligible card with history so adding it preserves
       existing bottom-up cabinet keys.
164. **Start Now Shows The Gap It Brackets** (`start-now-shows-the-gap-it-brackets`)
     - While a gap is open, the day ribbon shows exactly how much Gap Time a bare =
       started right now would add, computed by bob with the start writer's own
       resolution.
165. **Subprojects Inherit Project Blocking** (`subprojects-inherit-project-blocking`)
     - _[partly superseded by `decisions:unblocked-tasks-are-offered`]_ A blocked
       project passes its dependency or schedule reason through its project descendants,
       with reconcile as the authority and the ^prj tag as the proxy for other engines.
166. **Sync Merges Task Blocks** (`sync-merges-task-blocks`)
     - Vault-sync merges a note both sides changed block by block, audits every merge
       for missing tasks, and journals each change it cannot keep.
167. **sync-sorts-event-task-links** (`sync-sorts-event-task-links`)
     - Every bob gcal sync run reorders each Pomodoro entry's same-note Event Task links
       by meeting span; other children keep their slots.
168. **Synced Meetings Are Linked By Phase At Birth** (`synced-meetings-link-by-phase`)
     - _[partly superseded by `decisions:untracked-sessions-omit-t-field`,
       `decisions:event-buffers-widen-the-span`, `decisions:sync-sorts-event-task-links`
       , `decisions:ended-synced-meetings-are-born-done`,
       `decisions:meet-filing-follows-google-until-edited`]_ A new Event Task is filed
       under a past, running, or planned MEET at birth: closed clusters for ended
       meetings, one open MEET for current and future.
169. **Task Card Agent Stage** (`task-card-agent-stage`)
     - `a` on the Task Card opens one Agent stage that follows the task's state; a digit
       selects, only Enter launches, and recipes come from shared Bob config.
170. **Task Card Tags Toggle Catalog** (`task-card-tags-toggle-catalog`)
     - The Task Card toggles the capture `%o` catalog on existing tasks with `g`,
       batches, and a tristate mixed-row cycle.
171. **Task Chips Name A Template** (`task-chips-name-a-template`)
     - A task chip stores a template ID and an optional label. Task text and agent
       instructions live in Bob's config.
172. **Task Decay Is One Ladder** (`task-decay-is-one-ladder`)
     - _[partly superseded by `decisions:review-tasks-do-not-decay`]_ Repeated freshness
       keeps on WIP, Next, Ready, and P-level tasks follow one consent-based decay
       ladder (WIP → Next → Ready → P1 → … → P4): each rung allows a configured number
       of due keeps, then the next due keep opens one rung-aware card whose Enter steps
       exactly one rung down and whose Alt+F stays and restarts the count.
173. **Task Dependencies Are Links On One Depends-On Line**
     (`task-deps-are-depends-on-links`) - _[partly superseded by
     `decisions:capture-link-drops-blocking-deps`]_ A task's prerequisites live as plain
     task dependency links on one managed Depends-On first-child line; that line is the
     source of truth and the [dependsOn::] / [id::] fields are derived from it.
174. **Task Jumps Put The Headline On Top** (`task-jumps-put-the-headline-on-top`)
     - A jump that lands on a `#task` line puts its headline at the top of the note
       pane, like Vim's `zt`, adding blank space below the last tasks when needed; every
       other line, and `<C-o>` / `<C-i>`, scroll as before.
175. **Task Lines Carry Their Birth And Close Minutes**
     (`task-lines-carry-birth-and-close-minutes`) - _[partly superseded by
     `decisions:requirements-carry-their-birth-minute`]_ A #task line records its birth
     and close minute in optional Bob-owned [created_at::] / [closed_at::] companions
     beside Tasks' date-only fields; Bob writes a minute only when it witnesses the
     moment, and a plain note filed in the recorded birth minute is unstamped.
176. **Task Log Entries Are Stamped At Write** (`task-log-entries-are-stamped-at-write`)
     - Every new Work, Schedule, Rotten, Cancel, and Reopen Log entry leads with a
       YYYY-MM-DD HH:MM stamp of the minute it was written; one gesture shares one stamp
       across all of its logs, and legacy date-only entries stay valid.
177. **Task Pickers Toggle Closed With Cmd X** (`task-pickers-toggle-closed-with-cmd-x`)
     - _[partly superseded by `decisions:duplicate-inserts-a-checked-copy`]_ Eligible
       task pickers start Open and toggle Closed with exact Mod+X; Depends On stays
       open-only.
178. **Task Requirements Are Met With Their Task** (`task-reqs-are-met-with-their-task`)
     - _[partly superseded by `decisions:requirements-carry-their-birth-minute`,
       `decisions:nested-ids-are-obsidian-block-ids`,
       `decisions:demote-moves-merge-retires`]_ A req is a non-#task checkbox child of a
       task or of another req; it is met or moot with its owner and never written as
       completed; only drop and carry write to it.
179. **Task Search Finds Agent IDs** (`task-search-finds-agent-ids`)
     - Every task search matches agent IDs independently of the title, ranks them by the
       same rules, and keeps the winning ID visible.
180. **Task Tags Expand Unique Matches** (`task-tags-expand-unique-matches`)
     - _[partly superseded by `decisions:capture-tags-existing-tasks`]_ In the
       `task_tag` context a typed `%o:` name auto-applies once it proves one tag over
       the full catalog (claimed letter, else unique name prefix, else unique `_`
       /`-`/`/` segment) and Bob's reparse proves the edit; no trailing space, overtype
       absorbs.
181. **Task Text Stays Live On Its Bead** (`task-text-stays-live-on-its-bead`)
     - While a run works, every change to what its Bob task asks for replaces the text
       on the bead and reminds the agent once; lanes, dates, logs, and links do not.
182. **Task TODOs Ask But Never Block** (`task-todos-ask-but-never-block`)
     - `TODO:` with a colon, or a row that is only `TODO`, is an unfinished point; Bob
       derives the count from the text and asks before newly arming #agent, but a TODO
       never blocks, holds or changes a task.
183. **The Mac `w` Mark Counts Lane Excess** (`w-count-reads-lane-excess`)
     - The Mac `w` mark shows Bob's summed WIP/NEXT/READY lane excess.
184. **The PENDING Badge Says WIP** (`pending-badge-says-wip`)
     - The PENDING lane's badge in daily `bob-plan` blocks and on `dash.md` is labelled
       WIP; the lane, its walk group, its `PENDING Tasks` section, and every machine
       name stay PENDING.
185. **Theme Hue Is Config Then Pin Then Exempt Then Unconfigured Then Area Then Hash**
     (`theme-hue-is-config-pin-exempt-area-hash`) - _[partly superseded by
     `decisions:areas-hang-from-the-vault-root`]_ A theme's hue is configured themes
     color, then journal pin, then plan.exempt mute, then the unconfigured mute, then
     top-level area stem, then name hash; clients render the hue Bob reports.
186. **Theme Hue Is Pin Then Exempt Then Area Then Hash**
     (`theme-hue-is-pin-exempt-area-hash`) - _[superseded by
     `decisions:theme-hue-is-config-pin-exempt-area-hash`]_ A theme's hue is journal
     pin, then plan.exempt mute, then top-level area stem, then name hash; clients
     render the hue Bob reports.
187. **Theme Preferences Live In A Per-Host Journal**
     (`theme-prefs-live-in-per-host-journal`) - Hide, unhide, color, and rename events
     live in vault-synced `.bob/themes/<host>.jsonl`; fold is last-writer-wins and bob
     is the only writer.
188. **Today Is Read From The Ledger, Never Written To Tasks**
     (`today-is-read-from-the-ledger`) - _[partly superseded by
     `ready-is-freshness-gated`]_ Today is the open tasks with a dedicated Task Link
     under today's open Pomodoros, computed at read time by bob plan and
     bob-ledger-tools; never a tag, task-line field, or file-path filter; #now is
     retired.
189. **Today Walk Follows The Badge** (`today-walk-follows-the-badge`)
     - The `t` mark is lit exactly while the TODAY badge is red; its count is the
       counted links over the cap, and Mac Capture reads it from the saved agenda.
190. **Took Card Opens While A Timer Runs** (`took-card-opens-while-a-timer-runs`)
     - An open timed Pomodoro no longer suppresses the Took card: a task planned under a
       `()` placeholder still asks, offering time before the timer when ending now
       overlaps it, and `0` joins the running Pomodoro.
191. **Tree Notes Walk Sibling Rings And Tour Their Parents**
     (`tree-notes-walk-sibling-rings`) - Area, project, notebook, and prose notes walk
     derived same-type sibling rings that wrap, with project lanes and occupied parents
     toured in outline order; nothing is written, authored nav lines win, and the rail
     is the card's floor.
192. **Type Accelerators Claim One Letter** (`type-accelerators-claim-one-letter`)
     - A configured type accelerator claims its one-letter capture query for that type
       and reports the letter to clients for display.
193. **Unblocked Tasks Are Offered, Never Auto-Linked** (`unblocked-tasks-are-offered`)
     - Every would-be successor link from a managed Done gesture is offered for explicit
       selection; recovery remains automatic.
194. **Unblocked Tasks Resurface As Ticklers** (`unblocked-tasks-resurface-as-ticklers`)
     - _[partly superseded by `decisions:unblocked-tasks-are-offered`,
       `decisions:gmail-reply-wait-is-a-tagged-hold`]_ Every automatic Blocked-to-Ready
       recovery records [unblocked:: today] unless a WRITE skip applies, so the task is
       TICKLER in the next morning review; a keep on that row leaves the streak
       unchanged.
195. **Untracked Sessions Omit T Field** (`untracked-sessions-omit-t-field`)
     - _[superseded by `decisions:off-clock-pomodoros-count-apart`]_ A timed ledger row
       without [t::] is an untracked session; writers decide trackedness when they write
       a span and readers only look at the row.
196. **Vault Root File Is Configured** (`vault-root-file-is-configured`)
     - The vault root is the exact top-level `<root_file>.md` named by `vault.root_file`
       (default `root`; Bryan's is `life`), while role words in JSON, codes, and config
       stay `root`.
197. **Vault Root Is Path Canonical** (`vault-root-is-path-canonical`)
     - _[partly superseded by `decisions:vault-root-file-is-configured`]_ The untyped,
       parentless, taskless root.md hub is identified by its exact path, with one Root
       Card owner, and @root refuses tasks.
198. **Waiting Agents Pick Late** (`waiting-agents-pick-late`)
     - A `#agent` task that can't start yet keeps `sase @auto`, and the default machine
       picks its machine once nothing holds it.
199. **Walk Landings Take Half A Second** (`walk-landings-take-half-a-second`)
     - After a review answer, the next note shows within 0.5 s (median) and 1 s (worst)
       of the answer's notice, with five tabs open; background refreshes wait for the
       landing, and a miss gets a follow-up bead.

<!-- /sase:strands -->
