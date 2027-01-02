# Capture

`bob capture` writes tasks, bullets, Record Notes, and notebook notes, queues bare public links as background
reference jobs, and manages Pomodoro sessions without opening desktop
Obsidian. The job confirmation says reading queue. The background job files
the note when it runs; a queued clip appears in `bob ref list` after the
host's intake drain (`bob ref scan -i`). Companion commands
parse in-progress drafts, complete markers and wikilinks, list routes and
tasks, assign block IDs, and name Pomodoros.
Bob Mac Capture is the macOS menu-bar frontend: it owns the hotkey and panel,
then delegates grammar, preview, completion, and vault writes to these `bob`
commands.

`bob capture --help` is the concise usage contract. This page is the full
workflow guide.

## Contents

- [Grammar at a glance](#grammar-at-a-glance)
- [`bob capture`](#bob-capture)
  - [Routing and insertion](#routing-and-insertion)
  - [Global destination declaration](#global-destination-declaration)
  - [Scheduling and priority](#scheduling-and-priority)
  - [Typing tasks with `#<type>`](#typing-tasks-with-type)
  - [Tags (`%o:`)](#tags)
  - [Route scopes](#route-scopes)
  - [Multi-item capture](#multi-item-capture)
  - [Bulk templates](#bulk-templates)
    - [Saved templates](#saved-templates)
  - [Authored sub-bullets](#authored-sub-bullets)
  - [Lists: several tasks or notes at once](#lists-several-tasks-or-notes-at-once)
  - [Directives (`%`)](#directives)
  - [Clipboard](#clipboard)
  - [Saving links to your reading queue](#saving-links-to-your-reading-queue)
  - [Task with a requested block ID](#task-with-a-requested-block-id)
  - [Pomodoro-linked tasks](#pomodoro-linked-tasks)
  - [Starting the session atomically](#starting-the-session-atomically)
  - [Linking and starting existing tasks](#linking-and-starting-existing-tasks)
  - [Picking any open task with ':'](#picking-any-open-task-with)
  - [Go To Tasks](#going-to-a-task-with)
  - [Go To Notes](#going-to-a-note-with)
  - [Going to a task with '@route^id'](#going-to-a-task-with-at-route-caret)
  - [Adding prerequisites with '&'](#adding-prerequisites-with)
  - [Blocking existing tasks with '*'](#blocking-existing-tasks-with)
  - [Relating existing tasks with '&' and '*'](#relating-existing-tasks)
  - [Linking tasks with '~' and '~~'](#linking-tasks)
  - [Dependencies within one capture](#dependencies-within-one-capture)
  - [Completing tasks with '!'](#completing-tasks-with)
    - [Recording a past Pomodoro with -T/--took](#recording-a-past-pomodoro-with-took)
  - [Confirming email-task closes](#confirming-email-task-closes)
  - [Finishing a question](#finishing-a-question)
  - [Confirming #agent on tasks with TODOs](#confirming-agent-todos)
  - [Routing inbox tasks out](#routing-inbox-tasks-out)
  - [Plan budget](#plan-budget-and-strict-mode)
  - [Starting the next Pomodoro](#starting-the-next-pomodoro)
  - [Starting a named Pomodoro](#starting-a-named-pomodoro)
  - [Which clock a session is on](#which-clock-a-session-is-on)
  - [Adjusting the current Pomodoro](#adjusting-the-current-pomodoro)
  - [Shifting the current Pomodoro](#shifting-the-current-pomodoro)
  - [A start you did not size fits before the next event](#a-start-you-did-not-size-fits-before-the-next-event)
  - [Running into an event](#running-into-an-event)
  - [Closing the running Pomodoro](#closing-the-running-pomodoro)
    - [Closing at a size](#closing-at-a-size)
    - [Close names follow the work](#close-names-follow-the-work)
    - [Retired close spellings](#retired-close-spellings)
    - [Choosing each Task Link's outcome](#choosing-each-task-links-outcome)
    - [Logging work while closing](#logging-work-while-closing)
  - [Recording a past Pomodoro](#recording-a-past-pomodoro)
  - [Chaining session operators on one line](#chaining-session-operators-on-one-line)
  - [Project notes](#project-notes)
    - [Offer a new project's tasks](#offer-a-new-projects-tasks)
  - [Record notes](#record-notes)
    - [Guided fields](#guided-fields)
    - [Choice-field rules](#choice-field-rules)
    - [Area fields](#area-fields)
    - [Root fields](#root-fields)
  - [Notebook notes](#notebook-notes)
  - [Sub-bullets under existing tasks](#sub-bullets-under-existing-tasks)
    - [Task-note stamps](#task-note-stamps)
    - [Moving and merging tasks with `>`](#moving-and-merging-tasks-with)
    - [Merging tasks into a new task with `<`](#merging-tasks-into-a-new-task-with)
  - [Task Link toggle](#task-link-toggle)
  - [Pomodoro notes](#pomodoro-notes)
  - [Section bullets](#section-bullets)
    - [Creating a missing section](#creating-a-missing-section)
  - [Command-line options](#command-line-options)
  - [Input, stdin, and JSON output](#input-stdin-and-json-output)
  - [Copying new tasks' text with `--copy-text`](#copying-new-tasks-text-with-copy-text)
  - [Interactive editor markers](#interactive-editor-markers)
- [`bob capture-parse`](#bob-capture-parse)
- [`bob capture-lexicon`](#bob-capture-lexicon)
- [`bob capture-related`](#bob-capture-related)
- [`bob capture-rewrite`](#bob-capture-rewrite)
- [`bob capture-complete`](#bob-capture-complete)
- [Task picker scope](#task-picker-scope)
- [`bob capture-draft`](#bob-capture-draft)
- [`bob capture-split`](#bob-capture-split)
- [Discovery commands](#discovery-commands)
- [`bob capture-templates`](#bob-capture-templates)
- [`bob capture-task-id`](#bob-capture-task-id)
- [`bob capture-pomodoro-name`](#bob-capture-pomodoro-name)

## Grammar at a glance

One capture item is a parent line plus optional authored child bullets. Blank
physical lines split a draft into multiple items; an `@route` header with
bullets is a list of items, while a lone `@route` header pulls tasks from that
note (see [Lists](#lists-several-tasks-or-notes-at-once) and
[Pulling ready tasks from a note](#pulling-ready-tasks-from-a-note)). A lone
`@route#section` remains an empty section list. Each item is planned before
anything is written, and any failure rolls the whole batch back.

**`@` says where. `#` names a place or a task type. `%` says how: item directives shape the whole item, task directives (`%f`, `%s`, `%z`, `%p`, `%o:<tag>`) configure the task their own physical line writes. On an explicit `@route+id` target, `%o:<tag>` tags that existing task instead, alone or beside notes for it.**

| Marker | Meaning |
| --- | --- |
| Bare public URL | A new reference needs a parent (`ref_parent_required`). Use `URL @route`, `@@route` on a separate line, `-r route`, or `@mac_inbox`. Use `-R, --no-ref` for a task. |
| `URL @route` or `@route URL` | Queue the reference under that route (aliases resolve; source `explicit`) |
| `URL %l` | Request companion audio (`ref.listen` true). Supply the parent with `@@route` on another line or `-r route`. |
| `URL %l @route` or `@route URL %l` | Queue the reference with companion audio under that explicit parent |
| Bare URL with `-r route` | Queue the reference under that route (source `explicit`) |
| `@@route` | Draft-wide destination, anywhere in the draft, for otherwise-unrouted items (notes when the route is a notebook); also routes default (routeless) refs (source `global`) |
| `@<digit><query>` | With `capture.route_scopes`, a route-menu scope at an item's leading or trailing edge; remains unresolved until a scoped route is picked |
| `%t` | Mark the draft's first item as a [template](#bulk-templates): expand one capture item per row below it; captures exactly like the expansion |
| `@route` with task text | Write a task to `<route>.md` (default route is `mac_inbox`) |
| `Title @dir/` or `@dir/ Title` | Create a Record Note in an album folder (see [Record notes](#record-notes)) |
| `Title @dir/^stem` | Same, with an explicit filename stem |
| `Note text @dir/stem` | Update an existing Record Note's supplied fields and append note text |
| `Title @eat` | An album route refuses with `album_holds_no_tasks` and teaches `@eat/` |
| `Buy stamps @bank` | The bank hub holds no tasks: `@bank` refuses with `bank_holds_no_tasks` and teaches `@cash` |
| `Buy stamps @root` | The vault root (`root.md` by default; configured by `vault.root_file`) holds no tasks: capturing to it refuses with `root_holds_no_tasks` and teaches `@mac_inbox` |
| `test idea @sase_blog_contents` | A prose note holds no tasks: `@sase_blog_contents` refuses with `prose_holds_no_tasks` and teaches `@sase_blog_contents#section <text>` |
| `Buy milk @sase_ideas` | An [idea note](idea-notes.md#capture-routes) takes no new content: it refuses with `idea_note_holds_no_captures` and teaches `@sase` |
| `@route+id @route+id <note>` | Apply the same note, child bullets, and item operations to each named existing task (see [Several tasks on one line](#several-tasks-on-one-line)) |
| `@route` alone on its line, with no bullets or other markers | Pull the note's unlinked, unblocked Pending, Next, and Ready tasks into today's Pomodoros through the explicit Pull-In choice; see [Pulling ready tasks from a note](#pulling-ready-tasks-from-a-note) |
| `- ^<id>` in a sealed project-note item | Move that open top-level task from the parent note into this slot in the new project's `## Tasks` section; see [Moving parent tasks in](#moving-parent-tasks-in) |
| `- :<id>` in a sealed project-note item | Move the parent task into this slot, make it Next, and link it into today's plan (or the selected `#name`); see [Moving parent tasks in](#moving-parent-tasks-in) |
| `- ^^` in a sealed project-note item | Ask which open parent tasks to move at Return; answer with `-m, --move-in` before any write; see [Choosing parent tasks in](#choosing-parent-tasks-in) |
| `- ^` / `- :` in a sealed project-note item | Incomplete move picker (`capture-parse` needs `project_task_move`); `bob capture` refuses until an ID is selected |
| `Title ^id` with no inline `@route` | Name the new task `^id`, keeping `@@route` or inbox routing; `prj` is reserved, a lone `^` stays prose |
| `&-` / `&^id` (also `*`, `~`, `~~` forms) | Depend on, block, or link a task in the same capture; `capture-parse` resolves them, `bob capture` wires both directions exactly like the matching explicit locators ([Dependencies within one capture](#dependencies-within-one-capture)) |
| `@route#Section` | Write an ordinary bullet under a matching non-`Tasks` heading, or under a new `## Section` at the end of the note |
| `@route#` | Write an ordinary bullet into any non-`Tasks` heading |
| Notebook `@route`, `@route#section`, `@route^id`, `@route+id` | Parse a notebook note or sub-note; commit writes it through the guarded transaction (see [Notebook notes](#notebook-notes)) |
| `@route#section^id` | Ordinary bullet or notebook note with an authored block ID; a caret inside a quoted title stays title text |
| `@route` on its line, bullets below | Task list: each first-level bullet below becomes its own task in `<route>.md` (see [Lists](#lists-several-tasks-or-notes-at-once)) |
| Notebook `@route` on its line, bullets below | Note list: each first-level bullet is a note; `- #Section` with nested one-line notes files those notes under `## Section` |
| `@route#Section` alone on its line, bullets below | Section list: each first-level bullet below becomes its own bullet under that heading; the first bullet creates a missing one |
| `- <task> :<task-id>` (list bullet) | Same as the project-note bullet: name the task, make it Next, and link it into the Pomodoro the task's type places |
| `- <task> ^<task-id>` (list bullet) | Same as the project-note bullet: name the task only |
| `@route^block-id` | Ordinary open task with a user-authored block ID |
| `@route:block-id` | Next-status (`[*]`) task plus a Pomodoro task link; a future schedule (`%s<N>`, N ≥ 1) starts Blocked (`[?]`) and unlinked; the bare link lands in the Pomodoro the new task's type places |
| `text @route %z<when>` or `text %z<when> @route` | Create a Next task and place its Task Link in today's `## Snoozed`; a missing block ID is minted through the normal capture ID helper |
| `@route:block-id#pomodoro` | Same, linked under a matching named open Pomodoro or a new named future Pomodoro whose every `+` component is a configured type when `types:` is set |
| `@route:block-id=<X>` | Same, and atomically start the selected session; `<X>` mirrors the `se<X>` snippet (empty is 25 minutes, or fits before the next event when it would run into one); a typed length keeps its duration; the bare start lands in the Pomodoro the new task's type places, creating a started `— T` entry when none fits |
| `@route:block-id#pomodoro=<X>` / `@route:block-id=name` | Same under the named Pomodoro, starting that session (`@sase:deep-fix=bugs` links under `BUGS` and starts it, exactly like `@sase:deep-fix#bugs=`); under the shared suffix rule a link takes every spelling a lone start takes except drop lists (`=bugs3`, `=3bugs`, `=#deep-work`) |
| `@route:block-id[#pomodoro][=<X>]` with no other text, optionally followed by note bullets | Link the existing `^block-id` task in `route.md` into today's ledger (no new task); a task Blocked only by its own prerequisites drops them first; `=<X>` starts the resolved session atomically; child bullets file as notes under that task |
| `^route:block-id[#pomodoro][=<X>]` with no other text, optionally followed by note bullets | Identical execution; `^` is the active-task spelling and completes In Progress and Next tasks; child bullets file as notes under that task |
| `@route:block-id` / `^route:block-id` followed by `- note` bullets | Link the existing task, then file each first-level bullet and its nested children as a note; drawer and requirement bullets keep the multi-note grammar |
| `@route:block-id %z<when>` | Snooze that existing task until a same-day time, without adding a Pomodoro link or dropping its dependencies |
| Snoozed `@route:block-id` | Link the task now with ordinary placement and carry its snooze-row notes to the destination |
| Snoozed `@route:block-id!` | Drop only the active snooze row; this is not the `@route+block-id!` Task Link toggle |
| `:<query>` | Incomplete: pick any open task to link (`capture-parse` needs `task_link`); accepting inserts `@route:block-id`, and execution never captures it |
| `+query` or terminal prose `+` | Incomplete: choose a parent task (`capture-parse` needs `task_parent`); accepting inserts `@route+block-id`, and execution never captures the unresolved selector |
| lone `+` | Opens the same task picker in an editor; Escape leaves the valid +5m Pomodoro adjustment unchanged |
| `&note:block-id` | Prerequisite task link: the captured (or explicitly selected) task depends on `note.md`'s `^block-id` task; nested notes use `&projects/foo:bar`, notes with spaces use `&"Shopping List":bar` |
| `&`, `&query`, `&note:` | Incomplete: the prerequisite picker is still open (`capture-parse` needs `task_dependency`); execution refuses with a teaching error |
| `^route:block-id &note:id` or `&note:id ^route:block-id` | Add a prerequisite to the existing open owner task; `^route:id` is a bare owner alias here and does not create a Pomodoro link |
| `&note:block-id` with no owner | Incomplete: a prerequisite is selected but no dependent is named (`capture-parse` needs `dependency_target`); type task text or `+` to choose an existing owner |
| `&note:block-id +query` | Incomplete: choose the existing owner with the `task_parent` picker; execution refuses until the selection is complete |
| `+query &note:block-id` | Incomplete: choose the dependent owner with the `task_parent` picker |
| `*note:block-id` | Blocked-task link: the named open task depends on the captured (or explicitly selected) task; nested notes use `*projects/foo:bar`, notes with spaces use `*"Shopping List":bar`. Quote `*` on the shell (`bob capture 'Ask Kelly *job:cleanup'`): zsh globs it |
| `X *`, `X *query`, `X *note:` | Incomplete: the blocked-task picker is still open (`capture-parse` needs `blocked_task`); a line-initial bare `*` is never this marker |
| `^route:block-id *note:id` or `*note:id ^route:block-id` | Make the named open task depend on the existing owner; `^route:id` is a bare owner alias and does not create a Pomodoro link |
| `*note:block-id` with no owner | Incomplete: a blocked task is selected but no owner is named (`capture-parse` needs `dependency_target`); type task text or `+` to choose an existing owner |
| `*note:block-id +query` | Incomplete: choose the existing owner with the `task_parent` picker; execution refuses until the selection is complete |
| `+query *note:block-id` | Incomplete: choose the blocking owner with the `task_parent` picker |
| `~note:block-id` | The captured or selected task links to the named task. Paths can include folders (`~projects/foo:bar`) or spaces (`~"Shopping List":bar`). One pipe adds a [label](#linking-tasks). Two pipes also hide the label from suggestions after capture. |
| `~`, `~query`, `~note:`, `~~note:` | An unfinished target needs `relation_target`. A trailing pipe or pair after a complete target needs `relation_label`. |
| `~~note:block-id` | The named task links to the captured or selected task, which gets a block ID. The named task must have an editable LINKS line. The same label syntax applies. |
| `^route:block-id ~note:id`, `~note:id ^route:block-id`, `^route:block-id ~~note:id` | Relate an existing owner; `^route:id` is a bare owner alias here and does not create a Pomodoro link |
| `~note:block-id` or `~~note:block-id` alone | `capture-parse` needs `dependency_target`. Supply task text to create the other task or `@route+id` to select it. |
| `!` | Incomplete: pick an open task to complete (`capture-parse` needs `task_complete`); accepting inserts `!<note>:<block-id>`, and execution never captures it |
| `!fix`, `!sase:`, `!"Shopping List` | Incomplete: still typing the completion query (`capture-parse` needs `task_complete`) |
| `!note:block-id` with no other text | Complete an existing open task (`capture-parse` mode `task_complete`); `bob capture` closes it exactly as `x!N` would, retires its Task Links, removes only Pomodoro entries this completion empties, preserves closed rows with recorded time, and unblocks dependents |
| `!note:block-id` plus `- answer:: …`, `- root:: …`, and detail bullets | [File the answer](questions.md#drafts) of a question task and finish it, in one write |
| `!note:block-id` plus anything extra | Claimed and invalid (`invalid_task_complete`); a completion must be the whole capture item, never a junk inbox task |
| `+[N]` / `-[N]` | Adjust today's current timed Pomodoro by N five-minute units (`+5` extends by 25 minutes, `-` shortens by 5 minutes; the count defaults to 1); the item must contain only the signed count |
| `++[N]` / `--[N]` | Shift today's running timed Pomodoro N five-minute units later/earlier, keeping its duration (`++3` moves 15 minutes later, `--` moves 5 minutes earlier; the count defaults to 1); the item must contain only the operator |
| `=` / `=<X>` | Start today's next future Pomodoro now with `se<X>` timing (`=` is 25 minutes unless it would run into the next event, when it fits before it; a typed length such as `=5` keeps 25 minutes; `=3` is 15 minutes; `=-2` is 25 minutes with a 10-minute earlier offset; `=+2` is 25 minutes with a 10-minute later offset), or restart the running session with that timing; a restart prints an override warning; the item must contain only the start token |
| `=name`, `=<X>name`, `=name<X>`, or `=<X>#non-bare-name` | Start the named Pomodoro now (`=bugs` defaults to 25 minutes and fits before the next event when needed; `=3bugs` and `=bugs3` are 15 minutes); timing can precede or follow a bare name, while `#` is for names a bare start cannot spell (`=3#deep-work`, `=#2fa`, `=#x2`, or a quoted literal); an open match (whole slug, else prefix) starts in place, a completed match starts a new session with that name ("again"), otherwise a new named session is created and started; when `types:` is configured, creating or again-minting requires every `+` component to be a configured type (quoted literals included; inventory labels such as `LATER` do not mint); while another session runs, a different named target swaps in (an empty timing keeps the running ledger); the item must contain only the start token |
| `=name~<K>`, `=<X>name~<K>`, `=name<X>~<K>`, or `=<X>#non-bare-name~<K>` | Start without the queued Task Links in `<K>` (`=~2`, `=3~2,4`, `=bugs~2`, `=3bugs~1,3`); `~` drops, the drop part always comes last, and the item must contain only the start token |
| `==` / `==<X>` / `==[<X>]#name` | Retired. For example, `` `==` is retired: `=` restarts or swaps the running Pomodoro by itself; write `=` ``; `==3` gives the same message and teaches `=3`; other claimed forms teach their one-`=` rewrite |
| `x[<N>][*<P>][!<M>][~<K>][@<N>]` | Close today's running timed Pomodoro (lowercase `x` only, with `*`, `!`, `~`, and `@` in any order; `<N>` may instead be typed last as `@<N>`, so `x!1@2` means `x2!1`); any numbered list makes the close explicit, so only listed links are included and other plain links defer; `<N>` keeps listed links in progress, `*<P>` parks those links (normal work without carrying forward), `!<M>` completes those links, `~<K>` drops those links (removed, not carried, not started), and a lone `0` means none; a present-but-empty `*` or `!` selects every remaining numbered Task Link after explicit assignments and is represented by `park_all`/`complete_all` with an empty lexical list; `x*1`/`x!1` act only on task 1; one Work Log entry may sit on the close line (the one entry may be a star: `x * <text>` logs it to every worked task), several use child bullets |
| `[N]x[<N>][*<P>][!<M>][~<K>][@<N>]` | Close at exactly N five-minute blocks from the session start (`2x` records 10 minutes; `2x!2` records 10 minutes then completes task 2; `2x0` closes and defers every plain link); the prefix is never a task selection and may lengthen the session, but never records time that has not happened — a size that has not elapsed, a session that has not started, or an unparseable range refuses with a named fix and writes nothing (see [Closing at a size](#closing-at-a-size)) |
| `x [<n>] <entry text…>` | One entry on the close line: with no number it logs to the first task the close works (task 1 for plain `x`, the first eligible worked link for wildcard closes); a leading number names the task, so only the first token is an index (`x 1 3 bugs fixed` logs `3 bugs fixed` to task 1) |
| `x` + `- [<n>] <text>` / `- * <text>` (+ `  - <detail>`) | Several entries while closing: bullets are numbered all or none except star bullets — a numbered bullet logs its text to worked task `<n>`, unnumbered bullets log in order to the close's worked tasks (one worked task takes them all, otherwise bullet `i` logs to worked task `i`), and `- * <text>` logs the same entry to every worked task no other entry in this close logs to; a two-space bullet nests an undated detail under its entry; an inline entry plus bullets fails |
| `+2 x`, `x =`, `x =bugs`, `x =~2`, `x wired the lexer =` | Same-line session-operator chain: whitespace-separated session tokens on one line run left to right exactly like blank-line items; an inline entry sits right after its close with operators trailing (`x wired the lexer =` closes with the entry then starts); `x =~2` closes then starts without link 2 of the next lineup, while `x~2 =` drops link 2 of the running session and then starts |
| `x =` + `- 1 wired the lexer` | Close with a Work Log bullet in a chain: the child lines attach to the line's `x`, so this logs the entry then starts the next session |
| `x=E[s][!][=X] [@route:id ...]` | Record finished work and optionally attach existing tasks; `E` is an optional block count or name (`0` takes no time), `!` permits trimming a closed row's edge, and the optional second `=X` applies the existing close outcomes |
| `@route:block-id=x…` with no other text | Put that existing task into the running session, then close it (own-prerequisite Blocked targets drop those links first; a refused drop keeps today's history link); the `=` is the suffix separator, a `Nx` size may precede the `x` (`@route:block-id=2x!1` closes at 10 minutes), the same selection may follow the `x`, and numbers refer to the post-link lineup |
| `^route:block-id=x…` with no other text | Identical execution; `^` is the active-task spelling |
| `<text> @route:block-id=x…` | Create the new Pomodoro-linked task in the running session, then close it; numbers refer to the post-link lineup |
| `@route^block-id@` | Create the project note `<route>_<block_id>.md`; the `^prj` task is never linked and the daily note is untouched. With `%n`, create a notebook instead (see [Notebook notes](#notebook-notes)) |
| `@route^block-id@#pomodoro` | Same; ` :<id>` Task Links go under the named open Pomodoro, creating that named future Pomodoro when missing |
| `@route:block-id@` | Create the same project note, then **offer** its open task rows as successors of the new `^prj`; explicit ` :<id>` bullets still link, and nothing else links until you pick it with `-p/--pull-in` |
| `@route:block-id@#pomodoro` | Same; explicit links and picked offers go under the named Pomodoro, which is created only when something lands there |
| `- <task> :<task-id>` (project-note bullet) | Name the task, make it Next (`[*]`, or `[?]` when scheduled), and link `[[<stem>#^<task-id>]]` into the Pomodoro the task's type places, or the `#pomodoro` one |
| `- <task> ^<task-id>` (project-note bullet) | Name the task only: `- [ ] #task <task> [created_at:: MINUTE] [created::DATE] ^<task-id>` |
| `@route+block-id` | Ordinary child bullet under an existing task |
| `@route+block-id#drawer <text>` | Child bullet inside the named task drawer |
| `@route+block-id` + bullets, no note text | File each first-level bullet as its own note, drawer bullets into that task's drawers |
| `@route+block-id#drawer` + bullets, no note text | File each first-level bullet as its own note inside that drawer |
| `@route+block-id` with no other text | Ensure the task is Next and relocate its existing open-Pomodoro Task Link to the Pomodoro the task's type places; a task Blocked only by its own prerequisites drops them first |
| `@route+block-id #<type>` with no other text | Retype that existing task, then Ensure Next and relocate its existing Task Link in today's open Pomodoros; refuses if no link exists |
| `@route+block-id!` with no other text | Toggle that task's Pomodoro Task Link: link it when unlinked (Ready and own-prerequisite Blocked rise to Next; other Blocked stay unlinked) or unlink it when linked (lane unchanged) |
| `T < @a+x [@b+y …]` | Create task T, then merge each listed task into it through the explicit merge engine (see [Merging tasks into a new task with `<`](#merging-tasks-into-a-new-task-with)) |
| `T <` / `T < @r` / `T < @r+` / `T < +q` | Incomplete merge-in: pick tasks to merge in (`capture-parse` needs `merge_in_source`); `bob capture` refuses until the picker resolves |
| `%n` | Plain-text note on a Pomodoro, or a notebook on a complete `@parent^id@` caret seal; `%n` does not open task-type completion |
| `%s` / `%s<N>` | `[scheduled::]` N days from today (`%s` is tomorrow); checkbox-bearing captures start Blocked (`[?]`) |
| `%p` / `%p<N>` | Write priority level N (bare `%p` = 1) and roll a scheduled date in that level's window |
| `%c` / `%c<N>` | Capture clipboard content as child bullets (`%c` is one live value; `%c3` is three) |
| `%c!` / `%c<N>!` | Save each clipboard value's text as a linked file (`%c3!` saves three) |
| `%c:<name>` / `%c:<name>!` | Use a [saved clip](#saved-clips) instead of the live clipboard |
| `%c*` / `%c<N>*` / `%c!*` | [Read the clipboard while you type](#expand-a-clip-while-you-type) instead of at capture |
| `%t` | Mark the draft's first item as a template; its rows follow the first blank line |
| `%` | Incomplete directive: add `%c`, `%n`, `%t`, `%l`, `%s`, `%z`, `%p`, `%f`, `%o:<tag>` or write `\%` to keep a literal `%` |
| bare `#` / `%` | Open the task-type or directive menu with no row preselected |
| `#<type>` | Type a new task or retype the existing task it targets (`#fix`); at either item edge, one per item; unknown names are refused |
| `#off`, `#on`, `#offclock`, `#off-clock`, `#untracked` | At an item edge, keep the clock tag as task text; it never selects a type |
| `#` | Incomplete `#<type>` at a parent-line or nested-bullet edge: add a type (`#fix`) or write `\#` to keep a literal `#`; a first-level `- #` names a drawer under a task or a notebook section under a route-only `@nb` list / `%n` body; `#`+digit, `##…`, `#-…`, mid-line, and glued hashes stay prose |
| `#"NAME"` | Same with a quoted name for spaces or punctuation (`#"DEEP WORK"`; punctuated drawers like `WHAT IS SASE?` are reached through the menu or `#"WHAT IS SASE?"`, since `#what-is-sase` does not select them) |
| `\#<type>` | Keep a literal hash tag in the body; escaped markers do not open type completion |
| `- #future-work` | Drawer shortcut on a first-level bullet under a task: nest notes beneath it; completion inserts a whole-bold title such as `- **Future Work**` |
| `- **Future Work**` with nested notes | Bold container header: creates or selects the task drawer; new project notes write `## Future Work`, and `%n` seeds create the same section title |
| `- FUTURE WORK` with nested notes | Ordinary bullet content; it remains a note and does not create a drawer |
| `- #` | Incomplete drawer shortcut under a task, or incomplete notebook section under a route-only `@nb` list / `%n` body: add a name (`needs: ["drawer"]` / `["section"]`) or write `\#`; a complete childless shortcut needs nested notes (`needs: ["drawer_notes"]` / `["section_notes"]`) |
| `- #Section` under `@nb` or `%n` | Notebook section bullet: nested one-line notes file under `## Section`; the selector line is never a note; `\#git` keeps a literal `#git` note |

### Several tasks on one line

Two or more adjacent `@route+block-id` markers name a target run. Bob applies
the line once per task, in marker order, inside the same atomic capture. A
member is any complete, partial, or malformed token accepted by the
sub-bullet marker grammar, optionally with its own glued `#drawer` or terminal
`!` suffix. Plain routes, section routes, colon/caret routes, `^route:id`, and
`!note:id` are not members. Existing quoting, protected Markdown, and escape
rules still apply.

The run fills the one route/mode slot that a single marker uses. Bob removes
type and `%` directives, dependency/relation modifiers, and terminal
schedule/priority markers before route selection; those operations still
apply to each member.

| Position | Meaning |
| --- | --- |
| Start of parent line | The maximal adjacent run selects the tasks; remaining tokens are the note. |
| Entire parent line | Each member gets its existing marker-only operation (Ensure Next, toggle, or retype). |
| End of parent or child line | A run is selected when body text precedes it, as with a single trailing marker. |
| Between prose words | The markers stay literal text. |

Each member has the same meaning it would have if its marker stood alone.
Every task in the run gets the same [task-note stamp](#task-note-stamps).
Suffixes stay local: `@a+x#notes @b+y note` puts the note in ^x's NOTES
drawer and as a plain child of ^y; `@a+x! @b+y` toggles ^x and Ensures Next
for ^y. Note-less child bullets, clipboard notes, `#type`, `%s<N>`/`%p<N>`,
`&`/`*`/`~`, drawers, Ensure Next, and `!` toggle keep their existing
semantics for every member.

Bob validates the whole run before staging it, including duplicate task
identities reached through normalized paths or symlink aliases. Members then
plan in marker order against the same transaction snapshots; any refusal rolls
back the entire capture. A clipboard value is read once per capture invocation, and
each `%p<N>` priority date is rolled once and reused for all members. Identical
warnings from the members are shown once. Errors include the marker that
failed. Human output prints a `targets  @a+x · @b+y` line, and JSON adds
`fanout: {line, position, count, marker}` to the item result and each member
capture.

| Line shape | Each named task gets |
| --- | --- |
| `@a+x @b+y <note>` (or a trailing run) | The same child note, with authored bullets nested beneath it. |
| `@a+x @b+y` plus child bullets | Each first-level bullet as a note; drawer bullets merge into or create each task's drawer. |
| `@a+x @b+y <note> %c` or `%c<N>` | The shared clipboard content under the child note. |
| `@a+x @b+y %c` | Clipboard notes directly under each task. |
| `@a+x @b+y <note> %s3` or `%p1` | The same schedule or rolled priority on each capture. |
| `@a+x @b+y` | Ensure both tasks are Next and relocate their existing Pomodoro links. |
| `@a+x! @b+y!` | Toggle each task's Pomodoro link. |
| `@a+x @b+y #fix` (with or without a note) | Retype both tasks; marker-only input also Ensures Next. |
| `@a+x @b+y %o:hide` (with or without notes) | [Tag](#tags) both tasks, and file the notes under each. |
| `… &p:q`, `… *t:u`, `… ~r:s` | Apply the same dependency or relation for each owner. |

Non-target tokens end the run: `@a+x @b:y note` selects only ^x and leaves
`@b:y note` as text; `@a+x @bob hi` leaves `@bob hi` as text. A malformed
member is still selected and receives its normal error or editor `needs`.
Forced `-r/--route`, `--task`, and `--drawer` destinations keep `@` tokens
literal. A run on a task-list bullet keeps the existing `list_bullet_marker`
refusal. A second route-bearing physical line in the item still triggers the
existing `duplicate_capture_marker` refusal; the run itself consumes one
route slot.

A line whose parent content is only targets (with any terminal modifiers) is
one whole-line run and keeps each marker's marker-only operation; it is not a
split-edge refusal.

Bob refuses two cases before planning writes:

- Repeating a normalized route and exact block ID in one run reports
  `duplicate_capture_target` on the repeated marker: `` `@work+a` names ^a
  twice on this line; name each task once ``. Drawer and toggle suffixes do
  not make duplicate task identities distinct.
- A target at the start and another target after intervening prose reports
  `split_capture_targets` on the trailing target: `` `@a+x` and `@b+y` are at
  opposite ends of the line; put every `@route+id` target in one run at the
  start or end ``. A trailing plain route is not a target, so
  `@a+x note @work` keeps `@work` as text.

`#` is not one marker. Read it by what it is attached to:

| You typed | Meaning |
| --- | --- |
| `remembered the timeout #` | Incomplete type marker: add `#fix` or write `\#` |
| `remembered the timeout %n` | Pomodoro note |
| `@notes#Ideas` | Bullet under a heading in `notes.md`, created if missing |
| `@notes#` | Bullet under any non-`Tasks` heading in `notes.md` |
| `- #future-work` | First-level drawer shortcut: names the `Future Work` drawer (catalog explicit spelling, else the notebook create-title) |
| `@cash+id#notes <text>` | Child under that task's `NOTES` section |
| `@cash+id#coding` with no other text | Ensure Next and retype that existing task to `CODING` |
| `@sase:deep-fix#bugs` | Pomodoro-linked task under open `BUGS`, creating future `BUGS` when needed |
| `@sase:deep-fix#"SASE V18"`, `=#"DEEP WORK"` | Exact-name literal: the quoted spelling is the name, matched by key equality, never by slug or prefix; straight `"…"` and curly `“…”` both lex, `\"` and `\\` are the only escapes, and the token runs through the closing quote |
| `@sase:deep-fix#bugs=-2` | Same, starting a 25-minute session with a 10-minute earlier offset |
| `^sase:deep-fix#bugs` | Link the existing `^deep-fix` task under open `BUGS`; the `#` names a Pomodoro, and `^` is the active-task spelling |
| `+5` | Extend today's current timed Pomodoro by 25 minutes; the `+` is an adjustment, not a sub-bullet |
| `-2` | Shorten today's current timed Pomodoro by 10 minutes |
| `-` | Shorten today's current timed Pomodoro by 5 minutes; a bare sign is one unit, not an incomplete state |
| `++3` | Shift today's running timed Pomodoro 15 minutes later; the doubled sign moves the whole session |
| `--` | Shift today's running timed Pomodoro 5 minutes earlier; a bare doubled sign is one unit |
| `- foo` | Ordinary task text; a bare sign run followed by more text stays prose |
| `+++` | Ordinary task text; a sign run longer than two stays prose |
| `++3 more` | Error: a shift item must contain only the operator; remove extra text, markers, or child lines |
| `Plan +5` | Ordinary task text; a count mid-body stays prose |
| `x` | Close today's running timed Pomodoro; lowercase `x` is the close token, not task text |
| `x1,3!2` | Close keeping tasks 1 and 3 in progress, completing task 2, deferring the rest |
| `x1~2` | Close keeping task 1 in progress, dropping task 2, deferring the rest |
| `x1!2~3` | Close keeping task 1 in progress, completing task 2, dropping task 3 |
| `x0` | Reset a note-free session to the first future placeholder; close (deferring every numbered Task Link) when the session owns a stand-alone note |
| `x*` | Close parking every numbered Task Link |
| `x!` | Close completing every numbered Task Link |
| `x*1` / `x!1` | Close parking or completing only task 1 |
| `x*!2` | Close parking every link except task 2, and completing task 2 |
| `x1*` | Keep task 1 in progress and park every remaining link |
| `x~` | Incomplete: type a task number after `~` (`capture-parse` needs `pomodoro_close_task`) |
| `=` | Start the next future Pomodoro (25 minutes); a bare `=` is a complete start, not an incomplete state |
| `=3` | Start the next future Pomodoro for 15 minutes; a counted `=` token is a start, not prose |
| `=-2` | Start the next future Pomodoro for 25 minutes with a 10-minute earlier offset |
| `=+2` | Start the next future Pomodoro for 25 minutes with a 10-minute later offset |
| `=3 more` | Error: a start item must contain only the token; remove extra text, markers, or child lines |
| `==` | Retired: `` `==` is retired: `=` restarts or swaps the running Pomodoro by itself; write `=` `` |
| `==3` | Retired: `` `==3` is retired: `=` restarts or swaps the running Pomodoro by itself; write `=3` `` |
| `==#bugs` | Retired; Bob removes one leading `=` and prints the corresponding rewrite (`=bugs`) |
| `=bugs` / `=3bugs` | While another session runs, swap `BUGS` in and keep the running ledger / start `BUGS` with fresh 15-minute timing |
| `=bugs` | Start `BUGS` (open whole-slug match, else prefix; completed match starts "again"; otherwise create and start) |
| `=bugs3` | Start `BUGS` for 15 minutes; `=3bugs` starts it with the same timing |
| `=bugs~2`, `=bugs3~2` | Start `BUGS` without link 2, with optional timing; the drop list comes after the timing |
| `=bugs more`, `=deep work` | Claimed: the named-start shape error; a multi-word name can use its hyphen spelling after `#` (`=deep work` teaches `=#deep-work`) |
| `=bugs=3` | Error: timing appears after the name; write `=bugs3` or `=3bugs` |
| `=2fa` | Start `FA` for 10 minutes; write `=#2fa` to select the name `2FA` |
| `@work:outline=bugs` | Link the existing `^outline` task under `BUGS` and start it, exactly like `@work:outline#bugs=` |
| `@work:outline#"SASE V18"` | Same link start under the literally named Pomodoro; the bare `=name` suffix never takes quotes (`@work:outline="SASE V18"` stays prose), so quote only after `#` |
| `@work:outline=bugs@3`, `@work:outline=3#bugs`, `@work:outline=#bugs` | Retired link-start spellings; write `@work:outline=bugs3`, `@work:outline=3bugs`, or `@work:outline=bugs`; a `~<K>` part in a link suffix (`@work:outline=~2`, `=bugs~2`) gets a teaching error because a link start takes a timing and a name, not a drop list |
| `@work:outline#bugs=focus` | New error: name the Pomodoro once (`@work:outline=focus` or `@work:outline#focus=`) |
| `==important== thing`, `==foo`, `== foo`, `===` | Ordinary task text; `==` is retired, and a bare `==` run followed by prose stays prose, which protects Obsidian highlights |
| `==x` | Error: `` `==x` is not a close: close the running Pomodoro with `x` `` |
| `=/` | Split the current Pomodoro (running, else next planned); all merged-in types split |
| `=/build` | Split the open merged Pomodoro whose base is build; all merged-in types |
| `=/build#fix` | Split only FIX out of BUILD + FIX + READ (target must have ≥3 types) |
| `=/#fix` | Same, on the current Pomodoro |
| `=/build foo` | Error: a split item must contain only the token; remove extra text, markers, or child lines |
| `=*build#fix` | Merge planned FIX into BUILD |
| `=*#fix` | Merge planned FIX into the current Pomodoro |
| `=*build#fix#read` | Merge planned FIX and READ into BUILD, in that order |
| `=*` / `=*build` | Merge the next planned Pomodoro below the current/source Pomodoro |
| `=*1`, `=*!2`, `=**` | Unchanged retired-close teaching errors |
| `= foo` | Ordinary task text; a bare `=` followed by prose stays prose |
| `=xx`, `=xa`, `=xmas`, `=Bugs` | Grammar and CLI: named start; `x` followed by more name characters is not close-shaped. In Mac Capture's editor, typing `xx` on a link-close suffix gives `=x!` |
| `=x`, `=X`, `=x2!1`, `=*1`, `=!`, `=x wired the lexer` | Unchanged retired-close teaching errors |
| `=x#bugs` | Unchanged retired error, now teaching `x =bugs` |
| `xx`, `xa`, `x.`, `x-ray`, `xylophone` | Grammar and CLI: ordinary prose; only a plain `x`, a sized `Nx`, or a selection-shaped `x…` token closes. In Mac Capture's editor, typing `xx` gives `x!` |
| `Plan x` | Ordinary task text; a mid-body `x` stays prose |
| `Plan =x` | Ordinary task text; a mid-body `=x` stays prose |
| `X`, `X2`, `X post about the launch` | Ordinary task text; only lowercase `x` closes |
| `X *job:cleanup` | Ordinary blocked-task capture; capitalizing the first letter is the escape for a task that must start with the word `x` |
| `x86 build` | Close claiming task 86 (`x86`); fails unless that Task Link exists |
| `2X4 lumber`, `2x-ray`, `2.5x`, `2 x!2` | Ordinary task text; a capital `X`, a glued non-selection suffix, or a space before the `x` keeps the size from claiming the line — capitalizing is the escape for text that must start with digits and `x` |
| `x made it 2x` | Close with the entry `made it 2x` on task 1: a sized token is never a trail head |
| `x 2x faster` | Close with the entry `2x faster` on task 1: a sized close comes first on its line, after any `+`/`-`/`++`/`--` moves |
| `= 2x` | Ordinary task text; a sized token after a start keeps today's parse, as `= foo` does |
| `0x` | Error: `` `0x` needs at least 1 block: write `1x` to close at 5 minutes, or `x0` to reset the session `` |
| `100x` | Error: `` `100x` is too large: a close size is 1–99 five-minute blocks (`12x` is an hour) ``; three or more digits stay reserved for a possible clock-time close |
| `2x=3` | Error: `` `2x=3` mixes a close size with a past record: `x=` takes its size after `=`; write `x=3` to record 15 minutes, or `2x =3` to close at 10 minutes and then start `` |
| `=2x` | Error: `` `=2x` is not a start: write `2x` to close at 10 minutes, or `=2#x` to start a Pomodoro named X `` |
| `2x#bugs` | Error: `` `2x` always closes the running Pomodoro; remove `#bugs`, or write `2x =bugs` to close it and then start that Pomodoro; `=bugs` swaps it in without closing the running session `` |
| `x *job:cleanup` | Error: `` task relationships need a task owner: '*note:block-id' cannot attach to a Pomodoro operator capture (add task text or '@note+task-id' for the dependent) `` |
| `Plan =3` | Ordinary task text; a mid-body `=3` stays prose |
| `x more` | Close with the entry `more` on task 1, exactly like `x` plus `- 1 more` |
| `x2,3 2 foo bar baz` | Close with the entry `foo bar baz` on task 2; `x 1 3 bugs fixed` logs `3 bugs fixed` to task 1 |
| `x 1` | Incomplete: `` `x 1` is incomplete: type the Work Log text after task 1 `` (`capture-parse` needs `pomodoro_close_log_text`); `x1` keeps only task 1 in progress |
| `x * wired the lexer` | Close with `wired the lexer` on every worked task; same as `x` plus `- * wired the lexer` |
| `x *` | Incomplete: `` `x *` is incomplete: type the Work Log text after `*` `` (`capture-parse` needs `pomodoro_close_log_text`) |
| `x* wired` vs `x * wired` | `x* wired` parks all and logs `wired` to the first worked task; `x * wired` logs `wired` to every worked task |
| `x3,4` + `- foo bar` + `- baz bam` | Close with `foo bar` on task 3 and `baz bam` on task 4, exactly like `- 3 foo bar` plus `- 4 baz bam` |
| `x` + `- wired the lexer` + `- * code review` | Close with `wired the lexer` on the first worked task and `code review` on every other worked task |
| `x` + `- 1 a` + `- b` | Error: bullets are numbered all or none (``start each Work Log bullet with the number of the task it logs to; bullets are numbered all or none: `- 1 b` ``) |
| `x` + `- a` + `- 2 b` | Error: ``Work Log bullets are numbered all or none, and the first one has no task number; to log text that starts with `2`, number every bullet: `- 1 2 b` `` |
| `x3,4` + `- a` + `- b` + `- c` | Error: `` `x3,4` works 2 tasks (3 and 4) but has 3 unnumbered Work Log bullets; start each bullet with the number of the task it logs to: `- 3 c` `` |
| `x` + `- ` | Plain `x`; the placeholder row is ignored |
| `x` + `- 1` | Incomplete: `` `- 1` is incomplete: type the Work Log text after task 1 `` (`capture-parse` needs `pomodoro_close_log_text`) |
| `x` + `- *` | Incomplete: `` `- *` is incomplete: type the Work Log text after `*` `` (`capture-parse` needs `pomodoro_close_log_text`) |
| `x2` + `- a` + `- * b` | Error: ``every task `x2` works (1 task: 2) already has its own Work Log entry, so `- *` has no task left to log to; drop the `- *` bullet`` |
| `+2 x` | Extend by 10 minutes, then close; exactly like `+2`, blank line, `x` |
| `x =` | Close the running session, then start the next future Pomodoro; on a last-entry close with nothing carried, that start re-creates a childless continuation of the closed session |
| `x =bugs` | Close the running session, then start the open `BUGS` Pomodoro; a session switch in one line |
| `=bugs +2` | Swap `BUGS` in, then extend it by 10 minutes; session operators chain left to right exactly like blank-line items |
| `=~2` | Start the next session without queued Task Link 2 |
| `=3~2,4` | Start the next session for 15 minutes without links 2 and 4 |
| `=bugs~2` | Start the open `BUGS` Pomodoro without its link 2 |
| `=3bugs~1,3` | Start `BUGS` for 15 minutes without links 1 and 3 |
| `x =~2` | Close the running session, then start the next one without link 2 of that session's own lineup (the links `x` carried into it) |
| `=~2 +2` | Start without link 2, then extend by 10 minutes |
| `=~` | Incomplete: type a task number after `~` (`capture-parse` needs `pomodoro_start_task`) |
| `=~2,` | Incomplete: type a task number after `,` (`capture-parse` needs `pomodoro_start_task`) |
| `=~0` | Error: task numbers start at 1 |
| `=~2,2` | Error: `` task 2 is listed twice in `=~2,2` `` |
| `=~,2` | Error: `` expected a task number before `,` `` |
| `=~2~3` | Error: `` use one `~` list: `=~2,3` `` |
| `=~2!3` | Error: `` a start can only drop Task Links; `!` completes them when you close (`x!3`) `` |
| `=~2#bugs` | Error: `` write the drop list after the name: `=bugs~2` instead of `=~2#bugs` `` |
| `=~2a` | Error: `` `=~2a` is not a drop list: write `~`, then comma-separated task numbers (for example `=~2,3`) `` |
| `=~ 2` | Error: `` write the task numbers right after `~`, with no spaces (for example `=~2,3`) `` |
| `=#~2` | Error: the existing empty-name error on `=#` |
| `= ~2` | Ordinary task text; a bare `=` followed by separate text stays prose |
| `=#deep-work` | Start the open `DEEP WORK` Pomodoro now for 25 minutes; whole-slug match wins, else prefix (`=deep` matches too) |
| `=#"DEEP WORK"` | Start `DEEP WORK` exactly as spelled: key equality finds the open entry, a completed-only match creates a new session keeping that entry's spelling, otherwise a new session is created with the literal's canonical name; `SASE V18` and `SASE-V18` stay distinct |
| `=#"BOB"` with `BOB BUILD` open | Creates `BOB` instead of selecting `BOB BUILD`: a literal never prefix-matches |
| `=#"DEEP` | Incomplete: type through the closing quote (`capture-parse` needs `pomodoro_name`); an unterminated literal is never a mistake |
| `=3bugs` | Start the open `BUGS` Pomodoro now for 15 minutes |
| `=bugs3` | Start the open `BUGS` Pomodoro now for 15 minutes (`=3bugs` puts the timing first) |
| `=bugs3~2` | Start `BUGS` for 15 minutes without task 2 (`~` always follows the timing) |
| `==#bugs@3` | Retired: `` `==#bugs@3` is retired: `=` restarts or swaps the running Pomodoro by itself; write `=bugs3` `` |
| `=~2@3` | Start without task 2 for 15 minutes (`=3~2` typed last) |
| `x!1@2` | Close keeping task 2 in progress and completing task 1 (`x2!1` typed last) |
| `x@2` | Close keeping only task 2 in progress (`x2` typed last) |
| `x@` | Incomplete: type a task number after `@` (`capture-parse` needs `pomodoro_close_task`) |
| `x2@3` | Error: lists the in-progress tasks twice (`x2,3` or `x@2,3`) |
| `==#bugs@` | Retired: `` `==#bugs@` is retired: `=` restarts or swaps the running Pomodoro by itself; write `=bugs` `` |
| `=3#bugs@5` | Error: gives the timing twice; write one timing (`=3bugs` or `=bugs5`) and omit the redundant `#` |
| `x @2 foo` | Error: `` write the task numbers right after `x`, with no spaces (`x@2`); to log text that starts with `@2`, put the task number first: `x 1 @2 foo` `` |
| `=#` | Incomplete: type a non-bare Pomodoro name after `#` (`capture-parse` needs `pomodoro_name`) |
| `=# bugs` | Error: remove the space and use the bare spelling (`=bugs`) |
| `=deep work` / `=#deep work` | Error: join a multi-word selector with `-` (`=#deep-work`) or use an exact literal (`=#"DEEP WORK"`) |
| `=bugs=3` | Error: write the timing beside the name (`=bugs3`) or before it (`=3bugs`) |
| `=bugs+2` | Start `BUGS` 10 minutes later; a trailing `+` after a bare name is later-start timing |
| `x#bugs` | Error: `` `x` always closes the running Pomodoro; remove `#bugs`, or write `x =bugs` to close it and then start that Pomodoro; `=bugs` swaps it in without closing the running session `` |
| `=3#bugs more` | Error: a named start item must contain only the token; use `=3bugs` and remove extra text, markers, or child lines |
| `= -2` vs `=-2` | `= -2` starts 25 minutes then shortens 10 minutes; `=-2` is one 25-minute start with a 10-minute earlier offset, while `=+2` starts 10 minutes later |
| `- -` | Two bare adjustments in a row; lines made only of bare operators are chains, not prose |
| `@cash^goog-exit@` | New project note `cash_goog_exit.md`; the `@` is a project-note seal, not a sub-bullet |
| `@cash^goog-exit@#bugs` | New project note with its ` :id` Task Links under the Pomodoro named `BUGS`; the `#` names a Pomodoro, not a task drawer |
| `@cash:goog-exit@` | New project note `cash_goog_exit.md`, then its open tasks are offered; only `-p` picks (and explicit ` :id` bullets) are linked |
| `@cash:goog-exit@#bugs` | Same; links and picks go under the Pomodoro named `BUGS` |
| `@cash^goog-exit+`, `@cash^goog-exit+#bugs`, `@cash:goog-exit+`, `@cash:goog-exit+#bugs` | Retired project-note forms; the error teaches `@cash:goog-exit@` (choose tasks to link) and `@cash^goog-exit@` (link none), with `#bugs` carried over |
| `@cash^goog-exit#bugs@`, `@cash:goog-exit#bugs@` | Error: the `@` seal goes right after the block ID (`@cash:goog-exit@#bugs`); after `#bugs` it would be part of the Pomodoro name |
| `@sase:deep-fix#bugs+` | Pomodoro-linked task under the Pomodoro named `BUGS+`; a trailing `+` after a `#name` stays part of the Pomodoro name |
| `Fix it @sase #now` | Refused with `type_not_configured` unless `NOW` is configured; the bare `@sase` route adds the heading hint |
| `Fix it #now @sase` | Refused with `type_not_configured` unless `NOW` is configured; the bare `@sase` route adds the heading hint |
| `@sase:deep-fix #now` | Refused with `type_not_configured` unless `NOW` is configured |
| `Fix it @sase #n` | Refused with `type_not_configured` unless `N` is configured; the bare `@sase` route adds the heading hint |
| `Fix it @sase^parser#fxi` | Refused: type a new task with a separate marker, such as `@sase^parser #fix` |
| `@sase+parser#fxi` | Incomplete drawer capture: add note text or child bullets |

A separate `#<type>` token after `@route^id` types the new task. After
`@route+id`, it retypes the existing task in the same transaction; a glued
`#drawer` suffix names a task drawer for the child bullet. A `#` in the middle of the body stays ordinary text.
`@route::id` is retired; use `@route^id` for an ordinary task with a block ID.

Leading `@route text` is accepted only on an item's first physical line. Later
lines in the same item take trailing markers only. `@@...` has no such
restriction: a declaration token may appear on any parent or authored child
line. Terminal `%s<N>`, `%p<N>`, `%...`, and `@...` markers configure the whole
item no matter which of its lines they appear on.

## `bob capture`

```bash
bob capture [OPTIONS] [--] [TEXT]...
```

Captures tasks, ordinary Markdown bullets, task sub-bullets, or reference links
without requiring desktop Obsidian to be open. Reference links queue for
background capture as described in [Saving links](#saving-links-to-your-reading-queue).
`TEXT` is one or more physical lines: the first nonblank line is the captured
parent, and whitespace within each line is
normalized, but line breaks are meaningful -- see "Authored sub-bullets"
below for the bounded hierarchy later lines accept. Task mode writes
`- [ ] #task <text> [created_at:: YYYY-MM-DDTHH:MM] [created::YYYY-MM-DD]` when
unscheduled, or `[?]` when a scheduled property is resolved, and routes to
`mac_inbox.md` by default; bullet mode writes into a selected non-`Tasks`
section as described below. The created date uses the local date from
`BOB_NOW`, `DATE`, or the system clock.

An ordinary new task also records its birth minute. The `created_at`
companion comes from the same clock sample as `created`, one per draft, and
sits directly left of the line's Tasks suffix: before `[created::]`,
`[priority::]`, `[scheduled::]`, and `^id`, and before a trailing tag such
as `#off` or `#agent`. A `%f` birth reads `[fresh::] [created_at::]
[created::]`. Bob omits `created_at` if the body has `[repeat::]` or
`[created::]`. Ordinary task capture still appends today's `[created::]`
even when the text includes a creation date. Bullets, drawers, and notes
have no task minute ([witness rule](task-instants.md#witness-rule)).
Requirements added later can carry their own
[birth minute](#requirement-birth-minutes).

Every task line a capture closes records its close minute the same way:
`!` completes and the embedded subtasks they close, complete and cancel
labels, Close Card and successor-offer verdicts (`-x` / `-X`, a blank-reason
cancel included), Gmail Task closes, and the tasks a live Pomodoro close
completes. The `closed_at` companion comes from the draft's one clock
sample, the same as the close date and any Cancel Log stamp, so every close
in one capture shares one minute. It sits directly left of the Tasks suffix,
beside `[completion::]` or `[cancelled::]`:
`- [x] #task Fix flaky gkeep test [closed_at:: 2026-10-05T09:30] [completion:: 2026-10-05] ^fix-flaky`.
A sized Pomodoro close stamps the draft's minute, not the earlier session
end. For a [recurring close](recurring-tasks.md#done-planning), the closed
occurrence gets `closed_at` and the new occurrence gets a creation date
without a minute. Ordinary closes dated another day and the tasks a
[past recording](#recording-a-past-pomodoro) completes get the date alone
([witness rule](task-instants.md#witness-rule)).

### Settle: every changed note leaves grouped

Capture settles every Markdown note it changes in the same write. That covers
the status groups and the badge row on eligible area and project notes, in the
[layout](task-status-hooks.md#one-section-or-three) that
`plan.split_lane_sections` asks for, plus the local future-schedule `[?]` rule.
Capture writes nothing and reports `note_changed` when the config or an agent
note it read for this changes before the write. Dry-run previews the settled bytes. Every
emitted line coordinate is post-settle: `parent_line`, `task_blocks`,
`section_blocks`, `open_notes`, `inbox_route` moved lines, `project_note` moved
and successor lines, and the jump landing. See
[Writers settle note-local structure](task-status-hooks.md#writers-settle-note-local-structure).

### Routing and insertion

Automatic routing uses a leading `@route text` prefix when present; otherwise a
trailing `text @route` suffix is used. A draft-wide `@@route` declaration,
described below, supplies the same destination
to every item that has no local route or mode marker.
Route names use `A-Z`, `a-z`, `0-9`, `_`, and `-`, are lower-cased, and write
to `<route>.md` at the vault root. A notebook destination makes the item a
note instead of a task (see [Notebook notes](#notebook-notes)); the item-local
route wins, otherwise an eligible item inherits the one draft-wide `@@route`.
Existing target files, including
`mac_inbox.md`, prefer a Markdown `Tasks` section: new captures insert after
the last top-level `#task` block in that section, or after one blank line below
the `Tasks` heading when the section has no tasks yet. When
a status-count badge row sits directly below
the heading (written by capture, `bob ref today`, or `bob task reconcile`),
the empty-section insertion point is below that row. Files without
a `Tasks` section keep the older fallback of inserting after the last top-level
`#task` block and its indented continuation lines, or appending at EOF.

### Global destination declaration

A global declaration is a whitespace-free `@@<route>` token anywhere in the
draft. It may sit at the end of an item, on an authored child line, in the
middle of a line, or on a line by itself:

```text
Buy milk @@groceries
```

```text
Parent task
- child detail @@work
```

```text
First task

Second task @@foo
```

A physical line whose tokens are all `@@...` declarations is metadata only. It
is removed before blank-line item splitting, so the historical top-of-draft
spelling still behaves the same:

```text
@@foo
First task

Second task
```

```text
@@foo

First task

Second task
```

`@@<route>` sends every otherwise-unrouted item to `<route>.md` as a task,
or as a notebook note when the destination is a notebook. Two unrouted text
items plus `@@dev_tools` become two notebook notes, preserving order and
local-route overrides. Authored children stay nested under their own capture
parent. Route validation matches `@route`.

`@@` stays draft-wide and does not start a notebook list. A dash-led item
under a notebook `@@` route is ambiguous and refuses; use an explicit route-only
`@notes` header for list notes:

```text
@dev_tools
- a
- b
```

The declaration is metadata, never capture text: it is absent from item counts,
semantic capture text, preview bodies, and note contents. A draft that contains
only a declaration fails with an actionable "add a capture item" error. `@@` is
reserved for this grammar. A second declaration fails with a duplicate global
destination error naming both lines:

```text
@@foo
Buy milk @@bar
```

Unsupported forms such as `@@foo#Ideas`, `@@foo^id`, `@@foo:id`,
`@@foo+id`, `@@foo^id@`, and `@@foo:id+` are errors
rather than literal task text. Notebook globals with a place or ID suffix
(`@@nb#sec`, `@@nb^id`, `@@nb+id`) refuse with `invalid_global_destination`:
put the place on the item (`@nb#sec`). Wrap `@@...` in inline code to keep
it literal.

An item-local marker still wins for that item. If the same item also owns the
declaration, `bob capture-parse` reports a `global_destination_shadowed`
warning and `bob capture` surfaces the same warning:

```text
Buy milk @dev @@groceries

Other task
```

Here `Buy milk` routes to `dev.md`; `Other task` inherits `groceries.md`.

Do not combine a textual `@@` declaration with `--route`, `--section`, `--task`,
or `--drawer`. Clipboard, scheduling, priority, dry-run, formatting, and
stdin remain composable.

Each real item resolves in this order:

1. An item-local route or mode marker wins. That includes `@bar`, `@bar+b-id`,
   `@bar#...`, `@bar^...`, `@bar:...`, `@bar^id@`, and a `%n`.
2. Otherwise inherit the complete `@@...` declaration.
3. Otherwise keep today's `mac_inbox.md` task default.

A local override is not a duplicate-route diagnostic merely because a declaration
exists. Later items still see earlier staged edits to the same note or parent,
and any failure rolls every target back.

### Scheduling and priority

Append a `%s` or `%s<N>` task directive at either edge of any physical line
to schedule the capture `N` days from today (`%s` alone is tomorrow).
Only other markers may stand between the token and the line edge, and masking
preserves the leading-route rule, so `%s3 Buy milk @home` routes to `@home`.
The token is removed from the body and adds
`[scheduled::YYYY-MM-DD]` after the created stamp. Checkbox-bearing captures
with a resolved scheduled property start Blocked (`[?]`), including `%s0`.
Ordinary bullet and sub-bullet captures still render without a checkbox.
`N` is a non-negative integer. An offset that cannot be added to today
inside the representable calendar — for example `%s9999999999` — fails
before any write. Human output is
`bob capture: scheduled offset is out of range` (exit 2). With
`--format json`, stdout is
`{"ok": false, "error": "scheduled offset is out of range"}`. A `%p<N>`
roll that lands outside that calendar uses the same error.

Append a `%p` or `%p<N>` task directive at either edge of any physical line
to write a priority level, where `N` selects
the Nth level in the bullet-property config file. A bare `%p` means `%p1`.
Bob looks for that file at
`BOB_CONFIG_FILE`, then `$XDG_CONFIG_HOME/bob/config.yml`, then
`~/.config/bob/config.yml` — the same file the Obsidian picker reads. A missing
or unreadable file is an error; `%p<N>` has no built-in default levels. There
is no `%p0`: P0 means no priority level. The
currently deployed file uses four levels:

| N | Label | Value    | Day window |
| - | ----- | -------- | ---------- |
| 1 | `P1`  | `high`   | 2-7        |
| 2 | `P2`  | `medium` | 8-30       |
| 3 | `P3`  | `low`    | 31-90      |
| 4 | `P4`  | `lowest` | 91-365     |

The token writes `[priority::<value>]` and rolls a random
`[scheduled::YYYY-MM-DD]` date inside that level's day window. Each capture
rolls independently, so a `--dry-run` preview differs from the real capture
unless `BOB_PRIORITY_ROLL_SEED` is set. A task with no priority field is
implicitly P0 (do it now, no roll), so there is no `%p0`. An explicit `%s<N>`
wins the scheduled date; `%p<N>` still writes the priority. A rolled `%p<N>`
date also writes a `🗓️ **SCHEDULE LOG**` child bullet with one dated `🎲 …`
entry recording why, byte-for-byte matching what the Obsidian
Task Card picker writes for the same level with no reason prompt:

```markdown
- [?] #task someday idea [created_at:: 2026-08-07T09:05] [created::2026-08-07] [priority::lowest] [scheduled::2026-11-06]
	- 🗓️ **SCHEDULE LOG**
		- *2026-08-07 09:05 · 2026-11-06* — 🎲 P0 → P4 · in **91** (91–365) days
```

The italic lead opens with the run's `YYYY-MM-DD HH:MM` write stamp: one
clock read per `bob capture` run, shared byte-identical by every Schedule
entry that run writes, across every target.

The bold number is the exact relative day offset selected for that scheduled
date. The parenthesized range is the configured priority window.

A `%p<N> %s<N>` capture writes no entry, since `%s<N>` wins the scheduled date
and no roll happened. A `%p<N>` past the configured level count is a usage
error (exit 2). The message is
`%p<N> is not a configured priority level; use %p or %p1 through %p<count> (<labels>)`.
Any resolved scheduled property makes a checkbox-bearing capture start Blocked
(`[?]`); `bob task reconcile` still reconciles tasks whose schedules are
edited later.

`%p`/`%p<N>` lives at either line edge, so a mid-line
amount stays text: `Pay $3 to Bob`. A trailing `$<N>` inside the configured
levels is retired and teaches `%p<N>`; `Pay Bob $50` and `$19.99` stay prose.

To keep a trailing dollar amount as task text, escape it the same way as
`\&` / `\*`: `Pay Bob \$3` writes body `Pay Bob $3` with no priority, and
`Pay Bob \$3 %p2 @cash` writes body `Pay Bob $3` at level 2 routed to
`cash`. Elsewhere `\$` stays verbatim (`cost \$3 today` keeps the
backslash). Shell quoting is no longer needed for priority: `%p2` has no `$` to expand.

#### Snoozing until later today with `%z` {#capture-snooze}

Append one `%z<when>` task directive at either edge of the parent line,
before or after its route. It accepts the shared [snooze time grammar](snooze.md#time-grammar):
`1530`, `15:30`, `3:30p`, `3p`, `19`, `+45m`, `+2h`, `+1h30m`, and the
next-occurrence-today reading of bare `330`. Relative offsets round up to a
multiple of five minutes and are added to the current minute: at 12:03
`+45m` wakes at 12:48 while `+2m` rounds up to five minutes and wakes at
12:08. Bob resolves and validates the value through the same
zoned clock used by `bob snooze`; `BOB_NOW` fixes that clock in tests, and
`BOB_DAY_FILE` selects the daily note. Only a future time today is accepted.
Past, tomorrow, daylight-saving gaps, duplicate `%z` markers, and
combinations with `%s<N>`, `%p<N>`, a Pomodoro name, session start/close, or
another `!` operation refuse the whole draft before writes. A bare `%z` is
incomplete and opens the time picker. For later days,
use `%s<N>`.

`@jobs:email-dan-eod %z1530` snoozes one existing eligible task. Ready tasks
become Next; Next and In Progress task lines stay unchanged. A snooze does not
pull a schedule forward or remove prerequisites, so locally or inherited
Blocked tasks refuse. Event Tasks, completed or cancelled tasks, and
non-task targets also refuse. Retime an active row with another `%z` time;
the resolved task identity can have only one active row. Trailing `z:<when>`
is retired and teaches `%z<when>`.

`Fix sink @home %z19` creates a Next task and snoozes it without placing a
Pomodoro link. `- Fix sink @home %z19` does the same for a routed task list
item. The normal capture block-ID helper mints an ID when none was authored
and preserves an authored ID. This form commits an ordinary routable task;
notes, drawers, references, records, requirements, session operations, and
navigation forms have no snoozable task target. A `%z` on a child line
refuses: put it on the first line.

While a task is snoozed, `@jobs:email-dan-eod` links it now using ordinary
capture placement, carries the snooze row's child notes to the destination,
and removes the active row. `@jobs:email-dan-eod!` drops only the active row;
it does not wake, complete, cancel, or toggle the task. The drop spelling
must stand alone and refuses when no active row exists. See
[Snoozed tasks](snooze.md) for row editing, wake behavior, and the complete
clock and refusal contract.

`capture-parse` exposes the full `%z` token as a `spans[]` row with
`kind: "snooze"` and UTF-8 byte offsets. `capture-complete` exposes a
`snooze` context whose replacement range covers the full token; typed `%z<partial>`
values map to full-token `%z<HHMM>` replacements with no trailing space.
Candidate `replacement` is a literal four-digit `HHMM`; `label` keeps its
earliest source, such as `15:30 · after Yogi interview` or `+1h · 16:00`. The menu
orders future meeting ends first, then valid `+30m`, `+1h`, `+2h`, then future
times already used in today's `## Snoozed` section. It deduplicates by minute,
keeps the first label, and filters typed prefixes without changing source
order. A deduplicated event-labelled row still matches its relative prefixes
(for example `+1` and `+1h` still find the `13:00` event row) through private
filter aliases that never appear in JSON. A bare `%z` opens with
`initial_selection: "none"`; typed queries omit that field.

Capture results add an optional `snooze` object for these operations:

```json
{
  "snooze": {
    "action": "add",
    "time": "1300",
    "wake_at": "2026-11-25T13:00:00-05:00",
    "route": "home.md",
    "block_id": "fix-sink",
    "daily_file": "2026/20261125.md"
  }
}
```

`action` is `add`, `retime`, `link_now`, or `drop`. `time` and RFC 3339
`wake_at` appear for `add` and `retime`; `row` is the final one-based daily
note line when the active row remains. `route`, `block_id`, and `daily_file`
identify the task and daily note for every action. Dry-run reports the same
planned snooze object as a real capture, without writing. Human output says
`snoozed until 13:00` or `dropped snooze`; link-now uses the ordinary link
summary. See [JSON outputs](reference/json-capture.md#capture-snooze).

#### Fresh tasks with `%f` {#fresh-tasks}

Append `%f` or `%f0` at either edge of any physical line to capture a task
that is already reviewed, so it skips today's GTD walk. `%f` creates fresh
Next (`[*]` plus `[fresh:: today]`); `%f0` creates fresh Ready P0
(`[ ]` plus `[fresh:: today]`, with no priority field). One run resolves one
local date, shared by template rows. The gesture adds no Task Link, block ID,
priority, refresh interval, keep streak, or Rotten Log. `%f` composes with
`%c`, `#type`, free clock tags, `~` / `*`, and `<`. A new-task `@route:id`
link, including a list bullet's trailing ` :id`, is written as `@route^id`:
it has no Task Link or Pomodoro creation, just like typing `^`. Its `&`, `*`,
`~`, `%c`, `#type`, `%o:<tag>`, and derived Blocked behavior match the caret form.
`#<pomodoro>`, `=<X>`, and `=x` on the `:` link refuse because they need the
Pomodoro destination. This rewrite follows the `%z` new-task link rewrite.
A derived schedule or prerequisite still yields `[?]` Blocked, and the stamp
stays for TICKLER recovery. `%f` refuses on existing-task items,
child lines that write notes, records, notebooks, references, `%l`, `%n`,
transfers, Pomodoro starts, list headers, new `^prj` lines, recurring or
PRE/POST rows, and destinations outside freshness scope; `%f0` also refuses
when a `*` prerequisite would promote the task to Next. `%f` / `%f0` with `%s`, `%p`, or `%z`
on the same line refuses: they answer the same "when does this return"
question. `%f1`–`%f9` teach the fresh/priority split. A `%f0` birth stamp
counts toward the daily `✓ N today` upkeep meter like any Ready stamp. JSON
gains additive `fresh` and `fresh_lane`; human output adds `· fresh Next`,
`· fresh Ready`, or `· Blocked · fresh`.

### Typing tasks with `#<type>`

Add a free-standing `#<type>` marker at either item edge (`#fix Fix it`,
`Fix it #fix`). A slug starts with an ASCII letter and uses letters, digits,
and hyphens (`#fix`, `#deep-work`); quote spaces or punctuation
(`#"DEEP WORK"`, `#"Q&A"`). A free-standing bare `#` at an item edge is an
incomplete type marker: add a type (`#fix`) or write `\#` to keep a
literal `#`. A leading `# Heading text` is therefore incomplete, and
`\# Heading text` is the literal. `#` plus a digit, `##…`, `#-…`, mid-line
`#`, and glued hashes stay ordinary prose. Escape a marker as `\#fix` to
keep the literal `#fix` text in the body. The retired `t:` spelling is
ordinary prose.

A `#` that begins a first-level authored bullet (`- #future-work`) names a
drawer, never a type. Nested `  - #fix` still types. Type markers keep
working at every line's trailing edge and on the parent line.

The clock tags `#off`, `#on`, `#offclock`, `#off-clock`, and `#untracked`
stay as typed at either item edge and are written onto a newly captured task.
They are not task types, even if a matching type exists in configuration or
history. `%o:off` writes the same `#off` without typing it (see
[Tags](#tags)); for an existing task, use `%o:<tag>` on its `@route+id` line
or press `g` on its Task Card to open Tags. The same
spellings are reserved in `types:` and rejected by
`bob types rename` and `bob types split`.

The active agent request tag is `#agent`. The exact retired spellings
`#agent_plan` and `#agent_research` remain reserved as task tags, never task
types, so history keeps its meaning. Bob capture refuses either spelling in a
new task and teaches its recipe replacement. An escaped or code-form mention
stays ordinary text. `#agents` and `#agent-x` remain ordinary type markers,
and unique-prefix expansion for other `a…` types keeps working. An item that
names an existing task (`^block`, `@route+block`) still refuses a typed active
`#agent` tag with `agent_tag_on_existing_task`; use `%o:agent` on its
`@route+id` line or press `g` on its Task Card to add the tag. `%o:agent`
writes `#agent` on new tasks and eligible open existing tasks. When the agent
signature resolves (`agent.name_env`; see [Agent-signed
notes](records.md#agent-signed-notes)), every Bob writer refuses a write that
would add a family tag the file did not already have, or reopen a closed task
that carries one, with `agent_request_refused`: agents cannot request agents,
so ask Bryan to add `#agent`. That covers capture, task edits (move, restore,
merge, relate, tidy, drawer rename), record notes, vault-wide renames and
catalog syncs, Gap Notes, Pomodoro naming, period drafts and updates, and gcal
and gkeep pulls. Removing a family tag and editing beside one that is already
present stay allowed.

The marker types a new task with an explicit block ID
(`Fix it @sase^fix-x #fix`). A separate `#type` token on `@route+block-id`
retypes the existing task in the same transaction; a marker-only item also
ensures Next. With a body, the glued `@route+block-id#drawer` suffix keeps
its drawer meaning. A marker on a
whole-item link or a relationship-only owner also retypes its existing
subject task. Each item accepts one marker, and a marker alone still needs a
task.

Separate markers work at either item edge, including a leading route such as
`@sase^parser #fix Fix the parser`. Literals may contain spaces, for
example `@sase^parser #"DEEP WORK"`. A glued `#` after `^id` is refused;
after `+id` it names a drawer. An unconfigured name refuses with
`type_not_configured`: Bob may suggest up to two marker spellings with
`did you mean`, then explains how to add the type or escape the marker. A
marker on a bare `@route` adds a heading hint. When the refused name is a
[tag](#tags) on a new task, as `#hide` is, the refusal teaches the tag
directive instead: "`#hide` is a tag, not a task type — write `%o:hide`".

Exactly one marker per item. A second marker fails with the duplicate
`type marker (#<type>)` error. The marker types the item's subject task; it
never types prerequisites, blocked tasks, or relation targets. A marker on a
note-heading bullet, project note, reference, Pomodoro note, or
completion/close/start/adjust/shift/split/merge gesture is refused with a teaching error.
A link-close suffix (`@route:id=x`) also refuses: remove the close gesture
to capture a task.

Type leads: accepting a configured task type from the `#` menu at the start
of a new-task item also types that type's lead word (`#f` accepts to
`#fix Fix ▌`, with the caret after the typed word). A separated title already
after the caret is preserved, with the lead inserted after its first space or
tab (`#f stranded escalations` becomes `#fix Fix stranded escalations`). A
unique-prefix expansion that selects a row with a lead applies both the marker
and lead in one typed key (`#w` → `#write Write ▌` when `WRITE: Write` is
configured). At an empty item start, type `/` to open the menu; a space or tab
immediately after the caret may precede existing title text. Configure leads
with the `capture.type_leads` mapping of type to one-line lead; without it the
menu behaves exactly as before. A lead applies only at the start of a
new-task item — an empty panel, a route-first item, any item of a bulk draft,
or after an edge clock tag — never on a child bullet or continuation line,
after existing title text, on an existing or refused subject, or on template,
record, notebook, or project-note items. A lone trailing route token such as
`#f @sase` stays lead-free because adding a title could change the token's
meaning; a title followed by a destination placeholder may receive the lead
when the parser preserves its incomplete destination. Shell completion and
every write path stay lead-free. The inserted word is ordinary editable title
text: on a unique-prefix expansion, Backspace or ⌘Z first removes the lead and
a second press peels the marker; Tab is consumed, and Return / ⌃↩ / ⌘↩ stay
consumed while the lead is untouched. In the `#` menu, Backspace or ⌘Z right
after an untouched lead removes it, and accepting with ⌃↩/⌘↩ skips the lead
and keeps today's "needs a task" refusal.

Type accelerators: configure a one-letter key drawn from each type's name in
`capture.type_accelerators`. For example, `CHORE: c` and `CLEAN: l` make `#c`
expand to CHORE and `#l` expand to CLEAN, even though both names start with C.
The same keys work in `=` and `x=` menus. Accelerator letters must be unique;
ordinary multi-letter prefixes such as `#ch` and `#cl` keep working.

Retyping an existing task stages the `[type::]` field edit before the
gesture runs, so a bare link places by the new type. The live Task Link is
then relocated so it keeps agreeing with the new type (D8): Ensure Next
already moves the link to its typed placement, while already-queued links,
relationship-only owners, and toggles that link an already-linked task run
the shared relocation applier. The item reports `type_relocation` when the
ledger moves; types are never refused. Closed targets are refused:
closed tasks keep their fields as history.

If a `#type` retype renames or moves an open timed entry, capture re-stamps
that entry's clock from its post-retype links in the same transaction, even
when the child lines did not change. A retype that leaves the entry in place,
hand edits to a task type or `[root::]`, and note-default edits keep the
running key until close re-stamps it.

With a configured `types:` vocabulary, only its entries are accepted.
Without one, only names already present in Pomodoro history are accepted;
inventory labels are excluded. Literals match by key, and slugs also try
spaces for hyphens. Unknown names fail transactionally with code
`type_not_configured`, including in dry-run mode. Bob suggests a nearby
configured type when available and explains how to add a type or keep the
text as an escaped tag. When the item also names a Pomodoro (`#NAME` in a
Pomodoro-link position), the marker sets the task's type before landing.
A destination with type components gains that type if missing. A container
(a name with no type components) keeps its name and the task's type, with a
warning. A MEET type destination changes a different effective type to MEET.

### Tags (`%o:`) {#tags}

`%o:<tag>` tags the new task its line creates. Like every task directive, it
sits at either edge of its physical line, and Bob writes the tag after the
task text, byte-identical to typing that tag there.

```bash
bob capture 'Walk the dog %o:off'
bob capture '%o:hide Renew the passport @home'
bob capture 'Triage the inbox rules @work^triage-rules %o:agent'
bob capture 'Plan the move @work^plan-move %o:agent %sase: #plan'
bob capture 'Research the issue @work^research-issue %o:agent %sase: #research_swarm'
```

**On an existing task.** Beside an explicit `@route+id`, `%o:<tag>` tags that
open task and changes nothing else about it: not its status, dates,
prerequisites, or Task Links. Only `%o:agent` does more: it [links the task into
today](#agent-links).

```bash
bob capture '@work+preview %o:agent'
```

Notes for the same task can share the item. The tag goes on the task and the
notes are filed under it, in one write:

```text
@work+preview %o:agent
- See the epic bead for context.
- Think hard about the best way to do this.
```

```markdown
- [*] #task Fix preview [fresh:: 2026-12-23] #agent ^preview
	- *2026-12-23 10:00* — See the epic bead for context.
	- *2026-12-23 10:00* — Think hard about the best way to do this.
```

The result is what two items would write, the tag first and then the notes, and
if either would be refused nothing is written. The notes can take any shape that
files under a `@route+id` task: a same-line note, [several
bullets](#several-notes-at-once), requirements, a drawer, [clipboard
notes](#clipboard-notes), or a `#type` or `&`/`*`/`~` link beside them. A
[SASE recipe edit](#sase-recipes) can join too, with `%o:agent` as the only tag
beside it. In a [run of targets](#several-tasks-on-one-line), every task gets the tag and the
notes.

The rules for the task itself:

- It must resolve to one open task. A bare `@route+id` still means Ensure
  Next. A tag skips that, and every tag but `#agent` leaves the daily note alone.
- A tag the task already has changes nothing and succeeds.
- A different agent or clock tag refuses with `tag_conflict`. Use Task Card
  Tags to swap it.
- Without notes, only a recipe edit fits beside the tag. A drawer, `#type`, or
  `&`/`*`/`~` link needs those notes. Toggles (`!`), `%f`, and `%z` never fit.
- `@route:id` and `^route:id` links take no tag. Write `@route+id`.
- Protected markup and a project's own `#hide` still refuse.

<a id="agent-links"></a>
**`#agent` links the task into today.** A task that you hand to an agent belongs in
today's note, so the capture that tags it also links it there:

```bash
bob capture --dry-run '@sase_bob^nightly-sync Fix the nightly sync %o:agent'
```

```text { .no-copy title="Output" }
[dry-run] ok would capture  sase_bob.md
  - [*] #task Fix the nightly sync [fresh:: 2026-12-22] [created_at:: 2026-12-22T10:00] #agent [created::2026-12-22] ^nightly-sync
  🍅 links under FIX                         plan 11 → 12 of 13
```

- The link goes under the first open Pomodoro of the task's type, never into a running
  session. [The rule](agents.md#today-rule) has every outcome.
- Tagging a task is a pull by hand. A linked Ready task becomes Next and gets a
  [`[fresh::]` stamp](freshness.md), as if you had linked it yourself.
- A link that the same draft makes stays where you put it: `@note:id`, a Pomodoro
  `#name`, or `%z`.
- A [blocked](task-dependencies.md) task keeps its date and prerequisites. Its link
  goes in when the agent starts.
- It happens once a day for each task. If you remove the link, tagging the task again
  does not bring it back.
- A task that already had `#agent` is left alone, and so is one that only gets a new
  recipe. Taking the tag off later leaves the link in place.

<a id="agent-homes"></a>
**A home and a name for an agent.** Today's note can link a task only by
its block ID, and a task in an inbox has no type to pick a Pomodoro by. So a task that
you tag `#agent`, typed or as `%o:agent`, needs a block ID and a home outside the
[inboxes](#routing-inbox-tasks-out):

```bash
bob capture 'Fix the nightly sync %o:agent'
```

```text { .no-copy title="Output" }
bob capture: "Fix the nightly sync" needs a home and a name before an agent can take it — add `@<area-or-project>^fix-nightly-sync`
bob capture --bob-dir '/home/me/bob' -- 'Fix the nightly sync %o:agent @<area-or-project>^fix-nightly-sync'
```

- **A dry run always succeeds.** It prints `🤖 Needs a home and a name` under the item and
  lists each such task in [`agent_handoff.needs`](agents.md#today-capture). The task gets
  no link line until nothing is missing.
- **A real run writes nothing.** It exits 2 with `agent_home_required`. The message ends
  with the finished draft to run. `<area-or-project>` stands for what only you can
  choose. The error JSON has the same tasks in `agent_home_required.items`.
- **A new task** gets its answer in the draft, before any `%sase:`. Bob glues a name to
  the `@route` you typed and replaces an inbox you typed. In a list that files into an
  inbox, the task leaves the list and becomes an item of its own.
- **Drafts without a safe place** are ones from a [template](#bulk-templates) and ones
  with `--route`, which keeps `@` and `^` as text. Bob then says what to type.
- **A task already in an inbox** has to move. Answer its
  [route](#routing-inbox-tasks-out): `-i 1=sase_bob` moves, tags, and links it in one
  write. Keeping it there is refused.
- **Other tasks stay as they are:** one that had `#agent` before, and one that you
  reopen, complete, split, or carry.

The refusal for [signed agents](records.md#agent-signed-notes) comes first, then
this one, then the pull-in and inbox cards, and the
[TODO question](#confirming-agent-todos) last.

The name must be in the task-tag catalog. With no `capture.tags` key, Bob
uses its built-in catalog, in menu order:

| Tag | Group | Meaning |
| --- | --- | --- |
| `#agent` | agent | Hand to a SASE agent · links it into today |
| `#off` | clock | Keep Pomodoros linked only to this task off the work clock (see [Which clock a session is on](#which-clock-a-session-is-on)) |
| `#on` | clock | Keep this task on the work clock where its note or type defaults off |
| `#hide` | — | Hide this task from Bob's walks, plan counts, and pull-in offers |

The three active agent and clock tags are reserved: they always parse, and
they are never task types (see [Typing tasks with `#<type>`](#typing-tasks-with-type)).
The two retired agent spellings remain reserved from type and personal-tag
reuse, but are absent from the writable catalog.

**The TAGS menu.** `%o`, `%o:`, and a partial `%o:<name>` open a menu of
the catalog's tags, so you never need to remember a spelling. The bare `%`
menu's Tag row inserts `%o:` and opens it. In the editor, typing lowercase
`o` immediately after `%` inserts `:` where the bare `%o` opens the TAGS menu,
so `Review %o` becomes `Review %o:` with the caret after the colon, the TAGS
menu open, no selection, and no trailing space; typing `h` next gives
`Review %o:hide`. The backslash alias still supplies the `%`, so typing
`Review \oh` reaches `Review %o:hide` the same way. In the editor, `;` typed
right after `%o` becomes `:` (Bob shows the typing tip when you type `:` the
hard way), so `\o;` reaches the menu without Shift. With nothing typed after
`%o:`, the rows list the catalog in order and none is selected; a typed
name ranks a claimed accelerator letter (`a` for `#agent`), then an exact
name, a name prefix, a `_`/`-`/`/` segment prefix, and finally a substring.
Choosing a row writes the whole
`%o:<tag>` with no trailing space. As soon as the typed name identifies one
tag, the editor expands it (`\o;a` becomes `%o:agent`; see
[Tag expansion](#tag-expansion)). When the typed name is already a
complete tag, nothing is selected, so Return submits. Tags capture would
refuse stay in the menu, greyed with the reason: a child line or an item
that neither writes a task nor names one with `@route+id`, a tag the line already has (typed as `#tag` or
through another `%o:`), a second tag from the same group (`#on` while
`%o:off` is on the line), or an agent tag while an agent signs the
capture. The menu reads only the catalog, never the vault.

**Configuring the catalog.** Set `capture.tags` in the
[config file](reference/configuration.md#capture) to choose your own tags.
Each entry is a tag name without `#`, or a mapping with `tag` and optional
`description` and `accelerator`:

```yaml
capture:
  tags:
    - tag: agent
      accelerator: a
    - "off"
    - "on"
    - hide
    - tag: waiting
      description: Waiting on someone else
```

A present list is authoritative: its tags, in list order, are the menu, and
each has only the description and accelerator its entry gives (built-ins
keep Bob's description unless the entry sets one). Personal tags write the
spelling you configure, carry no hue, and conflict only with themselves.
Inspect the effective catalog with `bob tags` (`bob tags -f json` for the
machine report: `source`, `tags`, `deprecated`, `bob_owned`, and
`warnings`; hue is lowercase, matching capture-complete, and unlisted
reserved rows carry `accelerator: null`).
The three active reserved tags always parse: one the list leaves out still
writes, but it is not a menu row and never an expansion target. The retired
agent names are skipped with a warning even if a stale list contains them.
`hide` is not reserved, so a list without it makes `%o:hide` refuse with
`tag_not_configured`. Tag names use ASCII letters, digits, `_`, and `-`,
with optional `/`-separated segments (`area/sub-tag`) and at least one
non-digit.

Bob loads `capture.tags` on its own, so a bad entry never changes how other
keys load. Each bad entry warns and is skipped while the rest of the list
loads: a name that breaks the name rule, a Bob-owned tag (listed below), a
repeated name (ignoring case), or the name of a configured task type under
`types:` (matched the way an edge `#<name>` resolves), since `#<name>` at a
line edge always means the type. A bad `description` (more than one line
or 120 characters) or `accelerator` (not one ASCII letter of the name, or
claimed by two tags) warns and is dropped while the tag stays. Warnings
print on stderr for `bob capture-parse` and `bob capture`, appear in the
dry-run JSON `warnings`, and ride the `warnings` of the `%` menu and the
TAGS menu in `capture-complete`. Older bob builds ignore the key.

**An edge `#<tag>` is still a type.** Configuring a tag never changes what
a draft means: `Fix it #waiting` keeps its type marker. When that marker
would be refused as a type on a new task, the refusal names the tag
directive instead — "`#waiting` is a tag, not a task type — write
`%o:waiting`" — and the editor offers the one-click rewrite to
`%o:waiting`. A configured type of the same name wins, and `\#waiting`
still keeps a literal tag in the title.

**Writing.** The name matches ignoring ASCII case, and Bob writes the
catalog spelling: `%o:AGENT` writes `#agent`. Several distinct tags compose
on one line, and they land in the order you typed them, whichever edge holds
each one: `%o:hide Fix it %o:agent` writes `#hide #agent`. Tags go after the
task text and any leading `[fresh::]` / `[created_at::]` stamps, and before
`[created::]`, priority, `[scheduled::]`, and the block ID.

**Which task it tags.** A tag directive tags the task its own line writes, or
the existing task its `@route+id` names. It refuses on an item that links or
otherwise edits an existing task (press `g` on its Task Card to open Tags, or
edit the line), on an item that writes a note, record, or reference or
moves or pulls tasks rather than creating one, and on a child line that
writes no task ("put it on the task's line"). In the editor, a finished
existing-task item that can't take its tag shows `task_tag_not_applicable`.
On a new project, set
`offclock: true` in the project note to default its tasks off-clock, or add
the tag to a task in the note.

**Conflicts.** A task takes at most one tag from each group:

- **clock** (`#off`, `#on`): `%o:off %o:on` refuses with `tag_conflict`, and
  so does `%o:off` on a line that already has a typed `#on` (or `%o:on`
  against a typed `#off`, `#offclock`, `#off-clock`, or `#untracked`).
- **agent** (`#agent`): one active agent request per task.
- Ungrouped tags conflict only with themselves: `%o:hide` on a line that
  already has `#hide`, or the same tag typed twice, refuses with
  `duplicate_capture_marker`.

Line tags inside code spans and Markdown links do not count, and neither do
agent tags inside wikilinks. While the agent signature resolves
(`agent.name_env`), a capture that would add an agent tag refuses with
`agent_request_refused`: agents cannot request agents.

**Put the tag directive last.** A `%o:<tag>` that stays task text only
because raw reserved tags follow it at the trailing edge, as in
`Review %o:agent #off`, refuses with `misplaced_task_tag`; its rewrite moves
the directive after those tags (`Review #off %o:agent`).

**Refusals and rewrites.** Each of these refuses before anything is
written, and the editor offers a one-click rewrite where one is clear:

| Typed | Result |
| --- | --- |
| `%o` / `%o:` | Incomplete: `capture-parse` reports `needs: ["task_tag"]`; `bob capture` refuses with `incomplete_task_tag`. Bare `%o` no longer writes `#off`, and the editor offers the rewrite `%o:off` |
| `%o:agent_plan`, `%o:agent_research`, `#agent_plan`, `#agent_research` | `retired_agent_tag`: write `%o:agent %sase: #plan` or `%o:agent %sase: #research_swarm`; no draft rewrite is offered |
| `%a` | Retired (`retired_agent_marker`): rewrites to `%o:agent` |
| `%oagent`, `%o:#agent`, `%o;agent` | `unknown_directive`; rewrites to `%o:agent` |
| `%off`, `%on`, `%agent`, `%hide` | `unknown_directive` ("not a capture directive"); rewrites to `%o:off`, `%o:on`, `%o:agent`, `%o:hide` |
| `%o:agnet` | `tag_not_configured`; suggests near names and rewrites to `%o:agent` when exactly one is near |
| `%o:offclock`, `%o:off-clock`, `%o:untracked` | `tag_bob_owned` (deprecated spellings of `#off`); rewrites to `%o:off` |
| `%o:task`, `%o:prj`, `%o:ref`, … | `tag_bob_owned`, naming the writer that owns the tag |
| `Fix it #hide` (a catalog tag that is not a task type) | `type_not_configured`, teaching the tag directive; rewrites the whole `#hide` to `%o:hide` |

Bob owns these tags, so `%o:` never writes them and `capture.tags` skips
them: `#task` (capture writes it on every task), `#prj` (each project
note's `^prj` task), `#prj_is_blocked` (project dependencies), `#ref`
(reference tasks), `#chapter` (book project chapter tasks),
`#awaiting_reply` (Gmail reply holds), `#unacked` (calendar event tasks),
the retired `#now`, and the deprecated `#off` spellings `#offclock`,
`#off-clock`, and `#untracked`. The retired request spellings `#agent_plan`
and `#agent_research` are reserved and skipped from `capture.tags`.

`gtd`, `pre`, and `post` pass the tag-name rule, but the built-in catalog
does not seed them: PRE and POST checklist rows carry them in the lead slot
right after `#task` (`#task #gtd #pre Brush teeth`), and `%o:` writes only
after the task text. You can list them in `capture.tags`, but a tag `%o:`
writes after the title does not make a checklist row.

#### Tag expansion {#tag-expansion}

`bob capture-complete` expands a tag as soon as the typed name identifies
it, through the same additive `auto_apply` proposal that
[configured types](#typing-tasks-with-type) and
[route scopes](#route-scope-expansion) use. Bob asks the whole catalog, in
this order, counting the reserved tags a `capture.tags` list leaves out and
the rows the menu shows disabled:

1. A claimed accelerator letter wins outright: `a` is `#agent`. A claimed
   letter never reaches another tag, even while its own tag is disabled.
2. Otherwise, the one tag whose name starts with the typed name.
3. Otherwise, when no name starts with it, the one tag with a `_`-, `-`-, or
   `/`-delimited segment that starts with it, such as `deep` for
   `#work/deep-focus`.

Two names that start with the typed name keep the menu, and a substring
match never counts. Bob proposes the tag only when all of these hold:

- The caret ends the `%o:` token, and the typed name is nonempty, unquoted,
  and unescaped.
- The tag is a listed, enabled row. A reserved tag the list leaves out
  still blocks other tags but never expands, and neither does a row the
  capture would refuse.
- The typed name is not already the whole name. `%o:on` and `%o:agent` are
  complete: nothing is selected, and Return submits.
- Reparsing the draft with the row's `%o:<tag>` keeps the item's mode (or
  turns an `@route+id` item without notes from `task_toggle` to
  `task_tag`), adds no diagnostic, and names that tag.

The proposal's `peel` restores the token minus its last character (`%o:of`
peels to `%o:o`). Tags get no trailing space. `overtype`
holds the rest of the name after the matched prefix or segment, so the
letters you keep typing are absorbed: `%o:a` expands to `%o:agent` with
`overtype: "gent"`. `overtype` is `null`
when nothing is left, or when a claimed letter sits inside a word.
Expansion never submits. `bob capture` still checks the exact name, so a
stale or pasted `%o:r` refuses with `tag_not_configured`. With a choice of
machines, `%o:a` also opens the [MACHINE menu](#machine-menu).

Each enabled row carries `accelerator`: its claimed letter, or else the
shortest typed name that expands to it (shorter first, then the name's
start, then the leftmost segment). Clients underline it where it begins.
Disabled rows carry none, and neither does a tag that only its whole name
identifies (`#on`).

With the built-in catalog, where `\` types `%` and `;` types `:` in the
editor:

| Tag | Keys | Why |
| --- | --- | --- |
| `#agent` | `\o;a` | `agent` claims the accelerator `a` |
| `#off` | `\o;of` | `o` starts both `off` and `on`; `of` starts only `off` |
| `#on` | `\o;on` | The exact name; Return submits |
| `#hide` | `\o;h` | The only name that starts with `h` |

Vocabulary changes fail safe to the menu: adding `hint` to `capture.tags`
turns `\o;h` back into a menu, and the `#hide` row's underline grows to
`hid`.

### SASE recipes {#sase-recipes}

Store one reusable recipe on a task. A task without a request tag keeps
the recipe as a draft. To request dispatch in the same edit, put
`%o:agent` on the task's own line (before any inline `%sase:`). Write a
one-line recipe on its own indented **recipe line** beneath the task's first
line — or keep it at the end of the first line for shell commands and scripts.
The two forms are equal: same parse, same preview, and same bytes in the vault.

```text
@work^preview Fix preview %o:agent
  %sase: #plan
```

Typing `%sa` on an eligible task line opens that recipe line directly beneath
it (`  %sase: `, two spaces deeper than the first line), with the caret ready
for the recipe. With two or more [machines](#machine-menu) it writes
`  %sase:` alone and leaves the caret at the colon, where the MACHINE menu
opens. Typing `%sa` alone on a line beneath the task indents that line in
place, and typing `- %sa` turns the bullet into a recipe line. An existing
space stays after the caret. A line is eligible when only the recipe is
missing: `@work+` still needs its task, and a notebook or record route holds no
recipe. Bob accepts any indentation on a recipe line, skips at most one
separating space after `%sase:`, and keeps the rest of that line literally,
including trailing spaces.

```bash
bob capture '@work^preview Fix preview %sase: #plan'
bob capture --dry-run -f json '@work+preview %sase:'
bob capture '@work+preview %o:agent %sase: +demo #plan'
```

The empty recipe in the preview loads the current recipe. Submitting an empty
recipe fails. To replace the recipe with several lines, put a standalone
fence below the item header. Blank lines and marker-like text inside the
fence belong to the recipe.

````text
@work+preview
```sase
+demo #plan

Check {{ bead_id }} and %c
```
````

Use one recipe line, inline tail, or fence per item. On an existing task, use
one explicit open `@route+id` target. The edit preserves the lane and skips
Ensure Next, unless `%o:agent` beside it [links the task into today](#agent-links).
Notes for that task can share the item, so one capture can save the recipe,
request the run, and brief the agent:

```text
@work+preview %o:agent
  %sase: #plan
- See the epic bead for context.
- Think hard about the best way to do this.
```

[Notes beside a tag](#tags) work the same way here: Bob writes the recipe and
tag first, then the notes, or nothing at all. A recipe line or fence can sit
above, between, or below the note bullets, requirements, and drawers, and under
a bullet of an `@route` task list. A bulleted `- %sase: …`, a tag or text
before `%sase:` on the recipe line, two recipes in one item, or a recipe line
with no task above it is refused (`invalid_sase_block` or
`duplicate_sase_block`); a child `- %sase: …` bullet carries a diagnostic
rewrite that turns it into a recipe line. After the optional machine name,
the rest of that line is recipe text. Put `%c` and other markers on the
task's own line before an inline
`%sase:`. A recipe takes one task, never a run of targets.

A [dispatch claim](agents.md#claim) consumes the request tag and keeps the recipe.
`%sase!` on its own line beneath the target — or inline, as in
`bob capture '@work+preview %sase!'` — removes the recipe and leaves any
request tag in place.

Bob's completion stops where the recipe text starts. The text before it — and
any note lines below a recipe line — completes as if the recipe were not there,
so you can still add a block ID or link a task, and the row you pick leaves the
recipe alone. Inside the recipe,
Obsidian and Mac Capture show rows from `sase lsp` instead. In both, `%` opens
the menu at once, `#` waits for the next letter, and Ctrl-Space asks at any
point. For the keys, see [Bob SASE](reference/plugins/bob-sase.md#complete-a-recipe) and
[Mac Capture recipes](reference/mac-capture/sase-recipes.md#complete-text-and-expand-snippets).

#### Choosing a machine {#machine-menu}

With machines in `agents.machines`, the word glued to the
`%sase:` colon names where the task runs — on a recipe line or inline:

```text
Fix the nightly sync @work^nightly-sync %o:agent
  %sase:apollo #plan
```

```bash
bob capture 'Fix the nightly sync @work^nightly-sync %o:agent %sase:apollo #plan'
```

With [capacity pacing](agents.md#capacity-pacing) enabled, write
`%sase:auto` to let Bob choose. For example, this previews the task
and the machine that has room for it.

```bash
bob capture --dry-run 'Fix the nightly sync @work^nightly-sync %o:agent %sase:auto #plan'
```

```text
runs on ● apollo · auto · 40% free
```

The preview uses cached readings only. If none is usable, Bob says
`auto · checks again when you save`. A save can check the gateways once.
If that still leaves no reading, Bob warns you and uses the default machine
or the first allowed machine if the default is excluded or unset. In a batch
Bob uses one snapshot and counts each earlier agent request as one unit on
its machine, including machines you named or left at the default.

Bob writes the chosen name (`sase @apollo`), even for a recipe without
`%o:agent`. A stored task stays on that machine until you change it.
`@work+nightly-sync %sase:auto` chooses again and keeps the recipe text.
A draft fence can also start with ```` ```sase @auto ````. Case doesn't matter.
To start the recipe itself with the word “auto”, write `%sase: auto`.

With `agents.capacity_pacing_waits` on, an agent that can't start yet keeps
`sase @auto`, and Bob [picks its machine later](agents.md#pacing-waits):

```bash
bob capture --dry-run 'Write the docs @work^docs %o:agent ~work:parser|"starts after" %sase:auto'
```

```text
runs on ○ auto · picked when it can start
```

With two or more machines, `bob capture-complete` answers at the colon with
the `sase_machine` context, the MACHINE menu. Its rows are the configured
machines. The default one (`agents.writer`) comes first, and the rest keep
config order:

```text
MACHINE
▸ athena  default · home server · 1 free  t
  apollo  rendezvous server · 0 free      p
Where should this run? · ⏎ default · ⌫ keep %o:agent
```

When Bob's [capacity cache](agents.md#capacity-cache) holds a live reading for
a machine, its row appends the capacity headline to `detail` (`1 free`,
`0 free`, or `blocked`). An unknown, missing, or stale reading (three minutes
or older) adds nothing. Opening the menu reads only that cache file — it never
fetches from a gateway, takes the fetch lock, or starts a process — and row
order, the default machine, the letters, and what Return does stay the same.

With [capacity pacing](agents.md#capacity-pacing) on, the last row is `auto`. It
names the machine Bob would pick now, counting the agents that earlier tasks in
the draft ask for. A machine you keep out of automatic work says so:

```text
MACHINE
▸ athena  default · home server · 7 free   t
  apollo  rendezvous server · 8 free       l
  hypnos  laptop · 4 free · not automatic  y
  auto    picks apollo · 40% free
```

Without a usable reading the row says `checks again when you save`. Type `auto`
or choose its row to pick it. It has no letter, and `a` or `au` never expands to
it, so every machine keeps its own shortcut. If no machine allows automatic
work, there is no `auto` row.

- **Return** on the untouched menu writes the default machine and a space. A
  second Return submits. Beside a same-line note
  (`Note @work+preview %sase:`), Return chooses nothing: type a letter to
  pick.
- **One letter** picks a machine. A configured `key` wins. Otherwise each
  machine claims the first letter of its name that no other configured name
  contains, so `athena` and `apollo` get `t` and `p`.
- **A longer prefix** works the way [tag expansion](#tag-expansion) does: `at`
  is `athena`. Every accepted name ends in one space. `overtype` holds the
  rest of the name and that space, so typing the whole word and Space needs no
  Backspace.
- **Space** closes the menu and keeps the default machine. So does `#`, `%`,
  `+`, or `{`, which gets its separating space from
  [`space_sase_recipe`](#bob-capture-rewrite). After that space every word is
  recipe text, even a machine's name.

Bob preselects no row when a recipe already follows the colon, when the word is
already a machine's whole name or `auto`, when a same-line note goes to an existing task,
or when `agents.writer` is unset. A whole [old name](agents.md#machine-hosts)
counts as its machine's name: the menu shows that machine, and nothing replaces
the word. Without at least two machines there is no menu, and `%sa` opens an indented
`%sase: ` recipe line directly.

`%o:a` opens the menu too. When it expands to `%o:agent`, the proposal carries
`auto_apply.lead`, a separate `\n  %sase:` edit (using the draft's line ending
and two spaces more than the first line's indentation) for the client to apply
after the tag. Bob proposes the lead only when all of these hold:

- Config has at least two machines and a default.
- The caret ends the task's own line.
- This item has no recipe yet. Recipes in other items don't matter.
- The line holds no note for an existing task, and names at most one.

Completion never reads the vault, so it can't tell whether an existing task
already owns a recipe. For a `@route+id` target the lead says so with
`requires: {"existing_sase_block": "absent"}`, and the client applies it only
when the settled `bob capture --dry-run` preview reports that `state`.

#### Filling in `auto` {#machine-fill}

With capacity pacing on and at least one machine that allows it, `%o:a` and
`%sa` also offer to write `auto` for you. Bob adds an optional `fill`: in
`auto_apply.lead` for `%o:a`, and at the top of the
[`capture-rewrite`](#bob-capture-rewrite) reply for `%sa`. It is a separate edit,
made after the one that writes `%sase:`:

```json
{"insert_at": 26, "text": "auto ", "cursor_after": 31}
```

Offsets are UTF-8 bytes into the draft with the earlier edit applied, and the
caret must be at `insert_at`. If a space already follows the colon, `text` is
`auto` and `cursor_after` still lands after that space. Undoing the fill removes
exactly `text`, which leaves the caret at the colon with the menu open.

On an existing task, the `%sa` fill carries
`requires: {"existing_sase_block": "absent"}`, so `auto` never moves a task that
already has a recipe. The `%o:a` lead's own `requires` covers its fill. A client
that ignores `fill` opens the menu as before. Typing `%sase:` in full, or picking
the **SASE recipe** row, also opens the menu and offers no fill.

### Route scopes

Configure `capture.route_scopes` to reserve single digits for note-kind route
menus. The kinds are `album`, `notebook`, `prose`, `leaf`, `root`, `project`,
and `area`; integer YAML keys and quoted digit keys have the same meaning, and
two digits may map to one kind. For example:

```yaml
capture:
  route_scopes:
    1: album
    2: notebook
    3: prose
    4: leaf # projects that report under another project
    5: root # areas and root projects: the homes Bob reports by
    6: project # every open project note
    7: area # every area note, inboxes included
  route_scope_expand: unique
```

At an item's leading or trailing route slot, `@<digit><query>` is a scope only
when that digit is configured and the next character is not a digit. The
capture parser reports an unresolved scope with `needs: ["route"]`; choose a
route from its scoped menu before submitting. `bob capture` and `--dry-run`
refuse an unresolved scope with `route_scope_unresolved` before writing any
note, and one unresolved item blocks every item of a multi-item draft. The
error names the kind and digit and tells you to pick from that menu, for
example `` `@4sa` is a leaf-project scope: pick a leaf project from the `@4` menu ``.

Digits and other route forms keep their ordinary meaning outside that rule:
`@10`, `@10:00`, and `@2024` are ordinary tokens; `x@2` is not a route slot;
`@@1` is a global destination; and `@route:id` remains a task link. Unconfigured
digits are not reserved. Pasted `.1z` stays literal; when typed at an empty
item start, `.` first aliases to `@`, so the following `1z` uses the same
scope grammar. To route a literal digit-leading note from the CLI, use
`--route`, for example `bob capture --route 1sa 'Make zettel'`.

Configure every host's bob before sharing a config that names a new kind. An
older bob warns about a kind it does not know and skips it, which leaves that
digit unreserved: `@4foo` then routes to, and can create, `4foo.md`.

`capture.route_scope_expand` accepts `off` or `unique` and defaults to `off`.
The unique setting opts into Bob-proved rule-B expansion among scoped route
rows; see [Route scope expansion](#route-scope-expansion) below.

With the caret in a `route_scope` span, `bob capture-complete` answers in the
`route` context from that kind's domain: albums are `capture-targets` record
rows, notebooks are notebook rows, and prose is vault-root files whose snapshot
types are prose or legacy article. The four task-home kinds filter the
`capture-targets` area, project, and inbox rows, so terminal projects stay
out. Kinds 4 and 5 split the task homes by role; kinds 6 and 7 split them by
type:

| Kind | Domain |
| --- | --- |
| `leaf` | Open project notes whose Stats root parent is another note |
| `root` | Area notes, plus open project notes that are their own root parent (`root: true`, top-level, or orphan) |
| `project` | Every open project note |
| `area` | Every area note, inboxes included |

So every leaf is a project, every area is a root note, and each task home
appears in exactly one role menu and one type menu. Membership follows the
row's note: the default inbox row is an area home when `mac_inbox.md` is an
area note, and the [vault root](reference/vault-format.md#vault-root) is never a row. Roles come from the
resolver that Stats and keep-moving use, so a note's role matches where Stats
reports its tasks; a task's `[root::]` field never changes a note's role.

Rows rank exact stem, stem prefix, `_`/`-` segment prefix, then substring,
each reporting that tier in `match_kind`. Accepting an album inserts `dir/`
with no trailing space and opens the record menu; a prose row
(`kind: "prose"`) inserts `stem#` and opens the section menu; a notebook or
task-home row inserts the bare stem with no continuation, so `:`, `^`, `#`,
and `+` work after it unchanged. The digit is a selection aid and is never
stored.

The response adds `route_scope: {key, kind, label, description, broader,
legend}`. `label` is the menu title (`Albums`, `Notebooks`, `Prose notes`,
`Leaf projects`, `Root notes`, `Projects`, or `Areas`) and `description` is
one line saying what the menu offers. `broader` names the configured digit
whose domain strictly contains this one, `{key, label}`: `project` for
`leaf` and `root` for `area`. It is omitted for other kinds and when that
kind is unconfigured. `legend` lists every configured scope as `{key, label}`
in key order. An empty domain or match set returns that object with zero
rows.

Task-home rows add detail that says where the work will go:

- `breadcrumb`: ancestor stems from the top-level area down to the immediate
  parent, never the row itself or `root`. A parent missing from the route
  inventory still shows and ends the walk, as do cycles and a 16-step bound.
  Top-level areas omit it.
- `summary`: the note's frontmatter `summary:` on one line.
- `status`: the project status, as on unscoped rows.
- `role`: `leaf` or `root`, on `leaf`, `root`, and `project` menus only.

`bob capture-targets` JSON and the unscoped `@` menu never carry this detail.

#### Route scope expansion

With `capture.route_scope_expand: unique`, `bob capture-complete` can add the
same additive `auto_apply` proposal that
[configured types](#typing-tasks-with-type) use, under a sibling rule (rule
B). A query *matches* a scoped row when, ignoring case, it is a prefix of the
row's stem (the route without a trailing `/`) or of one of the stem's `_`- or
`-`-delimited segments. Substring rows are still listed, but they never count
as matches. Bob proposes a row only when all of these hold:

- The caret ends the scope token and the query after the digit is nonempty,
  unquoted, and unescaped. A bare `@1` never expands.
- Exactly one stem in the scope's whole domain matches. Bob counts the full
  domain, not the visible rows, so a competitor a client would not show
  still blocks the expansion. An exact stem that also starts another stem
  (`vim` and `vim_plugins`) stays a menu; Tab or Return accepts its first
  row.
- Reparsing the draft with that row's replacement removes the `route_scope`,
  resolves the route to that row in its kind's form (an album `record_route`
  on `dir/`, a notebook note route, a prose route plus `#`, or a task home's
  plain `@stem` route), and adds no diagnostic and no need beyond that
  destination's next step: a record title, a note, or a section; a task
  home needs nothing more. A typed task such as `#fix Title @1z` therefore
  stays a menu, while `#fix Title @4mon` expands to its leaf project.

The proposal's `peel` restores the scope token minus its last character
(`@1z` peels to `@1`). Route-scope proposals have no lead. `overtype` holds
the stem letters after the matched query for every row with no
continuation, that is, notebook and task-home rows, for a stem-prefix and a
segment match alike. `@2py` gives `@python` with `overtype: "thon"`, and
`@4mon` gives `@sase_monitor` with `overtype: "itor"`, so typing the rest of
the name quickly cannot leave `@sase_monitoritor` and file into a new note.
A segment match continues after the leftmost segment that starts with the
query. `overtype` is `null` when nothing is left, and for album and prose
rows, which open a menu that the next letters filter.

Each scoped row can carry `accelerator`: the shortest rule-B query that
selects only that row. Shorter queries win, then a stem prefix, then the
leftmost segment. A query that starts with a digit is never offered,
because `@<digit><digit>` is not a scope: in a root-note menu `job_2026`
offers `job_`, never `2`. Clients underline it where it begins: at the stem
start, or else at the first segment that starts with it. Accelerators are
omitted when the item cannot take that kind of destination.

With albums `sase_blog_zettel` and `subscriptions`, notebooks `python`,
`vim`, and `vim_plugins`, and the prose note `sase_blog_contents`:

| Typed | Result |
| --- | --- |
| `@1` | Album menu; never expands |
| `@1z`, `@1sa` | `@sase_blog_zettel/`, then the record menu |
| `@1s` | Menu: both albums match |
| `@2py` | `@python` |
| `@2vim` | Menu: `vim` (exact) and `vim_plugins` |
| `@3s` | `@sase_blog_contents#`, then the section menu |
| `@10` | Ordinary route query |

Task homes expand under the same rule, and each digit can change the
outcome of one query. With areas `dev`, `job`, and `cash`; root projects
`bob`, `sase`, `sase_blog` (`root: true`), `job_2026`, and
`dev_plex_hack_patch`; and leaves `bob_git` (under `bob`),
`job_email_recruiters` (under `job_2026`), and `sase_monitor` (under
`sase`):

| Typed | `@4` leaf | `@5` root | `@6` project | `@7` area |
| --- | --- | --- | --- | --- |
| `job` | `@job_email_recruiters` | Menu: `job`, `job_2026` | Menu | `@job` |
| `dev` | Empty | Menu: `dev`, `dev_plex_hack_patch` | `@dev_plex_hack_patch` | `@dev` |
| `git` | `@bob_git` | Empty | `@bob_git` | Empty |
| `cash` | Empty | `@cash` | Empty | `@cash` |
| `blog` | Empty | `@sase_blog` | `@sase_blog` | Empty |

Type expansion (`#f`) is unchanged, and with the setting off or unset no
route-scope response carries `auto_apply` or `accelerator`.

### Multi-item capture

One or more blank or whitespace-only physical lines split `TEXT` into ordered
capture items. A lone `@route` or `@route#section` header line also starts a
new item even with no blank line before it, and its bullets split into one
item per bullet (see [Lists](#lists-several-tasks-or-notes-at-once)).
Leading, trailing, and repeated separator runs are ignored, so
a draft with at least one nonempty item is valid even if it starts or ends
with blank rows. Each item uses the normal capture grammar independently:
the first nonblank line is that item's parent, later contiguous authored
bullet rows belong only to that item, and terminal `%s<N>`, `%p<N>`,
`%...`, and `@...` markers configure only that item.

Bob plans the whole batch against in-memory note and daily-ledger snapshots
before writing anything. Later items see earlier planned edits to the same
target, so order, insertion points, duplicate block-ID checks, sub-bullet
lookups, and Pomodoro links match a successful sequential capture. If any
item fails to parse, read the clipboard, validate, stage, or replace, Bob
leaves notes, ledgers, and newly-created clipboard files at their original
state. Members of one target run also plan in marker order within that item;
the run shares its clipboard read and any rolled schedule date. `--dry-run`
uses the same planner with the commit step disabled.

Before replacing a note, Bob checks that its on-disk contents still match the
planning snapshot. The check runs before any temporary files are created,
again after those files exist, and once more immediately before each
replacement. A mismatch refuses the batch with exit 1 and one of these
messages:

- `refusing to overwrite <path>: note changed on disk after planning`
- `refusing to overwrite <path>: note was deleted on disk after planning`
- `refusing to overwrite <path>: note was created on disk after planning`

A newly created note is installed by hard-linking the temporary file onto the planned path (or, when hard links are unsupported, by creating that path with `create_new`); if the path appears after the last check, Bob refuses with the created-on-disk message and never overwrites the foreign file.

Reload the affected note and rerun the capture. The checks narrow the race
with another writer; they do not lock the file. If a later replacement fails,
Bob restores notes it already replaced in this batch. A successful rollback
appends `; rolled back earlier note writes`. A failed rollback names the
file: `rollback of <path> failed: …`.

Reference jobs are written before note files. If the note write fails, Bob
removes the jobs it just created and appends
`; removed ref jobs created by this capture`. A later clip failure writes a
fallback task in that link's parent and leaves the other captured items in
place.

Same-line session-operator chains split the same way: a physical line holding
only whitespace-separated session operators (`+2 x`) yields one item per
token, in order, exactly like the same operators on blank-line-separated
rows. See [Chaining session operators on one line](#chaining-session-operators-on-one-line).

Single-item success JSON keeps the legacy shape. A multi-item success keeps
the first result in the legacy top-level fields and adds an ordered
`captures` array containing every per-item result. When a `@@` declaration is
present, success JSON also adds an optional top-level `global_destination`
object with `route`. The declaration never creates an extra result. Human
output numbers batch items as `1/N`, `2/N`, and so on, and prints a compact
`global  foo.md` summary when a declaration was used.

### Bulk templates

For tasks that come back on a date, such as a weekly review, use a
[task template](task-templates.md) instead: a named draft in the config that
`bob templates add` captures once per date.

A draft whose first item carries the [`%t` directive](#directives) expands one
capture item per row. The planner receives the same text that `bob capture -E`
prints, so a template capture has the same results, ordering, and all-or-nothing
writes as capturing that expansion directly.

The template is the draft's first item: a parent line and optional authored
child bullets, ending at the first blank line. `%t` sits at either edge of any
line of that item and stays where you typed it; nothing is rewritten. The rows
are the nonblank physical lines after that blank line.

```text
Apply to {0}! @job^apply-{1} %t
- **URL**: {2}

Foobar foo http://foobar.com/career/some_foo_job
"Two Sigma" two-sigma https://www.twosigma.com/careers/some_role
```

This expands to two ordinary items, preserving the authored child bullet and
dropping `%t` along with one adjacent separator space:

```text
Apply to Foobar! @job^apply-foo
- **URL**: http://foobar.com/career/some_foo_job

Apply to Two Sigma! @job^apply-two-sigma
- **URL**: https://www.twosigma.com/careers/some_role
```

Blank lines after the template separate rows and are ignored. Each nonblank
row supplies one capture, except a template using only `{0}` takes one capture
per space-separated value, so values may share a line or sit one per line; rows
cannot have child bullets yet.

| Draft part | Rule |
| --- | --- |
| Directive | `%t` at either edge of any line of the draft's first item; one per draft |
| Placeholder | `{0}` through `{999}`; indices must start at zero and have no gaps; repeats and any order are allowed |
| Literal braces | Write `{{` for `{` and `}}` for `}` |
| One placeholder | Split the row on spaces and tabs; each value is its own row, numbered left to right then top to bottom; quote values containing spaces as below |
| Multiple placeholders | Separate fields with spaces or tabs; quote fields containing spaces with `"..."` or `“...”`; `\"` and `\\` are the only escapes inside quotes |

A `{0}`-only template takes one capture per value:

```text
foo: {0}! @sase:foo-{0} %t

bar baz bam
```

This expands to three ordinary items, exactly like one value per line:

```text
foo: bar! @sase:foo-bar

foo: baz! @sase:foo-baz

foo: bam! @sase:foo-bam
```

Values are inserted once and are not scanned again. Every ordinary marker in
the template applies independently to each row, including routes and sections,
`%s<N>`, `%p<N>`, `&` and `*` dependencies, completion (`!note:id`), task
links, `%n`, `%l`, and reference URLs. Duplicate block IDs across rows are
refused by the normal planner. A row with an empty or incomplete picker value
gets the existing capture error, scoped to that template row.

Use `@route:{1}` when each row should link its task under the one selected
Pomodoro; the normal `plan.max_links` warning applies. Use `@route^apply-{1}`
when rows should create plain Ready tasks that you link as you work them.

Templates refuse `@@` declarations, clipboard capture, and Pomodoro session
operators. This includes `%c` even with `--no-clip` or `--clip`, saved clips
(`%c:<name>`), whole-item forms such as `=`, `x`, `+N`, and `++N`, and start/close suffixes on task
markers. A row value that injects `%c` or `%t` at an expanded item's edge is
refused too, so templates never nest. `%l` and `%n` apply per expanded row. In a
`{0}`-only template, keep the directive on its URL by quoting the row
(`"https://example.com/one %l"`) or by putting `%l` in the template
(`{0} %l %t` covers the all-listen case); an unquoted
`https://example.com/one %l` row is two values and refuses naming row 2. A
template is limited to 1,000 rows and 1 MiB of
expanded text; it is refused rather than truncated when it exceeds either
bound.

Template errors use stable codes in JSON mode. Execution reports the first
problem in draft order and writes nothing:

| Code | Example message |
| --- | --- |
| `template_directive_misplaced` | `%t` marks the first item as the template |
| `template_missing_rows` | Add a blank line, then one row per capture; with the blank separator present: add one row per capture (`: N values separated by spaces`, `: one value per capture, separated by spaces or new lines`, or bare) |
| `template_needs_separator` | Add a blank line between the template and its rows |
| `template_missing_placeholder` | Add at least one placeholder such as `{0}` |
| `template_invalid_placeholder` | Use `{N}`; write `{{` for a literal brace |
| `template_placeholder_gap` | This template uses `{0}` and `{2}` but not `{1}`; number placeholders without gaps |
| `template_row_bullet` | Rows can't have child bullets yet; put each capture's values on one row |
| `template_unterminated_quote` | Quoted field has no closing quote |
| `template_row_arity` | Template row 3 (line 7) has 4 fields but the template uses `{0}`–`{2}` |
| `template_global_declaration` | A template draft can't declare `@@` destinations; put the destination in the template line |
| `template_clipboard` | A template can't capture the clipboard: `%c` would repeat once per row. `capture-templates save` refuses a saved clip or a `%c*` in the template with this code too |
| `template_session_operator` | A template can't drive the Pomodoro session; capture `=`, `x`, `+N`, and `++N` on their own |
| `template_too_large` | Expanded template exceeds the 1 MiB limit |
| `template_row_incomplete` | `capture-parse` reports an incomplete expanded item on its row |

Success JSON adds a top-level `template` summary (`line` — the line carrying
`%t` — `field_count`, and `row_count`) and a `template_row` (`row`, `line`) on
each result item. Human output prints a dim row-count and source-line summary
before the numbered items. `-E, --expand` prints the expanded text and exits
before vault access or planning; JSON mode returns it as `expanded` with the
same `template` summary. On drafts without `%t`, `-E` returns the original
text.

### Saved templates

Every successful real `%t` capture saves its template block to a
bob-owned shelf, so the next wave reuses it instead of retyping it. Only the
block is saved, never the rows: rows carry one-off values that must not
replay.

Saving happens after the vault write succeeds, once per invocation (not once
per row), and only for real captures: `--dry-run`, `-E`, failed or refused
captures, drafts without `%t`, and forced `-r`/`-s`/`-t` destinations
never touch the shelf. `capture-parse`, `capture-complete`, and
`capture-rewrite` never touch it either. Saving is best-effort and never
fails a capture: the exit code stays 0, and a shelf failure prints
`bob capture: warning: template not saved: <reason>` on stderr with
`template.not_saved` in JSON.

The shelf lives at
`${XDG_STATE_HOME:-~/.local/state}/bob-cli/capture/templates.json`.
`BOB_CAPTURE_TEMPLATES_FILE` overrides the exact file path. The directory is
`0700` and the file is `0600`. Entries are keyed by the first 12 hex digits
of SHA-256 over the canonical block text (`%t` and its one adjacent separator
space removed, trailing spaces and tabs stripped, lines joined with `\n`), so
adding `%t` to a stored definition never changes its id, ordered most recently touched first, with
`first_saved_at`, `last_used_at`, and a `use_count` of successful captures.

`capture.max_saved_templates` in the Bob config caps the shelf from 0 to 36
and defaults to 36. Every write trims to the cap by dropping the least
recently used entries. `0` turns saving off: bob never writes the shelf
except for an explicit `delete` or `clear`, and existing entries stay listed
and usable. An invalid value or a config read error prints one stderr warning
and uses 36.

A save may carry the app's checkout origin: when the used block differs from
the checked-out entry, the edited version replaces the original in the same
locked write and keeps its history, so edits never pile up near-duplicates.
Abandoning a checked-out draft leaves the shelf untouched, and the copy on
disk is never deleted by picking it.

Use `bob capture-templates` to manage the shelf. Bare invocation and `list`
show the newest templates first. `show TEMPLATE` prints the ready-to-insert
draft (the definition with ` %t` appended to its first line, then an empty
rows area) without styling, so it can be piped or copied directly. `TEMPLATE` is a 1-based list
index of one or two digits, or the content id shown by `list`.

```sh
bob capture-templates
bob capture-templates show 1
bob capture-templates save -f json < template-draft.txt
bob capture-templates delete 1 9c1f0e2a7b3d
bob capture-templates clear
```

`save` accepts TEXT arguments joined with spaces or a complete draft on stdin.
It checks the definition (`%t`, separator, placeholders, and block-level
markers) while ignoring missing rows and row errors. Saving a definition does
not increment `use_count`. The hidden `--template-origin ID` supports the Mac
client's checkout flow; it replaces an edited origin atomically while keeping
its history. `delete` is idempotent and reports unresolved selectors in JSON's
`missing` array. `clear` also removes a corrupt quarantine copy and is allowed
when the shelf was written by a newer schema.

`list -f json` returns `schema_version`, `capacity`, `saving`, the resolved
`file`, and entries with their canonical `text`, insertion `draft`, UTF-8 byte
`cursor`, `field_count`, `line_count`, `route`, capture-parse `spans`, and usage
timestamps. The Mac client can render and insert those values without parsing
the capture language. Shelf and config warnings appear in `warnings`.

### Authored sub-bullets

`TEXT` may carry authored bullets beneath the parent line:

```text
Prepare the launch review
- Confirm the rollout owner
  - Send the owner the final date
- Attach the final checklist @work $1
  - Verify the links
```

Within one capture item, every physical line after the first must be a
Markdown bullet. A first-level bullet starts at column zero, and each level
below it adds two ASCII spaces. **A bullet may sit at most one level below the
bullet above it**, and levels go as deep as you indent them, up to 64. At every
level, `-`, `*`, or `+` must be followed by at least one space or tab. The
source marker and separating whitespace are stripped, and each item is rendered
with the canonical `- <body>` marker. First-level items render one indentation
unit beneath the captured parent, and each deeper level adds one more. The unit
matches the target note's dominant tab-or-two-space child indentation, with a tab for
a fresh note:

```markdown
- [ ] #task Prepare the launch review [created_at:: 2026-08-14T09:30] [created::2026-08-14] [priority::high]
	- Confirm the rollout owner
		- Send the owner the final date
	- Attach the final checklist
		- Verify the links
```

The rule holds wherever capture files notes: under new and existing tasks, in
task lists, new project notes, `@route#section` notes, `%n` Pomodoro notes, and
notebook notes. Records, Work Logs, question answers, `- #Section` groups, and
notebook creation give each level a fixed meaning, so they keep their own depth.

A marker with nothing after it (`- ` or `  - ` alone, at any depth) is a harmless
placeholder and produces no child; this keeps interactive editors safe while
a row is only half-typed. A placeholder is no parent and does not clear the
bullet above it, so a later nested item still attaches there. So is a row that
holds only relationship modifiers. A true blank
row ends the item and starts the next item at the following nonblank line.
A bullet that skips a level, and odd-space, tabbed, wrapped, or ordinary
continuation prose, is an `invalid_child_line` usage error naming the physical
line number. A nonempty nested item with no bullet above it is an
`orphaned_nested_bullet` error, and an item that becomes empty only because its whole body was a
capture marker is rejected the same way. Every recognized
terminal `%s<N>`, `%p<N>`, `%...`, and `@route`/`@route#`/`@route^block-id`/
`@route:block-id`/`@route+block-id`/`@route^block-id@`
marker is an item-wide directive no matter
which physical line in that item it appears on -- as shown above, `@work` and
`%p1` on the last child still route and prioritize that item -- and is
stripped from the rendered line it was typed on. A second line in the same
item that resolves the same marker slot is ambiguous and fails with a usage
error before anything is written. An adjacent target run consumes one route
slot; a repeated task within that run is `duplicate_capture_target`, while a
route-bearing marker or run on another physical line remains a duplicate
slot. Only the first physical line of an item accepts a leading target run;
later lines compose trailing runs only. A `sub_bullet`
capture (`@route+block-id`) nests the newly captured line under the selected
existing task, then keeps the authored levels relative to that new line.

Under a task, a first-level `- #future-work` is a drawer shortcut. Accepting a
completion row inserts a whole-bold header, for example `- **Future Work**`,
with the caret opened on a nested note. You can also author the complete
container as `- **Future Work**` followed by nested notes. The title is one
line, has no `*` or whitespace inside the delimiters, contains a Unicode
letter or digit, and does not end in `:`; Bob preserves its spelling. A
childless bold container is refused with `empty_drawer_bullet`. A nested
Plain uppercase bullets such as `- FUTURE WORK` remain ordinary content. When a nested plain bullet matches a known drawer key, `capture-parse` reports the nonblocking `caps_drawer_retired` warning and suggests the whole-bold form. `Title__` writes visible bold
text that stays an ordinary note.

A shortcut takes no same-line text (`drawer_bullet_text`); nest the note
beneath it. Same-line notes under `@route+id <note>` still nest, and a drawer
shortcut there is refused (`drawer_bullet_position`). Bob-managed names such
as `TASKS`, `SCHEDULE LOG`, and `LINKS` cannot be selected with `#` and report
`reserved_drawer`; a bold line with one of those names stays an ordinary note.
On a new project note, a whole-bold container such as `- **Future Work**`
with nested notes becomes a verbatim `## Future Work` section. On an existing
`^prj` task, drawer completion resolves against eligible `##` sections.

#### Requirement bullets {#requirement-bullets}

A checkbox bullet (a body that starts with `[c]` followed by a space, a tab,
or the end of the line) directly under a task or another requirement is a
[task requirement](task-requirements.md). Requirements nest like every other
bullet:

```text
Fix the export
- [ ] Handles CRLF
  - [ ] Windows line endings
    - [ ] Mixed files
      - seen in the March import
- see the ticket
```

| Item and position | Checkbox bullet | Plain bullet |
| --- | --- | --- |
| New task (`Task`, `@route`, `@route^id`, `@route:id` with text, a task-list bullet) or note-less `@route+id`, first level | Requirement, depth 1 | Note, or a drawer header (`- #slug`, whole-bold with nested bullets) |
| Under a drawer header | `req_in_drawer` | Drawer note |
| Under a requirement at depth `d` | Requirement, depth `d+1` | Note of that requirement |
| Under a note | `req_parent` | Nested note |
| `@route+id [ ] text` (same-line form, also with `--task`/`--task-ref`): the item line | Requirement, depth 1 (`req_state` when pre-checked) | — |
| Same-line form, first level | Requirement, depth 2 | Note of the item's requirement |
| `@route+id <note>`, first level | `req_parent` | Nested note |
| `@route+id#drawer` or `--drawer`: any bullet, and a same-line `[ ] text` | `req_in_drawer` | Drawer note |
| New project note, first level | `## Tasks` row (status kept) | Row, section, or move |
| New project note, under a task row | Requirement, depth 1 of that row | Note of that row |
| New project note, under a section | `req_in_drawer` | Section entry |

These positions hold at every depth, so a checkbox under a note is `req_parent`
at level 3 as it is at level 2. A deep line reads like a level-2 line: its
markers, modifiers, `+query` picks, completion pickers, and typing aliases all
work. Every other item (notebook routes and lists, `@route` note lists,
`@route#section` and `--section` bullets, records, close logs, Pomodoro starts
and closes, transfers, merge-ins, and templates) keeps its existing checkbox
rules.

Each checkbox is checked in order: its position (`req_in_drawer`, then
`req_parent`), then `req_state` (any mark other than a space: requirements
start open), then `req_depth` (deeper than 16). A refused bullet's subtree
reports nothing further. `bob capture` refuses the first problem in draft
order with that usage code; `bob capture-parse` reports every problem as an
error diagnostic on the bullet's whole line. An empty `- [ ] ` with nothing
nested is a harmless placeholder like a lone `- `: no diagnostic and no write
(a note-less `@route+id` whose only bullets are placeholders reads like
`@route+id` alone). An empty requirement with nested bullets is
`empty_child_after_markers`.

`bob capture-parse` marks each admitted requirement's checkbox with a
`req_marker` span: the `[`, the mark, the `]`, and one following space or tab.
The span never covers the bullet marker or the text, and its wire object adds
`depth` (1 is a direct child of the task). Refused checkboxes get no span.
`sub_bullet_depths` reports authored levels after any list shift.
Admitted requirements on a new task, list
task, Pomodoro-created task, or project-note row land in the reqs zone with
their subtrees, checkbox kept. Loose notes of a new task that owns
requirements file into `NOTES` (created only when a note lands). A new
zero-req task keeps its notes loose and writes its child subtrees in zone
order, with authored children before drawers and trailing logs. JSON
`sub_bullets` stay in draft order; the written block and `preview_rows` show
the ordered result. On an existing task, note-less `@route+id` inserts every
first-level requirement group at the end of the reqs zone before planning its
notes. Its first requirement scoops only pre-existing loose notes; later
notes from the same draft file into `NOTES`. The same-line `@route+id [ ]
text` form inserts the item and its authored children as one requirement
block. Both forms preview the scoop and report the requirements added. An
implicit note on an existing zero-req task stays loose, even if `**Notes**`
exists; an explicit `#notes` selects that drawer. Capture inserts at the
authored slot without repairing unrelated drift. `bob task tidy` repairs
drift on open tasks; closed task history is preserved.

Requirements never get a note-stamp lead; the notes do (see
[Task-note stamps](#task-note-stamps)). A requirement written with its new
task stays plain. A requirement root added to an existing task records the
minute it was added as a trailing `[created_at:: …]`, and its authored
children stay plain; see
[Requirement birth minutes](#requirement-birth-minutes).

In an editor, typing the space in an eligible dash-bullet start `- [` expands
it to `- [ ] ` through `bob capture-rewrite`; the shared resolver decides
eligibility, so notebook checkboxes and other refused positions stay literal.
The editor absorbs a typed `]` and then a space when they overtype the inserted
marker. Backspace immediately after `[ ] ` removes the entire four-byte marker
as one edit, even when it was not just expanded. Pasting text and `bob capture`
do not apply this typing assist.

New task blocks are written in zone order. A line-owned clip stays with its
anchor; a parent clip follows the authored notes and stays before drawers, and
a drawer-owned clip stays inside that drawer. A priority Schedule Log stays
last. Existing-task captures insert only their new child or clip at its
placement slot.

#### Naming a requirement or note {#naming-a-requirement-or-note}

End a requirement or a nested note in ` ^id` to name that row, so another note
can link to it:

```text
@db
- Ship import ^ship
  - [ ] Accept an empty file ^empty-input
  - Morgan asked for this ^why
```

The written lines end in `^empty-input` and `^why`, so `[[db#^empty-input]]`
opens the requirement. A `[created_at:: …]` stamp goes before the ID.

| On a nested row | Result |
| --- | --- |
| `^id` at the end | Names that row, in a single task, a [task list](#lists-several-tasks-or-notes-at-once), an existing task (`@route+id`, `@route:id`, `^route:id`), or a [new project](#project-notes) |
| A lone `^` at the end | An unfinished ID: `capture-parse` reports `incomplete` needing `block_id`, and `bob capture` refuses it. [The prompt](#bob-capture-complete) suggests names from that row's words |
| ` :id`, or a lone ` :` | In a list or a new project it still speaks for the bullet's own task: `misplaced_project_task_id`, or that task's unfinished ID. Elsewhere it is text. `:` plans a task, and a requirement cannot be planned |
| `\^id` | Literal text, as on a task line |
| Under `@route#section`, or in a notebook or record | Literal text and no prompt |
| A drawer title, or a row that holds only `^id` | As before: the token names no row. In a list or a new project it is refused, elsewhere it is text |

An ID may stand before trailing markers, as it can on a task bullet. `^prj` is
the project's own task and is refused as `invalid_project_task_id`. On
`@route+id <note>`, the note itself is the row, so its trailing `^id` names it
and a lone `^` there stays text.

An ID is in use when any live row of the note ends in it, ignoring case,
because Obsidian opens `[[db#^QA]]` and `[[db#^qa]]` as one link. Frontmatter,
code fences, and `%%` comments do not count. A row whose ID the note or another
line of the draft already uses, or the other note of an
[idea-note pair](idea-notes.md#block-ids), is refused as `block_id_in_use` before anything
is written:

```text
^docs is already used in db (line 12); try ^export-docs
```

The suggested name starts with the task's own ID when it has one, then falls
back to a number (`^docs-2`). When several rows clash, `bob capture` lists each
with its draft line, and `capture-parse` reports one diagnostic per row, ranged
on its token. `capture-parse`, `--dry-run`, and the write run the same check.

Lines that are not in the draft, such as `%c` text or the notes under a moved
task, are known only once the capture is planned. When one of them repeats an
ID, `--dry-run` and `bob capture` refuse with the same code, and
`capture-parse` has nothing to report. A new task follows the same rule: its
ID is refused when any row of the note uses it, in any case.

Bob checks only the rows it is about to write: it never reports duplicates a
note already has, and it never adds an ID to a nested row on its own.

### Lists: several tasks or notes at once

A first line that is only `@route` or only `@route#section`, followed by one
or more bullets, files each first-level bullet below it as its own item in
that file, with the bullet's nested bullets as its children. A notebook header
files each bullet as its own stamped note (a terminal `^id` names that note).
A first-level `- #Section` in a route-only `@nb` list is a section bullet:
nested one-line notes file under that `##`, the selector is never a note, and
plain first-level siblings stay in the top region in source order. A header
that already names a section (`@nb#Git`) refuses a nested `- #` with
`section_bullet_position`. `@dev_tools+id` files each bullet as an unstamped
child of that parent; text on a notebook route plus authored bullets nests
those bullets beneath the one note, and a leading `#` there stays opaque
detail. A bare `@route`
with no bullets is a note pull instead; see
[Pulling ready tasks from a note](#pulling-ready-tasks-from-a-note). A header
line also starts a new list when no blank line precedes it, so `@dev` / `- a`
/ `@cash` / `- b` is a note pull from `dev.md`, then a task list in `cash.md`.
A section header may name a heading with spaces
as `@sase#future-work` or `@sase#"Future Work"`; both file under
`## Future Work`. An unterminated `@sase#"Fu` is incomplete (`needs:
["section"]`) rather than a list. For example, with this `dev.md`:

```markdown
## Tasks

A `- [ ] text` bullet whose structural parent is a task or another such
bullet is a [task requirement](task-requirements.md), not a note.

- [ ] #task Existing thing [created::2026-10-01] ^existing
```

capturing

```text
@dev
- Fix flaky gkeep test :fix-flaky-gkeep
  - repro on CI first
- Write release notes ^release-notes %s2
- Ping Alice about the cutover
```

writes `dev.md`:

```markdown
## Tasks

- [ ] #task Existing thing [created::2026-10-01] ^existing
- [*] #task Fix flaky gkeep test [created_at:: 2026-11-02T10:00] [created::2026-11-02] ^fix-flaky-gkeep
	- repro on CI first
- [?] #task Write release notes [created_at:: 2026-11-02T10:00] [created::2026-11-02] [scheduled::2026-11-04] ^release-notes
- [ ] #task Ping Alice about the cutover [created_at:: 2026-11-02T10:00] [created::2026-11-02]
```

and, in the same atomic batch, links `[[dev#^fix-flaky-gkeep]]` under the
Pomodoro the new task's type places in today's daily note.

Each bullet captures exactly as `<bullet text> @route` would on its own
line: a trailing ` :<id>` is `@route:<id>` (Next plus the Pomodoro link),
a trailing ` ^<id>` is `@route^<id>` (name only), and the ID token may sit
anywhere in the line's trailing marker run (`:call-bank %s2` and
`%s2 :call-bank` are the same task). A bullet under `@route#section`
captures as `<bullet text> @route#section`; a ` :id` / ` ^id` there stays
literal text and opens no prompt. Every per-task behavior that already
exists — insertion point, duplicate-ID check, future-schedule and
blocked-project guards, `&`/`*`/`~`, `%c` — applies unchanged, because it
is the same code path. When no nested line starts with `#`, a list writes
byte-for-byte what the equivalent blank-line batch writes.

| Draft | Writes (and why) |
| --- | --- |
| `- Call the bank` | `- [ ] #task Call the bank [created_at:: M] [created::D]` at the ordinary `@dev` insertion point |
| `- Call the bank ^call-bank` | Ordinary task with that block ID (`@dev^call-bank`); `[?]` when scheduled |
| `- Call the bank :call-bank` | Next `[*]` task plus `[[dev#^call-bank]]` under the Pomodoro the task's type places in today's daily note |
| `- Call the bank %s2 #fix :call-bank` | Trailing markers configure **this** task. A future `%s<N>` gives `[?]`, unlinked; a blocked destination project gives `[?]` + `#prj_is_blocked`, unlinked |
| `- Deploy &dev:build` | `&`, `*`, `~`, `~~`, and `%c` work per task. A later bullet may name a task an earlier bullet creates, because items plan in order against staged content |
| `  - detail` (nested) | A child of that task, one indentation unit beneath it; deeper lines nest further |
| `- [ ] Call the bank` | A leading open checkbox is dropped; the bullet becomes an open task |

A bullet's nested lines open the same completion pickers as the child lines
of the ordinary `<bullet text> @route` task. While a `&`, `*`, `~`, or `~~`
marker is unfinished on the bullet or on a nested line, `capture-parse` reports
its need: `task_dependency`, `blocked_task`, `relation_target`, or
`relation_label`. A finished marker joins `dependencies`, `blocked_tasks`, or
`relations`, and `dependency_target` names the bullet's new task. Under
`@route#section` the bullets are notes, so any of these markers is
`dependency_unsupported_target`. The `@` and `+` pickers open too, but neither
has a finished form in a list: both keep the `list_bullet_marker` refusal
described below, and an open `+` reports `task_parent` beside it.

A section header with no bullets captures nothing: `capture-parse` reports
`incomplete` needing `list_item`, and `bob capture` refuses `empty_list`. A
bare `@route` header with no bullets is the note-pull form, not an empty-list
refusal.
A header with other markers on its line is refused `list_header_marker`:
the header stands alone, so move the marker to the bullet it configures.
Route-changing markers on a bullet (`@…`, trailing `+`/`+query`, `%n`,
`%t`, `%l`, `!note:id`) are refused `list_bullet_marker`. Other checkbox
states (`- [x] …`, `- [?] …`) are refused `list_bullet_checkbox`. A
bullet-start `#` is refused `drawer_bullet_position`. A ` ^id` on a nested
line [names that line](#naming-a-requirement-or-note); a ` :id` there, or a
nested line that holds only an ID, is `misplaced_project_task_id`. A lone
` :` / ` ^` ending a bullet or a nested line is an unfinished ID:
`capture-parse` reports `incomplete` needing `block_id`, and `bob capture`
refuses it. A nested ` ^` is that line's own ID, and a nested ` :` is its
bullet's.
The existing codes apply: an invalid or reserved ID or an empty body is
`invalid_project_task_id`, and two bullets with one ID in a list are
`duplicate_project_task_id`, ignoring case and naming both lines. Whole-item
forms do not
apply: a list bullet is always task text with trailing markers, so `- x`,
`- =`, `- https://…`, and `- :dee` stay text or follow the ID rules above.
Drawers are not offered under list tasks: a nested plain uppercase line is
ordinary note content. In a `%t` template draft, a header in the template body is refused
(`template_list`), and template rows are never split by headers.

### Pulling ready tasks from a note {#pulling-ready-tasks-from-a-note}

Type one root route by itself to ask Bob which open tasks in that note can be
pulled into today's Pomodoros:

```text
@sase
```

This form is recognized only when the item is exactly one task-list header
line: `@route` with no section, bullets, task text, or other markers. Route
resolution matches task capture: ASCII letters, digits, `_`, or `-`, folded to
lowercase, resolving to `<route>.md` at the vault root. Aliases do not resolve.
Adding bullets makes it a normal task list. `@route#section` alone remains an
`empty_list` refusal, and `@@route`, `@route:id`, `@route+id`, and `@route^id`
keep their existing meanings. Any other marker on the header keeps the
existing list grammar and validation.

Bob offers open `#task` residents that are not already linked under today's
open Pomodoros and can be proved unblocked. The order is Pending → Next →
Ready, then note order. This is the open-lanes offer set, not the freshness-
gated READY bucket: a Ready task remains eligible even when it is NEW or
ROTTEN. `#ref` tasks, nested subtasks, and recurring tasks due today or earlier
are eligible too. A task's own open prerequisite or `#prj_is_blocked` folds it
as blocked; future-scheduled tasks fold as scheduled, `#hide` tasks as hidden,
and live-linked tasks as already planned. A scheduled date of today is
eligible. The note's own `^prj` row is never offered or counted, and residents
of sub-projects are not pulled by their parent's route.

Bob does not preselect or write any row while previewing. Use the existing
Pull-In selection to choose offers:

```text
bob capture --dry-run @sase
Pull from sase · 3 ready tasks
  offer 1  Pending Ship the badge renderer  sase.md ^ship-renderer → FIX
  offer 2  Next Wire badges into the README  sase.md ^readme-badges → FIX
  offer 3  Ready Write badge docs  sase.md → new DOCS session
  not offered  2 already planned · 3 blocked · 1 scheduled later · 1 hidden
  nothing pulled in · choose with -p 1,3 or -p all · -x N done · -X N[=why] cancel

bob capture -p 1,3 @sase
Pull from sase · 2 of 3 pulled in
  linked Pending Ship the badge renderer  sase.md ^ship-renderer → FIX
  linked Ready → Next Write badge docs  sase.md ^write-badge-docs → new DOCS session · added ^write-badge-docs
  not pulled in  offer 2 Wire badges into the README
  not offered  2 already planned · 3 blocked · 1 scheduled later · 1 hidden
```

`-p, --pull-in` accepts offer numbers or keys, `all`, or `none`. With no
selection Bob reports offers without writing. `--require-pull-in-choice`
turns an unanswered set into the existing write-free
`pull_in_choice_required` refusal. If nothing can be offered, capture refuses
`nothing_to_pull_in` and includes the note and fold counts so the reason stays
visible. If `<route>.md` is neither on disk nor staged by an earlier draft
item, Bob refuses `pull_note_missing`. Unknown or stale picks use the usual
teaching error and write nothing.

A note pull reads today's daily note to preview placement. Bob uses normal
typed placement: an open Pomodoro with the task's effective type, or a new
typed placeholder; without an effective type it uses the current or next open
entry as an implicit destination. If there is no daily note or no eligible
Pomodoro, capture returns the usual missing-file or no-eligible-Pomodoro
error. A typed placeholder is created only if a picked task lands there.

Picking changes a Ready (`[ ]`) task to Next (`[*]`); Pending (`[/]`) and Next
(`[*]`) keep their lane. Bob mints a missing block ID, stamps
`[fresh:: today]`, clears `[unblocked::]`, then inserts a plain Task Link. A
pick that raises the lane also clears `[keeps::]`; one that keeps the lane
[keeps the count](freshness.md#today-links). Schedules and dependency links
stay as they are. A task created earlier in the same draft is stamped the
same way. Unpicked tasks are untouched and receive no recovery marker. If picking changes a Ready inbox
task to Next, the existing inbox-route choice can move it in the same batch;
picked Pending and Next inbox tasks do not become route candidates.

The JSON result uses `kind: "note_pull"` and an additive `note_pull` object
with the note, route, offered `successors`, and folded counts. Each offered row
uses the normal successor-offer shape with `trigger: "note_pull"`, an empty
`unblocked_by`, and `offer.group: "note_pull"`. The matching
`pull_in.groups[]` row carries `note` and Bob-authored copy. Capture remains
unversioned; `capture-parse` reports `mode: "note_pull"`, `needs: []`, no
diagnostics, the route spans, and the ordinary list summary with
`kind: "tasks"`, `count: 0`, and its header ranges under `grammar: 36`.
See [task-dependencies.md §12.20](task-dependencies.md#1220-note-pull-offers)
for the JSON, copy, gate, and protocol contracts, and
[§12.21](task-dependencies.md#1221-np-note-pull-vectors) for the NP vectors.

### Directives (`%`)

A `%` token at either edge of any physical line, with only other markers
between it and that edge, is a capture directive. Mid-line tokens such as
`50%` or a URL `%25` stay prose. `\%c` at an edge captures the text without
the backslash; mid-line `\%` stays verbatim. In an editor, typing `\` where
a bare `%` would open the directive menu types `%` instead (the `\%` and
`\#` double-tap escapes still type one literal).

This grammar recognizes item directives, which shape the whole item,
content directives, which file the clipboard beneath their own line, and
task directives, which configure the task their own physical line writes.
All three sit at either edge of that line with only other markers between
the token and the edge.

| Token | Scope | Meaning |
| --- | --- | --- |
| `%c` | content | Lands where you type it: the clipboard files beneath that line |
| `%c<N>` (N ≥ 2) | content | Live clipboard plus history, N values in all. `%c1` is `%c` |
| `%c!` / `%c<N>!` | content | The same values, each saved as [a linked file](#clipboard-as-a-file). `%c1!` is `%c!` |
| `%c:<name>` / `%c:<name>!` | content | The [saved clip](#saved-clips) with that name. The final `!` belongs to clips saved as files |
| `%c*` / `%c<N>*` / `%c!*` / `%c<N>!*` | content | An editor [reads the clipboard now](#expand-a-clip-while-you-type). Capture refuses a star that is still there (`clip_not_expanded`) |
| `%n` | item | Capture the item as a plain-text note on a Pomodoro, or create a notebook on a complete `@parent^id@` caret seal |
| `%t` | item | Mark this item as the draft's template; see [Bulk templates](#bulk-templates) |
| `%l` | item | Queue a routed reference with companion audio (`URL %l @route`) |
| `%f` | task | Fresh Next: `[*]` plus `[fresh:: today]`, no Today link, no block ID |
| `%f0` | task | Fresh Ready P0: `[ ]` plus `[fresh:: today]`, no priority field |
| `%s` / `%s<N>` | task | Schedule N days out (`%s` is `%s1`); `%s0` stays valid |
| `%sase: <recipe>` | task | Store the rest of the line as a [SASE recipe](#sase-recipes) — on its own indented line beneath the task or at the end of the first line |
| `%sase!` | task | Clear the recipe on one explicit open `@route+id` target (on its own line or inline), alone or beside notes for it |
| `%z<when>` | task | Snooze until later today; bare `%z` is incomplete |
| `%p` / `%p<N>` | task | Priority level N with a rolled date (`%p` is `%p1`); no `%p0` |
| `%o:<tag>` | task | Tag the new task, or the existing `@route+id` task, with a catalog tag (`%o:off` writes `#off`, `%o:agent` writes `#agent`), byte-identical to a trailing tag; see [Tags](#tags) |
| `%` | — | Incomplete (add an item or task directive, or write `\%`) |
| `%o` / `%o:` | — | Incomplete tag (`incomplete_task_tag`); bare `%o` no longer writes `#off` — write `%o:off`. Typing `o` after `%` inserts the colon in the editor (`Review %o` becomes `Review %o:`) |
| `%a` | retired | `retired_agent_marker`; rewrites to `%o:agent` |
| anything else (`%3`, `%C`, `%clip`, `%build_log`, `%S3`) | — | `unknown_directive` |
| `s:<N>`, `z:<when>`, `$<N>`, `p:<N>` | retired | Teaching refusals with rewrites to `%s<N>`, `%z<when>`, `%p<N>` |

`%c0`, a leading zero (`%c01`), and a count that overflows `usize` are
invalid (`unknown_directive`), with or without `!` and `*`. The count comes
first, then one `!`, then one `*`: `%c!3` refuses with a rewrite to `%c3!`,
`%c!!` with one to `%c!`, and `%c*!` with one to `%c!*`. After `%c:` comes one whole saved clip name, then at most one `!`. A
missing or malformed name (`%c:`, `%c:text`) refuses and points to `%c*`, and a
`*` after the name refuses because the clip is already saved. The malformed task forms `%f1`–`%f9`, `%s01`,
`%p01`, `%s:3`, `%p:2`, `%z:1530`, `%sx`, `%px`, `%p0`, `%o1`, `%ox`, and
`%offclock` refuse with teaching copy. A misspelled tag directive that
names a catalog tag — `%oagent`, `%o:#agent`, `%o;agent`, `%off`, `%on`,
`%agent`, `%hide` — refuses with a rewrite to the `%o:<tag>` it meant
(see [Tags](#tags)). `\%` keeps literal text and a mid-line `%` stays
prose. `%c`, in any spelling, appears at most once per physical line
(`duplicate_capture_marker`, "`%c` may appear once per line"). Letters
are lowercase only. `%t` is valid only on the draft's first item; a `%t`
anywhere else is `template_directive_misplaced`.

One resolver owns every `%c` refusal: the `%` menu row, `capture-parse`,
the dry-run preview, and the commit refuse the same contexts with the same
coded, personalized sentence. A disabled `%` menu row carries the commit's
sentence, and refusals fire before any clipboard provider runs. A note-less
`@route+id` with first-level bullets places each line's `%c` like any other
line; only its item-wide `%s`/`%p` refuse with `multi_note_marker`, naming
the user's own route.

A bullet holding only `%c` is a slot: the clipboard rows replace that
bullet at its own depth and position, leaving no empty wrapper. A drawer
header holding only `%c` is not empty: the clipboard rows become that
drawer's content.

See [Clipboard](#clipboard) for what `%c` reads.

### Clipboard

`%c` is line-owned: it files the clipboard beneath the line it is typed on.
Append `%c` or `%c<N>` at either edge of any physical line to capture clipboard
content there:

- `%c` captures the live clipboard once.
- `%c<N>` (N ≥ 2) captures exactly that many values: the live clipboard
  first, followed by recent history newest first. For example,
  `bob capture research links %c3` captures three values. `%c1` is
  equivalent to `%c`. N is the total count, not a history index.
- `%c!` and `%c<N>!` read the same values and save each one as a file. See
  [Clipboard as a file](#clipboard-as-a-file).
- `%c:<name>` files a clip saved earlier, whatever is on the clipboard now. See
  [Saved clips](#saved-clips).
- `%c*`, `%c<N>*`, and `%c!*` read the clipboard while you type. See
  [Expand a clip while you type](#expand-a-clip-while-you-type).

Capture JSON includes top-level `clip_sha256` when it reads clipboard values or
saved clips. This is the lowercase SHA-256 of the UTF-8 JSON encoding of the
ordered array of selected strings, one per selected value at each clip site. Clients pass
the preview digest on submit with hidden `--expect-clip-sha256 HEX`; a mismatch
returns `clip_changed` before commit. The field is omitted when neither was
read.

A site lands beneath its own anchor today: the new task (into **Notes**
when requirements are present); a note bullet; a requirement, staying under
it; a drawer title, as its entries; a nested bullet; a slot, in place; the
same-line existing-task note and clipboard-notes forms; every note,
requirement, drawer bullet, and slot of a note-less `@route+id` (with the
header's `%c` filed as clip notes after the authored notes); a non-close
`@route:id` or `^route:id` link and its bullets; `@route+id &dep %c`, as
clip notes beside the prerequisite; list bullets; section bullets and
section-list slots; notebook notes and sub-notes; project-note `## Tasks`
rows, their nested lines, and bold sections; Pomodoro notes including
bodyless `%n %c`; fan-out members; and merge-in. Since grammar 41 a
child-line `%c` no longer files onto the
parent — `Fix thing %c` restores the old parent placement with one edit.

Top-level clipboard rows filed under an existing task get a
[task-note stamp](#task-note-stamps).

The `%` menu's Clip row names that destination before anything is read.
Where `%c` would be accepted on the caret's line, the row's `detail` is
`` → <destination> · `%c3` for the last three clips ``, worded like the `%n`
row: `here, in place of this bullet` for a slot; `under “Fix parser” · task`,
`· note`, `· requirement`, or `· Work Log` for the line's own new row;
`into **Screenshots**` for a drawer title; `## Research` for a bold section
of a new project note, notebook, or record (`## Notes` for the record line
itself); `notes on ^fix-parser` (or `into #drawer on ^fix-parser`) for a
bodyless existing-task line; `top notes of “Title”` for a new notebook;
`notes on the Pomodoro` for bodyless `%n %c`; and `Work Log · 1 Fixed` or
`Work Log · one entry per clip line` for close-log entries. The label comes
from the editor parse the menu already runs for its refusal probe, so it
adds no vault or clipboard read. Where `%c` would refuse, or on a draft the
probe cannot place, the detail stays the count hint
(`` Add a count, such as `%c3`, to paste the last three clips. ``).

A bare `%` lists one Clip row. Typing `%c` adds the **As a file** row (`%c!`)
and the **Expand now** row (`%c*`) below it, and typing `%c!` or `%c*` leaves
only that row. Each detail names the same destination and hints at `%c3!` or
`%c3*`. Where `%c` would refuse, every clip row is disabled with the same
sentence.

Counted history comes from one clipboard manager, newest first, in the
manager's own most-recently-used order — matching what its viewer shows —
never "the last N copy keystrokes". On macOS `auto` reads Alfred's
clipboard history, falling back to Clipy when Alfred's store is absent;
both stores open read-only. Which source `%c<N>` reads is selected by
`capture.clipboard_history` in the config file: `auto` (the default),
`alfred`, `clipy`, `command` (which reads
`capture.clipboard_history_command`, a non-empty list of argv strings with
the same newest-first JSON-array contract as `BOB_CLIPBOARD_HISTORY_CMD`),
or `off` (which refuses `%c<N>` while `%c` keeps working). A non-blank
`BOB_CLIPBOARD_HISTORY_CMD` still overrides every config value. An invalid
value refuses the counted capture with a config error instead of falling
back silently.

Before using counted history, Bob waits up to 1.5 seconds, polling every
150 ms, for a provider's newest entry to match the normalized live clipboard.
With `auto`, Bob tries providers in preference order and uses the first one
that agrees. If none agrees, the capture refuses. The chosen provider must
also have N text entries; a short history or a file/image entry at a requested
position refuses the whole capture. `%c` still reads the live clipboard alone.
If the manager skips the current copy because it was concealed, transient, or
from an ignored app, counted capture refuses rather than adding older history.
To troubleshoot that refusal, run [`bob clipboard`](reference/cli/clipboard.md)
for the selected provider, its health, entry ages, and a content-free
`%c<N>` verdict.

One capture invocation shares a single live read and a single history read:
every `%c` site sees the same live value, and every `%c<N>` site takes the
first N values of one history read at the largest requested count. A draft
with only `%c` sites never reads history, and one with only saved clips never
reads the clipboard at all. Every clipboard command — the live
read and both history-command sources — runs with a 5-second deadline, a
16 MiB stdout cap, and process-group reaping. A command that exceeds the
deadline refuses naming the command and the deadline; output past the cap
refuses with "clipboard output exceeds 16 MiB; copy a file path instead".

Clipboard history refusals keep exit status 1 and expose these stable JSON
codes:

| Code | Meaning |
| --- | --- |
| `clipboard_history_mismatch` | No provider's newest text entry matched the live clipboard before the wait ended. |
| `clipboard_history_short` | The agreeing provider had fewer than N entries. |
| `clipboard_history_not_text` | A requested history entry was a file, image, or unusable text value. |
| `clipboard_history_unavailable` | History is disabled, the configuration is invalid, or the selected provider could not be read. |

The marker composes with `%s<N>`, `%p<N>`, `#<type>`, ordinary routes, bullet
routes, ID-only task routes, and Pomodoro routes in either terminal order. A
counted capture requires every requested entry to read, normalize, classify,
and plan successfully; insufficient or invalid history aborts the capture
instead of writing a partial result.

Clipboard content is rendered according to its shape:

- One text line up to 1,000 characters becomes an inline child bullet.
- Two to ten flat text lines become child bullets.
- One to ten top-level unordered Markdown list items using `-`, `*`, or `+`
  become child bullets. Their source list markers and separating whitespace are
  removed while inline Markdown, including checkbox text, is preserved.
- A value becomes attachments only when every line is a path to an existing
  file. Images are copied to `img/` and videos to `vid/`, both embedded at
  400px; other files are copied to `file/` and linked. Paths may be quoted,
  use `file://` URIs, or start with `~/...`. See the [shared media
  catalog](attachments.md#shared-media-catalog) for the exact extension sets.
- If every non-blank line is a single path token (including quoted paths and
  `file://` URIs) but any file is missing, capture fails with
  `clipboard attachment does not exist`. The message offers `%c!`, which
  saves the path as text.
- A path-looking line inside other text is text. For example, a compiler
  diagnostic such as `/src/App.swift:12:3: error: …`, a traceback, or a copied
  slash command follows the text rules above.
- Long, indented, blank-line-separated, or other Markdown-structured text is
  saved verbatim as `file/clip-YYYYMMDD-HHMMSS[-slug].md` and linked without
  the `.md` suffix. Ordered, nested, wrapped, mixed, or empty-item lists use
  this snippet fallback instead of being partially normalized.

Each value in a counted history capture is classified independently, so limits
such as the ten-attachment maximum apply per entry. All resulting lines are
flattened in source order as direct, headerless children; entries receive no
index labels, container bullets, or separators.

#### Clipboard as a file

Add `!` when the text should stay a file whatever its shape, such as command
output whose columns must line up. `%c!` skips the shape rules above: a short
line, a list, or a copied path is saved as text, and nothing is attached.
`%c<N>!` saves one file per value.

Each file is `file/clip-YYYYMMDD-HHMMSS[-slug].md`, linked where `%c` would
have put its bullets. It holds the text inside a code fence. The fence has at
least three backticks and is always longer than any run of backticks in the
text, so the text cannot close it. For example,
`bob capture 'Look into this %c! @work'` writes:

```markdown
- [ ] #task Look into this [created::2026-12-22]
	- [[file/clip-20261222-141845-pid-tty-time-cmd]]
```

and saves the copied `ps` output as that file:

````markdown
```
  PID TTY          TIME CMD
 1234 pts/0    00:00:01 bob
```
````

As everywhere in this section, line endings become `\n` and blank lines at the
end of the clipboard are dropped. Files that `%c` saves for long text keep no
fence.

#### Placement and names

Clipboard children use the target note's dominant tab-or-two-space indentation
and fall back to a tab, matching the sub-bullet capture rule.

When one item targets several tasks, Bob reads each clipboard value once and
fans the planned content out to every member. Byte-identical snippet content
uses one reserved file path for all of those task notes.

One item is written as a direct child and multiple items are written as
direct sibling children:

```markdown
- [ ] #task Parent
	- clipboard text
- [ ] #task Another parent
	- first line
	- second line
```

For example, a clipboard containing this flat Markdown list:

```markdown
- first copied item
* second item with **inline Markdown**
+ [ ] third checkbox item
```

is normalized beneath the captured parent without doubling the source markers:

```markdown
- [ ] #task Parent
	- first copied item
	- second item with **inline Markdown**
	- [ ] third checkbox item
```

Attachment names are sanitized for Obsidian links. An existing identical file
is reused; differing content receives an eight-character SHA-256 suffix. Up to
ten attachment paths may be pasted at once. Clipboard text must be non-empty
UTF-8 without NUL bytes; binary clipboard contents should be represented by a
copied file path. Clipboard and note edits are planned before anything is
written, and newly created clipboard files are removed if the note write fails.
`--dry-run` performs the same planning but creates no directories or files.
Each copied attachment's origin is recorded in the attachment origin journal;
see [Attachment origins](attachments.md).

Every attachment kind is checked before hashing or writing. At 50 MiB or
more, Bob adds the structured `attachment_large` warning; at 95 MiB or
more, it refuses the capture with `attachment_too_large`. In a Git vault,
an attachment destination matched by `.gitignore` is refused with
`attachment_not_synced`. Dry runs show the same warnings and refusals.
The size limits and import codes are documented in
[attachment copy safeguards](attachments.md#copy-safeguards).

Use `-c, --clip` to force a clipboard read as if a parent-line `%c` were
written. It adds nothing when any line of the item already has `%c`, so
`%c3 --clip` still reads three values and `%c! --clip` still saves a file. A
saved clip counts too, so `--clip` beside `%c:<name>` reads nothing extra. Use
`-n, --no-clip` to never read the clipboard, even when `%c` is written: a dry
run reports `not_read` for each live site in `clips[]`, and a real capture
refuses with `clip_not_read`. Saved clips still file under `--no-clip`.
`--clip` and `--no-clip` conflict.

A note-less `@route+id` (or `@route+id#drawer`) with only `%c` files the
clipboard lines as notes directly under that task (or drawer), with no
wrapper bullet. For example, `bob capture '@cash+goog-exit %c'` with a
two-line clipboard writes:

```markdown
- [ ] #task Finish Google Exit Packet [created::2026-07-31] ^goog-exit
  - existing note
  - *2026-07-31 11:22* — first line
  - *2026-07-31 11:22* — second line
```

See [Clipboard notes](#clipboard-notes).

#### Expand a clip while you type

`%c` reads the clipboard when you capture. Add `*` to read it while you type
instead, so you can copy something else before you capture. `%c*` reads the
current value, `%c3*` the last three, and `%c!*` saves the text as a file.

The star needs an editor. When you type it, or pick **Expand now** from the `%`
menu, the editor runs [`bob capture-rewrite --expand-clip`](#bob-capture-rewrite).
Bob reads the clipboard once and changes the draft in one of two ways:

- Short plain text becomes ordinary bullets where `%c` would have put them. You
  can edit them like any others.
- Anything else becomes a [saved clip](#saved-clips): `%c:<name>` takes the
  star's place.

For example, copy these two lines:

```text
assertion failed: left == right
at tests/cli/capture/clip.rs:88
```

Then type `Fix flaky test @dev %c*`. The draft becomes:

```text
Fix flaky test @dev
- assertion failed: left == right
- at tests/cli/capture/clip.rs:88
```

Bob writes bullets only for a new task or note with its own text, for at most
2,000 characters, and only when the new draft captures exactly what `%c` would
have. These become a saved clip instead:

- copied files, and every clip with `!`
- text that means something else once it is typed, such as `ask bob @work`,
  `[ ] item`, `**Title**`, or two spaces between words
- a clip anywhere else, such as under an existing task, a requirement, or a
  drawer, or in a record, notebook, or Work Log

To give each item in one draft its own clip, copy something, type its star, and
repeat for the next item. Then capture them all together.

If Bob can't expand a star, the draft stays as you typed it, nothing is saved,
and the editor says why. Fix that, then retype the star to try again. Where `%c`
is refused, `%c*` is refused for the same reason and reads nothing.

A star that was never expanded doesn't read the clipboard later. `capture-parse`,
the dry run, and the capture all refuse it with `clip_not_expanded`. Retype the
star to expand it, or delete the star to use a plain `%c`.

#### Saved clips

A saved clip is one or more clipboard values kept outside the vault, so a draft
can still use them after you copy something else.
[`%c*`](#expand-a-clip-while-you-type) saves one when the clipboard can't become
bullets, and `%c:<name>` uses one that is already saved.

`%c:<name>` works wherever `%c` does and writes the same lines, links, and
files that `%c` or `%c<N>` would have written for those values. For example,
`bob capture 'Look into this %c:text-3f9a1c0b7e52d846 @work'` files that saved
text beneath the task. A clip saved as a file keeps its `!`, as in
`%c:text-3f9a1c0b7e52d846!`. A draft can mix saved and live clips and can name
the same saved clip more than once.

Bob checks the saved clip each time you preview or capture. A clip it can't use
refuses the whole draft with `clip_pin_unavailable`, writes nothing, and is never
replaced by the live clipboard. The message names the token, says why, and says
what to do:

| Reason | What to do |
| --- | --- |
| No saved clip has this name on this machine | Copy again and replace the token with `%c*` (`%c!*` for one ending in `!`) |
| The saved clip is damaged, or a newer `bob` wrote it | The same |
| An attachment moved or changed since the clip was saved | The same |
| The final `!` doesn't match how the clip was saved | Add or remove the `!`, as the message shows |

`capture-parse` and `capture-complete` never open saved clips, so they accept a
well-formed name whether or not the clip exists.

Each saved clip is one JSON file in
`${XDG_STATE_HOME:-~/.local/state}/bob-cli/capture/clips/`. The folder is
`0700` and the files are `0600`. A file is named by its kind (`text`, `image`,
`video`, `file`, or `clips` for several values), a dash, and 16 hex digits of
its SHA-256, so names never show what you copied. Saving the same clip again
reuses its file.

The file holds the copied text and how Bob files it, plus the source app and
time of each clipboard history value. For a copied attachment it holds the path,
size, and SHA-256, not a copy of the file. If that file is moved or its content
changes, Bob refuses the saved clip and you need to copy again.

Bob keeps a saved clip for at least 30 days after it was last saved. Saving any
clip removes the expired ones, except those named in the draft being edited.
Having many recent clips never removes one, and neither does capturing,
previewing, or restoring a draft. A stashed draft holds only the clip's name, so
it can outlive the clip. Its text is unaffected, but that clip must be copied
again.

To clear every saved clip, delete the folder:

```sh
rm -r "${XDG_STATE_HOME:-$HOME/.local/state}/bob-cli/capture/clips"
```

### Gmail links

Paste a Gmail thread URL alone or inside task text. It stays a task, including
when public-link routing is enabled. Bob preserves the fragment and ignores
Gmail's browser account selector; `gmail.account` selects the account.

```bash
bob capture 'Reply to Dana https://mail.google.com/mail/#all/1a0b9eb2cc26ab96'
bob capture -d -f json 'https://mail.google.com/mail/#all/1a0b9eb2cc26ab96'
```

Parsing, preview, and submit make no Gmail or gog calls. A thread already saved
for the configured account becomes its labelled `[[mail/…|✉️ …]]` link inside
the capture transaction. A Markdown link keeps its authored label. Code and
existing wikilinks stay untouched. An unsaved thread remains a URL at submit;
a detached worker then saves the thread and replaces the URL. Refused,
unresolvable, or failed URLs stay as typed. Linking adds no freshness stamp.

Each item's optional `gmail` array contains `url`, `verdict`, and `message`,
plus `thread_id`, `note`, `link`, and `date_hint` when available. Verdicts are
`known`, `decoded`, `search`, `unresolved`, and `refused`. `message` is the
same offline explanation printed in human output; `date_hint` is an RFC 3339
estimate derived from a thread id, not a confirmed message date. No email body
is returned. Dry-run shows the same saved-link substitution without writing or
starting a worker.

The worker starts only after a successful capture write, on `gmail.writer`
when configured, with a local login receipt from `bob gmail login`. Run login
once after upgrading if your grant predates this feature. Logout clears the
receipt. `BOB_GMAIL_KICK=off` (also `0` or `false`) disables background linking.
The host-local queue contains only vault and note paths, under
`$XDG_STATE_HOME/bob-cli/gmail/`; one worker drains it, including captures that
arrive while it runs. `worker.log` retains a bounded log. Without a worker,
the URL waits for an explicit `bob gmail link NOTE` or backfill.

See [Link emails to tasks](guides/link-emails-to-tasks.md) for setup and recovery.

### Saving links to your reading queue

An eligible public link alone becomes a reference item (`kind: "ref"`).
If it would queue a job, omitting the parent aborts the batch before
any writes. For a new URL, `bob capture 'https://example.com/essay'` exits 2 with
`example.com/essay would become a reference, which needs a home`. Name a
parent with exactly one ordinary leading or trailing `@route`
(`URL @sase` or `@sase URL`), a plain `@@sase` declaration on another line,
a bare URL with `-r sase`, or a typed `@mac_inbox` to file it later:
aliases resolve to the canonical route (so `URL @bob-cli` files under
`bob`). The body holds only the URL; the input token and its canonical parent
stay distinct, and the parent source is `explicit`, `global`, or `default`
(`default` only survives on no-op verdicts). A new link prints
`queued  example.com/essay → sase` with the detail
`clipping in the background · reading task lands in sase.md`. That line means the
job was saved. The refusal is exit 2 with `code: ref_parent_required` and a
`ref_parent_required.items` array in draft order (`item`, `url`, `display`,
`verdict`, `line`, `insert_at`); splicing ` @<route>` at an `insert_at`
offset files that item, in descending offset order for batches, and
`insert_at` is null for template rows. You can also splice one item, submit
again and take the next offset from the new refusal.
The reading appears in `bob ref list` when the worker or a later scan
files the note. See [job states and recovery](ref-jobs.md#lifecycle).

Use `%l` as a separate token on the URL line for companion audio.
`https://example.blog.com/somepost %l @sase` clips like
`bob ref create <URL> -P sase -L`. `URL %l @sase` and
`@sase URL %l` combine listen with an explicit parent; a bare `URL %l`
refuses like a bare URL, while `@@route` global, `-r` forced, or typed
`@mac_inbox` parents queue. Do not attach the marker
to the URL, or put it in a query, fragment, encoded `%25`/`%40`, or userinfo —
those bytes stay part of the URL. One optional `<...>` wrapper around the URL
is still accepted. Exact `URL %l` is a [directive](#directives) like `%c`; `--clip URL` and `-R 'URL %c'` keep the clipboard/task path. A non-URL
bare `@` and prefixes such as `@sa` remain route completion, and completing a
claimed `%l` never replaces it (a separate ` @sa` after `URL %l`
still completes the parent).

`· Listen` means Bob saw the marker. A new article shows `would queue` in a
preview and `queued` on submission, with `· companion audio requested` in
both cases. Narration needs a configured `highlights.listen_command`.
Inline intake files the PDF and MP3 together. If intake waits, `bob ref scan -i`
or the local timer pairs them later.

Spotify episodes and short links, Audible books and
[YouTube videos](highlights-create.md#youtube) still show `· Listen` but
ignore `%l`. For a duplicate article, pending job or library hit, `%l`
queues nothing. Bob suggests `bob ref create <URL> -L` to attach audio,
including `-P <parent>` when you supplied a parent.

Anything more — an extra word, `#tag`, `%s`, `%p<N>`, `%c`, an operator, a child
line, task/destination flags beyond `-r`
(`-s -t -S -c`, `--task-ref`), or a second `@route` — keeps the item a task.
`-R` also keeps it a task. Hosts without a dot (`http://go/x`, `localhost`),
IP literals and excluded hosts stay tasks too. [Supported links](ref.md#url-routing)
include Spotify episodes and short links, Audible books and individual YouTube
videos. The worker resolves Spotify short links and requires an episode.
A YouTube channel or playlist alone stays a task. An unresolvable
route fails the item with near-miss hints and the whole batch rolls back; it
never silently creates a new note.

A pasted blank-line-free block in which every line is a bare URL splits into
one item per line. A line may also carry `%l` and its own leading or trailing
`@route`, so each link can have its own parent:

```text
https://example.com/1 @sase
https://example.com/2 %l @books
```

Each line is then classified on its own, so mixed lists queue the links and keep
the rest as tasks. Any other word, an unfinished `@` or a second `@route` on a
line stops the split. A plain `@@sase` routes default (routeless) refs to
`sase`; an explicit local route or target run keeps local precedence. A target
run is one local route slot. A target at both edges of one line is refused as
`split_capture_targets` instead of silently keeping the trailing target in the
note. Forced destinations keep every `@` token literal. Ordinary task `@route`
capture does not resolve aliases.

Submit never touches the network and returns at once: it writes a durable
ref job staged with the resolved parent and a detached background worker
clips it through the same engine as `bob ref create`. If the clip fails, the
link falls back to the parent note (`<parent>.md`) with exactly the URL task
line capture previewed, plus a `⚠️` child with the reason and a
`bob ref create <url> -P <parent>` retry command. `bob ref jobs` lists
pending, clipping, and stuck jobs plus finished jobs from the last 7 days
(`--all` shows older finished jobs); see [ref jobs](ref-jobs.md).

`--dry-run` is offline and writes nothing, including no job. Its headline and
one detail line follow the library verdict (with the resolved parent):

| Verdict | Headline | Detail |
| --- | --- | --- |
| `not_found` | `would queue <display> → <parent>` | `new to your library · reading task lands in <parent>.md` (`· file it later` for `mac_inbox`) |
| `legacy` | `would queue <display> → <parent>` | `in your library as a legacy note (<path>) · a fresh copy will be clipped` |
| `unknown` | `would queue <display> → <parent>` | `library check unavailable: <message> · the clip still dedupes` |
| `in_library` | `already in library <path>` | title and reading state, when known |
| `in_intake` | `already queued <path>` | `waiting for bob ref scan` |
| `clipping` | `already clipping <display>` | `a pending ref job has this link · bob ref jobs` |
| `duplicate` | `duplicate <display>` | `same link as an earlier item` |

A real submit uses `queued` in place of `would queue`. The `not_found`
detail becomes `clipping in the background · reading task lands in
<parent>.md` (`· file it later` for `mac_inbox`); legacy and unknown keep the
details above. `placement` is `"queued"` for `not_found`, `legacy`, and
`unknown` (a job will be written) and `"unchanged"` for the other verdicts
(no new job). Reference items report `routed: false`, `route: null`,
`route_label: ""`, and `task_line: ""`, plus an additive `ref` object with
the classified URL, the library verdict, the canonical `parent: {route,
label, kind, source, alias}` (including already-known URLs), and the
parent `fallback` on queued items. Only a real run that queues a new job
includes `ref.job`. Previews omit the key even with `placement: "queued"`.

With `%l`, `ref.listen: true` records the marker. For `route_hint` values
`podcast`, `audiobook` and `video`, `ref.listen_hint` explains why Bob skips
narration. For an unchanged article it gives the explicit `bob ref create`
command. Capture never upgrades an existing job.

`bob capture-parse` reports `ref_parent: {token, source}` on `ref` items
outside `needs`. A local route has source `explicit` and keeps its `route`
span. An inherited `@@route` has source `global`. With no route, the parser
reports token `mac_inbox` and source `default`. Only the capture planner
checks whether the link needs a new job and therefore a named parent.
An eligible URL with `%l` also reports `ref_listen: true` and a `directive`
span over `%l`. Both are omitted when listen is false.
Route completion also matches `project_name_aliases` with
`match_kind: "alias"` after canonical prefix matches.
Opt out per capture with `-R, --no-ref`, or per entry point with
`highlights.url_routing.capture: false` (silent; an invalid config warns and
also keeps the link a task).

### Task with a requested block ID

Use a leading or trailing `@<route>^<block-id>` marker to create an ordinary
open task with a requested Obsidian block ID, without creating or modifying a
Pomodoro task link. For example,
`bob capture '@dev^foobar' 'Some ordinary task.'` writes:

```markdown
- [ ] #task Some ordinary task. [created_at:: 2026-07-10T13:40] [created::2026-07-10] ^foobar
```

The route is lower-cased, and the destination may be an existing note or a
missing note that can be created like any ordinary routed task. The task
remains an ordinary `[ ]` task when unscheduled, or starts `[?]` when scheduled:
priority and scheduled properties render before the final `^block-id`, and the
JSON `kind` stays `"task"`. The block ID uses the same validator as other Bob
task block IDs (letters, digits, and `-`).
Before a real capture or `--dry-run` reports success, Bob rejects an ID that
already appears anywhere in the destination note, ignoring case, leaving the note
unchanged.
The refusal teaches the Go To: `block ID ^foobar already exists in dev.md;
remove the task text to go to it with @dev^foobar`. This form never reads,
validates, creates, or writes today's daily note; an invalid or missing
`BOB_DAY_FILE` has no effect. The retired `@<route>::<block-id>` spelling is
no longer accepted; use `@<route>^<block-id>` instead.

A standalone task with no inline `@route` marker can also carry the ID as a
trailing `^id`: `bob capture 'Sketch the panel ^sketch'` names the new task
`^sketch` under `@@route` or inbox routing. The ID may come before or after
the task's modifiers, so `Sketch the panel ^sketch &-` and
`Sketch the panel &- ^sketch` are the same task. `prj` is reserved, a lone `^`
stays prose, and `\^id` stays a literal `^id`. Another task in the same
capture can then name this one: `&-` is the previous task and `&^id` a named
one, and `*`, `~`, and `~~` take the same two forms. See
[Dependencies within one capture](#dependencies-within-one-capture).

### `#now` is retired

The `#now` weekly-bet tag was retired: the Next lane took over what it
tracked, and Today is read from the ledger at render time (see
`docs/plan.md`). A `#now` at an item edge is an ordinary unknown-type
refusal unless `NOW` is configured. Write `\#now` to keep it as an ordinary
tag. Existing vault lines that still carry `#now` keep working — the text
is ignored.

### `s:`, `z:`, `$`, and `p:` are retired

The trailing `s:<N>`, `z:<when>`, `$<N>`, and `p:<N>` markers are retired.
Write `%s<N>`, `%z<when>`, and `%p<N>` instead (bare `%s` means `%s1` and
bare `%p` means `%p1`). A typed `s:3` fails with
`` `s:3` is retired — write `%s3` (3 days out; `%s` alone is tomorrow) ``
and capture-parse reports `retired_schedule_marker` on that token; `z:1530`
teaches `%z1530` (`retired_snooze_marker`); `$2` and `p:2` teach `%p2`
(`retired_priority_marker`), so nobody learns a two-hop migration. A `$`
above the configured range (`Pay Bob $50`), `$0`, and decimals such as
`$19.99` stay prose. A leading `s:3` or a mid-line `z:` stays prose exactly
as before, and bare `s:` never becomes valid.

### Pomodoro-linked tasks

Use a leading or trailing `@<route>:<block-id>` marker to create a
Pomodoro-linked next task. For example,
`bob capture '@dev:foobar' 'Some foobar task.'` writes:

```markdown
- [*] #task Some foobar task. [fresh:: 2026-07-10] [created_at:: 2026-07-10T13:40] [created::2026-07-10] ^foobar
```

The `fresh` stamp [confirms the task for the day](freshness.md#today-links),
so the review walk leaves it alone until tomorrow. A task that lands unlinked
gets no stamp.

It also adds `[[dev#^foobar]]` as a child bullet of an eligible open Pomodoro
in today's daily note. The route is lower-cased and may contain letters,
digits, `_`, and `-`. The block ID may contain letters, digits, and `-`,
the same rule as `@route^id`. Scheduled offsets work in either
terminal order; a scheduled Pomodoro-linked task starts `[?]`, and the block ID
remains the final task token after any `[scheduled::YYYY-MM-DD]` property.
A newly captured task that is Blocked after the gesture is never linked (`docs/task-dependencies.md`
§13.5): a future `%s<N>` (N ≥ 1), open `&` prerequisites, or a blocked
destination project lands the new task `[?]` (plus `#prj_is_blocked` in a
blocked project) with no Task Link. The open prerequisites rise along the
task's edges instead, and JSON reports `link_guard` (`reasons` with the §13.9
kinds, `promoted` with `route#^block` identities, and a one-sentence
`detail`); human output prints the same sentence after the task line.

The daily note is selected from `BOB_DAY_FILE` when set, otherwise from
`<bob-dir>/YYYY/YYYYMMDD.md` using `BOB_NOW` or the local date. Within its
`Pomodoros` section, capture prefers the single open top-level entry with a
recognized bold or legacy time range; when there is no timed entry, it uses the
first open top-level entry. Completed and nested entries are ignored. Multiple
open timed entries are treated as an invariant error for this implicit
selection. The link is inserted after the selected entry's existing children
and reuses their indentation when possible.

An optional `#<pomodoro>` component names the target: `@sase:deep-fix#bugs`
links under the open Pomodoro named `BUGS` and leaves the current Pomodoro
alone. The selector is a slug — ASCII-lowercase, internal whitespace collapsed
to `-` — using `A-Z`, `a-z`, `0-9`, and `& ' ( ) + , . / -`. That is its own
explicit set: the drawer base characters plus `+`, without the drawer
sentence punctuation (`?`, `!`, `;`, `:`). Matching is a whole-slug match in
document order, else the first slug-prefix match, so `#bugs` and `#bug` both
reach `BUGS`, and `#memory` still reaches `MEMORY` when `MEMORY WORK` appears
first. Duplicate names resolve to the first open match; give the second a
distinct name to target it. A typed `#` with an empty name is incomplete — it
never falls back to "any Pomodoro". An existing open match is explicit, so it
resolves even when the ledger has more than one open timed entry. Quote the
name after `#` (`@sase:deep-fix#"SASE V18"`, with straight or curly quotes) to
spell it exactly: the literal matches by key equality, never by slug or
prefix, so `SASE V18` and `SASE-V18` stay distinct and `#"BOB"` creates `BOB`
even with `BOB BUILD` open. An unterminated literal (`@sase:deep-fix#"SASE V`)
is incomplete, never a mistake.

When the selector has no matching open entry, capture treats the authored
component as the name of a new future Pomodoro. The visible name uses the same
canonicalization as `bob capture-pomodoro-name`: whitespace is collapsed,
ASCII letters are uppercased, and allowed punctuation is preserved, so
`#after-tui-fix` creates `AFTER-TUI-FIX`. The new entry renders as
`- [ ] () — NAME` followed by the captured task link as its child. It is
inserted after the current Pomodoro's complete block when there is one,
otherwise after the last completed Pomodoro's complete block, otherwise before
the first Pomodoro in the section. Completed-only matches create a new future
Pomodoro keeping the completed entry's spelling — reusing completed
`deep-work` creates `DEEP WORK`, never `DEEP-WORK`; completed history is not
modified.
Cancelled, nested, and fenced lookalikes are not anchors. Multiple open timed
entries remain an invariant error when a new named entry would need the
current-Pomodoro anchor.

An explicit `#NAME` choice lands by merging (R2) into an existing
destination: the task keeps its type and the destination Pomodoro gains
it. When the same capture run created the destination entry, the task
instead takes the retype path (A10): the field is set to the matching
type component of the new name (or cleared on an inherited match), and
`task_theme` reports the change. That retype is part of the start or add,
so the open timed entry is re-stamped from the staged post-retype links in
the same transaction. For a new task, the type comes
from its staged line and destination note (a free `#<type>` marker sets X
first). For an existing task, its staged pre-edit line and destination note
resolve the effective type. When that type is missing from the resolved name,
Bob renames the destination to `D + T` in catalog spelling and reports
`merged: {before, after, added}` on the destination endpoint; human output
appends ` · merged T` to the destination row. A merge writes no task field, so
`task_theme` stays omitted. A container name such as `#later` or `#snack`
keeps the task's type and warns. A consistent landing, a guarded link, or a
no-op leaves both the line and the name alone. The rename joins the routed
note and daily-note transaction, and later batch items resolve against the
merged name, so two captures landing BUILD in BUGS append it once. MEET
destinations still take the retype path and never grow.

The routed note and daily note are both parsed and validated before either is
replaced. A missing daily note or Pomodoros section, no eligible unnamed target,
timed ambiguity for implicit or named-creation captures, invalid Pomodoro name,
malformed marker, duplicate block ID, or duplicate Pomodoro link leaves both
notes unchanged. `--dry-run` and multi-item batches use the same staged
daily-note snapshot as a real capture, so a later batch item can reuse a
Pomodoro created by an earlier item without creating a duplicate.

### Starting the session atomically

Append `=<X>` to a `@<route>:<block-id>[#<pomodoro>]` marker to start the
selected Pomodoro in the same transaction: `bob capture 'Write outline
@sase:outline=3'` creates the task, links it to today's next session, and
starts a 15-minute session. `@sase:outline#deep-work=-2` uses the named
target and starts a default 25-minute session with a 10-minute earlier offset;
`@sase:outline=+2` starts 10 minutes later.
Prefer the short name spelling: `bob capture '@sase:deep-fix=bugs'` links
under `BUGS` and starts it, exactly like `@sase:deep-fix#bugs=`.

`<X>` is exactly the suffix of the Obsidian bob-ledger-tools `se<X>`
snippet:

| Suffix | Duration | Offset |
| --- | --- | --- |
| (empty) | 25 minutes | none |
| `3` | 3 × 5 minutes | none |
| `-` / `+` | 25 minutes | 1 × 5 minutes earlier / later |
| `-2` / `+2` | 25 minutes | 2 × 5 minutes earlier / later |
| `3-` / `3+` | 3 × 5 minutes | 1 × 5 minutes earlier / later |
| `2-1` / `2+1` | 2 × 5 minutes | 1 × 5 minutes earlier / later |

An omitted duration means five 5-minute units (25 minutes); an omitted
offset count with either sign means one unit; no sign means zero offset.
`0` and leading zeros are valid; `+0` is refused, and one suffix cannot
contain both signs. At the capture clock's local hour/minute, `start =
ceil((nowMinutes - 5*earlierUnits + 5*laterUnits)/5)*5` and `end = start +
5*durationUnits`, displayed modulo 24 hours as `(**HHMM-HHMM** [t:: Nm])`
byte-for-byte like the snippet's range. `BOB_NOW`/Bob's existing clock sets
the time; numeric overflow is a useful error rather than a wrong time. A
rounded `start` before today's midnight refuses before anything is written:
the offset would reach the previous day, so the error names the wrapped
`HHMM` and the largest offset that still stays today (for example `=-3` at
00:05 refuses and teaches `=-1`). Later `+` starts that cross midnight
forward stay valid, and a session that starts today and ends after midnight
(such as `=` at 23:58 writing `0000-0025`) keeps working.

The suffix is item-local and applies only to new `:` task captures — not
`+` ensures, project-note `@` forms, global `@@` declarations, or ordinary
text. It cannot combine with `%s<N>` or `%p<N>`: a scheduled Blocked task
cannot start its session, so those combinations fail before anything is
written. Only an untimed, open placeholder is ever started. Any open timed
Pomodoro — including one past its nominal end — is restarted by a whole-item
`=` start, with a visible warning before the write. Link starts keep the
existing "finish the current Pomodoro first" error because they never override
a running entry; only `x` closes one. A selected non-placeholder or structurally
ambiguous ledger fails with the same error. A newly created started entry uses the
same placement as named creation: after the last completed Pomodoro's complete
block, otherwise before the first Pomodoro in the section. Starting an existing
placeholder moves it, with its child block, to that same slot. JSON output keeps
every existing key and adds an additive `pomodoro_start` object (resolved
`start`/`end`, `duration_minutes`, earlier-only `offset_units`, nonzero
`later_units`, destination name/line,
whether the entry was created); human output names the Pomodoro and its time.

### Linking and starting existing tasks

Capture a whole item that is only `@route:block-id[#pomodoro][=<X>]` (or the
`^route:block-id[#pomodoro][=<X>]` active-task spelling, including the short
`@route:block-id=name` / `^route:block-id=name` suffix) to link an existing
task into today's Pomodoro ledger and optionally start that session
atomically. `bob ref today` reuses this planner for a reference's reading
task; its exact-name (`-e`) and entry-ref (`-P`) targets are
`bob ref today`-only and the capture grammar is unchanged. For example, `bob capture '^sase:deep-fix='` links the existing
`^deep-fix` task in `sase.md` and starts its session, and
`bob capture '@sase:deep-fix=bugs'` links it under `BUGS` and starts that session. The link marker occupies the whole first line and has no body text. A non-close link may be followed by authored child bullets, which use the same multi-note grammar as `@route+block-id`: each first-level bullet and its nested children becomes a note, `- **Title**` and `- #drawer` target drawers, and `- [ ] text` adds a requirement. The link stages first, including any retype, safe prerequisite drop, pull-forward, Pomodoro link, and optional session start; notes are then planned against the staged task text. Both writes commit atomically.

For example, `@cash:goog-exit` followed by `- Call Morgan` and `- **Future Work**` with a nested note links the existing task, then files those notes under it. If the project guard leaves the task unlinked, capture still files and reports the notes after its `not linked` output. Link-close forms such as `@route:id=x` and `^route:id=x` continue to refuse child bullets and `%c`. A non-close link places `%c` on each line like the multi-note form: a bullet's clip lands beneath that bullet, and a header `%c` (`@route:id %c`, `^route:id= %c`) files the clipboard as notes on the linked task after any authored notes. Snooze links with children, `%s<N>`, `%p<N>`, forced destination flags, and relationship modifiers keep their existing refusals. A token with the complete
`^route:block-id…` shape claims its item; anything else on the item fails with
an `invalid_pomodoro_link` error instead of becoming task text. Partial shapes
(`^`, `^fragment`, `^route:`, `^route:block-id#`) are incomplete editing
states when they are the whole item and ordinary prose otherwise. Anything
else starting with `^` (`^_^`, `^^`, `^.`) stays ordinary text, and `^` is
only recognized as the first token of an item's first line. `^…+` and `^…!`
are rejected with messages naming the `@route^block-id@` project-note and
`@route+block-id!` toggle spellings. A `@@` declaration never applies to a
`^` item. Body-bearing `<text> @route:block-id[#name][=<X>]` keeps its exact
current new-task meaning.

If the first line beside a link-start marker contains only session-operator
tokens, capture refuses it as `invalid_pomodoro_link` and ranges the operators
wherever they appear before or after the marker. A single unsigned `++[N]`
shift folds into the link's start while preserving its route, task link, and
Pomodoro name: `@foo:bar= ++3` becomes `@foo:bar=+3`,
`@foo:bar=fix2 ++` becomes `@foo:bar=fix2+`, and
`@foo:bar=3#"DEEP WORK" ++3` becomes
`@foo:bar=3+3#"DEEP WORK"`. The same rule applies to
`^route:block-id=<X>`. Starts that already contain a signed offset and bodies
with multiple operators stay separate: keep the link start as one item and put
each operator on its own capture item. Prose such as
`@foo:bar= Fix the ++3 bug` remains a task body.

An explicit Pomodoro name on a whole-item existing-task link also lands by
merging as described above. This includes the `^route:block-id` active-task
spelling and the equivalent `=name` shorthands. A separate `#<type>` token on a
marker-only `@route+id` item is the type marker for Ensure Next, not a Pomodoro
selector. A `#<type>` marker combined with a named destination sets X first,
then merges a disagreeing destination. The merge is evaluated from the task's
staged line and destination note; the rename is staged with the task and
ledger changes and reported the same way.

The existing task resolves with the task-toggle lookup, so missing notes,
missing IDs (with a close-match suggestion plus a hint to add text for a new
Pomodoro-linked task), duplicate IDs, and non-task block IDs reuse those
errors. Ready `[ ]` and Blocked `[?]` tasks become Next `[*]`; Next stays
Next and In Progress `[/]` is never demoted. A single valid future
`[scheduled::]` is retired with the pull-forward Schedule Log entry when a log
already exists — all under the existing Ensure Next rules, plus the §13.5
link guard: a target that is Blocked after the gesture stays unlinked while
its open prerequisites (own plus inherited) rise, unless §13.5.1 permits
capture to drop its own prerequisites and link in the same staged write.
Project-blocked tasks and `^prj` targets keep their prerequisites and stay
unlinked. A refused drop adds `drop_refused` to `link_guard`. The one refusal is a `^prj` whose only reason is its own future
schedule: it fails with "move the project date from the `^prj` Schedule
action" instead of pulling the date forward. Done, canceled, and unknown
statuses fail: only Ready, Blocked, Next, and In Progress tasks can be linked.

Let _Q_ be the open Pomodoro whose children hold the task's dedicated
`[[route#^id]]` Task Link (links under completed Pomodoros are history and are
never edited; more than one movable link is the existing write-free invariant
error). An already-queued task respects the
queue: the destination is _Q_ and nothing moves. Without a name and no _Q_,
the task's effective type places the link: the running exact entry, else
the first open exact entry, else the first open entry whose name contains
the type, else a created `— T` placeholder, exactly like a new-task
capture. Types are never refused: any new `— T` entry is created.
`=<X>` uses the same `se<X>` math, clock, and guards: any open timed Pomodoro
fails with "finish the current Pomodoro first"; `#name=<X>` needs an untimed
open placeholder or creates a started entry; no-name with _Q_ starts _Q_
(it must be an untimed open placeholder); no-name without _Q_ starts the
first untimed open entry the task's type places, or creates a started
`— T` entry instead of an unnamed one (a queued task still starts its
queue; a pure `=` with no task keeps the legacy next-placeholder rule).
Every
started entry moves, with its child block, to the current slot: right after
the last completed Pomodoro's complete block, otherwise before the first
other open Pomodoro.

With `BOB_NOW=2026-07-10 09:02:00` and a ledger holding completed `PLAN`,
open `BUGS` (with `[[sase#^deep-fix]]` plus child notes), and an open unnamed
entry, while `sase.md` holds `[*] ^deep-fix`, `[/] ^outline`, and `[ ]
^ready`:

| Item                     | Result                                                        |
| ------------------------ | ------------------------------------------------------------- |
| `^sase:deep-fix`         | True no-op: already Next, Task Link already in BUGS           |
| `^sase:deep-fix=`        | BUGS becomes `(**0905-0930** [t:: 25m]) — BUGS`; link kept    |
| `^sase:deep-fix#focus=3` | Started `FOCUS` (0905-0920) created after PLAN; link moved    |
| `^sase:outline=`         | Stays `[/]`; BUGS starts with a new `[[sase#^outline]]`       |
| `@sase:ready`            | `[ ]` → `[*]`; new link under BUGS                           |
| `@sase:ready#bugs=-`     | `[ ]` → `[*]`; BUGS starts 0900-0925; link appended           |

Successful JSON reports kind `"pomodoro_link"` with `text: ""`, the post-image
`task_line`, `placement: "linked"`, the task-toggle vocabulary (`block_id`,
`day_file`, `block_link`, `previous_task_line`, `previous_status_symbol` /
`_name`, `status_symbol` / `_name`, `status_changed`, `removed_scheduled`,
`schedule_log` when written, `pomodoro_name`, `creates_pomodoro`),
`pomodoro_link_action` (`"linked"`, `"moved"`, or `"already_current"`),
pre-image `pomodoro_link_source` (only when a link existed), post-image
`pomodoro_link_destination`, `pomodoro_link_placement` (when a link was
inserted or moved), and the exact `pomodoro_start` object `pomodoro_task`
uses (only with `=<X>`). It emits no `toggle_direction`/`toggle_behavior`.
When the guard consumes the gesture, JSON uses the additive kind
`"link_guard"`, omits `block_link`, `creates_pomodoro`,
`pomodoro_link_action` and its endpoints, `pomodoro_link_placement`, and
`pomodoro_name`, and reports `link_guard` (`reasons`, `promoted`, `detail`).
When existing live links are removed, top-level `removed_pomodoro_links` and
`day_file` report the cleanup; neither field is copied into the nested
`link_guard` object. With no cleanup, both fields are omitted. This neutral
kind lets older clients show a generic preview instead of a false link
confirmation; newer clients can render the guard details. Any live links
removed from today's open Pomodoros appear in the batch-level `pomodoro_blocks`
diff. Human output says `not linked` and reports the guard detail without a
generic capture confirmation. Successful human output follows the Ensure Next
style: a `link`/`would link` or
`start`/`would start` header, a status line (`[ ] → [*]`, `[*] already
Next`, `[/] stays In Progress`), a ledger line (`Linked … under BUGS`,
`Moved Task Link BUGS → FOCUS (created FOCUS)`, `Task Link already in
BUGS; no ledger change.`, or the `⛔ not linked (…) · promoted …` guard
sentence), and the existing start phrasing.

### Picking any open task with ':'

Type `:` at the very start of an input to fuzzy-search linkable open tasks
(Ready `[ ]`, Blocked `[?]`, Next `[*]`, or In Progress `[/]`) in the
routable inbox, area, and non-terminal project notes listed by
`bob capture-targets`. Nested notes, reference notes, untyped notes other than
the inbox, and terminal projects are outside this catalog. An ID-less row
requires the explicit Add block ID action before it can be accepted.
Typing a bead or an agent's name finds [that agent's task](agents.md#find-task).
Accepting an identified row replaces the `:` query with the
canonical `@route:block-id` link, which captures exactly like a typed link:
as-is it links the task, and with a trailing `=` it also starts that
session. Acceptance edits the draft; submitting it performs the vault write.
A `:` query is only ever a picker query — it is never executable
and never a third spelling of the link.

An item is a task-link query exactly when it has one physical line and that
line (ignoring leading and trailing whitespace) is a single
whitespace-delimited token starting with `:`. The token is the sigil plus a
query of any non-whitespace characters, possibly empty. Each item of a
blank-line-separated batch draft is judged alone, so bulk linking works, and
a `@@` declaration never applies to a query item.

| Draft item | Reading |
| --- | --- |
| `:` | Query `""`: the picker opens on the full list |
| `:dee` | Query `dee` |
| `:sase:deep-fix` | Query; execution teaches the `@` spelling (T2 below) |
| `:sase:deep-fix=` | Query; execution teaches the `@` spelling (T2 below) |
| `: dee`, `:dee more`, `Buy :dee` | Prose: several tokens, unchanged |
| `:dee` with a child line | Prose: several lines, unchanged |

`bob capture` (and `--dry-run`) rejects a claimed item before any other item
parser, so the whole batch rolls back and forced flags change nothing. The
teaching errors keep the usual `capture item K starting on line L: …`
prefix. T1 reads `` `:dee` opens the task picker; pick a task to insert its
`@<route>:<block-id>` link, or write the link yourself (for example
`@sase:deep-fix`) ``. T2 applies when `^` plus the query parses as a
complete caret link, and reads `` `:sase:deep-fix=` opens the task picker;
to link that task, write `@sase:deep-fix=` ``. A finished query can never
silently become a junk inbox task.

Only statuses the link path accepts are listed: Ready `[ ]`, Blocked `[?]`,
Next `[*]`, and In Progress `[/]`. Notes are the `capture-targets` set: the
inbox (when the file exists), area notes A→Z, then non-terminal project
notes A→Z. Done, canceled, and unknown statuses are excluded, as are notes
in terminal projects and untyped vault-root files.

Groups, in precedence: `queued` (an identified task whose dedicated
`[[route#^id]]` link sits under an open Pomodoro today), `in_progress`,
`next`, and `note` (everything else). The empty query keeps the canonical
order: `queued` in ledger order, then `in_progress` and `next` each by
route then line, then `note` tasks in targets order and document order.
Ranking splits the query into lowercase
whitespace-separated terms that must all match over `route:block-id`, the
block ID, the text, the route, the section, and the Pomodoro name — field
prefix first, then word prefix, substring, and in-order subsequence — with
ties keeping the canonical order.

Tasks without a block ID always list, with `requires_block_id: true`, an
empty `replacement` clients must never insert, and up to 3 deterministic
`block_id_suggestions` that are free in that note (for example
`Fix flaky gkeep test` suggests `fix-flaky-gkeep`). Name one with
`bob capture-task-id --route sase --task-ref <ref> --block-id fix-flaky-gkeep`
using the candidate's `route` and `ref`, then capture the link with an
optional `=` as usual. Linking retires a single future
`[scheduled::YYYY-MM-DD]` exactly like a typed link; candidates flag that
with `pulls_forward: true` and the `scheduled` date.

### Going to a task {#going-to-a-task-with}

In Mac Capture, press `Ctrl-F` in an empty draft, or `Ctrl-Shift-F` over any
draft, to fuzzy-search the same catalog `:` uses:
linkable open tasks (Ready `[ ]`, Blocked `[?]`, Next `[*]`, or In Progress
`[/]`) in the routable inbox, area, and non-terminal project notes listed by
`bob capture-targets`, as described in [Picking any open task](#picking-any-open-task-with).
Picking a row opens that task in Obsidian at its home note — caret at column 0,
line centred — instead of inserting a link. Go To never writes: no block-ID
minting, freshness stamps, lane changes, ledger edits, walk moves, Task Card
opens, or completions. It leaves your draft as it was.

Go To is not capture text, so nothing you type in a draft opens it. `/fix`,
`//cash`, `/usr/bin is full`, `\fix`, and `\\cash` are captured as written, like
any other task text. (While you type in an editor, a `/` at an empty item start
becomes `#`; see [Sigil alias](#bob-capture-rewrite).)

A client asks for the rows with
[`bob capture-complete --goto tasks`](#capture-complete-goto), which serves
context `task_goto`: the same rows and order as `task_link` for the same query,
including ID-less rows and the inbox. Each candidate carries `replacement`
(always `""`; clients never insert it), `ref`, `route`, optional `note_kind`
(present on open rows, omitted on closed rows), `note_path` (the exact
vault-relative path with extension), `target` (the absolute path),
nullable `block_id`, `status_symbol`, `status_name`, `status_type`, `text`,
nullable `section`, `depth`, 1-based `line`, `group`, nullable `scheduled`,
nullable `pomodoro`, optional `closed`, optional `closed_at`, and optional
`task_kind`. There is no
`requires_block_id`, `block_id_suggestions`, or `pulls_forward`. Human rows read
`[status] text · note_path:line`.

Pass `-C`/`--closed-tasks` to list done and canceled tasks from the whole
vault instead of the open rows. `task_goto`, `relation_to`, `relation_from`,
and `wikilink_task` use the date order below and send `closed` / `closed_at`.
`relation_from` Closed keeps only editable living-note sources (`done/`,
daily notes, and read-only files are omitted). `task_dependency` still
accepts `-C` for a closed/archive pool, but clients never toggle it.
Closed task rows come from the vault-wide task catalog (the same
catalog the `&` and `((` pickers use), filtered by the query.
For an empty query they order newest close date first, with undated rows last;
same-day closes order by `closed_at`, newest minute first, then rows without a
minute; remaining ties go by `note_path` then `line`. `#hide` rows sort last.
For a non-empty query score comes first. Each closed row carries
`group: "completed"` when the task is not open, an optional close date, and
an optional `closed_at` minute
([Task minutes](task-instants.md#json)).
The navigation itself runs through bob-navigation-hotkeys'
`obsidian://bob-goto-task` URI; see the [Go to task URI reference](reference/plugins/goto-task-uri.md).

### Going to a note {#going-to-a-note-with}

In Mac Capture, press `Ctrl-F` in the open Go To search to fuzzy-search the
living notes in the vault and open one in Obsidian; pressing it again switches
between [tasks](#going-to-a-task-with) and notes. Picking a row opens that note — no
line, ref, or block — through bob-navigation-hotkeys'
`obsidian://bob-open-notes` URI
([Open notes URI](reference/plugins/open-notes-uri.md)). Go To Notes never
writes: no capture, stamps, ledger edits, or `.obsidian` touches. Like Go To
Tasks, it is not capture text: a `//cash` draft is captured as written.

A client asks for the rows with
[`bob capture-complete --goto notes`](#capture-complete-goto), which serves
context `note_goto` and adds one top-level object:

- `note_goto`: `{vault_root: "<absolute vault path>", listed: <row count of
  the unfiltered catalog>, archived: <boolean>}`. `archived` is always present.

Pass `-A`/`--archived-notes` to list archived notes instead of living notes.
With the flag, `note_goto.archived` is `true`; otherwise it is `false`.
Unreadable or non-UTF-8 files go into the bounded, deduplicated `warnings`
array and are skipped; they are never fatal.

Each candidate carries `replacement` (always `""`; clients never insert it),
`note_path` (the exact vault-relative path with extension; the app's row ID),
`kind`, `title`, non-empty `match_keys` (first element equals `title`),
optional `detail`, `status`, and `hue`, `rank`, optional `group`, and
optional `depth` (omitted when 0). Human rows read `kind title · note_path`.

**Catalog.** Go To Notes lists the documents Bryan writes or reads as notes. It
hides what bob or Obsidian owns as machinery, files that duplicate a listed
note, and attachments that have their own opener. It never hides a real note
for being old, empty, or unnamed: there are no `Untitled`/`tmp`/size
heuristics. The scan is one walk of frontmatter-only reads (first 8 KiB per
file) and never writes.

Path tiers, with the first matching rule winning:

| Tier | Rule |
| --- | --- |
| Non-Markdown | Only regular `*.md` files are candidates; `.base` Views list separately; symlinked directories are never followed |
| Hidden | Any dot-prefixed path component; any `_`-prefixed directory at any depth, including `_meta/` |
| Hidden | Configured Highlights library roots (`lib`, `xlib`) and any `X.md` whose sibling `X.pdf` exists |
| Archive | The top-level `done/` tree and top-level `old_lib/`, `ref_history/`, and `lit_review/` folders. A nested `projects/done/` and a root `done.md` stay live |
| Archive | `YYYY/YYYYMMDD_{habit,done,poms,events}.md` under a matching top-level four-digit year directory |
| Living | Every other note |

Go To Notes uses the Living tier by default. `-A`/`--archived-notes` uses the Archive
tier; Hidden paths never appear in either scope.

Kinds (first match wins) and rank:

| Kind | Rule | `rank` |
| --- | --- | ---: |
| `inbox` | An inbox file (`mac_inbox`, `inbox`, `gkeep_inbox`, `gmail_inbox`, …) | 0 |
| `area` | Area frontmatter | 1 |
| `project` | Open (non-terminal) project | 2 |
| `notebook` / `album` | Notebook or album registry | 3 |
| `bank` / `mail` / `agent` / `note` / `view` | Bank hub or month; Gmail folder; agents folder ([agent notes](agents.md)); everything else; Obsidian Bases (`.base`) | 4 |
| `project` (closed) / `record` | Done or canceled project; record note | 5 |
| `period` | Week, quarter, year, `all_time`, or frontmatter `type: [[day]]` | 6 |
| `ref` | Frontmatter `type: [[ref]]` or under the configured ref directory | 7 |
| `daily` | `YYYY/YYYYMMDD.md` under a top-level four-digit directory | 8 |

**Titles and keys.** A daily's title is the ISO date `YYYY-MM-DD` and its
`match_keys` are `[ISO date, stem]`; weekday aliases such as `2026-11-14 Sat`
are never keys. Every other row uses a non-empty frontmatter `title:` or else
the file stem, then `[title, stem when ≠ title, each frontmatter alias]`.

**Empty-state map.** Map rows come first, in this group order, and every
other listed row has no `group`: `today` (today's daily note, then the
current ISO week note, each only when the file exists), `inbox` (capture
targets order, `mac_inbox` first), `areas` (area tree order, `depth` capped
at 2), `projects` (open projects in capture-targets order), `notebooks`,
`albums`. Remaining rows sort by `(rank, within-rank key)`: dailies and
periods newest-first by `note_path`, everything else by case-folded title
then path.

A non-empty query scores `match_keys` with the same matcher `:` uses (AND
across whitespace terms). Primary matches come first by score descending;
rows whose only match is `note_path` (without `.md`) come next; ties keep
canonical position. There is never a row cap.

### Going to a task with '@route^id' {#going-to-a-task-with-at-route-caret}

Type a bare `@route^block-id` as the whole capture draft to open that block
in Obsidian. `Ctrl-F` searches when you remember words; `@route^id` addresses a
block when you know where it lives. The address reaches closed tasks,
archived tasks, notebook notes, headings, bullets, and paragraphs — anything
with a trailing `^block-id` outside frontmatter and fenced code.

Go To never writes: no Task Link, no lane raise, no freshness stamp, no
ledger edit, no walk move, no block-ID minting, no stash or capture-history
entry, no "Captured" toast. The vault's `git status` is identical before and
after a resolution and after an accepted navigation.

A draft is a caret Go To exactly when, after trimming surrounding whitespace,
it is one item on one physical line, and that line is one whitespace-delimited
token `@<route>^<block-id>`. `<route>` uses today's route charset and is
matched lower-cased, as minting resolves it. `<block-id>` is non-empty and
passes `[A-Za-z0-9-]+`. The token has no body text at either edge, no `@`
seal, `#section`, `#type`, `%s`, `%p`, `%` directive, `=` suffix, `+`/`:`
separator, children, second item, or `@@` declaration.

| Draft | Reading |
| --- | --- |
| `@bob^intention-rollovers` (± surrounding whitespace) | Go To `bob.md` at that line |
| `@bob^` / `@bob^int` | Scoped Go To browse: `task_block_id` completion with `block_id.goto` Go rows for the note |
| `@bob^x Fix it` / `Fix it @bob^x` | Mint with the authored ID, unchanged |
| `@bob^x@`, `@bob^x@ %n`, `@bob^x#section` | Seal, notebook creation, or section bullet, unchanged |
| `@bob^x` + a child bullet, or + a second item | Not claimed; today's behavior, byte for byte |
| `@bob:x`, `^bob:x`, `@bob+x` | Link and ensure-Next writes, unchanged |
| `@taxes^z-250414-15` on a notebook route | Go To the named note bullet, badged `Note` |
| `Discuss @bob^x later` | Literal task text, unchanged |

The four caret-family forms:

| Draft | Reading |
| --- | --- |
| `@r:x` | Link that existing task into today's ledger |
| `^r:x` | The active-task spelling of the same link |
| `@r^x` (whole draft) | Open that block in Obsidian |
| `text @r^x` | Create a new task with that authored ID |

**Resolution.** `bob capture-parse` resolves the route as minting does
(`<route>.md`), then scans the living note for lines whose trailing block ID
equals the requested ID (case-sensitive; frontmatter and fences do not
count):

1. One hit → `found`, with a `landing` row naming the note, 1-based line,
   `target` (absolute path), `ref`, `target_kind`
   (`task` / `notebook_note` / `bullet` / `heading` / `paragraph`), and the
   task fields when the line is a task. A closed task's `closed` date gains
   an optional `closed_at` minute when the line carries a valid one
   ([Task minutes](task-instants.md#json)).
2. Two or more hits → `duplicate_block_id`, naming every hit. This fails
   closed and never guesses.
3. Zero hits → follow the archive pair once: the note's `done_tasks:`
   frontmatter wiki link when present, otherwise the canonical
   `done/<parent>/<stem>_done.md` path when that file exists. A unique archive
   hit is `found` with `archived: true` and `note_path` naming the archive
   file. A present `done_tasks:` link that does not exist on disk does not
   fall through to the canonical path.
4. Still nothing → `missing_block_id`, with up to three did-you-mean
   suggestions: first, IDs in the same living note that differ only by case,
   extend the typed ID as a prefix, or sit within edit distance 2; only when
   that pass finds nothing, the exact same ID in other routable notes from the
   catalog `/` already reads. Each suggestion carries the exact replacement
   draft (`@other^id`). Prefixes never auto-resolve:
   `@bob^intention` does not land on `intention-rollovers`.

A missing route is `missing_note`.

`bob capture` (and `--dry-run`) refuses a claimed draft before any other item
parser, before the `&` dependency scan, so the whole batch rolls back and
forced flags such as `-r` and `-s` change nothing. No vault file changes. The
teaching error (T5) keeps the usual
`capture item 1 starting on line L: …` prefix and reads
`` `@bob^intention-rollovers` opens bob.md at ^intention-rollovers in
Obsidian — it never captures; add task text after the ID to create a task
with this ID `` (on a notebook route the kind word is `note`). The quoted
token is the exact typed token.

`bob capture-parse` reports a claimed draft as mode `task_goto` with empty
`needs`, the route and block ID, the existing `task_block_id_route` /
`task_block_id` spans (the caret itself unspanned), no diagnostics, and an
additive top-level `goto` object (`status`, `route`, `block_id`,
`note_path`, `target`, `archived`, plus `landing`, `hits`, or `suggestions`
as the status requires). `schema_version` stays 1; this mode was introduced
in grammar 31. A `@@`
declaration never applies. The human renderer prints one `go to` line,
for example `bob.md:9  [ ] Allow rollovers of intentions` or
`no ^x in bob.md (did you mean ^y?)`.

**Scoped browse.** An empty or partial ID (`@bob^`, `@bob^int`) as the whole
draft stays `task_block_id` completion and gains an additive `block_id.goto`
object: `eligible`, `note_path`, `target`, an optional `archive_path`, and
unfiltered `rows`. Rows list every uniquely identified block in the living
note in document order — tasks, notebook notes, bullets, headings, and
paragraphs — each shaped like a parse `landing` row, then the paired
archive's rows flagged `archived: true`. IDs that occur more than once are
omitted; the parse card explains them. A missing route reports
`note_exists: false` with no rows. Body text at either edge, seals, and
suffixes never claim, so the mint composer keeps today's shape byte for
byte. Typing `/bob^intention-rollovers` in the `/` picker finds the same
task, since the `task_goto` index carries a `route^block-id` key beside
`route:block-id`.

The navigation itself runs through bob-navigation-hotkeys'
`obsidian://bob-goto-task` URI, whose contract is in the [Go to task URI
reference](reference/plugins/goto-task-uri.md). See the [Mac Capture destination
card](reference/mac-capture/capture-panel.md#caret-go-to) for Return, suggestions,
and failure behavior, and the [scoped browse](reference/mac-capture/task-pickers.md#block-id-picker)
for opening a row or completing its ID with Tab.

### Choosing a parent task with `+`

Type `+` at the start of an otherwise empty item, or after a space at the end
of a capture line, to search the same task catalog as the `:` picker. Typing
letters before the picker response arrives seeds the search, so `+bank` finds
matching tasks. A terminal `+` in prose such as `Call the bank +` appends the
selected task marker to that line; a leading `+` in a fresh item produces the
marker by itself. The selector is unresolved input: `bob capture` refuses it
until an editor replaces the token with an identified `@route+block-id` marker.

The picker searches open Ready, Blocked, Next, and In Progress tasks in the
routable inbox, area notes, and non-terminal project notes. It uses the full
capture-target catalog across notes; it does not search arbitrary nested or
unroutable notes, or closed tasks. Results keep the `:` picker order and
ranking, including ID-less tasks. An ID-less row has no insertable replacement;
accepting it explicitly opens the stale-safe Add block ID flow. After a
successful `capture-task-id --route` assignment Bob returns a
`parent_replacement` such as `@sase+fix-flaky-gkeep` for the editor to insert.
Choosing an identified row only prepares the draft: a body-bearing marker
appends a note under the task, while a solo marker keeps the existing Ensure
Next behavior.

The exact lone `+` is dual-use. Editors offer the task picker and show the
Escape hint to extend the running Pomodoro by five minutes. Escape preserves
the draft, so submitting `+` still performs that existing adjustment. Numeric
adjustments (`+N`), double-plus shifts (`++N`), and numeric near misses remain
Pomodoro operators. A prose-terminal `+` is always a task selector. Shell
completion lists only identified `@route+block-id` rows and never assigns an
ID or writes the vault.

On a transfer line, `> +` and `> +query` use this same vault-wide picker to
choose the merge target; see [Moving and merging tasks with
`>`](#moving-and-merging-tasks-with).

### Adding prerequisites with '&'

`&note:block-id` means "the task I am capturing or explicitly targeting
depends on the task at `note.md` / `^block-id`". It adds a plain task
dependency link (normally `[[note#^block-id]]`) to the dependent's managed
`⛓️ **DEPENDS ON:**` child line (see `docs/task-dependencies.md`). The note
is a vault-relative identity, not a capture destination: simple vault-root files
use `&foo:bar`, nested notes use `&projects/foo:bar`, and notes with
whitespace or reserved punctuation use a quoted component such as
`&"Shopping List":bar` (inside quotes only `\"` and `\\` are escapes; case
and Unicode are preserved). Block IDs keep Bob's existing rules. The note
component is extensionless, like current routes; an explicit relative path
resolves first, otherwise a unique basename. Absolute paths, empty
components, and `.`/`..` are rejected.

Modifiers sit at the leading or trailing marker positions of the parent
line, interleaving with destination, schedule, priority, and clipboard
markers in either order, or close an authored child line (a child holding
only modifiers contributes no empty bullet). Both runs skip the same
trailing-transparent marker shapes (`@…`, `#…`, `%s`, `%p`/`%p<N>`, schedule,
priority, and clip tokens), so `@cash &foo:bar Buy milk` is a dependency
on a `cash.md` task, not literal text. An explicit `@route+task-id`
selects the existing parent even with child-bullet text; a bare solo
`@route:task-id` alongside modifiers is a narrow alias for the same owner.
Without `&`, both spellings keep their existing link/toggle meanings.

| Draft item | Reading |
| --- | --- |
| `Buy Groceries! &foo:bar` | New inbox task depending on `foo.md#^bar` (`task` + `new_task` target) |
| `Buy Groceries! @home &foo:bar &cash:budget` | New `home.md` task with two prerequisites, in typed order |
| `@cash &foo:bar Buy milk` | New `cash.md` task depending on `foo.md#^bar` (leading run skips the destination marker) |
| `&foo:bar @body+excercise` | Add the dependency to existing `body.md#^excercise` (`task_dependency`, no new task) |
| `&foo:bar ^body:excercise` | Same owner via the bare `^` alias; no Task Link is written |
| `&foo:bar @body:excercise` | Same owner via the narrow colon alias (only when bare: no `#name`, `=…`, or `!`) |
| `Waiting for approval @body+excercise &foo:bar` | Keep the sub-bullet prose, add the dependency to its explicit parent |
| `&foo:bar` | Incomplete: needs `dependency_target` (type task text or `+` to choose an existing owner) |
| `&foo:bar +` | Incomplete: needs `task_parent`; the picker chooses the task that will depend on `foo.md#^bar` |
| `&`, `Buy Groceries! &fo`, `Buy Groceries! &foo:` | Incomplete: needs `task_dependency` (the picker stays open) |
| `Research & Development`, `R&D research` | Literal text: mid-word and between-words `&` is never a directive |
| `Buy Groceries! \&foo:bar` | Literal task text `Buy Groceries! &foo:bar` (only the `\` is consumed) |
| `&foo:bar` inside `[[…]]` or `` `…` `` | Literal text: wikilinks and code are never scanned |

`capture-parse` reports each modifier in per-item `dependencies` (`raw`,
decoded `note` and `block_id`, sigil-inclusive `range`) with
`dependency_sigil`, `dependency_note`, and `dependency_block_id` spans, plus
`dependency_target` (`new_task` or `existing_task` ownership). A complete
dependency-only action reports mode `task_dependency`; new-task and
sub-bullet captures keep their mode and gain the modifier fields. Frozen
v1 examples (schema version 1, additive fields only):

```json
// bob capture-parse -f json -- 'Buy Groceries! @home &foo:bar &cash:budget'
{
  "body": "Buy Groceries!",
  "mode": "task",
  "route": "home",
  "needs": [],
  "dependencies": [
    {
      "raw": "&foo:bar",
      "note": "foo",
      "block_id": "bar",
      "quoted": false,
      "range": { "start": 21, "end": 29 }
    },
    {
      "raw": "&cash:budget",
      "note": "cash",
      "block_id": "budget",
      "quoted": false,
      "range": { "start": 30, "end": 42 }
    }
  ],
  "dependency_target": { "kind": "new_task", "route": "home" }
}
```

```json
// bob capture-parse -f json -- '&foo:bar @body+excercise'
{
  "body": "",
  "mode": "task_dependency",
  "route": "body",
  "block_id": "excercise",
  "needs": [],
  "dependencies": [
    {
      "raw": "&foo:bar",
      "note": "foo",
      "block_id": "bar",
      "quoted": false,
      "range": { "start": 0, "end": 8 }
    }
  ],
  "dependency_target": {
    "kind": "existing_task",
    "route": "body",
    "block_id": "excercise"
  }
}
```

`capture-complete` serves context `task_dependency` with a replacement range
covering exactly the active modifier (sigil and quoted note included), the
decoded `query`, the lexical `owner`, and the vault-wide candidate list:

```json
// bob capture-complete -b VAULT -c 19 -f json -- 'Buy Groceries! &foo'
{
  "cursor": 19,
  "replacement": { "start": 15, "end": 19 },
  "context": "task_dependency",
  "candidates": [],
  "query": "foo",
  "owner": { "kind": "new_task", "text": "Buy Groceries!" }
}
```

The discovery scan lists every task-bearing vault note — untyped root
notes, nested folders, ref notes, terminal projects, daily notes, hidden
tasks, and completed/cancelled/archive history — excluding only
dot-directories, `_templates`, `_generated`, `_conflicts`, fenced code, and
non-task block anchors. It never requires today's ledger file. Empty-query
order is same-note open tasks, In Progress, Next, other open tasks grouped
by note, then completed/cancelled history, with hidden tasks last within
their section; queries rank with the same tiered AND-term matcher as the
`:` picker (task text, exact note locator, block ID, path, section) and
rank completed history by score too, with open matches ahead only at
equal score. Each row carries the
exact `note_path` (with extension, never a lowercased route), display
`locator`, stable `group`, `already_dependency`, the additive `plain_link`
(`to` / `from` / `both` from vault LINKS only, omitted when none), and optional
`disabled_reason`; ID-less rows carry `requires_block_id` with suggestions
and no insertable replacement, and self/already-selected/duplicate-ID rows
stay visible with their guard reason. Refetching at `replacement.start`
returns the unfiltered snapshot.

Pass `-D`/`--draft-candidates` to prepend an `in_draft` group to the
`task_dependency`, `blocked_task`, `relation_to`, and `relation_from`
pickers. The `((` picker takes the flag too, with
[rules of its own](#draft-task-links). The immediately previous task appears first; earlier tasks follow
nearest-first, then later tasks in draft order. A new project's task bullets
are rows of their own, and each one also gets these pickers; see
[Picking a new project's tasks](#picking-project-tasks). A named task inserts
the matching `&^id`, `*^id`, `~^id`, or `~~^id` token. An unnamed previous task
inserts the `-` form. An unnamed non-adjacent task gets one row with
`draft_edits` that names that task and inserts the reference together; the
row also carries `final_cursor` and an `action_summary`. Bob reparses this
two-edit draft before offering the row. The ID goes where the target line can
take it: after a bullet's title, at the end of an item's line, or on a route
that ends that line (`@home^call-bank`). The suggested ID avoids IDs already
used in the destination note, IDs named elsewhere in the draft, and dangling
`^id` references. The task that owns the modifier is not listed. Duplicate
relationships, dependency cycles, and tasks that cannot take an ID stay
visible as disabled rows with a reason. Multi-edit rows are omitted while a
`%t` template is still unexpanded.

Without `-D`, a bare `&`, `*`, `~`, or `~~` keeps the existing vault-only
candidate list. Typing `&^`, `*^`, `~^`, or `~~^` opens only draft rows and
does not scan the vault; these rows use one edit, such as `&-` or `&^id`.
Shell completion also offers single-edit draft rows and omits the two-edit
splice rows. `--draft-candidates` conflicts with `--links-only`. With
`-C`/`--closed-tasks` the flag adds no rows to `&`, `~`, or `~~`, because that
scope lists the vault's closed tasks; see
[Task picker scope](#task-picker-scope).

```bash
bob capture-complete -D -c 14 -f json -- $'First\n\nOwner &'
```

Pass `-O`/`--open-first` for the `&`, `~`/`~~`, or `((` picker to return
open tasks outside `done/`. The response adds the top-level
`omitted_closed_tasks` count for all omitted closed or archived task rows;
the count is independent of the current query. Clients request `-O` for
Open scope and `-C`/`--closed-tasks` only on an explicit user toggle.
A zero-match Open list never auto-merges history. The flags are mutually
exclusive. Without either flag, the full candidate list and its JSON bytes
are unchanged. See [Task picker scope](#task-picker-scope).

Contract status: parsing, spans, needs, completion ranges, the candidate
wire shape, and the discovery scan are frozen above, and `bob capture`
executes the modifiers through the staged batch writer: the dependent
gains (or merges into) the managed `⛓️ **DEPENDS ON:**` child line plus
the derived `[dependsOn:: …]` field, open prerequisites flip it to
`[?]` Blocked, existing dependents are freshness-stamped, and repeats
are idempotent (`0 added`). Each added prerequisite's `🧱 **BLOCKS:**`
line is staged in the same batch (the dependent's minted `^id` when it
has none), reported as `blocks_line_updates` plus
`minted_dependent_block_id` when a mint happens; the prerequisite is
reported as a `dependency_target` task block
([task-dependencies.md §14](task-dependencies.md#14-blocks-lines)).
Multi-note batches plan every note before writing anything; a failed
preimage check or write aborts the batch and rolls back notes already
staged, and dry runs plan through the same planner without touching the
vault. A draft with prerequisites never
captures without them. Section bullets, a new project's own line, note
constructions, Pomodoro ledger links, and session operators reject the
modifiers with a targeted diagnostic, as do suffixed (`#name`, `=…`) or
`!`-toggled dependency-only owners. A new project's
[task bullets](#project-task-relationships) accept them. Missing notes, missing block IDs,
self-dependencies, and batch cycles fail with an actionable error and
leave the vault intact.

`&` aimed at a project's `^prj` writes the same Depends-On line and
field, plus the project side effects (`docs/task-dependencies.md`
§13.10): targets inside the same project note or its
[idea note](idea-notes.md) refuse (a project cannot wait on its own
tasks), while pre-existing hand-authored same-note
links stay on the line unprojected. When any target is open, `^prj`
and every open resident, parked ones included, flip to `[?]` in the
same write, residents gain exactly one `#prj_is_blocked`, and their live links leave
today's open Pomodoros. Open
prerequisites rise to at least the strongest lane among `^prj` and its
residents — never onto a `^prj` target, which the walk passes through
to that project's own prerequisites. More generally, any `&` that
leaves its dependent Blocked consumes that dependent's live links in
the same write. Capture consumption is one shared path for `&`, `*`,
and the link-guard Consume branches: match by identity, keep authored
notes under a consumed link-only bullet, delete only Pomodoro entries
this capture emptied, and report `consumed_links[]` plus `removed`
Pomodoro blocks ([Blocking existing tasks with '*'](#blocking-existing-tasks-with);
[task-dependencies.md §13.5](task-dependencies.md#135-consumption),
PDL8–PDL11). Reconcile and plugins keep removing the whole subtree
(PDL7). Human output prints the structured `−` consumption lines and
suppresses the legacy `removed N live Pomodoro link(s) to newly
Blocked task(s)` warning string, which still appears in `warnings[]`
for older clients.

A successful `&` item always carries `dependency_update` and
`dependency_updates[]` (the array's first entry equals the singular
field, with `role: "dependent"`). See
[Dependency updates and consumed links](#dependency-updates-and-consumed-links).

#### Picking a new project's tasks {#picking-project-tasks}

On a first-level task bullet of a new project, all four pickers work for that
bullet alone:

- `owner` is the bullet's task in the project's note, and only its own
  modifiers count as already added.
- The previous row is the task bullet directly above, the one `-` names. When
  `-` would name nothing there, no row is marked previous.
- Every task bullet of the draft is a row, except bold sections, `- ^id`
  moves, and `- ^^` choices, which `^id` cannot name either.
- A task finished in the draft (`- [x] …`) can be waited on and linked, but
  not blocked. A finished bullet can own `~` and `~~`, but not `&` or `*`.
- `*` disables a project that the new project sits under, since a project
  cannot wait on its own work. `&` still offers it.

Elsewhere in the project (its own line, a nested note, a bold section) nothing
can own a relationship, so `owner` is null and every row is disabled.

```bash
bob capture-complete -D -c 54 -f json -- \
  $'Plan trip @home^trip@\n- Book hotel\n- Pay\n- Pack bags &'
```

The first two rows are `Pay`, inserted as `&-`, and `Book hotel`, which names
that bullet `^book-hotel` and inserts `&^book-hotel`.

### Blocking existing tasks with '*'

Obsidian's existing-task twin is the reverse Blocks stage, documented in
[task-dependencies.md §15](task-dependencies.md#15-the-blocks-stage-navigation-hotkeys).

`*note:block-id` is the dual of `&note:block-id`. Let N be the item's
task (new, or an existing owner) and T the task named with `*`. Arrows
mean "depends on":

| Draft | Stored edge | Line that changes |
| --- | --- | --- |
| `N &P` (today) | N → P | N's Depends-On |
| `N *T` | T → N | T's Depends-On |
| `N &P *T` | T → N → P | both ("insert between") |
| `*T @route+id`, `@route:id *T` | T → `route#^id` | T's Depends-On |
| `Note text @route+id *T` | T → `route#^id`, plus the sub-bullet | T's Depends-On |

The edge lives only on T's `⛓️ **DEPENDS ON:**` line, and N's
`🧱 **BLOCKS:**` line is the usual generated mirror. No new data model,
field, or tag is added. `*` shares `&`'s ownership rules
(`resolve_execution_ownership`, `@@` inheritance, forced
`--task`/`--route`), child-line trailing runs, and rejections.
Quote `*` on the shell, because zsh globs it:
`bob capture 'Ask Kelly *job:cleanup'`.

#### Grammar

`*` is a directive only when **all** of these hold:

1. **Placement.** It starts a whitespace-delimited token in the parent
   line's leading run or in any line's trailing run, exactly where `&`
   is allowed. A mid-line `*foo:bar` stays body text. Both runs skip
   the `is_trailing_transparent` marker shapes (`@…`, `%…`, `%s`,
   `%p`/`%p<N>`, schedule, priority, and clip tokens).
2. **Next byte.** The byte after `*` is neither whitespace nor `*`.
   This keeps `**bold**`, `* bullet`, and `5 * 3` literal.
3. **Rest of the token.** The rest of the token contains no `*`, which
   keeps `*urgent*` literal. `validate_note` rejects `*` in the note
   component for both sigils, since Obsidian file names cannot contain
   it (`&no*te:id` and `*no*te:id` are invalid).
4. **Bare `*`.** A bare `*` is a directive (it opens the picker) only
   as the **last token of a line that has other text before it**. A
   line-initial `*` is always literal or a list marker. This differs
   from `&`, whose bare form also works as the first parent token.
5. **Escape.** `\*` escapes it, but only where an unescaped token
   would have been a directive under rules 1–3. Elsewhere `\*` stays
   verbatim Markdown.

Rejections:

- Whole-item `x*…` / `x*` are close park operators. `==*` is not a
  close and teaches `x*`. Link suffixes keep `=x*…`.
- Session operators, `+N`/`-N`, section bullets, a new project's own line,
  `!` completions, `--task-ref` pickers, and suffixed owners reject `*`
  exactly as they reject `&`. Error text names the
  sigil the user typed. A claimed `!` keeps precedence
  (`!sase:x *foo` stays the bang teaching error).
- `@route:id=x… *T` and `<text> @route:id=x… *T` are also rejected:
  closing and blocking in one item is incoherent. Capture the close
  first, then `N *T` as a separate blank-line item.

| Draft item | Reading |
| --- | --- |
| `Ask Kelly *job:cleanup` | New inbox task N; `job#^cleanup` depends on N |
| `*job:cleanup Ask Kelly`, `@cash *job:cleanup Ask Kelly` | Same (leading run, past `@cash`) |
| `Ask Kelly @mac_inbox:ask-kelly *job:cleanup` | Same, and N is linked first so it takes T's place in the session |
| `Ask Kelly *job:cleanup *job:send-batch` | N blocks both, in typed order |
| `Call registrar &school:transcript *job:apply-x` | Insert between; cycle-checked |
| `*job:cleanup @bob+ask-kelly`, `@bob:ask-kelly *job:cleanup` | Existing task blocks T (mode `task_dependency`) |
| `^bob:ask-kelly *job:cleanup`, `*job:cleanup ^bob:ask-kelly` | Same relationship with the bare `^` owner alias; no Pomodoro Task Link is written |
| `Order parts *projects/house/kitchen:cabinets`, `X *"Release Plan":publish` | Nested and quoted targets |
| `*job:cleanup` with no owner | Incomplete: needs `dependency_target` (type task text or `+` to choose an existing owner) |
| `*job:cleanup +` | Incomplete: needs `task_parent`; the picker chooses the task that will own the relationship |
| `X *`, `X *jo`, `X *job:` | Incomplete: needs `blocked_task` (picker open) |
| `Fix *urgent* bug`, `Read **Dune**`, `* Buy milk`, `5 * 3`, `R*D`, `Fix *foo:bar now` | Literal |
| `X \*job:cleanup` | Literal `*job:cleanup` |
| `Support *nix` | Partial; submit fails with a teaching error that suggests `\*nix` |
| `N *T &T` | Direct cycle; refused, vault byte-identical |
| `x*1`, `x*` | Close park operators |
| `==*` | Error: `` `==*` is not a close: close the running Pomodoro with `x*` `` |
| `@cash &foo:bar Buy milk` | `&` dependency (leading run skips `@cash`); STP twin of the `*` leading-run rows |

Parse vectors **STP** are the rows of this table plus those extras.
`capture-parse` reports each `*` modifier in per-item and top-level
`blocked_tasks` (`raw`, decoded `note` and `block_id`, `quoted`,
sigil-inclusive `range`) with `blocked_task_sigil`, `blocked_task_note`,
and `blocked_task_block_id` spans. Never put a direction flag on
`dependencies[]`. A complete existing-owner action reports mode
`task_dependency`; new-task and sub-bullet captures keep their mode and
gain the `blocked_tasks` fields. A partial `*` needs `blocked_task`. A
complete `*` with no owner needs `dependency_target`, the same need
`&` uses. Frozen v1 examples (schema version 1, additive fields only):

```json
// bob capture-parse -f json -- 'Ask Kelly *job:cleanup *job:send-batch'
{
  "body": "Ask Kelly",
  "mode": "task",
  "route": null,
  "needs": [],
  "blocked_tasks": [
    {
      "raw": "*job:cleanup",
      "note": "job",
      "block_id": "cleanup",
      "quoted": false,
      "range": { "start": 10, "end": 22 }
    },
    {
      "raw": "*job:send-batch",
      "note": "job",
      "block_id": "send-batch",
      "quoted": false,
      "range": { "start": 23, "end": 38 }
    }
  ],
  "dependency_target": { "kind": "new_task" }
}
```

```json
// bob capture-parse -f json -- '*job:cleanup @bob+ask-kelly'
{
  "body": "",
  "mode": "task_dependency",
  "route": "bob",
  "block_id": "ask-kelly",
  "needs": [],
  "blocked_tasks": [
    {
      "raw": "*job:cleanup",
      "note": "job",
      "block_id": "cleanup",
      "quoted": false,
      "range": { "start": 0, "end": 12 }
    }
  ],
  "dependency_target": {
    "kind": "existing_task",
    "route": "bob",
    "block_id": "ask-kelly"
  }
}
```

`capture-complete` serves context `blocked_task` with a replacement
range covering exactly the active modifier (sigil and quoted note
included), the decoded `query`, the lexical `owner`, and the
open-editable candidate list:

```json
// bob capture-complete -b VAULT -c 13 -f json -- 'Ask Kelly *jo'
{
  "cursor": 13,
  "replacement": { "start": 10, "end": 13 },
  "context": "blocked_task",
  "candidates": [],
  "query": "jo",
  "owner": { "kind": "new_task", "text": "Ask Kelly" }
}
```

Rows reuse the `DependencyCandidate` shape, plus `already_blocked`
(omitted when false) and `disabled_reason`:

- `the owner task itself`
- `would create a dependency cycle`
- `a project cannot depend on its own resident`
- the existing duplicate-block-ID reason

The pool is open, editable tasks only: refuse daily notes, `done/`,
`_templates`, `_generated`, `_conflicts`, dot-directories, and fenced
code. With an empty query, ranking is (1) today's linked tasks (the
running entry's first), (2) Pending `[/]`, (3) Next `[*]`, (4) the
owner's note, (5) everything else. With a non-empty query, ranking is
match score first, then the same order. Replacements use `*`
(`replacement_for_sigil`). Shell completion adds a `blocked tasks`
group.

#### Execution

The whole draft plans before anything is written. For an item with
`blocked_tasks`:

1. **Resolve and check every target.** Dedupe by resolved identity.
   The note resolves vault-wide exactly like `&note`: path or basename,
   nested, quoted, plus staged notes. T must be an open, editable
   task. Refuse targets in daily notes, `done/`, `_templates`,
   `_generated`, `_conflicts`, dot-directories, or fenced code. Also
   refuse a self target; a T with several or malformed Depends-On
   lines; and a `^prj` T when N lives in that project's note or a
   descendant project (a guaranteed deadlock). A repeat is a no-op
   reported as `already_present`.
2. **Give N a block ID.** Use the typed `^id` or `:id`. Otherwise mint
   one with this batch's reservations, even when
   `dependencies.blocks_lines: false`. When the ID was minted, report
   it as `minted_blocker_block_id`. Never reuse
   `minted_dependent_block_id`, which means the opposite (`&`'s BLOCKS
   mirror for N-as-dependent).
3. **Plan N as today.** N's own `&` prerequisites come first, so N may
   be born `[?]`. Insert N and stage its Task Link if `:id`/`#pomodoro`
   asked for one and the existing link guard allows it. This is the
   "link N, then consume T" order: `N @mac_inbox:id *T` keeps the
   session alive by putting N into T's slot before T's link is
   consumed.
4. **Run one writer pass per T, in typed order.** Each pass is the
   existing-dependent writer with dependent = T (vault path plus block
   ID) and prerequisites = [N]. It merges the line and fields, stamps
   T fresh, flips T to `[?]`, blocks and tags `^prj` residents,
   consumes links, and stages N's BLOCKS line. **Commitment transfer:**
   an open N rises to T's pre-capture lane (for a `^prj` T, the
   strongest resident lane), **capped at Next `[*]` when N is new in
   this capture**. The cap applies to the whole promotion walk that
   this pass seeds. An existing owner gets the normal §5 transfer and
   may become `[/]`. A `^prj` N is never raised. Re-locate N by block
   ID after every pass.
5. **Existing owners** go through the dependency-only path. The
   sub-bullet path (`Note text @route+id *T`) and forced
   `--task`/`--route` mirror `&`.
6. **Cycles.** Direct, transitive, cross-item, and `&`+`*` cycles are
   refused; the vault stays byte-identical.
7. **Later link gestures.** A later `@T:id` in the same batch drops N
   from T's line under capture's own-prerequisite drop. That is
   intended, and the final preview reports it accurately. Capture does
   not auto-link N into T's slot; the explicit
   `N @mac_inbox:id *T` idiom covers it.

#### Capture consumption

Every capture path that consumes live links (`plan_existing_task_dependencies`,
`plan_resident_block`, and the link-guard Consume branches) follows
this contract. Reconcile and plugins are unchanged (PDL7).

- **Scope.** Only live (unstruck) Task Links under **today's open**
  Pomodoros (running and planned), every occurrence. Closed entries,
  `🍅` history, other days, prose outside `## Pomodoros`, and
  dependency lines are never touched. A missing day file means there
  is nothing to consume.
- **Identity.** Match by resolved `(vault-relative path, block id)`,
  not by text. Aliases (`|x`), `[[#^local]]`, basename, path, and case
  spellings all match.
- **Notes kept (PDL8).** A consumed **link-only bullet with children**
  is not deleted. Its link token is replaced by the task's clean
  display text: the same `text` capture reports, with checkbox, tags,
  inline fields, and `^id` stripped, and any `[[…#^…]]` inside it
  flattened to plain text. The marker, indentation, and children stay
  unchanged, and the bullet carries no Task Link. A childless
  link-only bullet is deleted. A prose bullet loses only the token
  (PDL6).
- **Only entries this capture emptied (PDL9).** "Pomodoro" means the
  column-0 entry, never the `## Pomodoros` heading. An entry is
  deleted only if it had a child list item before this consumption
  and has none after it, judged after all of the item's edits. That
  includes a running timed entry. Entries that were already childless
  stay.
- **Reported (PDL11).** Each consumed link becomes a `consumed_links[]`
  row. Each deleted entry appears in `pomodoro_blocks` with
  `removed: true`. Human output names the session. The legacy
  `warnings[]` consumption string stays for older clients; human
  output prints the `−` lines instead, so the same fact is never
  printed twice.

#### Human output

These lines are from a real ST3 capture; the final plan-budget footer is
omitted because its limits come from local configuration.

```text
✓ captured  mac_inbox.md
  - [*] #task Ask Kelly for references! [created_at:: 2026-10-14T10:20] [created::2026-10-14] [id:: mac_inbox__ask-kelly-references] ^ask-kelly-references
  🧱 blocks "Do cleanup tasks!"  job.md ^cleanup  [/] → [?] Blocked
  − removed its Task Link from JOB 10:10–10:35 (running) · deleted the empty Pomodoro
```

Variants:

- `− kept its notes under JOB 10:10–10:35 as plain text`
- `· blocked 4 project tasks` for a `^prj` T (dry run: `· would block 4 project tasks`)
- `would …` in dry runs (`🧱 would block "…"`, `🧱 would now block "…"`)
- A typed duplicate `*` target is skipped; a repeat that adds nothing
  prints `🧱 already blocks "Cleanup"  job.md ^cleanup` with no
  status arrow, live and dry-run
- Existing-owner items use the update header and owner status row, then print
  one relationship row per target; for example `✓ updated  body.md`,
  `  [/] → [?]  Exercise  ^excercise`, and
  `  🧱 now blocks "Do cleanup tasks"  job.md ^cleanup  [*] → [?] Blocked`.
  Dry runs use `would update` / `would now block`.

`&` consumption prints the same `−` lines.

Selected fields from the real ST3 `bob capture -f json` result are shown
below; the absolute `target` path and unrelated fields are omitted. The
`created` and `[id::]` properties are part of the emitted task line.

```json
{
  "ok": true,
  "kind": "task",
  "text": "Ask Kelly for references!",
  "relative_target": "mac_inbox.md",
  "block_id": "ask-kelly-references",
  "task_line": "- [*] #task Ask Kelly for references! [created_at:: 2026-10-14T10:20] [created::2026-10-14] [id:: mac_inbox__ask-kelly-references] ^ask-kelly-references",
  "dependency_update": {
    "role": "blocked_task",
    "dependent_note": "job.md",
    "dependent_block_id": "cleanup",
    "dependent_text": "Do cleanup tasks!",
    "new_task": false,
    "added": 1,
    "already_present": 0,
    "open_prerequisites": 1,
    "prerequisites": [
      {
        "note": "mac_inbox.md",
        "block_id": "ask-kelly-references",
        "link": "[[mac_inbox#^ask-kelly-references]]",
        "status_symbol": " ",
        "status_name": "Todo",
        "text": "Ask Kelly for references!",
        "open": true
      }
    ],
    "dependent_status": "?",
    "dependent_status_name": "Blocked",
    "status_changed": true,
    "previous_status": "/",
    "previous_status_name": "In Progress"
  },
  "dependency_updates": [
    {
      "role": "blocked_task",
      "dependent_note": "job.md",
      "dependent_block_id": "cleanup",
      "dependent_text": "Do cleanup tasks!",
      "new_task": false,
      "added": 1,
      "already_present": 0,
      "open_prerequisites": 1,
      "prerequisites": [
        {
          "note": "mac_inbox.md",
          "block_id": "ask-kelly-references",
          "link": "[[mac_inbox#^ask-kelly-references]]",
          "status_symbol": " ",
          "status_name": "Todo",
          "text": "Ask Kelly for references!",
          "open": true
        }
      ],
      "dependent_status": "?",
      "dependent_status_name": "Blocked",
      "status_changed": true,
      "previous_status": "/",
      "previous_status_name": "In Progress"
    }
  ],
  "consumed_links": [
    {
      "day_file": "2026/20261014.md",
      "line": 3,
      "link": "[[job#^cleanup]]",
      "note": "job.md",
      "block_id": "cleanup",
      "text": "Do cleanup tasks!",
      "action": "removed",
      "pomodoro": {
        "line": 2,
        "name": "JOB",
        "time_range": "1010-1035",
        "status": "running",
        "removed": true
      }
    }
  ],
  "minted_blocker_block_id": {
    "path": "mac_inbox.md",
    "line": 1,
    "block_id": "ask-kelly-references"
  },
  "pomodoro_blocks": [
    {
      "relative_target": "2026/20261014.md",
      "line": 2,
      "name": "JOB",
      "time_range": "1010-1035",
      "status": "running",
      "created": false,
      "removed": true,
      "roles": ["removed"],
      "lines": [
        {"text": "- [ ] (1010-1035) — JOB", "depth": 0, "change": "removed"},
        {"text": "  - [[job#^cleanup]]", "depth": 1, "change": "removed"}
      ]
    }
  ],
  "task_blocks": [
    {
      "relative_target": "job.md",
      "route": "job",
      "line": 1,
      "block_id": "cleanup",
      "text": "Do cleanup tasks!",
      "status_symbol": "?",
      "status_name": "Blocked",
      "created": false,
      "roles": ["dependency"]
    },
    {
      "relative_target": "mac_inbox.md",
      "route": "mac_inbox",
      "line": 1,
      "block_id": "ask-kelly-references",
      "text": "Ask Kelly for references!",
      "status_symbol": "*",
      "status_name": "Next",
      "created": true,
      "roles": ["dependency_target"]
    }
  ]
}
```

`dependency_update` equals `dependency_updates[0]`. For `N *T` that is
T's update (dependent T, prerequisites [N]), which older Mac builds
already render as a dependency on T. `&`-only items carry the array
too, with `role: "dependent"`. `blocked_residents` is omitted when 0.
`consumed_links[].action` is `removed`, `token_removed`, or
`notes_kept`. `line` values are 1-based in the item's pre-state day
text. Execution vectors **ST1–ST19** live in
[task-dependencies.md §13.5.2](task-dependencies.md#1352-capture-star-blocks-execution-vectors-st).

<a id="relating-existing-tasks"></a>

### Relating existing tasks with '&' and '*'

`&` adds a prerequisite to the item's owner; `*` makes the named task depend
on that owner. When the item has task text, that text creates the owner. When
it has no task text and names an existing task, that existing task is the
owner. An existing owner is edited in place and is never recreated as a new
bullet.

| Owner spelling | Meaning |
| --- | --- |
| `@route+id` | Canonical explicit owner; may lead or trail the relationship modifiers |
| `@route:id` | Existing bare alias; with `&`/`*` it names the owner and never links it |
| `^route:id` | Bare active-task alias; may lead or trail `&`/`*`, and never links it |

The aliases stay narrow: `@route:id` and `^route:id` name an owner only when
used bare with relationship modifiers. Without `&` or `*`, their existing
Pomodoro-link behavior remains unchanged. `&`, `*`, `~`, and `~~` are all
**relationship modifiers**: the first two change status and lanes, while
`~` / `~~` write inert relation lines, except a
[cancel-label](task-relations.md#17-cancel-labels) commit or a
[complete-label](task-relations.md#18-complete-labels) commit
([Linking tasks with '~' and '~~'](#linking-tasks)). The
familiar two-item form still
keeps a blocked task in a session while it takes over the blocker’s slot:

```text
@bob:ask-kelly

@bob+ask-kelly *job:cleanup
```

An owner must be in a location that `@route` can write: the inbox, an area
note, or a non-terminal project note. The prerequisite or blocked task can be
anywhere in the vault. If only one task is routable, flip the relationship so
that task owns it; for example, use
`@cash+budget *projects/house/kitchen:cabinets` instead of trying to own the
relationship from the unroutable project task.

#### Authoring flows

1. **Choose the owner first.** Type `@body+` for the note-scoped picker or `+`
   for the vault-wide picker, choose Exercise, then add `&foo:bar` or
   `*job:cleanup`. In relationship mode, the picker explains which task will
   depend on or block the named task. Self-edges and cycles are disabled with
   Bob’s reason.
2. **Choose the relationship first.** Type `&foo:bar` or `*job:cleanup`, then
   type task text to create the owner. To use an existing owner, type `+` and
   choose it; the replacement is the canonical `@route+id` spelling.
   `capture-parse` reports `dependency_target` while the owner is missing and
   `task_parent` while the `+` picker is open. A draft waiting for an owner
   shows a `dependency_target` hint in Bob Mac Capture instead of a failed
   preview.
3. **Use the current task.** Pick the active task with `^`, then add `&` or
   `*`. The resulting bare `^route:id` names the owner without adding or
   moving a Pomodoro Task Link.

For several prerequisites or blocked tasks, the picker names the first and
counts the rest, for example “Buy shoes + 1 more”. When only one relationship
direction is present, the owner picker says which task will depend on or block
the selected task; with both directions, it names both relationships.

#### Refusals

An unresolved `+` is never captured as task text. On submit it refuses with:

```text
`+` needs a task selection; choose the task to relate before capture
```

Submitting a completed relationship modifier without either task text or an
existing owner also refuses rather than creating a task named after the
modifier. The ownerless `&` and `*` messages are:

```text
task relationships need a dependent: add task text or '@note+task-id' for the task that should use the '&note:block-id' modifier(s)
task relationships need a dependent: add task text or '@note+task-id' for the task that should use the '*note:block-id' modifier(s)
```

The interactive `+` picker is the route for selecting an existing owner.

A relationship-only item with an existing owner edits only the Depends-On and
BLOCKS lines. It cannot carry `%p<N>` or `%s<N>` because those need task
text. A header `%c` instead files the clipboard as notes on the owner after
the new relationship line, and first-level bullets switch to the multi-note
form. Parse emits the ranged error diagnostic
`relationship_needs_text`, and execution returns the same message. The
offending token is named in the message; for example:

```text
`%p2` needs task text: `@body+excercise` with no text only adds task relationships; add text to write a sub-bullet (`Note @body+excercise &foo:bar %p2`)
```

The same template applies to `%s3`, a clipboard directive such as `%c`, and
`child bullets`. To write a child bullet, add parent task text to the owner
line, as in `Waiting @body+excercise &foo:bar` followed by `- detail`.

An existing task that is Done or Canceled cannot be the owner of `*`; capture
refuses without changing the vault. The exact error is:

```text
task ^old in foo.md is Done; a finished task cannot block another task (reopen it first)
```

The status word is `Canceled` for a canceled owner. Existing `&` closed-owner
refusal wording is unchanged. Suffixed owners (`#name`, `=…`, or `!`) keep the
existing “must be bare” refusal, since they combine relationships with a
Pomodoro action.

#### Terminal output

An existing-owner relationship uses the update layout: one header, one owner
status row, then one row per relationship. Status arrows appear only when the
status changes. A successful live example is:

```text
✓ updated  body.md
  [/] → [?]  Exercise  ^excercise
  ⛓ now depends on "Buy shoes"  foo.md ^bar  [ ] → [/] In Progress
  🧱 now blocks "Do cleanup tasks"  job.md ^cleanup  [*] → [?] Blocked
  − removed its Task Link from BODY 10:10–10:35 (running) · deleted the empty Pomodoro
```

That live example is one capture of
`@body+excercise &foo:bar *job:cleanup` while Exercise is In Progress and
linked in the running Pomodoro. The final plan-budget footer is omitted
because its limits come from local configuration.

A dry run begins `[dry-run] ok would update  body.md`; relationship rows say
`would now depend on` and `would now block`. An unchanged owner row uses the
toggle wording, for example `  [ ] stays Ready  Exercise  ^excercise`.
Repeated relationships say `already depends on` or `already blocks`, with no
status arrow and no write. The existing `· blocked N project tasks` chip stays
on `🧱` rows.

New-task owners use the same per-relationship row shape, for example:

```text
  ⛓ depends on "Buy shoes"  foo.md ^bar  [ ] Ready
```

For a sub-bullet owner, output prints the bullet and its authored children
first, then the relationship rows. The `under` row shows the parent’s final
status, such as `under [ ] → [?] Exercise  ^excercise`. Consumption continues
to use the structured `−` rows.

#### Completion wire additions

The schema stays version 1 and these fields are additive. In
`capture-complete`, `owner` gains optional `text`, `note_path`,
`status_symbol`, and `status_name` fields. For an existing owner they describe
the resolved task; for `new_task`, `text` is the non-empty draft body.
Unresolved existing owners retain the old owner shape. Drafts without `&` or
`*` keep their current JSON byte-for-byte.

```json
// Selected fields from bob capture-complete -b VAULT -c 17 -f json -- '@body+excercise &'
{
  "context": "task_dependency",
  "cursor": 17,
  "replacement": { "start": 16, "end": 17 },
  "query": "",
  "owner": {
    "kind": "existing_task",
    "route": "body",
    "block_id": "excercise",
    "text": "Exercise",
    "note_path": "body.md",
    "status_symbol": "/",
    "status_name": "In Progress"
  }
}
```

When a complete `&`/`*` modifier is present in a `task_parent` or scoped
`task` picker, its `picker` descriptor gains a `relationship` object. Each
entry carries the typed `raw` marker, exact vault-relative `note_path`,
`block_id`, and resolved task `text`; unresolved entries omit only `text`.
Candidate rows gain `disabled_reason` for self-edges, cycles, and a project
depending on its own resident. A disabled row has no insertable replacement,
and shell completion omits it. These selected fields show the vault-wide `+`
picker in owner mode; its self row is disabled and a cycle row uses the same
guard:

```json
// Selected fields from bob capture-complete -b VAULT -c 10 -f json -- '&foo:bar +'
{
  "context": "task_parent",
  "query": "",
  "replacement": { "start": 9, "end": 10 },
  "picker": {
    "kind": "parent_task",
    "scope": "vault",
    "scope_token": "+",
    "marker_range": { "start": 9, "end": 10 },
    "trigger_removal_range": { "start": 9, "end": 10 },
    "relationship": {
      "dependencies": [
        { "raw": "&foo:bar", "note_path": "foo.md", "block_id": "bar", "text": "Buy shoes" }
      ],
      "blocked_tasks": []
    }
  },
  "candidates": [
    { "replacement": "", "text": "Buy shoes", "disabled_reason": "the prerequisite itself" },
    { "replacement": "", "text": "Cycle candidate", "disabled_reason": "would create a dependency cycle" }
  ]
}
```

#### Conformance vectors

Each **RX** execution vector checks parsing, exact vault bytes, JSON, human
output, dry-run/live agreement, and a second live run as a no-op where
applicable. `foo.md#^bar` is Buy shoes, `body.md#^excercise` is Exercise,
and `job.md#^cleanup` is Do cleanup tasks.

| # | Draft / state | Contract |
| --- | --- | --- |
| RX1 | `&foo:bar @body+excercise`, `@body+excercise &foo:bar` | Exercise depends on Buy shoes; Exercise becomes `[?]`; no new bullet; mode `task_dependency` |
| RX2 | `@body+excercise *job:cleanup` | cleanup depends on Exercise; cleanup becomes `[?]`; Exercise gets the normal commitment transfer (`task-dependencies.md` §5) |
| RX3 | `@body+excercise &foo:bar *job:cleanup` | cleanup → Exercise → Buy shoes |
| RX4 | `^body:excercise &foo:bar`, `&foo:bar ^body:excercise`, `^body:excercise *job:cleanup` | Same relationship as RX1/RX2; parse owner is `existing_task` |
| RX5 | `@body:excercise &foo:bar` | Existing bare `@route:id` alias behavior remains unchanged |
| RX7 | `@foo+old *job:cleanup`, `Note @foo+old *job:cleanup`; owner `[x]` or `[-]` | Refuse with the closed-owner `*` message; vault bytes are unchanged |
| RX8 | `+ &foo:bar`, `+ex &foo:bar`, `&foo:bar +`, `*job:cleanup +ex` | Parse needs `task_parent`, no diagnostics; submit refuses with the exact `+` message above; never create a `+…` task |
| RX9 | `@body+excercise &foo:bar %p2`, `%s3`, or `%` | `relationship_needs_text` in parse and the identical execution error |
| RX10 | `@body+excercise &foo:bar` plus child `- note` | Multi-note form: links the prerequisite and files `note` under the owner |
| RX10c | `@body+excercise &foo:bar %c` | Links the prerequisite and files the clipboard as notes under the owner |
| RX11 | `@body+excercise &foo:bar *foo:bar` | Refuse the cycle with `foo.md^bar -> body.md^excercise -> foo.md^bar` |
| RX12 | `Waiting @body+excercise &foo:bar` plus child `- detail` | Print the sub-bullet and child, then `⛓`; `under` shows `[ ] → [?]` |
| RX13 | `@body+excercise#bugs &foo:bar`, `@body+excercise! *job:cleanup`, `^body:excercise=x &foo:bar` | Existing “must be bare” refusals stay unchanged |
| RX14 | Owner `[/]` linked in the running Pomodoro; `@body+excercise &foo:bar` | Existing consumption applies (`−` row; delete an emptied entry) with the new output layout |
| RX15 | Repeat RX1–RX4 | `already depends on` / `already blocks`; no write |
| RX16 | `Buy milk &foo:bar` | Per-prerequisite row: `⛓ depends on "Buy shoes"  foo.md ^bar  [ ] Ready` |

Completion vectors **RXC** check the additive wire contract:

| # | Draft (cursor at end) | Contract |
| --- | --- | --- |
| RXC1 | `@body+excercise &` | `owner` includes Exercise, `body.md`, and `/` / `In Progress` |
| RXC2 | `^body:excercise &`, `^body:excercise *` | Same owner fields; Exercise is disabled as `the dependent task itself` / `the owner task itself` |
| RXC3 | `Buy milk &` | `owner: {kind: new_task, text: "Buy milk"}` |
| RXC4 | `&foo:bar +` | `task_parent`; `picker.relationship.dependencies[0].text` is Buy shoes; the owner row is disabled as `the prerequisite itself`, and a would-cycle row is disabled |
| RXC5 | `*job:cleanup +` | `picker.relationship.blocked_tasks`; `@job+cleanup` is disabled as `the blocked task itself` |
| RXC6 | `&foo:bar @body+` | Scoped picker returns the same `relationship` object and guards |
| RXC7 | `+ &foo:bar`, cursor after `+` | `task_parent`; replacement covers only the `+` token |
| RXC8 | Any draft without relationship modifiers | Byte-identical to current output: no `relationship` object or new owner fields |

The RXC4 JSON excerpt above freezes the relationship descriptor and guard
strings. The RX8 parse shape for `+ &foo:bar` keeps the incomplete parent
selection and typed modifier, without diagnostics:

```json
// Selected fields from bob capture-parse -f json -- '+ &foo:bar'
{
  "input": "+ &foo:bar",
  "body": "",
  "mode": "incomplete",
  "needs": ["task_parent"],
  "dependencies": [
    {
      "raw": "&foo:bar",
      "note": "foo",
      "block_id": "bar",
      "quoted": false,
      "range": { "start": 2, "end": 10 }
    }
  ],
  "diagnostics": []
}
```

### Linking tasks with '~' and '~~' {#linking-tasks}

The **owner** is the task this item creates or selects. With `~` the
owner is the source. With `~~` the owner is the target. The source stores
the link on its `🪢 **LINKS:**` line. By default Bob maintains the target's
[`🪢 **LINKED FROM:**` mirror](task-relations.md).

Task text creates the owner. To select an existing owner, use `@route+id`.
In a relation-only item, `@route:id` and `^route:id` also select it without
adding a Pomodoro link. All three forms use mode `task_dependency`.

Each line stands alone. The single-pipe examples assume the labels
already have descriptions.

```text
Fix flaky capture retries ~bob_done:capture-star|"follow-up of"
Write the outline ~~sase_blog:prj|"next step"
@bob+fix-retries ~sase:retry-design|see
Fix trip ~work:foo||prompted-by
```

**Labels.** Read the [label](task-relations.md#32-labels) from the source's
side (`S — ‹label› → T`). Quote multi-word labels, as in `|"follow-up of"`.
A double pipe (`||`) stores the same Markdown and hides the label from
suggestions after capture. Bob warns with the link count before hiding a
visible existing label. Hiding a hidden label does nothing. If the journal
write fails, capture succeeds with a `bob relations hide` retry command.

Before using a new label with `|`, set its
[one-sentence description](task-relations.md#rv11-describing-a-label)
with `bob relations describe LABEL DESCRIPTION`. Without one, `bob capture`
rejects the entire draft with `relation_label_undescribed` (exit 2), even
with `--dry-run`. Using `||` anywhere exempts that label throughout the draft.
Visible labels already used or configured only warn if undescribed. Hidden
labels need no description. If Bob cannot check the journal or catalog,
it warns and continues.

**Guards.** A `~` / `~~` token is a directive only when it sits in the
same leading or trailing run as `&` / `*`, whitespace-delimited. A
mid-line `~foo:bar` stays body text. The byte after the sigil is not
whitespace or `/` (so `~/Downloads` stays literal), and not a digit
when the token has no `:` (so `~5m`, `~2h`, `~5pm` stay literal).
`~~old~~` is strikethrough, `x~~1` / `=~~2` teach "use one `~` list",
and `=~2` / `x~1` keep their drop-list meaning. A third pipe is a
teaching error (`use || to hide a label, | to name one`). `\~`
escapes the sigil where it would otherwise be a directive; `[[…]]`
and backtick spans are never scanned. An unresolved bare or partial
sigil refuses on submit with `` `~` needs a task; choose one, or write
`\~` for a literal tilde ``.

**Named tasks.** `~` can point to an open or closed task, including one
in a daily note or `done/`. Capture skips the mirror in `done/` and in the
most recent daily note before today. With `~~` the named task is the
source, so Bob must be able to edit it. Daily notes, `done/`, `_templates`,
`_generated`, `_conflicts`, dot-directories and fenced code are excluded.
Both directions require a block ID on the named task and reject self-links.

**Refusals.** A relation after `x` gives `operator_relation_error`.
Suffixed owners (`#name`, `=…`, `!`) get the "must be bare" refusal.
On a relation-only item, `%p<N>` or `%s<N>` causes `capture-parse` to
report `relationship_needs_text`. A header `%c` files clip notes on the owner.

**Shell quoting.** Quote `~` where the shell expands it
(`bob capture 'Fix it ~work:foo'`). In zsh, `~` at a word start can
glob; single-quote the draft.

**Status.** A plain relation leaves status, schedules and Pomodoro links
alone. Adding or changing a label in [`relations.cancel_labels`](task-relations.md#17-cancel-labels),
[`complete_labels`](task-relations.md#18-complete-labels) or
[`merge_labels`](task-relations.md#21-merge-labels) cancels, completes or
merges the open source in the same batch. Merges and labels with
[`dependents: move`](task-relations.md#23-moving-dependents) redirect
other open dependents to the target before closing the source.

**Agents that wait.** A label in
[`relations.agent_wait_labels`](task-relations.md#24-agent-wait-labels) holds the
source's *agent*, never the task. When the source has the `#agent` tag, a line
under the new link says when its agent starts:

```text
  🪢 linked to "Fix the parser" · starts after   work.md ^fix-parser
    ⧗ Starts after “Fix the parser” lands · running 12m
```

A link that would keep two tasks waiting for each other gets a `⚠` line there,
tagged or not. When a capture completes the last task that an agent waited for,
the Done line ends with ` · starts 1 agent`. The JSON is
[`agent_wait`](task-relations.md#new-links) and
[`agent_starts[]`](task-relations.md#agent-starts).

**Dependency ties.** A dependency and an unlabelled relation cannot
join the same task pair in either direction. Adding `&` or `*` absorbs
plain `LINKS` entries for that pair on writable open tasks in the same
batch and removes their generated `LINKED FROM` mirrors; labelled
relations remain. A plain `~` or `~~` over an existing dependency is a
reported no-op (`action: "unchanged"`, `subsumed_by: "dependency"`)
with the `plain_link_subsumed_by_dependency` warning. Add `|label` to
author a distinct relation beside the dependency. Naming the same
resolved target with a dependency sigil and a plain relation sigil in
one item is refused with `dependency_and_plain_link`. See
[task-relations.md §22](task-relations.md#22-plain-links-and-dependencies)
for writable-scope protections and the complete vectors. Human output
shows `🪢 already tied by a dependency "T"` for the no-op and prints
`🪢 would replace the link to "T"` / `🪢 replaced the link to "T"`
after the dependency rows when capture absorbs a plain link.

**Cancel-label commits.** Adding a cancel label — or relabeling into
one — cancels the relation's source in the same staged batch: the
LINKS edit, `[-]` plus `[cancelled:: today]` beside the draft's
`[closed_at::]` minute (with a Cancel Log prepend, stamped with that
minute, only when a log already exists), today's Pomodoro-link prune,
and ordinary dependent recovery share one all-or-nothing batch, so a
refusal writes nothing. For a `^prj`, residents wait for the lifecycle
cascade, which runs under the maintenance lock after the cancel is
written; external dependents still recover normally. The result includes
top-level `project_cascades[]` when settling changes project work. If
settling fails, the cancel remains saved and the warning says to run
`bob projects sync`. `~~` retires the picked task; `~` on the task the
item creates is refused (`relation_cancels_new_task`, with a `~~`
hint), as are recurring sources
(`relation_cancels_recurring_task`) and an item that also changes the
source through `&` / `*`
(`relation_cancel_conflicts_with_item_action`). Already-closed
sources link only. A later item sees an earlier cancel through the
staged batch, so linking, starting, or completing a just-cancelled
task is refused by the existing closed-task checks.

**Complete-label commits.** Adding a complete label — or relabeling
into one — marks the relation's source Done in the same staged batch:
the LINKS edit, `[x]` plus `[completion:: today]` beside the draft's
`[closed_at::]` minute, today's Pomodoro
Task Link retirement, dependent recovery, and successor offers share
one all-or-nothing batch, so a refusal writes nothing. This is
exactly what `!note:id` runs against the same staged snapshot.
`~~` finishes the picked task; `~` on the task the item creates is
refused (`relation_completes_new_task`, with a `~~` hint).
As with `!`, Bob closes a [recurring source](recurring-tasks.md#done-planning)
and writes the next occurrence. Undated and unparseable recurring sources refuse
with `recurring_undated` / `recurring_rule_unsupported`. An item
that also changes the source through `=` / `:` / `&` / `*` / `!`
fails with `relation_complete_conflicts_with_item_action`. A source that one
item or batch would both cancel and complete is refused
(`relation_close_effects_conflict`). Already-closed sources link
only. Offers join the batch's single offer set: numbered, picked with
`-p/--pull-in`, and gated by `--require-pull-in-choice`. A later item
sees an earlier completion through the staged batch, so linking,
starting, or completing it again is refused, or no-ops, exactly as
after a `!`.

**Moving dependents.** A close label moves dependents only when its
configuration opts in with `dependents: move`; a bare label keeps the
free-close behavior:

```yaml
relations:
  cancel_labels:
    - {label: duplicate of, dependents: move}
    - replaced by
  complete_labels:
    - {label: verified by, dependents: move}
```

On an added or relabeled moving edge, capture plans the source's open
dependents against the staged vault and places each eligible dependent
on the relation target before closing the source. Fan-out and later
items use earlier staged results. A dependent that would create a
cycle, is the target itself, has a malformed dependency line, or sits
in a read-only previous daily note stays in place; target status and
project boundaries can also make a dependent stay. These are reported
stays, not close refusals. Stays continue through the source's ordinary
cancel or complete recovery. Moved tasks stay Blocked and keep their
lane, freshness, schedule, priority, notes, and Task Links. They do not
receive a transient `[unblocked::]` stamp or enter successor offers.
Only the source's own dependents move: an embedded subtask's dependents
keep the existing tree-close recovery behavior.

The source's `🧱 **BLOCKS:**` line loses moved links and records their
destination in a `🧱 **MOVED:**` entry. The dependent's Depends-On edge
and the target's BLOCKS mirror are the live graph; MOVED is history and
does not drive blocking or reconciliation. The close row's optional
`dependents` JSON object reports `target_verdict`, `moved[]`,
`stayed[]`, `moved_lines[]`, and the Bob-authored summary `message`.
Moved rows identify their final target and say `now waits on`; stayed
rows retain the planner's reason. `--dry-run` returns the same planned
bytes and consequences without writing vault files, using `would move`
and `would wait` copy. The committed response differs only in the
documented dry-run metadata and those would-forms.

`bob capture-complete` includes `dependents_estimate` for a typed
moving close label. It estimates from the source's own BLOCKS line,
deduplicates identities, and subtracts the selected target when listed.
The estimate is only an inexpensive cue: it does not scan dependent
notes or replace the authoritative plan that `bob capture` builds from
the staged vault.

Rust `bob capture` and `bob capture-complete` implement these moving
close behaviors. The related label catalog and client surfaces continue
to follow the [Task relations](task-relations.md) contract.

**Human output.** Successful captures print `🪢` rows in the
dependency style, for example:

```text
✓ captured  mac_inbox.md
  - [ ] #task Fix flaky capture retries [created_at:: 2026-10-14T10:20] [created::2026-10-14]
  🪢 links to "Capture * blocks existing tasks" · follow-up of   done/bob_done.md ^capture-star · archived
```

An existing-owner rerun of the same edge reports `🪢 unchanged`; a
new label reports `🪢 relabeled`. A one-off hide prints
`🪢 hides "see" from suggestions (2 links)`. Dry runs say
`would link to` / `would now link here` / `would relabel`. A `~` line
names the task this capture links to. A `~~` line names the task that now
links here, and ends with that task's note and ID:

```text
  🪢 "Old work" would now link here · after   work.md ^old
```

A new project's lines also name the project task they belong to; see
[Relationships on a new project's tasks](#project-task-relationships). A staged
cancel adds one bob-authored `⊘` row per source, for example
`⊘ cancelled “Sell stocks” · Ready → Cancelled · removed 1 Pomodoro link · unblocked “Needs stocks”`
(`would cancel` / `would remove` / `would unblock` on dry runs);
an already-closed source prints the muted human line
(`Already Cancelled · link only` / `Stays Done · link only`) instead,
with no ⊘ and no `relation_cancels[]` row. A staged complete adds one
bob-authored `✓` row per source, for example
`✓ completed “Sell stocks” · Todo → Done · struck 1 Pomodoro link · unblocked “Needs stocks”`
(`would complete` / `would strike` / `would unblock` on dry runs);
an already-closed source prints the muted human line
(`Already Done · link only` / `Stays Cancelled · link only`) instead,
with no ✓ and no `relation_completes[]` row.

**JSON.** Every `schema_version` stays 1 and every field is
additive. `capture-parse` adds `relations[]` (top-level and per
item), the `relation_target` / `relation_label` needs, the five
`relation_*` span kinds, and top-level `relation_grammar: 1` whenever
the draft contains a `~` byte. `capture-complete` adds the
`relation_to` / `relation_from` / `relation_label` contexts, with an additive
`relation` object (direction plus the sigil-to-`|` range) and `owner` on
`relation_label` responses.
`capture-task-id` adds `relation_to_replacement` and
`relation_from_replacement`. `capture` adds, per item,
`relation_updates[]` (with `label_description` when the label has a
sentence), `linked_from_line_updates[]`,
`minted_relation_block_ids[]`, `mirror_skipped[]`, and
`absorbed_plain_links[]` (omitted when empty; each row names the
dependency direction and source/target task endpoints for a removed
plain link). Relation updates add optional `subsumed_by: "dependency"`;
same-item overlap refusals use `dependency_and_plain_link`, and
subsumed `~` / `~~` rows add one batch warning
`plain_link_subsumed_by_dependency` with the message
`"~T" adds nothing: a dependency already ties these tasks · give it a |label to relate them`.
Also,
`relation_label_hides[]` (`{label, key, existing_count, was_hidden,
action: hide|already_hidden}`, pre-capture counts, omitted when
empty), plus a `hides_existing_relation_label` warning object
(`{code, label, count, message}`) when a one-off hides a visible
existing label. A label in use that has no sentence adds a
`relation_label_missing_description` warning object,
`{code, label, message}`; a new one refuses with
`relation_label_undescribed` and `label`, plus `item` and `span` when the
draft spells it. Mention mirrors reuse `linked_from_line_updates[]`
(`mentions_added` / `mentions_removed`) and
`minted_relation_block_ids[]` (`reason: "mention"`); a draft with no
task block links is byte-identical to today. See [Task relations](task-relations.md#12-kill-switch-outputs-and-warnings).
Cancel-label fields (`relation_cancels[]`, `cancel_effect`,
`relation_cancelled_source`, and `cancels_source` spans) are specified in
[§17 CL7](task-relations.md#cl7-contracts) and
[JSON outputs](reference/json-outputs.md).
Complete-label fields (`relation_completes[]`, `complete_effect`,
`relation_completed_source`, and `completes_source` spans) are specified in
[§18 CP7](task-relations.md#cp7-contracts) and
[JSON outputs](reference/json-outputs.md).

### Dependencies within one capture {#dependencies-within-one-capture}

These tokens add a relationship. To only mention another new task in your
text, [link to it with `((`](#draft-task-links).

`&-` / `&^id` (and the `*` / `~` / `~~` forms) name another task in the
same capture. `capture-parse` resolves every reference to its target
item. `bob capture` and `--dry-run` wire the edge exactly like the
matching explicit locators (`&bob:impl`, `*bob:ship`, `~bob:alpha`):
referenced tasks mint their `^id` at birth, committed files are
byte-identical, JSON reports `in_draft` with the zero-based draft item,
and human previews read `· this capture` instead of the note locator.

| Token | Target |
| --- | --- |
| `&-` / `*-` / `~-` / `~~-` | The previous task item in this capture |
| `&^id` / `*^id` / `~^id` / `~~^id` | The draft task that carries that `^id` or `:id`, earlier or later |

A new project's task bullets are draft tasks too. On one of them `-` means the
task bullet above it, and `^id` reaches a named bullet from anywhere in the
draft. After the whole project, `-` still means the project's own `^prj` task.
See [Relationships on a new project's tasks](#project-task-relationships).

```text
@bob
- Design the parser
- Implement the parser &-
- Write conformance tests &-

@bob
- Ship &^impl
- Implement ^impl

@bob
- Next work :next &^ready
- Ready work ^ready
```

The first draft is a backward chain: each `&-` waits on the line above.
The second is a forward `&`: Ship waits on Implement even though
Implement is typed later. The third is a forward-blocked `:next`: Next
work is saved Blocked (`[?]`), stays out of today's Pomodoro, reports
`link_guard` (`not_linked`, reason `local_dependency`), and Ready work
rises to Next.

**Existing tasks.** An item that links or edits one existing task
(`@route:id`, `@route+id`) takes part too, on either side of an edge. Here
the release notes wait on `^impl`, and `^ship` waits on the new
documentation task:

```text
@bob:impl

Write the release notes &-

@bob+ship &^parser-docs

Document the parser @bob^parser-docs
```

The files are the same as if you had typed the vault locator (`&bob:impl`):
the existing task keeps its row and its block ID, and gets its DEPENDS ON or
BLOCKS line there. An item that names several existing tasks at once
(`@bob+ship @bob+impl`) can point back at an earlier task, but `&^id` to a
later one refuses.

**Refusals.** `capture-parse` reports these inline; `bob capture` and
`--dry-run` refuse before any write, leaving the vault untouched.

| Code | When |
| --- | --- |
| `local_ref_no_previous` | `&-` (or `*-` / `~-` / `~~-`) on the first task item, or on a new project's first bullet |
| `local_ref_unknown` | `&^id` names no draft task |
| `local_ref_self` | A task depends on itself |
| `local_dependency_cycle` | Draft edges form a cycle (`"A" -> "B" -> "A"`), or a new project would wait on its own work |
| `local_ref_not_a_task` | The previous item, or the project bullet above, is not a task |
| `local_ref_ambiguous` / `local_ref_ambiguous_previous` | More than one target matches |
| `local_ref_unproven` | Bob cannot tie the reference to one saved task. Today that is an item naming several existing tasks (`@a+x @b+y &^later`) that points at a later one |
| `duplicate_capture_block_id` | Two tasks in the draft claim the same `^id` in one note, or two items create the same project note |

A bare `&^` stays incomplete and narrows completion to draft rows.
`&:id` and `&^note:id` rewrite to `&^id` when that id is in the draft.

**Settled previews.** After both planner passes, each created task's
`task_line`, human preview, and `in_draft` summaries match the final
staged line. Forward `*` onto a later `:id` is the same unlinked
outcome as a forward `&` on that `:id`.

See [Adding prerequisites with `&`](#adding-prerequisites-with),
[Blocking existing tasks with `*`](#blocking-existing-tasks-with),
[Linking tasks with `~` and `~~`](#linking-tasks), and
[Task dependencies §13.5](task-dependencies.md#135-consumption).

### Block links that find nothing {#unresolved-block-links}

A block link typed in a draft, such as `[[sase_bob#^add-card]]`, is ordinary
text. Changing a route or an ID, or deleting a task, can leave it pointing at
nothing. `bob capture` and `--dry-run` then add the `unresolved_block_link`
warning:

| Case | Message |
| --- | --- |
| One new task elsewhere has that ID | `[[mac_inbox#^add-card]] finds nothing. Did you mean [[sase_bob#^add-card]]?` |
| The note lacks the ID | `[[sase_bob#^nope]] finds nothing. sase_bob has no ^nope.` |
| No such note | `[[bob_trip#^prj]] finds nothing. There is no bob_trip note.` |

The warning never blocks the capture, and Bob saves the text as typed. Links
are checked against the notes as the capture leaves them, so a link to a task
earlier or later in the same draft, to a new project's `^prj`, or to a task the
draft moves first is fine. Any block ID counts, not only a task's.

Bob suggests a link only when exactly one task created by this capture has the
ID, and no other block in that task's note does. It never guesses from a title
or from tasks already in the vault. Each note and ID is reported once, in draft
order.

Bob stays quiet when it cannot be sure: a note name shared by several notes, a
note it cannot read, or an attachment. It also skips `[[#^id]]` and heading
links, links inside code, comments, math, or a SASE recipe, links that came from
the clipboard, and broken links that were already in the note. The check does not
depend on the [text mention](task-relations.md#19-text-mentions) setting.

### Completing tasks with '!'

A capture item that is exactly `!note:block-id` marks that existing open
task Done, without closing a Pomodoro. The token names the task with the
same vault-wide note locator `&note:block-id` uses, so `!` and `&` share
one lexer, one resolver, and one replacement formatter: simple vault-root files
use `!foo:bar`, nested notes use `!projects/foo:bar`, and notes with
whitespace or reserved punctuation use a quoted component such as
`!"Shopping List":milk` (inside quotes only `\"` and `\\` are escapes).
Single-quote the draft on shells that history-expand `!`:
`bob capture '!sase:fix-flaky'`. Completing a Gmail Task asks first; see
[Confirming email-task closes](#confirming-email-task-closes).

A complete token must be the entire capture item: no body text, children,
`%`, `%s`, `%p<N>`, `#name`, `=…`, `@@`, or forced destination flags. The one
exception is a [question task](questions.md): its answer goes in bullets below it, see
[Finishing a question](#finishing-a-question).
Anything extra is a teaching error, never a junk inbox task. Bulk means
one `!` item per blank-line-separated block; every item is planned
against the same staged snapshot, and any failure rolls the whole batch
back.

| Draft item | Reading |
| --- | --- |
| `!` | Query `""`: incomplete, needs `task_complete`, the picker opens |
| `!fix`, `!sase:`, `!"Shopping List`, `!"Shopping List"` | Query: incomplete, needs `task_complete` |
| `!sase:fix-flaky` | Complete: mode `task_complete`; completes `^fix-flaky` in the note `sase` resolves to |
| `!projects/foo:bar`, `!"Shopping List":milk` | Complete: nested and quoted locators, exactly as `&` decodes them |
| `!sase:fix-flaky more`, `!sase:fix-flaky` plus a child line, `!sase:fix-flaky $1` | Claimed and invalid: `invalid_task_complete` |
| `!sase:fix-flaky=x`, `!sase:fix-flaky#bugs` | Claimed and invalid, with the hint "`!` takes no `=` or `#` suffix; to complete the running session's link while closing, use `x!N`" |
| `!sase:a !sase:b` | Claimed and invalid, with the hint "put each completion on its own item, separated by a blank line" |
| `!wow this works`, `! foo`, `Wow!`, `Buy milk !sase:x` | Prose, unchanged: several tokens with an incomplete first token, a space after `!`, or a non-leading `!` |
| `!fix` plus a child line | Prose: an incomplete token on a multi-line item, like `:dee` plus a child |
| `![[sase#^x]]`, `![alt](url)`, `!!`, `!!!` | Prose: embeds, images, and `!` runs are never claimed (the second byte is `[` or `!`) |

`bob capture` refuses a claimed query before any other item parser, with
the usual `capture item K starting on line L:` prefix and exit 2:
`` `!fix` opens the task picker; pick a task to insert its `!<note>:<block-id>` token, or write one yourself (for example `!sase:fix-flaky`) ``.
A claimed invalid item reads
`` `!sase:fix-flaky` completes an existing task and must be the whole capture item; remove `more` ``
(or `remove its child lines`), plus the targeted hints above.
`@@` declarations never apply to a `!` item.

`capture-parse` (schema 1, additive) reports query items with mode
`incomplete`, needs `["task_complete"]`, an empty body, and one
`interactive_placeholder` span over the whole token, sigil included. It
reports complete items with mode `task_complete`, `block_id`, three spans
(`task_complete_sigil` over the `!`, `task_complete_note` over the note
with quotes, `task_complete_block_id` over the ID), and the per-item
`task_complete` object (`raw`, decoded `note`, `block_id`, `quoted`, and
the sigil-inclusive `range`). When the draft has one item and that item is
`task_complete`, the same `task_complete` object is emitted at the top level
of the capture-parse result, mirroring how top-level `dependencies` is
emitted; other drafts omit it. Claimed invalid items report mode
`task_complete` with an `invalid_task_complete` diagnostic, the same mode
handling `invalid_pomodoro_link` uses for a padded `^route:id`.

Execution completes the named task through the shared task-completion
engine, in this order and all against the staged batch snapshot:

1. **Resolve.** The note resolves exactly like `&`: an explicit relative
   path first, else a unique basename (notes staged earlier in the batch
   count too). The block ID resolves through the same lookup, with the
   same missing-with-suggestion, duplicate, and not-a-task errors.
2. **Validate the status.** Ready `[ ]`, Blocked `[?]`, Next `[*]`, and In
   Progress `[/]` complete. An already-Done task is an idempotent no-op
   (`action: "already_done"`, nothing written). Canceled and unknown
   statuses fail with an actionable error.
3. **Recurring roots go through the planner.** Bob detects
   `[repeat:: …]`, `(repeat:: …)`, or `🔁`. The planner needs a supported
   rule and a date in Dataview format. Bob moves
   [standing instructions](recurring-tasks.md#done-planning)
   to the next occurrence and links the pair according to `recur.auto_link`.
   JSON includes [`task_complete.recurrence`](reference/json-capture.md#recurring-closes).
   Unparseable and undated rules refuse
   with `recurring_rule_unsupported` / `recurring_undated`, naming the rule.
4. **Close the tree** exactly as `x!N` writes it: the root gets `x` plus
   `[completion:: YYYY-MM-DD]` beside the draft's `[closed_at::]` minute
   (only when the line carries the global-filter tag), and embedded
   `![[…]]` subtasks close recursively with the same minute
   (Blocked, recurring, unknown-status, and over-cap descendants are left
   open and reported, never silently dropped). A Blocked descendant and
   everything below it stay open. Unlike `x!N`, the root may
   be Blocked.
5. **Recover dependents and offer successors.** Blocked `[?]` dependents
   that name a completed task's `[id::]`, have no other open dependency,
   and have no strictly future `scheduled` date recover to their derived
   rank, exactly like Task Status Cycler's Ctrl+Enter recovery. Every
   dependent this close fully unblocked, plus every available resident
   of a project whose `^prj` this close unblocked, each project
   pull-in, and each leaf project's ready tasks when this close drains
   its last task planned today, is **offered**; only `--pull-in` picks
   are linked into the predecessor's slot and become Next in the same
   write, per
   [task-dependencies.md §12](task-dependencies.md#12-successor-offers)
   and [§12.15](task-dependencies.md#1215-keep-moving-offers-leaf-projects).
   Capture never prompts. Selected successors keep the predecessor's slot.
6. **Retire Task Links** in today's `## Pomodoros` section. Bob strikes
   completed links, moves their bullets to the running entry or the last
   completed entry, removes emptied placeholders, and drops a carried copy
   when the destination already links the task. [`-T`](#recording-a-past-pomodoro-with-took)
   changes this step for the named task.

Parking is separate from close-time dependent recovery. A parked `[/]`
task can offer sources of configured `starts after` relations through
the `relation` group; it does not run dependency, project, or
keep-moving offers. See
[task-dependencies.md §12.18](task-dependencies.md#1218-relation-successors-starts-after).

Status-group moves, `^prj` frontmatter, `#hide`, and archiving stay with
their existing writers (`bob task reconcile`, `bob projects sync`, and
`bob task archive`); capture never writes them.

Worked example. Before (`sase.md` holds the task, today's daily note holds
the link under the running `CAPTURE` session):

```text
- [*] #task Fix flaky gkeep test ^fix-flaky
```

```text
## Pomodoros
- [ ] (**0920-0950** [t:: 30m]) — CAPTURE
  - [[sase#^fix-flaky]]
```

`bob capture '!sase:fix-flaky'` at 09:30 writes
`- [x] #task Fix flaky gkeep test [closed_at:: 2026-10-05T09:30] [completion:: 2026-10-05] ^fix-flaky`,
strikes the link in place to `~~[[sase#^fix-flaky]]~~`, and prints:

```text
✓ completed [*] → [x] Fix flaky gkeep test  sase.md ^fix-flaky
  ledger  Task Link struck in CAPTURE · 20261005.md
```

After, the day file reads:

```text
## Pomodoros
- [ ] (**0920-0950** [t:: 30m]) — CAPTURE
  - ~~[[sase#^fix-flaky]]~~
```

Dry-run JSON equals real-run JSON except for `dry_run`. A dry-run excerpt
for the same capture carries the additive `task_complete` object with its
clean `text` and named ledger entries:

```json
"task_complete": {
  "raw": "!sase:fix-flaky",
  "note": "sase",
  "note_path": "sase.md",
  "block_id": "fix-flaky",
  "action": "completed",
  "completion_date": "2026-10-05",
  "text": "Fix flaky gkeep test",
  "subtasks": [],
  "subtasks_left_open": [],
  "ledger": {
    "day_file": "20261005.md",
    "struck": 1,
    "struck_in": [{"line": 2, "name": "CAPTURE", "status": "running"}],
    "moved": [],
    "deduplicated": 0,
    "dropped": [],
    "removed_placeholders": []
  },
  "unblocked": []
}
```

The batch also carries top-level `pull_in` on every success (`supported:
true`, `offer_count`, `choice`, `picked_count`) and a `keep_moving`
array on every `task_complete` and `pomodoro_close` object (always
present, possibly empty; see
[task-dependencies.md §12.15](task-dependencies.md#1215-keep-moving-offers-leaf-projects)).
Note-pull items add `kind: "note_pull"` and
`note_pull: {note, route, successors, folded}`; see
[Pulling ready tasks from a note](#pulling-ready-tasks-from-a-note) and
[task-dependencies.md §12.20](task-dependencies.md#1220-note-pull-offers).
Dry-run JSON equals real-run JSON with the same flags, including
`--pull-in`. A sealed `@route:id@` project note contributes its tasks
to the same offer set
([Offer a new project's tasks](#offer-a-new-projects-tasks)). To pull in
numbered offers, pass `-p 1,2`, `-p all`, or `-p none`:

```text
bob capture -p 1 -- '!sase:fix-apollo'
```

An unknown or stale pick is a teaching error that writes nothing and
lists current offers. Without `-p`, capture recovers and reports
numbered `offer N` rows as not pulled in.

Card verdicts resolve offers in the same commit: `-x N` marks offer N
Done, `-X N=reason` cancels it. A resolved row reports
`offer.verdict` (`done`/`cancelled`), `selected: false`, and
`not_linked: "resolved_in_card"`; top-level `offer_closes[]` reports
each verdict with its pre-write identity, Cancel Log outcome, recovered
dependents, and the canonical receipt message. A canceled project offer
includes `· takes its N open tasks with it` (or `· takes its N open tasks
and M sub-projects with it`), counting residents and the direct open child
projects in its catalog, and live capture reports lifecycle
settles at top level in `project_cascades[]`. `pull_in.close`
(`supported: true`, `done_count`, `cancelled_count`) is the feature gate
older clients omit. For example, closing a project's last task and its
finished `^prj` row together:

```text
bob capture -x 1 -- '!proj:a'
```

```text
✓ completed [ ] → [x] A  proj.md ^a
  ledger  Task Link struck in FIX · 20261005.md
  Project finished
  offer 1  ✓ completed “Ship” · Ready → Done
```

Recovered dependents are reported under the verdict's `recovered[]`
with their `[unblocked:: today]` stamp state, never re-offered, and
come back as ticklers under the existing review rules. Conflicting
answers (`offer_verdict_conflict`), stale selectors
(`offer_close_stale`), and refused rows (`offer_close_refused`, with
the engine's `why`) all write nothing and carry `pull_in` plus the flat
offers list; see
[task-dependencies.md §12.14](task-dependencies.md#1214-cli-selection).

Card-resolved rows are removed from inbox-route candidates before the
required-choice check and before route candidates are numbered. Numeric
`-i` selectors address only the remaining candidates; a keyed `-i
KEY=destination` answer for a row resolved by `-x` or `-X` still refuses
write-free with `offer_verdict_conflict`. A dry-run pull-in hint appends
`· -x N done · -X N[=why] cancel` only when an unresolved offer supports
Done or Cancel.

The `ledger` line names entries in this order, joined with `·`, and ends
with the day file: one `Task Link struck in <NAME>` row per entry with an
in-place strike (` (completed)` appended when that entry is completed),
one `Task Link moved <FROM> → <TO> (struck)` row per move, one
`Task Link already in <TO>; dropped the <FROM> copy` row per deduplicated
bullet, and one `removed empty <NAME>` row per removed placeholder. When
an entry has no name, JSON carries `"name": ""` and the human line uses
`line N`. Other variants from the same vocabulary:

```text
  ledger  Task Link struck in PLAN (completed) · 20261005.md
  ledger  Task Link struck in SASE · Task Link moved SASE → CAPTURE (struck) · removed empty SASE · 20261005.md
  ledger  Task Link already in MORNING; dropped the SASE copy · removed empty SASE · 20261005.md
```

Refusals leave the vault byte-identical. Each failure prints
`bob capture: capture item K starting on line L: <message>`; usage errors
exit 2 and I/O-class errors exit 1:

| Refusal | Exit | Message |
| --- | --- | --- |
| Forced destination flags (`--route`, `--section`, `--task`, `--drawer`, `--clip`) on the `!` item | 2 | `` `!sase:solo` completes an existing task and must be the whole capture item; remove its forced destination flags `` |
| Ambiguous note | 2 | `ambiguous note "dup": matches a/dup.md, b/dup.md; use the full relative path` |
| No such note | 2 | `no such note: nosuchnote` |
| Canceled task | 1 | `` `^cx` in sase.md is Canceled; reopen it before completing it `` |
| Unknown status | 1 | `` `^wx` in sase.md has status `[>]`; only Ready, Blocked, Next, and In Progress tasks can be completed `` |
| Recurring task with an unparseable or undated rule | 2 | `recurring task cannot complete: unsupported recurrence rule: '...'` / `recurring task cannot complete: recurring task has no due, scheduled, or start date for rule '...'` (`recurring_rule_unsupported` / `recurring_undated`) |
| Missing ID (with a close-match suggestion when one is close) | 1 | `no task with block ID ^missing in sase.md (run 'bob capture-tasks -r sase.md' to list task block IDs)` |
| Duplicate ID | 1 | `block ID ^dup appears 2 times in sase.md; make it unique before capturing` |
| Non-task line | 1 | `^nt1 in sase.md is not a task (line 6: plain line ^nt1)` |

#### Recording a past Pomodoro with -T/--took {#recording-a-past-pomodoro-with-took}

Pass `-T/--took <ANSWER>` with one whole-item `!note:id` close to record
that close's past Pomodoro. The answer is `0` (done, no session) or a
duration from the `x=` grammar (`1`, `3!`, `2~1245`, `fix2`). To file a session
that [takes no time](#sessions-that-take-no-time), name it or place it: `fix0`,
`0~`. Without
`-T` the close follows normal link retirement. A dry run still reports the
[`past_record` offer](reference/json-capture.md#past-record-offer).

The flag applies to exactly one `!note:id` item in the draft. Zero such
items is usage error `took_needs_close` (exit 2). Two or more is
`took_ambiguous` (exit 1, nothing written). Other non-`!` items may share
the draft.

An open task closes exactly as `!` does today: `[closed_at::]` at the
capture minute, dependent recovery, and successor offers through `-p` /
`-x` / `-X` / `-j`. Retirement for this identity is replaced by the
recorded row (or the `0` disposition). Every other completed identity
keeps the normal retirement rules.

A task already Done today is ledger-only: nothing is recovered, offered,
or written to the task line. The link must still be unstruck under its
placeholder, and `[completion::]` must be today.

Bob re-checks eligibility at commit. A close that is not eligible refuses
`took_not_applicable` (exit 1, nothing written) with `reason`:
`running_session`, `no_placeholder_link`, `duplicate_link`, `event_task`,
`recurring`, `checklist`, `not_today`, `canceled`, or `not_task`.
`running_session` means that the task's link is already under an open timed
Pomodoro, even a future one. A timer that does not hold the link never
refuses. `--expect-past-windows` is honored for the Took window; a mismatch
refuses `pomodoro_past_windows_changed`. `--dry-run -T <answer>` previews
exactly the write.

Human output adds one receipt line, then the existing `!` tail:

```text
bob capture -T 1 -- '!sase:fix'
```

```text
✓ Done · READ 14:50–14:55 · 5m
✓ completed [*] → [x] Fix flaky gkeep test  sase.md ^fix-flaky
```

Answer `0` files no session, and what happens to the link depends on the
ledger:

| Today's ledger | Answer `0` | Receipt |
| --- | --- | --- |
| The first open timed Pomodoro with a child bullet is running | Moves the struck link and its notes there | `✓ Done · joined PLAN 10:25–10:50` |
| Anything else, such as no timer or a timer that has not started | Consumes the link | `✓ Done · no session` |

A timer is running from the minute after its start until it is closed, even
past its planned end. JSON adds a per-item `took` object; see [Took receipts](reference/json-capture.md#took-receipts).

Gap Note offers follow `x=` parity: an unplaced `-T/--took` record (such
as `-T 1`) offers exactly like an unplaced `x=` tail record, while placed
records (`-T 1~`, `-T 1~1245`) and `-T 0` stay silent like placed `x=`
records. `-g/--gap-note` stages the offered pin in the same atomic batch;
see [Gap Notes](gap-notes.md#capture).

A dry run of a whole-item `!note:id` close also carries a per-item
`past_record` offer with the Took card's slot table: one entry per
duration for `ending now`, the time before a running timer, `after the last
session`, and each open gap, with per-digit verdicts, answers, teaching copy, and a manual `x=` draft.
The offer is dry-run only and never changes commit output; clients render
and select while `bob -T <answer>` stays authoritative. See
[`past_record` offer](reference/json-capture.md#past-record-offer).

##### Took slots around a running timer {#took-slots-around-a-running-timer}

A running timer changes the offered slots in two ways:

- `now` is left out while the timer's planned time overlaps the five minutes
  that end at the rounded clock. It is back, and first, once that time is
  clear.
- `before_running` ends where the earliest running timer starts, with a label
  such as `before PLAN 1025`. It answers with an end pin (`N~1025+`), and its
  `gap` is the free stretch before the timer, with any Gap Note. When a closed
  Pomodoro ends at that minute there is no `gap`, and the answers trim that
  Pomodoro (`N~1+!`) or refuse when nothing would be left of it.

The middle `gap` slot for that same stretch is dropped only when the stretch
is exactly five minutes.

### Confirming email-task closes

Closing a [Gmail Task](mail-close-card.md#what-a-gmail-task-is) asks first.
After every item and post-pass, `bob capture` diffs the staged plan and
collects open→closed transitions whose original block is a Gmail Task
(`!` completes, successor `-x`/`-X`, relation complete and cancel, and
Pomodoro `x!` embedded closes included). Reopens, merge-retirement
tombstones, automation, requirement lines, and tasks this capture created
are not guarded; see [Mail Close Card](mail-close-card.md#exemptions).

A dry run reports a top-level `mail_close` object (`digest`, `verb`,
`title`, `subtitle`, `tone`, `consequence`, `confirm`, and uncapped
`tasks[]`) and writes nothing. A real run with guarded rows refuses
unless `-C, --mail-close DIGEST` equals that digest. The digest hashes
statuses, not line bytes, so a dry run from an earlier minute still
confirms, and the write carries the confirming run's `[closed_at::]`
minute. Codes:

| Code | Trigger |
| --- | --- |
| `mail_close_confirmation_required` | The plan would close a Gmail Task and no digest was given |
| `mail_close_confirmation_mismatch` | `--mail-close` was given but does not match this plan |

Both return exit 1, write nothing, and flatten `mail_close` into the
error JSON (`{ok:false, error, code, mail_close}`). A digest with
nothing to guard is ignored. `confirm` is the exact rerun command for this
vault, quoted like `bob gmail send`. Human output prints the same card strings,
then `Nothing was written.` and `Confirm with:`. The shared copy, digest,
and orphaned-thread rules live in [mail-close-card.md](mail-close-card.md).

### Finishing a question

A [question task](questions.md) becomes Done only after its answer is filed or its record
is declined. After every item and post-pass, `bob capture` checks each task the draft would finish, by a
toggle, a Pomodoro close, a relation, a successor offer, or a parent that closes its
subtasks.

A `!note:block-id` files the answer itself when nothing is missing, and reports
`question_filed`. For any other unfiled question, a dry run succeeds and reports a
top-level [`question_close`](questions.md#question-close) object, with the filing form
when there is one question. A real run writes nothing, returns exit 1 with code
`question_answer_required`, and flattens `question_close` into the error JSON. No option
skips it: [file the answer](questions.md#filing), [decline its
record](questions.md#declining), or cancel the question. See
[Closing a question](questions.md#closing).

Or answer it in the same draft. The answer is filed and the question finished in one
write:

```text
!sase_bob:pair
- answer:: Run the pair command on athena, then paste the code into settings.
- root:: dev
- Pairing is per device.
```

The result reports a top-level `question_filed` object. While something is missing,
`question_close.draft_edit` holds the bullets to add and the caret. The bullet
`- record:: no` [closes the question without a record](questions.md#draft-decline) and
reports `question_declined`; `decline_edit` holds the change that adds it. `capture-parse`
keeps mode `task_complete` and adds `record_field_key` and `record_field_value` spans; a
bullet that cannot be part of an answer is an `invalid_question_answer` diagnostic. The
bullets, the menus, and the edit are in
[Answering in a draft](questions.md#drafts). For the whole path from asking to closing,
see [Ask a question and keep the answer](guides/ask-a-question.md).

### Confirming #agent on tasks with TODOs {#confirming-agent-todos}

Putting `#agent` on a task that still has a [TODO](task-todos.md) asks first. The
check reads the notes as the whole draft would leave them, so it sees a new
task, `%o:agent` or a typed `#AGENT`, an expanded template tag, a tag added to a
stored task, a recipe written with the tag, and a marker that a later item or a
`%c` clip brings in. Moving a task that is already armed, or completing a
recurring one, does not ask. See [When Bob asks](task-todos.md#asks).

A dry run reports a top-level [`agent_todo`](task-todos.md#confirm) object and
writes nothing. A real run refuses unless `-A, --agent-todos DIGEST` equals its
digest. This is what `@work+ship %o:agent` prints without one:

```text
bob capture: this capture arms #agent on a task with 2 TODOs; finish them, or pass --agent-todos with the preview digest

⚠  Arm #agent with 2 TODOs?
      work.md · Ship it

      TODO: pick a host
      TODO(bryan): name it

      Arming keeps the TODOs in the task.

      Nothing was written.

      Confirm with: bob capture --agent-todos '3f0c5a9be1d7' --bob-dir '/home/me/bob' -- '@work+ship %o:agent'
```

| Code | Trigger |
| --- | --- |
| `agent_todo_confirmation_required` | The plan arms a task with a TODO and no digest was given |
| `agent_todo_confirmation_mismatch` | `--agent-todos` was given but stands for other tasks or TODOs |

Both return exit 1, write nothing, and flatten `agent_todo` into the error
JSON. The question comes last: every other refusal, such as the one for
[signed agents](agents.md), comes first and no digest skips it. When a draft also
[closes an email task](#confirming-email-task-closes), a real run asks about the
email first and about the TODOs once that digest is accepted, and each question's
`confirm` command holds only what you have been shown. A dry run shows both, so
both of its commands carry both digests.

`confirm` repeats the draft with its vault, choices, and stale-preview checks, and
leaves out `--dry-run`.

### Routing inbox tasks out

When a capture changes the checkbox of an existing task in `inbox.md` or a
direct area child of `inbox.md`, bob reports it so a client can ask where the
task should go. This comparison runs after the whole batch and successor
recovery have been planned. It includes completions and other status changes
caused indirectly by the batch. Edits to fields or children alone do not
count, with one exception: a task that the draft [tags `#agent`](#agent-homes) is a
candidate with `required: true`, because it has to leave the inbox. Other candidates
have no `required` key. A nested change reports its column-zero `#task` ancestor, since
that is the block a move carries. New tasks, `^prj` tasks, tasks in projects
under an inbox area, and untyped notes under an inbox are not candidates.

Detection vectors (`IR`) run against a sandbox vault:

| ID | Transition | Expected report |
| --- | --- | --- |
| IR1 | Link a Ready task in `mac_inbox.md` | One Ready → Next candidate |
| IR2 | Link an already-Next task and create a new inbox task in the same batch | Neither task is a candidate |
| IR3 | Link a task in the direct `gkeep_inbox.md` child | One candidate classified from its live parent |
| IR4 | Change a nested task, an id-less task, and a task to Done | Report the column-zero parent, stable id-less keys, and the completion |
| IR5 | Change a task in a project under `mac_inbox.md` | No inbox candidate |
| IR6 | Request a route choice with the hidden guard | Exit 1 with `inbox_route_choice_required`; notes stay byte-identical |
| IR7 | Require both pull-in and inbox-route choices | The pull-in refusal wins |
| IR8 | Build destinations with inboxes, nested notes, blocked `^prj`, projects, and excluded folders | Sorted task-move destinations with matching kind, status, parent, and blocked fields |
| IR9 | Resolve an inbox task with `-x` or `-X` | The row is omitted before route numbering and required-choice checks; an explicit keyed route answer for it is `offer_verdict_conflict` |
| IR10 | Tag a task in `mac_inbox.md` with `%o:agent` | One candidate with `required: true` and the same status before and after |

Apply vectors (`IRA`) answer the candidates with `-i/--inbox-route`:

| ID | Transition | Expected report |
| --- | --- | --- |
| IRA1 | Answer `1=health` for a linked Ready task | The task moves to the area with its Task Link repaired, `fresh` stamped, and `task_blocks`/`open_notes` following it |
| IRA2 | Dry-run and real-run the same answered capture | Identical JSON except for `dry_run` |
| IRA3 | Answer `1=health` for a completed task | The Done task moves home with no stamp |
| IRA4 | Answer an id-less recovered dependent by key | The task moves by exact line with `fresh` stamped and no `unblocked` marker |
| IRA5 | Answer a move whose block ID collides in the destination | The block is renamed and the rename is reported |
| IRA6 | Answer two candidates with two destinations in one bulk draft | Each task moves to its own destination |
| IRA7 | Answer `keep` and `N=` | Both keep the task; kept candidates satisfy the guard |
| IRA8 | Answer one candidate with two destinations | Exit 2; nothing is written |
| IRA9 | Answer an unknown candidate | Exit 2 with `inbox_route_stale` listing the current candidates; nothing is written |
| IRA10 | Answer an inbox destination | Exit 1 with `inbox_route_refused`; nothing is written |
| IRA11 | Answer a project without `## Tasks` | Exit 1 with the engine rule; nothing is written |
| IRA12 | Answer a Blocked `^prj` destination for a Next task | Exit 1 with the engine rule; nothing is written |
| IRA13 | Answer `--pull-in` picks and a route together | Both apply in one batch |
| IRA14 | Route a task a dependency touch tracks | Its `task_blocks` entry follows it and the engine mirror is repaired |
| IRA15 | Change a link-repaired file between planning and commit | The whole batch aborts with the `NoteChanged` failure; nothing is written |
| IRA16 | Answer `keep` or `N=` for a `required` candidate | Exit 1 with `inbox_route_refused`, in a dry run too; nothing is written |
| IRA17 | Answer `1=work` for a `required` candidate | The task moves, gets `#agent`, and is linked into today by its new path in one write |
| IRA18 | Leave a `required` candidate unanswered | A dry run succeeds; a real run exits 2 with `agent_home_required` |

Every successful capture JSON, including dry runs, carries `inbox_route`:

```json
"inbox_route": {
  "supported": true,
  "candidate_count": 1,
  "routed_count": 0,
  "kept_count": 0,
  "candidates": [{
    "key": "mac_inbox.md#^route-task",
    "n": 1,
    "note_path": "mac_inbox.md",
    "inbox": "mac_inbox",
    "block_id": "route-task",
    "line": 8,
    "text": "Prepare the handoff",
    "previous_status_symbol": " ",
    "previous_status_name": "Ready",
    "status_symbol": "*",
    "status_name": "Next",
    "answer": null,
    "outcome": "pending"
  }],
  "destinations": [{
    "relative_path": "areas/health.md",
    "route": "areas/health",
    "label": "health",
    "kind": "area",
    "status": null,
    "parent": null,
    "blocked": false
  }]
}
```

Candidates are numbered by note path and original line. A task with a block ID
uses `path#^id` as its key; an id-less task uses `path@<sha8>` and adds a
`~N` suffix when the display-text digest repeats in that note. Treat keys as
opaque. Candidate status symbols and names describe the task block that would
move. `block_id` is an empty string when the candidate has no block ID.

`destinations` is omitted when there are no candidates. It lists routable area
notes and `wip` or `waiting` projects, sorted by vault-relative path. Inbox
notes and notes under `done/`, `_templates/`, and `_conflicts/` are excluded.
Each row includes the resolved parent label when available and whether the
destination's `^prj` task is Blocked.

`bob capture` never opens a picker. Bob Mac Capture uses this report to ask,
then submits the selected route with the capture. Its hidden
`--require-inbox-route-choice` guard returns exit 1 with
`code: inbox_route_choice_required` and the same `inbox_route` payload when a
candidate has no answer; it writes nothing. The pull-in choice refusal runs
first, so clients resolve successor offers before inbox routes.

Answer candidates with repeatable `-i, --inbox-route ANSWER`:

- `<N|KEY>=<NOTE>` moves the candidate to `NOTE` (a stem or vault-relative
  path, resolved like `bob task move`'s `DEST`, and required to be in the
  destination set).
- `<N|KEY>=` keeps the candidate in its inbox.
- `keep` keeps every candidate not otherwise answered.

A `required` candidate cannot be kept: both answers fail for it with
`inbox_route_refused`.

Two different destinations for one candidate are a usage error (exit 2).
An answer naming an `N` or `KEY` that is not a current candidate fails with
exit 2 and `code: inbox_route_stale`, listing the current candidates exactly
as `-p` does for stale picks; it writes nothing. An answer whose destination
does not resolve or is refused fails with exit 1 and
`code: inbox_route_refused`, adding `refused` (`key`, `n`, `destination`,
`message`) beside `inbox_route`; it writes nothing. Conflicting answers,
stale answers, and refusals never write. Without the guard flag, unanswered
candidates stay where they are and the real run still succeeds with
`outcome: pending`. A `required` one is refused with
[`agent_home_required`](#agent-homes), and that error carries `inbox_route` too.

Answered moves run as a new stage inside capture planning: after every item,
the successor net post-pass, and candidate detection, and before the task
and Pomodoro block trackers finish. The capture acts first, then moves each
answered candidate through the `bob task move` engine (`--inbox-route` is
the only caller that moves closed selections or selects by exact line) in
one atomic batch: a full vault snapshot overlaid with the staged texts,
per-group move plans, the freshness stamp on each moved root line, and the
same link repair, collision renames, and preimage guard as any other batch
write. A moved open task is stamped `[fresh:: today]` like a Ctrl+Shift+M
move; a moved Done task is never stamped.

The move updates the batch outputs to their final, post-route text.
`answer` becomes `{"action": "move", "destination": "<relative_path>"}` or
`{"action": "keep"}`; `outcome` becomes `moved` or `kept`. A moved
candidate gains `moved` (`destination`, `line`, `block_id`,
`previous_block_id`, `fresh`, which is the stamped date or `null`). Once a
move is applied, `inbox_route` also carries `repaired_files` (`path`,
`link_count`, `dependency_token_count`), `renamed_block_ids` (`path`,
`old_block_id`, `new_block_id`), and `needs_reconcile`. A routed task's
`task_blocks` entry follows it to the destination path and its final lines
and block ID, and an `open_notes` entry that would land on a routed task
opens the destination at the moved line instead.

The human output prints one `inbox` row per pending candidate and a route
hint, one `kept  <text> · still in <inbox>` row per kept candidate, and one
`routed  <text>  <inbox> → <route>` row per moved candidate, with
`· ^old renamed ^new` and `· N links repaired` suffixes when they apply. In
dry-run output the rows say `would route`; ordinary previews never write.
The `run 'bob task reconcile' to reconcile Blocked state` hint prints when
`needs_reconcile` is true.

### Plan budget {#plan-budget-and-strict-mode}

When a batch changes today's Pomodoros section, the result carries a
top-level `plan_budget` with the before/after link meter (dry-run and
real runs use the same planner, so they agree). It is never per item,
and it is omitted when the ledger is unchanged. Types are listed,
never budgeted: new types never warn and never refuse:

```json
"plan_budget": {"status": "ok",
  "links": {"count": 8, "cap": 10, "over": false, "before": 7, "off_clock": 0},
  "added_themes": ["BOB"],
  "added_theme_refs": [{"key": "bob", "name": "BOB", "hue": "magenta",
    "hue_source": "hash"}]}
```

Off-clock links never grow the meter or warn: linking an off-clock task
leaves `count` unchanged and reports it in `links.off_clock`. The
link-cap warning fires only while the batch grows the on-clock meter
past its cap (`after > cap` and `after > before`). A capture that leaves an
over-cap plan alone stays quiet. Human output prints one meter line
after the result (`plan 8/10 links`) and
one `bob capture: warning: …` stderr line per fired warning; the
warnings never join the item `warnings` array. An invalid plan config
skips the budget and pushes one plain string into `warnings` instead.

`added_theme_refs` is ordered with `added_themes` and tints capture
destination pills. Human Task Link
destinations add a colored square before each known, non-exempt component
when stdout is a color terminal; `NO_COLOR` keeps the existing destination
text unchanged.

`code` appears on `pull_in_choice_required`
(§12.14 when `--require-pull-in-choice` is set, offers exist, and no
`--pull-in` was given), `nothing_to_pull_in`, and `pull_note_missing`;
every other capture failure omits it.

### Pomodoro type agreement

After every other planner runs, the batch agrees each open entry whose
direct child lines changed (capture unlink and drop, Ensure Next, link
into running, dependency drops, consumed links, cancel/complete pruning
and retirement, and every future writer). Entries map by header
identity, never by raw line number. Type inputs come from the planner's
staged files; when they are unavailable or incomplete the stage skips
and never blocks the gesture. Dry run and apply plan identical edits.

The result carries an additive top-level `type_agreement` array, omitted
when empty, with one row per renamed entry:

```json
"type_agreement": [{"line": 12, "before": "BUILD + FIX",
  "after": "BUILD", "added": [], "removed": ["fix"],
  "reason": "FIX has no link"}]
```

Human output prints one line per rename after the result
(`≈ renamed — BUILD + FIX → — BUILD (FIX has no link)`),
with `would rename` under `--dry-run`.

Every `pomodoro_link_destination` carries a `role` naming how the entry
was chosen: `current` (the running timed entry), `next_up` (implicitly
chosen and not running), `named` (an existing entry matched by `#NAME`),
or `created` (a new entry). Destinations Bob placed by type add a `type`
object `{theme, source, label}` with the task's effective type, the
cascade source, and the human label (`from dev`, `default type`); legacy
and named destinations omit it, and the `role` values are unchanged.
Destinations that gained a type on landing add a `merged` object
`{before, after, added}` with the pre-merge name, the merged name, and the
appended `ThemeRef` entries; consistent landings omit it. Destinations the
same run created carry no `merged` object: the task retypes instead, and
`task_theme` reports the Set/Clear. New
`<text> @route:id[#NAME]` Pomodoro-task captures report
`pomodoro_link_destination`, `pomodoro_name`, and `creates_pomodoro`
too, and human output names the landing spot: `→ into running GOALS
(0945-1015)`, `→ under GOALS (next up)`, `→ under GOALS (named)`, or
`→ new Pomodoro BOB`, each with ` · <label>` appended when Bob placed
by type and ` · merged T` appended when the landing merged.

### Starting the next Pomodoro

Capture a whole item `=`/`=<X>` to start today's next future Pomodoro now.
While an open MEET's event run occupies the start block (`[S, S + 5)`),
an unnamed start joins that meeting instead of the first future
placeholder; see [An unnamed start joins the meeting in
progress](#an-unnamed-start-joins-the-meeting-in-progress).

```bash
bob capture '='
bob capture '=3'
bob capture '=-2'
printf 'x\n\n=\n' | bob capture
```

Pomodoro sessions form a lifecycle, taught in this order:

| Item | Operator | Effect | Obsidian |
| --- | --- | --- | --- |
| `=` / `=<X>` | start / restart | Start the next future Pomodoro, or restart today's running Pomodoro with fresh `se<X>` timing (an uncounted `=` defaults to 25 minutes, then fits before the next event if needed; a typed length keeps its duration; MEET follows its [event run](#meet-starts-follow-the-calendar), buffers included). While an open MEET's event run occupies the start block, an unnamed start [joins that meeting](#an-unnamed-start-joins-the-meeting-in-progress). An override shows a warning before the write | `se<X>` + Tab inside `()` or on the running line |
| `=<X>#<pomodoro>` | start named / swap | Start that named Pomodoro (open match in place, completed match again, else created); while another session runs, swap in a different name, keeping its clock with an empty `<X>` or using fresh timing when `<X>` is given | `se<X>` + Tab inside `() — NAME` or on the running line after picking the name |
| `+[N]` / `-[N]` | resize | Move the running session's end N × 5 min later / earlier | `N\p` / `N\P` |
| `++[N]` / `--[N]` | shift | Move the running session's start and end N × 5 min later / earlier | `N\o` / `N\O` |
| `x` | close | Close the running session | Ctrl+Enter |
| `x=E[s][!][=X]` | record past | Record finished work ending at the next five-minute boundary (or at a timeline segment with `s`); `!` permits trimming a closed row's edge | — |

Mnemonic: "`=` starts now, `x` stops now, and `x=` records what already happened. `=name` starts that named session — or swaps it in."

Which clock the session is on — `[t::]` or `[off::]` — follows the
counted-links rule in [Which clock a session is on](#which-clock-a-session-is-on).

Recognition: let `t` be the item's first physical line trimmed of leading
and trailing whitespace (the token after a chain split; see
[Chaining session operators on one line](#chaining-session-operators-on-one-line)).
A start token is `=` followed by the longest run
matching the `se<X>` suffix grammar `[0-9]*([-+][0-9]*)?`. A token is bare when
its suffix is empty or contains no digit (`=`, `=-`, `=+`) and counted when its
suffix contains at least one digit (`=3`, `=-2`, `=+2`, `=3-`, `=3+`, `=2-1`,
`=2+1`, `=0`).
The whole-item close is recognized first, as a bare lowercase `x` token
(plain `x`, selection-shaped `x…`, or the `x#…` near miss), so a start token
never consumes a close. An exact start (`t` is exactly one start token and the item has
exactly one physical line) goes through the existing `se<X>` timing, so `=`
defaults to 25 minutes and can fit before the next event, `=3` is 15 minutes, `=-` is 25 minutes 5 minutes earlier,
`=+` is 25 minutes 5 minutes later, `=2-1` is 10 minutes 5 minutes earlier,
`=2+1` is 10 minutes 5 minutes later, `0` and leading zeros are valid,
`+0` and a suffix with two signs are refused, and an oversized value fails
before any write. A counted token
followed by anything else (`=3 more`, `=-2 @work`, `=3s:1`, `=2-1-`, `=3x`)
or an exact token with child lines fails as an invalid start, never a task.
A bare token followed by more text (`= foo`, `=- foo`, `=+ foo`, `=+ )`), bare
`x` lookalikes (`xx`, `xa`,
`X`, `X2`), and mid-body tokens (`Plan =3`, `Plan =bugs`, `Plan x`, `a=3`) stay ordinary
prose in the grammar and CLI; in Mac Capture's editor, typing `xx` gives `x!`. `=xx` and `=xa` are named starts now, not prose. In Mac Capture's editor, a named start beginning `xx`/`xs` must be typed uppercase (`=XS…`) or as `=#xs…`. The retired `==` spelling stays prose when followed by more text,
which protects Obsidian highlight syntax; a claimed `==` start token gets
the retirement error and teaches the matching `=` spelling.

Guards, checked in order on the staged daily note: a missing day file, a
missing `## Pomodoros` section, more than one open timed entry, and no future
Pomodoro (a later, separate bare `=` never creates an entry;
a same-capture `x =` or `x` then `=` after a last-entry close with nothing
carried materializes that skipped continuation as a childless headline and
starts it;
`=name` creates and starts a named session (see "Starting a named
Pomodoro"), and `^route:block-id=` starts a task's session). "Next future
Pomodoro" means the first entry
in document order that is open, a placeholder, and untimed — the same session
the `x` diagnostic names as "next up". If one open timed entry already
runs, a whole-item `=` restarts it as described in
[Overriding the running Pomodoro](#overriding-the-running-pomodoro); link
starts keep their separate refusal.

Selection, time, rewrite, and transaction mirror Obsidian's `se<X>` + Tab:
the `()` becomes the canonical `(**HHMM-HHMM** [t:: Nm])` range, preserving
checkbox, name, other bytes, children, CRLF, and a missing final newline,
then the entry moves to the current slot. No entry is created, no link is
added, and no task note is written. Later items see earlier staged edits and
dry-run computes without committing; any failure rolls the whole batch back.
A non-MEET start that newly runs past an open Event Task raises a
structured warning; see [Running into an event](#running-into-an-event).

Composable idioms: `x`, blank line, `=` switches sessions (or `x =` on one
line; the `x` closes before `=` plans, so no override warning appears);
`=`, blank line, `+2` starts then extends; `=`, blank line,
`^bob:ready` starts then links a
task into the now-running session. When the close was the last entry and
nothing carried, that same-capture start re-creates the closed session's
continuation as a childless headline and starts it. A later, separate bare
`=` refuses with today's "no future Pomodoro to start" message. A `@@` declaration never applies to start
items, and forced `--route`/`--section`/`--task`/`--task-ref`/
`--drawer`/`--clip` fail on them; `%`, `%s<N>`, and `%p<N>` after a
counted token are shape errors by construction.

The started session reports its queued Task Links (direct-child Task Links
of the started entry, resolved read-only). The lineup is numbered 1..N in
ledger order on the staged pre-image, so every whole-item start shows which
number a queued link holds: unversioned JSON kind `pomodoro_start` reports
`text` = the raw token, `task_line` = the started
ledger line, `placement: "started"`, and the existing `pomodoro_start`
object with `created_pomodoro: false` plus an additive `tasks` array where
each row carries its `index` (its lineup number). The
started session also appears in the batch-level `pomodoro_blocks` array;
see [Pomodoro blocks](#pomodoro-blocks).
Human output prints the started file, the session range and line, the
canonical ledger line, one numbered row per queued task, and `nothing queued`
when empty.

Quote `=` items in zsh, which expands a leading `=word` to a command path:
`bob capture '='`, `bob capture '=3'`, `bob capture '=-2'`.
Single-quote close tokens that contain `!`, `*`, or `~` (`bob capture 'x!1'`,
`bob capture 'x*'`).

#### MEET starts follow the calendar

A session named `MEET` (the type [Google Calendar sync](gcal.md) files meetings
under) takes its span from the Event Tasks in its lineup instead of the
25-minute default. The **event run** of a MEET is its earliest open Event Task
that has not ended, plus every following lineup Event Task that touches or
overlaps it (`next.buffered_start ≤ run.end`) and shares its clock verdict.
Every span here is what the event _occupies_: an Event Task's
`[buffer:: -30m +15m]` field (from a `-30 +15` [directive line](gcal.md#buffers)
in its Google description) widens the meeting by a lead-in and a lead-out,
so candidates end after the buffered end, runs sort and cluster by buffered
span, and the run's start and end are buffered. Bob computes
it on the staged daily note at the moment of the start, so a `~<K>` drop and
earlier items of the same draft already apply. Only plain same-note links
(`[[#^id]]`) to Event Tasks count; other links, done or cancelled Event Tasks,
and Event Tasks that already ended are skipped.

| Start | Span written | Clock key |
| --- | --- | --- |
| `=` or `=meet` (empty suffix) on a MEET, including an unnamed `=` that [joins the meeting in progress](#an-unnamed-start-joins-the-meeting-in-progress), or `=` restarting a running MEET | The run's real span, for example `(**1100-1200** [t:: 60m])` | `[off:: Nm]` when the run is off-clock |
| `=5meet`, `=3`, or any counted suffix | The explicit span | `[off:: Nm]` when the run is off-clock |
| Kept-ledger swap (`=meet` while another session runs) | The running session's span bytes | Dropped or restored to match the run |
| Link start (`@route:id#meet=`) | The written span | `[off:: Nm]` when the run is off-clock |
| Any non-MEET session, or a MEET with an empty run | Unchanged | Always written |

An event run is off-clock when every linked Event Task resolves off-clock:
`#off` (deprecated aliases `#offclock`, `#off-clock`, and `#untracked`) or
an inherited area/project clock policy (`offclock: true` or a matching
`offclock_types:` list), with `#on` and `offclock: false` as overrides. The session then writes `(**1200-1300** [off:: 60m])`, which
remains on the ledger and outside Worked metrics (see
[vault format](reference/vault-format.md)).
A worked event and an off-clock event never share a run, so lunch at
1200-1300 followed by a 1300-1330 standup starts an off-clock MEET; capture
`=` again after it closes to run the standup. Buffers inherit their event's
clock verdict and never bridge the two runs. A buffer widens the run without
moving the meeting: lunch at 1200-1300 with `[buffer:: -30m +15m]` starts at
1125 as `(**1130-1315** [off:: 105m])`, while the meeting span stays
1200-1300. A `+15` on a 1000-1030 standup bridges it to a 1045-1115 1:1,
because the standup occupies until 1045; while inside its lead-out, at 1035,
the standup's run still continues to 1045.

Two rules keep the ledger truthful:

- **Late joins never double count.** If today's latest closed session ends
  inside the run, the run's start moves to that end: with `BOB 1250-1310`
  closed and a `1300-1400` review, `=` at 1315 writes `1310-1400`. A closed
  session that took no time (`1315-1315`) does not count.
- **Early starts are real.** A run that starts after the next five-minute slot
  is written with its future start (`1300-1330` at 1250). A run more than 25
  minutes away raises the structured warning `pomodoro_event_run_later`:
  `MEET's next event, Lunch, starts at 1400 (2h 10m from now) · capture
  `=5meet` to start 25 minutes now`. The start still happens. The distance
  is measured to the run's buffered start, and a buffered first event names
  its buffer so the time makes sense: `MEET's next event, Lunch (1200-1300
  −30m), starts at 1130 (2h 10m from now) · …`.

Closing a session that has not started yet records a zero-length session at
its own start (the end never moves before the start) and warns that `x0`
resets it instead.

Capture JSON is unversioned and additive. `pomodoro_start.off_clock` is `true`
for an off-clock session and omitted otherwise; deprecated `tracked: false`
and `pomodoro_blocks[].tracked` remain for compatibility, while
`pomodoro_blocks[].off_clock` mirrors the new field. `pomodoro_start.clock_note`
is the vault-relative path of the shared inherited note when every counted
off-clock link resolved through one note's clock policy (`offclock:`
default or `offclock_types:` list), and is omitted otherwise. `pomodoro_start.event_run`
appears when a MEET
has a non-empty run:

```json
"event_run": {
  "time_range": "1200-1300", "start": "1200", "end": "1300",
  "off_clock": true, "untracked": true, "source": "calendar",
  "events": [{"index": 1, "title": "Lunch with Kelly",
              "time_range": "1200-1300", "line": 2,
              "block_id": "lunch", "off_clock": true, "untracked": true,
              "buffer": {"before_minutes": 30, "after_minutes": 15,
                         "time_range": "1130-1315"}}]
}
```

`time_range`, `start`, and `end` are the run's span after the late-join clamp,
and they are the buffered span: the span the session is written with. Each
event's own `time_range` stays the meeting span, and an event with a buffer
gains an additive `buffer` object (omitted when there is none):

```json
"events": [{"index": 1, "title": "Lunch with Kelly",
            "time_range": "1200-1300", "line": 2,
            "block_id": "lunch", "off_clock": true, "untracked": true,
            "buffer": {"before_minutes": 30, "after_minutes": 15,
                       "time_range": "1130-1315"}}]
```

`source` is `calendar` when the written session follows that span and
`explicit` when a counted suffix or a kept ledger set its own. Each event's
`index` is its lineup number on the pre-drop lineup, so a drop leaves gaps. Human
output appends the same facts: `MEET 1200-1300 (60m · off-clock) at line 7 ·
from your calendar: Lunch with Kelly`; when `clock_note` names one note the
duration reads `60m · off-clock via love`; a buffered event adds its meeting
span and buffer, `from your calendar: Lunch with Kelly (1200-1300 −30m +15m)`.
Obsidian's `se<X>` + Tab mirrors the rule through the shared
[`meet_event_run` vectors](https://github.com/bobs-org/bob-cli/blob/master/tests/fixtures/meet_event_run/vectors.json).

#### An unnamed start joins the meeting in progress

An unnamed whole-item start (`=`, `=3`, `=-2`, `=+2`, `=~2`, and the `=` after `x`
in an `x =` chain) that finds no running session prefers an open untimed
MEET whose event run overlaps the **start block**. `S` is the start minute
the typed start would write: now minus `5·earlier` plus `5·later`, rounded up to 5 minutes,
on today's unwrapped timeline. The start block is `[S, S + 5)`. A MEET
qualifies when its event run (buffered, the same run `=meet` follows)
satisfies `run.start < S + 5` and `run.end > S`. Several qualifying MEETs
take the earliest run start, then ledger line. After that, the drop plan,
the start rewrite, and the calendar span rule are the same as `=meet`: an
empty suffix writes the run's span (late-join clamp included); a counted
suffix keeps its explicit span and takes the run's clock key. When no MEET
qualifies, the first future placeholder starts as before. Named starts
(`=build`) always start what they name; a bare `=` while a session runs
still restarts that session.

Worked examples, with Swings! at 0800-0815 `#off` in MEET's lineup and
a closed BUILD ending at 0800:

- At 08:04 (`S` = 0805) `=` writes `(**0800-0815** [off:: 15m]) — MEET`.
- At 07:57 (`S` = 0800) the start block is the event's first block, so MEET
  starts at 0800.
- At 07:54 (`S` = 0755) MEET does not qualify. BUILD starts 0755-0820, and
  `pomodoro_runs_past_event` fires as before.
- At 08:12 (`S` = 0815) the run ends at `S`. MEET does not qualify, and
  BUILD starts with no warning.

#### A MEET close carries later meetings to the end

When a timed close of a session named MEET creates its continuation (the new
`- [ ] () — MEET` placeholder plus every carried line), that block goes
**after the block of the last open Pomodoro below the closed entry**, so
other planned work comes first. With no open entry below the closed entry,
the placeholder goes directly below the closed entry, exactly as before.
Only the position moves: the placeholder bytes, every carried line, the
closed entry's rewrite, Work Log writes, clock stamping, and embed
retirement are unchanged.

The anchor is the last entry the ledger scan reports as open below the
closed entry. Its block runs from its headline through its nested children
(keeping interior blank lines) up to, but not including, the trailing blank
lines — the same range the successor closing anchor uses. The continuation
lands after that block, before any trailing blank lines, hand-ordered
completed entries, or section text that follows. Open entries above the
closed entry never anchor: the continuation never moves above the session
it continues. The name test is the same one that keeps `MEET` whole
elsewhere: the continuation name, whitespace-collapsed and lowercased,
equals `meet`. Non-MEET closes keep today's slot directly below the
closed entry's sub-bullet range.

Worked example: closing a running `(**0800-0815** [off:: 15m]) — MEET`
that links an ended Swings! (0800-0815) and a later Lincoln Park
(1900-2000), with `() — BUILD` and `() — PLAN` placeholders below:

```markdown
- [x] (**0800-0815** [off:: 15m]) — MEET
- [ ] () — BUILD
  - [[dev#^build]]
- [ ] () — PLAN
- [ ] () — MEET
  - [[#^lincoln]]
```

This is safe because an unnamed start still joins the meeting in progress:
a bare `=` after the close starts the first future placeholder (BUILD
above), unless the carried MEET's event run occupies the start block —
back to back, a 0815-0830 meeting carried by a close at 08:15 makes `x =`
start the bottom MEET at 0815-0830. Successor offers are unchanged except
in position: a picked successor joins the continuation wherever it now
sits, else the first open same-name entry after the closed one, else a new
placeholder directly below the closed entry. That last placeholder holds
follow-up work, not later meetings, so it stays where it is.

In Obsidian, Ctrl+Enter places the MEET continuation the same way and moves
the cursor to the first open Pomodoro below the closed entry.

`pomodoro_close.next_pomodoro.placed_last` is `true` when the close moved
the block below at least one open entry (omitted otherwise), and the human
`next:` line appends ` · placed last` after the carry count: `next: MEET
(created) at line 12 · carries 1 link · placed last`.

#### Dropping queued Task Links as a session starts

Write a trailing `~<K>` drop list on a whole-item start to start lean:
`=~2` starts the next session without queued Task Link 2. One-card
mnemonic: **`~` drops** — `x~2` drops task 2 from the session you stop,
`=~2` drops task 2 from the session you start, using the numbers the start
lineup shows.

`<K>` is comma-separated task numbers, each at least 1, with no whitespace,
in any order; JSON reports the list sorted ascending. The drop part always
comes last: after `<X>`, and after `#name` when present. A named start's
name part ends at the first ASCII whitespace or `~`. Any start token with a
drop part claims its item, near misses included; a bare `=` followed by
separate text (`= ~2`, `= foo`) stays prose. Link and task starts
(`^route:id=<X>`, `@route:id=<X>`) do not take a drop part.

The lineup is the started entry's direct-child Task Links in ledger order,
numbered 1..N on the staged pre-image (after earlier batch items and chain
tokens have run). Every whole-item start reports these numbers, including a
plain `=`. A named start that creates its session has an empty lineup, so
any drop list fails before insertion.

Each dropped Task Link bullet is removed together with its nested child
lines (which belong to that link in a session about to start — unlike a
close, which keeps notes as history). No task note is written and no lane
changes: a dropped task keeps its status. Dry-run computes
without writing, and any failure rolls the whole batch back.

JSON kind `pomodoro_start` is unversioned: `text` is the raw token,
`pomodoro_start.drop` is the typed list (omitted when empty),
`pomodoro_start.tasks[]` are the rows still queued (each with `index`),
and `pomodoro_start.dropped[]` are the removed rows (with `index`,
the pre-image `ledger_line`, and `nested_lines`, omitted when 0).
Human output numbers the queued rows, prints dropped rows inline (`dropped
2 [[T]] · stays Next · +1 nested line`), follows with a dim `Dropped <K>`
summary, and prints `nothing queued` when nothing is left.

Worked example (`BOB_NOW=2026-09-30 09:42:00`, TAB indentation;
`^capture-stop`, `^web-capture`, and `^axe-restart` are `[*]`):

```markdown
## Pomodoros

- [x] (**0830-0855** [t:: 25m]) — PLAN
  - 🍅 [[bob#^capture-stop]]
- [ ] () — CAPTURE
  - [[bob#^capture-stop]]
  - [[bob#^web-capture]]
    - remember the URL parser
  - [[sase#^axe-restart]]
- [ ] () — SASE
```

`bob capture '='` numbers the lineup 1 `^capture-stop`, 2 `^web-capture`, 3
`^axe-restart`. `bob capture '=~2'` writes:

```markdown
## Pomodoros

- [x] (**0830-0855** [t:: 25m]) — PLAN
  - 🍅 [[bob#^capture-stop]]
- [ ] (**0945-1010** [t:: 25m]) — CAPTURE
  - [[bob#^capture-stop]]
  - [[sase#^axe-restart]]
- [ ] () — SASE
```

(`bob.md` and `sase.md` are untouched.)

### Starting a named Pomodoro

Capture a whole item `=name` to start one named Pomodoro now. When
`types:` is configured, creating a new named session (including "again"
from a completed name, and quoted literals) requires every `+` component
to be a configured type; selecting an already-open name still works:

```bash
bob capture '=bugs'
bob capture '=3bugs'
bob capture 'x =bugs'
```

Starting an open `MEET` placeholder (`=meet`) follows the session's
[event run](#meet-starts-follow-the-calendar) when the suffix is empty; a
created MEET has an empty lineup and keeps the 25-minute default.

A named start can put timing before or after a bare name: `=3bugs` and
`=bugs3` both start BUGS for 15 minutes. A bare name starts with an ASCII
letter, contains no `-`, does not end in an ASCII digit or `+`, and is not
close-shaped. Bare selectors use the Pomodoro selector bytes except `-`;
the maximal trailing run of digits and `+` is timing, so `=fix2+` starts
FIX for 10 minutes, five minutes later, and `=bugs+2` starts BUGS 10 minutes
later, while `=bob+decks` and `=bob+2fa` stay names. A leading timing can
also include an earlier or later offset, as in `=-2bugs` or `=+2bugs`.
Use `#` only when a bare spelling cannot express the name:
`=3#deep-work`, `=#2fa`, `=#x`, `=#x2`, and names that end in `+`
(`=#c++`, `=3#c++`, `=+#c++`). A doubled trailing `+` (`=c++`, `=fix++`)
is refused with a three-way hint. Timing for a `#` name goes before `#`;
`@` is retired as a timing separator. To spell a name with
spaces exactly, quote it after `#`:
`=#"DEEP WORK"` (or `=#“DEEP WORK”` with curly quotes) names `DEEP WORK`
verbatim, matched by key equality instead of the whole-slug/else-prefix
rule, so `SASE V18` and `SASE-V18` stay distinct and `=#"BOB"` creates `BOB`
even with `BOB BUILD` open. A quoted literal still refuses to mint a name
that is not composed of configured types. Bob always emits straight quotes; `\"` and `\\`
are the only escapes inside the quotes. The token runs through the closing
quote, and a literal without its closing quote (`=#"DEEP`) is an incomplete
editing state, never a mistake. The bare `=name` spelling never takes quotes:
`="BOB"` is ordinary prose. Every `#name` position takes the literal —
named starts, link suffixes (`@route:id#"…"`, `^route:id#"…"`),
project-note bullets, and close positions — so one rule holds everywhere
(`#"NAME"` type literals follow the same quoting rule; see
`### Typing tasks with #<type>`). A named start claims its item and is never
prose: an exact token (the item's only text, on exactly one physical line)
starts the session, and anything else is a precise error. Unchanged: `=`
without a name, every close form, `= #foo` and `= bugs` (a bare `=` with prose stays prose),
mid-body tokens (`Plan =bugs` stays prose; put any word before it to capture a task that must begin with `=word`, and use a child bullet for a Work Log entry that must end in `=word`), doubled `==` (which keeps protecting Obsidian highlights), and the link forms
(`^route:id#name=<X>` keep their `#name=<X>` order alongside the new `=name` suffix). `x#…` is a claimed
close near miss with a teaching error; it used to be prose.

Resolution runs against the staged daily note, so chains and batches see
earlier edits. Open entries match first (whole slug, else prefix), then
completed ones the same way:

| Match | Effect |
| --- | --- |
| Open untimed placeholder | Starts in place: the `()` becomes the canonical range and the entry, with its child block, moves to the current slot; `created_pomodoro: false` |
| Completed entry ("again") | A new session is created with that entry's canonical name and started; history is never modified; `created_pomodoro: true` |
| No match | A new session is created with the selector's canonical name and started; `created_pomodoro: true` |

Creation inserts the placeholder after the last completed entry's block,
otherwise before the first entry, otherwise at the section start — the same
placement the named link start uses — and the subsequent move is then a
no-op. An invalid name fails before anything is written, and when the name
is only a near miss of an open entry the capture still succeeds but pushes
a `did you mean …?` warning naming the open entry. A created entry reports
`tasks: []`; a started open entry reports its direct-child Task Links
through the existing queued lineup, exactly like an unnamed start, with
the same `tasks[].index` numbering.

Guards, checked in order: a missing day file (the message still names the
canonicalized selector), a missing `## Pomodoros` section, name resolution,
then more than one open timed entry. With exactly one timed entry, a different
named target swaps in behind the same override warning as `=`. A counted
start naming the running Pomodoro restarts it with the requested timing;
an empty suffix naming that same session is refused because it would not
change which session runs:

```text
`=capture` names CAPTURE, which is already running (0920-0945, line 5): restart it with `=` or `=<X>`, close it with `x`, or name another Pomodoro to swap in
```

When a running session must stay untouched, Bob Mac Capture passes the hidden
`--refuse-override` guard until the warning has appeared in its preview. A
matched open entry that is not an untimed placeholder or the running target
fails with the existing selected-Pomodoro wording instead of starting.

With `BOB_NOW=2026-07-10 09:02:00` and a ledger holding completed `PLAN`,
open `BUGS` (with `[[sase#^deep-fix]]`), open `DEEP WORK` (with
`[[bob#^outline]]` and `[[bob#^draft]]`), and an open unnamed entry:

| Item | Result |
| --- | --- |
| `=#deep-work` | `DEEP WORK` becomes `(**0905-0930** [t:: 25m])` and moves ahead of `BUGS`; queued: `^outline`, `^draft` |
| `=deep` | Identical (prefix match) |
| `=3bugs` | `BUGS` becomes `(**0905-0920** [t:: 15m])` and stays in place |
| `=bugs3` | Identical to `=3bugs` |
| `=plan` | A new `PLAN` session is created and started (the old `PLAN` is completed history) |
| `=#"DEEP WORK"` | `DEEP WORK` starts exactly as spelled, by key equality rather than slug or prefix |
| `=#"BOB"` with `BOB BUILD` open | A new `BOB` session is created and started instead of selecting `BOB BUILD` |

The bytes contract matches the unnamed start: checkbox, name, children,
CRLF, and a missing final newline are preserved. Dry-run computes the same
result without writing, and any failure rolls the whole batch back. JSON
kind `pomodoro_start` is unversioned, with `text` = the raw token,
`task_line`, `placement: "started"`, the existing `pomodoro_start` object
plus `pomodoro_name`, `created_pomodoro`, and the additive `tasks` array.
The started session also appears in the batch-level `pomodoro_blocks`
array; see [Pomodoro blocks](#pomodoro-blocks).
A non-MEET named start that newly runs past an open Event Task raises a
structured warning; see [Running into an event](#running-into-an-event).
Human output prints `started` (dry-run: `would start`), the session name,
range, and line with ` (created)` when the entry was created, the canonical
ledger line, one numbered row per queued task, and `nothing queued` when
empty. A `@@` declaration never applies to named starts, and forced
`--route` /
`--section` / `--task` / `--task-ref` / `--drawer` / `--clip` fail on
them with the existing start error. Quote named starts in zsh like every
other `=` item: zsh's `EQUALS` expansion rewrites a word that starts with `=`, so `bob capture =focus` fails unquoted. Always single-quote (`bob capture '=bugs'`, `bob capture 'x =bugs'`, `bob capture '=#"DEEP WORK"'`).

### Splitting a merged Pomodoro

Capture a whole-item `=/` token to split a merged Pomodoro by type. The token is `=/` plus an optional bare base plus `#type` selectors (`#name` or `#"Literal"`):

```bash
bob capture '=/'
bob capture '=/build'
bob capture '=/build#fix'
bob capture '=/#fix'
```

`=/` splits the current Pomodoro (running, else the next planned a bare `=` would start); all merged-in types split. `=/build` splits the open merged Pomodoro whose base matches build; all merged-in types split. `=/build#fix[#read]` splits only the listed types (target must have three or more types); `=/#fix` does the same on the current Pomodoro. With exactly two types the split type is implicit, so an explicit `#type` is refused with `split_type_not_needed` (write `=/` or `=/build`).

Inputs are the target entry (an open merged Pomodoro) and the split set (non-empty, a subset of the merged-in types). Each top-level child whose body is exactly a Task Link (`[[T]]`, `[[T]]#`, `![[T]]`, `![[T]]#`, including same-note `[[#^id]]`) moves with its whole subtree to its type's new entry; prose, notes, mentions, and every other link stay. The source keeps its checkbox, timespan, and position; new entries are untimed `- [ ] () — T` directly below the source block, in source-name order, even when a type has no links. Guards (closed history, MEET, single-type, base, unknown, repeated, two-type explicit) each produce a precise teaching refusal with stable codes (`split_not_merged`, `split_base_type`, `split_type_unknown`, `split_type_repeated`, `split_type_not_needed`, `split_meet`, `split_target_missing`). A missing explicit base never falls back to current, and closed entries never participate.

The bytes contract matches the start family: checkbox, timespan, position, separators, indentation, nested content, and neighboring sections are preserved. If the source is the running session, its key is restamped from the remaining links; a mixed lineup warns `pomodoro_clock_mixed`. Dry-run computes the same result without writing, and any failure rolls the whole batch back. Unversioned JSON kind `pomodoro_split` reports `pomodoro_split: {path, entry_line, before, after, base, created: [{type, line, name, moved_links}], stayed_links}` and `pomodoro_blocks` refs for the source and every created entry (including zero-link entries). Human output prints `split BEFORE → AFTER · path line N` plus `↓ TYPE new Pomodoro · N links` rows (`no links` when empty).

### Merging Pomodoros

Capture a whole-item `=*` token to merge planned Pomodoros into a source. Each `#` names one Pomodoro to absorb. Without a `#`, `=*` absorbs exactly one: the next planned Pomodoro below its source. The token is `=*` plus an optional source plus `#dest` selectors (`#name` or `#"Literal"`):

```bash
bob capture '=*#fix'
bob capture '=*build#fix'
bob capture '=*build#fix#read'
bob capture '=*'
bob capture '=*build'
```

`=*#fix` merges the planned FIX Pomodoro into the current Pomodoro (the one running, else the next planned Pomodoro). `=*build#fix` merges planned FIX into the open BUILD entry. Several `#dest` selectors append in typed order. A bare `=*` or `=*build` finds the first open, untimed, named Pomodoro below its source, passing completed, timed, running, unnamed, and MEET entries. It never wraps to entries above the source and absorbs only one entry per token. Repeating `=*` grows a session one planned entry at a time. If only MEET entries or unnamed placeholders remain below the source, the `merge_next_missing` error explains that MEET never merges when applicable. A trailing `#` still opens the destination picker and needs a name. Digit and marker forms (`=*1`, `=*!2`, `=**`) stay retired-close teaching errors. Link suffixes `^bob:stop=*` stay retired aliases (`=x*`). `==*` keeps its "not a close" error.

Each named dest must be an untimed planned entry other than the source. Children of each dest append under the source; a dest Task Link whose trimmed line already sits as a top-level child of the source (including a child moved from an earlier dest) is dropped with its entire subtree. The source keeps its checkbox, timespan, and ledger order; dest entries are removed. The survivor's name joins the source's components, then each dest's components in selected order, keeping the first spelling of each distinct component (`BUILD + FIX + READ`). Guards (timed dest, MEET, same Pomodoro, dest already part of the source, repeated dest, missing target) each produce a precise teaching refusal with stable codes (`merge_timed_pomodoro`, `merge_meet`, `merge_same_pomodoro`, `merge_already_part`, `merge_dest_repeated`, `merge_target_missing`, `merge_next_missing`). A timed dest teaches the swap (`=*fix#build` when FIX is running).

Moved child subtrees keep their nested content and adopt the surviving Pomodoro's child indentation; duplicate subtrees are removed as described above. If the source is the running session, its key is restamped from the merged links; a mixed lineup warns `pomodoro_clock_mixed`. Dry-run computes the same result without writing, and any failure rolls the whole batch back. Unversioned JSON kind `pomodoro_merge` reports `pomodoro_merge: {path, entry_line, before, after, source_role, explicit?, absorbed: [{name, role, from_line, moved_lines, dropped_duplicates}]}`. `source_role` is `current`, `next_up`, or `named`; each absorbed row is `named` or `next`. When an implied choice can be spelled without changing the selected entries, `explicit` gives the equivalent fully named token. `pomodoro_blocks` includes refs for the survivor and every removed dest. Human output prints the merge detail and, when a choice was implied, a `same as =*plan#fix · current PLAN, next FIX` line listing the implied source and destinations. Fully named merges keep their existing output.

### Overriding the running Pomodoro

A whole-item `=` / `=<X>` restarts the single running session with fresh
`se<X>` timing. A whole-item `=name` starts or swaps in the named
session. The warning appears in the preview before the write, so the person
can see which running session will be replaced. Link starts such as
`@route:id=<X>` and `^route:id=<X>` keep their existing refusal while a
session is running; only a whole-item start overrides.

```bash
bob capture '='
bob capture '=3'
bob capture '=-2'
bob capture '=bugs'
bob capture '=3bugs'
```

For a restart, `=` defaults to 25 minutes and fits before the next event when
needed; `=3` is 15 minutes, `=-2` is 25 minutes with a 10-minute earlier
offset, and `=+2` is 25 minutes with a 10-minute later offset; a MEET restart with an empty suffix re-derives
its [event run](#meet-starts-follow-the-calendar) instead. The running session stays the same; Bob
replaces its parenthesized time ledger and moves it to the current slot. A
trailing `~<K>` drops Task Links from the session that remains running,
numbered from the start lineup. Restarting is allowed even when the running
session is overdue or has notes; starts and overrides are never
refused.

The dry-run warning is printed ahead of the result. With the worked example
below, Bob prints these exact lines:

```text
⚠ overrides the running CAPTURE 0920-0945 · capture `x =` to close it first
CAPTURE 0920-0945 → 0935-1000 (25m) at line 5
```

A swap names the target in its close-first draft:

```text
⚠ overrides the running CAPTURE 0920-0945 · capture `x =bugs` to close it first
```

When the session is overdue, the warning says so:

```text
⚠ overrides CAPTURE 0920-0945, still open past its end · capture `x =` to close it first
```

For an unnamed running session with Task Links, the warning, the swap
demoted line, and the `--refuse-override` error name its derived homes
chip after the range:

```text
⚠ overrides the running session 0920-0945 ○ sase · capture `x =` to close it first
session 0920-0945 ○ sase → first future at line 7 · keeps 2 Task Links
```

An unlinked unnamed session prints exactly as before.

A named start resolves an open whole-slug match first, then a prefix match;
a completed match starts again with that name, and no match creates it. When
a different session is running, `=bugs` swaps `BUGS` in and hands it the
running session's ledger byte-for-byte (`ledger: "kept"`); `=3bugs` swaps
it in with fresh 15-minute timing. `=5bugs` explicitly swaps in with fresh
25-minute timing. The old session returns intact to the first future slot,
including its links and notes. Drops apply to the session that ends up
running. A swap follows the same warning and guard as a restart.

Naming the running session with an empty suffix is refused because it would
not change which session runs. Add timing to restart it, or choose another
name to swap in. For example, Bob reports:

```text
`=capture` names CAPTURE, which is already running (0920-0945, line 5): restart it with `=` or `=<X>`, close it with `x`, or name another Pomodoro to swap in
```

With exactly one open timed entry, the `pomodoro_start.override` object is
present on the `pomodoro_start` result. Its `action` is `restart` or `swap`;
`ledger` is `fresh` for a restart or a timed swap, and `kept` for an empty-
`<X>` swap. `previous` describes the running session before the write;
`pomodoro_name` is omitted for an unnamed session. `overdue` is omitted when
false and `true` once the current time reaches the session end. `close_first`
is the draft that would close the running session first. An unnamed session
also carries the derived R9 `homes` object (forecast) on `previous` and, for
a swap, on `demoted`; named sessions do no resolution and omit it:

```json
"override": {
  "action": "restart",
  "ledger": "fresh",
  "previous": {"pomodoro_name": "CAPTURE", "pomodoro_line": 5,
               "start": "0920", "end": "0945", "duration_minutes": 25,
               "time_range": "0920-0945"},
  "close_first": "x ="
}
```

An overdue session adds `"overdue": true` to `previous`. A swap adds
`demoted`, describing the old session in its first-future position, and
uses the matching close draft:

```json
"override": {
  "action": "swap",
  "ledger": "kept",
  "previous": {"pomodoro_name": "CAPTURE", "pomodoro_line": 5,
               "start": "0920", "end": "0945", "duration_minutes": 25,
               "time_range": "0920-0945"},
  "demoted": {"pomodoro_name": "CAPTURE", "pomodoro_line": 7,
              "entry_line": "- [ ] () — CAPTURE", "task_links": 2,
              "has_notes": false},
  "close_first": "x =bugs"
}
```

A plain start with nothing running has no `override` object. The result's
existing `pomodoro_start` fields describe the session now running; the
batch-level `pomodoro_blocks` reports it with role `started` and a swapped-
out session with role `reset`.

Bob Mac Capture passes hidden `--refuse-override` when the on-screen preview
for the current draft has not shown an override warning. If the state changes
before submit, Bob refuses with `code: pomodoro_override_refused`; the client
shows a fresh preview and requires another Return. This guards the warning
seen before a commit without adding a confirmation step. For an unnamed
running session with Task Links the refusal names the derived chip after the
range (`would restart the running session (0920-0945 ○ sase) and
--refuse-override is set`); named and unlinked sessions read as before.

Worked example (`BOB_NOW=2026-10-09 09:32:00`, TAB indentation):

```markdown
## Pomodoros

- [x] (**0830-0855** [t:: 25m]) — PLAN
  - 🍅 [[bob#^capture-stop]]
- [ ] (**0920-0945** [t:: 25m]) — CAPTURE
  - [[bob#^capture-stop]]
  - [[bob#^web-capture]]
- [ ] () — SASE
- [ ] () — BUGS
  - [[sase#^fix-flaky]]
```

| Item | Result |
| --- | --- |
| `=` | CAPTURE becomes `(**0935-1000** [t:: 25m])` in place |
| `=3` | CAPTURE becomes `(**0935-0950** [t:: 15m])` in place |
| `=-2` | CAPTURE becomes `(**0925-0950** [t:: 25m])` in place |
| `=+` | CAPTURE becomes `(**0940-1005** [t:: 25m])` in place |
| `=3+1` | CAPTURE becomes `(**0940-0955** [t:: 15m])` in place |
| `=~2` | CAPTURE restarts at `0935-1000` without `[[bob#^web-capture]]` |
| `=bugs` | BUGS takes over `(**0920-0945** [t:: 25m])` and moves under PLAN; CAPTURE becomes `- [ ] () — CAPTURE` right after BUGS, both links intact; SASE follows |
| `=3bugs` | Same layout, BUGS is `(**0935-0950** [t:: 15m])` |
| `=plan` | A new PLAN session ("again") takes over `0920-0945`; CAPTURE first future |
| `=capture` | Refused: CAPTURE is already running; restart it with `=` or `=<X>`, close it with `x`, or name another Pomodoro to swap in |
| `=3capture` | Identical to `=3` (a restart) |
| `=capture+` | Identical to `=+` (a restart) |
| `=bugs+` | Same layout as `=bugs`, BUGS is `(**0940-1005** [t:: 25m])` |
| `=bugs +2` | Swap, then BUGS extends to `0920-0955` |

`=bugs` writes:

```markdown
## Pomodoros

- [x] (**0830-0855** [t:: 25m]) — PLAN
  - 🍅 [[bob#^capture-stop]]
- [ ] (**0920-0945** [t:: 25m]) — BUGS
  - [[sase#^fix-flaky]]
- [ ] () — CAPTURE
  - [[bob#^capture-stop]]
  - [[bob#^web-capture]]
- [ ] () — SASE
```

A swap resolves the name against the pre-image, applies `~<K>` to the
incoming session's lineup, then demotes the running session. Demoting clears
the running ledger to `()` and moves the whole block before the earliest
other open untimed placeholder, so the old session is first future. The
headline suffix and every child byte stay intact, including Task Links,
struck links, nested details, and stand-alone notes. There is no note gate,
history row, task-note write, or Work Log. For an empty `<X>`, the incoming
session receives the previous ledger bytes verbatim, including range-local
annotations; for a non-empty `<X>`, it receives fresh timing. A note-free
restart leaves the day file byte-identical to `x0 =<X>`; a kept-ledger swap
matches `x0 =name` except that the target receives the old running ledger.

A kept-ledger swap still restamps `[t::]` / `[off::]` from the incoming
session's counted Task Links: see
[Which clock a session is on](#which-clock-a-session-is-on).

### Which clock a session is on

A session is **off-clock** when the Task Links it keeps, **K**, are
non-empty and every one of them resolves off-clock. First match on the
task wins: a standalone `#on` (even beside an off spelling, with warning
`clock_tag_conflict`); else `#off` or a deprecated alias (`#offclock`,
`#off-clock`, `#untracked`); else the nearest area or project note on the
task's root walk that declares a clock policy — a non-empty
`offclock_types:` list decides whatever the note's `offclock:` says (off-clock
iff the task's effective type key is listed), otherwise the nearest
`offclock: true|false`; else on-clock. An invalid nearer value stays
on-clock and raises `note_offclock_invalid` naming the key.
When a note declares `offclock_types:`, membership uses the task's effective
type key: its own type field, then the reading type or nearest note type
default, then `plan.default_type`. The list does not depend on the configured
`types:` catalog.
Anything else stays on the work clock: an unlinked session, a mixed
lineup, or a link that does not resolve. Mixed never splits per link —
one on-clock or unresolved neighbour keeps the whole session on the
clock. Off-clock rows write `[off:: Nm]`; worked rows write `[t:: Nm]`.

**K** is the counted lineup the write is looking at:

| Write | What counts |
| --- | --- |
| Start of a `MEET` with a non-empty [event run](#meet-starts-follow-the-calendar) | The run's events. Later lineup events are queue and do not mix the run. |
| Any other start (plain, named, created, restart, kept-ledger swap, link start) | The started entry's counted Task Links, resolved against the staged vault. Same-note Event Tasks read the note being rewritten. |
| Landing retype during a start or running-lineup add | Recompute after the type field is written, from the staged post-retype Task Links. A started `MEET` still follows its event run. |
| Close | The links the closed row keeps after by-the-clock classification and the selection. Deferred and dropped lines are gone; a worked link that is also carried still counts. The key switches even when remaining time is under five minutes and the span does not retime. |
| Running lineup edit (`^route:id`, a new-task link, `~K` on a start, merge `=*`, split `=/`, capture blocked-link consumption) | The running entry's counted Task Links after the add, move, or drop, so the Now card stays honest. Open rows never count toward stats. |
| Naming a timed open entry, or a `#type` relocation that renames or moves its running entry | Recompute from its counted Task Links after the linked tasks are retyped, even when the child lines stay the same. |
| Other task type, root, or note-default changes | Keep the current key; close re-stamps it from the links the row keeps. |

Four edges:

| Lineup | Clock | Notice |
| --- | --- | --- |
| No counted Task Links | Worked | None |
| Every kept link is off-clock (`#off`, an alias, inherited `offclock: true`, or a matching `offclock_types:` list) | Off-clock | None; human copy adds `via love` when every link inherited from the same note |
| At least one off-clock link and one on-clock task (including a love task mixed with a job task) | Worked | `pomodoro_clock_mixed` |
| At least one off-clock link and one unresolved link | Worked | `pomodoro_clock_mixed` |

The mixed notice is a structured warning, including in `--dry-run`:

`◌ LUNCH stays on the clock: it also links Fix the parser`

`◌ LUNCH stays on the clock: [[bob#^gone]] does not resolve`

A nested or glued token (`#offclock/nested`, `lunch#untracked`) is not a
standalone tag, so that task stays on the clock. An `#off` "Walk the
dog" start writes `(**0905-0930** [off:: 25m])`. An untagged love task whose
area has `offclock: true` writes the same key, and human output names the
source: `(25m · off-clock via love)`. Capture JSON reports
`pomodoro_start.off_clock` / `pomodoro_close.off_clock` as `true` for an
off-clock session and omits the field otherwise; `pomodoro_blocks[].off_clock`
mirrors it. Additive `clock_note` is the vault-relative path of that shared
inherited note when the via rule applies, and is omitted otherwise.

### Adjusting the current Pomodoro

Capture a whole item `+[N]` or `-[N]` to adjust today's current timed
Pomodoro by N five-minute units:

```bash
bob capture +5
bob capture -- -2
bob capture +
printf '+5\n\nCall bank @Cash+\n' | bob capture
```

`+5` extends by 25 minutes and `-2` shortens by 10 minutes. The count is
optional and defaults to 1, so a bare `+` or `-` is one unit rather than an
incomplete state. The item must contain only the signed count (or share its
line only with other session operators; see
[Chaining session operators on one line](#chaining-session-operators-on-one-line)):
trimmed text
matching `^[+-][0-9]*$` with a positive magnitude. Leading/trailing
whitespace is fine. `+0`/`-0` fail, and oversized magnitudes fail checked
parsing/arithmetic before any write. If a valid signed-count token starts an
item but has extra text, a marker, or a child line, the item fails as an
invalid adjustment instead of creating a task; `Plan +5` stays ordinary
prose.

The adjustment selects exactly one open timed, column-zero entry in today's
`## Pomodoros` section. Missing/unreadable day file or section, no open
timed entry, multiple open timed entries, or an unparseable target range
fail without writing. The start stays fixed; `new_duration =
max(0, old_duration + signed_units * 5)` with checked arithmetic and
`new_end = (start + new_duration) modulo 24 hours`. Only that ledger line is
rewritten with the same clock key it already had: a worked row stays
`(**HHMM-HHMM** [t:: Nm])`, an off-clock row stays `(**HHMM-HHMM** [off:: Nm])`,
preserving its checkbox, name, non-duration metadata, child bullets,
newline style, and surrounding bytes. Subtraction clamps at zero and reports both requested
units and actual applied minutes when clamping changes the delta.

A `@@route` declaration still routes ordinary items in the same draft but
never turns `+5` into a task or changes its destination. Forced
destination/task/section and clipboard options (`--route`, `--section`,
`--task`, `--task-ref`, `--drawer`, `--clip`, `%`, `%s<N>`, `%p<N>`)
are rejected on adjustment items with a specific error. Later items observe
earlier staged edits to the same daily file through `CaptureBatchPlanner`,
so a `+5` after a session-start item can adjust the session created earlier
in the draft; dry-run computes the same result without committing, and a
later invalid item rolls back all earlier staged changes. The same holds on
one line: `+2 x` extends then closes atomically.

Capture JSON is unversioned and reports a
distinct `pomodoro_adjust` kind with an additive `pomodoro_adjust` object
(direction/requested units, actual delta minutes, before/after
start/end/duration, resolved line/name, rendered new range). The adjusted
session also appears in the batch-level `pomodoro_blocks` array; see
[Pomodoro blocks](#pomodoro-blocks). Human output
names what changed and where; dry-run says what would change. `+N` that
newly runs past an open Event Task raises a structured warning; `-N` never
does. See [Running into an event](#running-into-an-event).

### Shifting the current Pomodoro

Capture a whole item `++[N]` or `--[N]` to shift today's running timed
Pomodoro N five-minute units later or earlier, keeping its duration:

```bash
bob capture ++3
bob capture -- --2
bob capture --1
printf -- '--2\n\n+\n' | bob capture
```

One sign moves the end; two signs move the whole session. `++3` translates
both endpoints 15 minutes later and `--2` translates both 10 minutes
earlier, exactly like Obsidian's `3\o` / `2\O` with the running Pomodoro
selected. The count is optional and defaults to 1, so `++` and `--` move one
unit. The item must contain only the operator (or share its line only with
other session operators; see
[Chaining session operators on one line](#chaining-session-operators-on-one-line)):
trimmed text matching
`^(\+\+|--)[0-9]*$` with a positive magnitude. Leading/trailing whitespace
is fine. `++0`/`--0` fail ("move nothing"), oversized magnitudes fail
checked parsing/arithmetic before any write, and a counted token with extra
text, a marker, or a child line (`++3 more`, `++3@work`, `--2 %s1`) fails as
an invalid shift instead of creating a task. A bare sign run followed by
more text (`-- aside`, `++ plan`), a run longer than two or mixed (`+++`,
`---`, `+-`), and mid-body tokens (`Plan ++3`, `C++`) stay ordinary prose.

Target selection mirrors the adjustment: exactly one open timed,
column-zero entry in today's `## Pomodoros` section. Both endpoints
translate modulo 24 hours (`new_start = (start + delta) mod 1440`,
`new_end = (end + delta) mod 1440`), so shifts wrap across midnight and
never clamp; a `++288` wraps a full day. There is no overlap check against
neighbouring entries. Only that ledger line is rewritten, keeping its
clock key: a worked row stays `(**HHMM-HHMM** [t:: Nm])` and an
off-clock row stays `(**HHMM-HHMM** [off:: Nm])`, preserving its checkbox, name,
non-duration metadata, child bullets, newline style, and surrounding bytes.
A `@@route` declaration never applies to shift items, and forced
destination/task/section and clipboard options (`--route`, `--section`,
`--task`, `--task-ref`, `--drawer`, `--clip`, `%`, `%s<N>`, `%p<N>`)
are rejected on shift items with a specific error. Later items observe
earlier staged edits, dry-run computes without committing, and any failure
rolls the whole batch back, so `--2` then `+` in one draft composes (or
`--2 +` on one line).

The shell sees a leading `-` as a flag: spell an earlier shift as
`bob capture -- --2`, or `bob capture --1` for one unit. A bare `--` stays
the end-of-options marker and carries no text; pipe the draft
(`printf -- '--\n' | bob capture`) when that reads better.

Capture JSON is unversioned and reports a
distinct `pomodoro_shift` kind with an additive `pomodoro_shift` object
(direction, requested units, signed delta minutes, before/after
start/end/duration, resolved line/name, rendered new range). The shifted
session also appears in the batch-level `pomodoro_blocks` array; see
[Pomodoro blocks](#pomodoro-blocks). Human output
names what shifted and where (`shifted 2026/20260928.md`, `FOCUS 0900-0925
to 0915-0940 (25m), 15m later at line 5`); dry-run says what would shift.
`++N`/`--N` that newly run past an open Event Task raise a structured
warning; see [Running into an event](#running-into-an-event).

### A start you did not size fits before the next event

When a fresh start has no duration digits, Bob uses the next open Event Task
as its end if the default 25 minutes would run into that event. Type a length
to keep it: `=` fits, while `=5` runs the full 25 minutes and keeps the
run-past warning. Offsets still apply before the fit is calculated, and the
result keeps the same five-minute clock rounding and `[t::]` or `[off::]`
key it would otherwise use.

| Fits when length is omitted | Keeps the full default or does not fit |
| --- | --- |
| `=`, `=-`, `=+`, `=-2`, `=+2`, `=~2` | Counted lengths such as `=5`, `=3`, `=2-1`, and `=fix5` |
| Named starts such as `=fix`, `=#deep-work`, and `=fix+2` | MEET starts, which follow their event run |
| Fresh restarts and fresh-timing swaps | Kept-ledger swaps, which reuse the running span |
| Task and link starts such as `@route:id=` | `x=` past records and duration adjustments |

The fit uses the earliest open event not already in that session's lineup.
Unbuffered events fit at their meeting start; buffered events fit at the
buffered start. If a start falls inside the lead-in or lead-out, no fit target
is available and the ordinary run-past warning remains. A fitted start ends
at the target, so it does not also report `event_conflict`. A mid-meeting
start can still report `event_in_progress` for a different event.

| Draft | Result |
| --- | --- |
| `=` at 11:50 before Standup at 12:00 | `1150-1200` (10m); `=5` keeps `1150-1215` and warns |
| `=+` at 07:50 before an 08:00 event | `0755-0800` (5m); the full-length spelling is `=5+1` |
| `=-2` at 11:52 before Standup at 12:00 | `1145-1200` (15m); the full-length spelling is `=5-2` |
| `=` at 11:10 before Lunch's 11:30 lead-in | `1110-1130` (20m), ending at the buffered start |

The JSON fit is additive and appears only when Bob changes the default length.
Its `event` uses the `event_in_progress.event` shape, with an optional
`buffer`; it omits the deprecated `untracked` key. A fitted start omits
`event_conflict`:

```json
"default_fit": {
  "default_minutes": 25,
  "minutes": 10,
  "full": "=5",
  "event": {"title": "Standup", "time_range": "1200-1230", "line": 2,
            "off_clock": false}
}
```

Bob emits the structured warning `pomodoro_fits_before_event` and this calm
line under the session in human output:

```text
⇥ BOB 1150-1200 fits before Standup (1200-1230) · 10m, not 25m · =5 for the full 25m
```

The companion Obsidian ledger-tools `se<X>` + Tab start follows the same rule
and shared `meet_event_run` vectors; type `se5` to keep the full 25 minutes.

### Running into an event

Counted starts, extending (`+N`), and shifting (`++N`/`--N`) a **non-MEET**
session warn when their new span newly conflicts with an open Event Task on
today's note. An uncounted fresh start first fits its default length before
the next event; it warns with `pomodoro_runs_past_event` only when no positive
fit exists. Warnings never block the write. `-N` and closes never warn.

An open Event Task conflicts with a new span `[S, E)` when it overlaps the
event's _occupied_ span (the meeting plus its `[buffer::]` lead-in and
lead-out) and the meeting is not already in progress at `S` (`start < S <
end`). Starting at the meeting start, or inside a lead-in or lead-out, is
that conflict. A start-family write whose written start is strictly inside
an open Event Task's meeting span raises a separate structured warning
`pomodoro_starts_during_event` (JSON `pomodoro_start.event_in_progress`):
the meeting you walked into stays open after a timed close, and a non-MEET
session that starts there is named. A conflict is new when the previous
span did not conflict (a fresh start has no previous span); mid-meeting
does not apply that "only new" rule, so a restart of a running BUILD
mid-meeting warns too. With a buffer the run-past warning covers running
into a lead-in, starting inside a lead-in and running into the meeting,
starting inside a lead-out, and running through the whole event. Both
warnings can fire for one start only when they name different events.
Events already in that session's own lineup are skipped. Done (`[x]`)
and cancelled (`[-]`) rows never warn. Off-clock Event Tasks, whether tagged
`#off` (or a deprecated alias) or inheriting an area/project clock policy,
warn like any other open Event Task. MEET sessions never raise
`pomodoro_starts_during_event`.

MEET sessions are exempt: their span follows the [event
run](#meet-starts-follow-the-calendar), so running through those events is
the point.

Bob emits one structured warning `pomodoro_runs_past_event` naming the
earliest conflicting event (by buffered start), the overlap in minutes
(the new span against the occupied span), `and N more` when later events
also newly conflict, and a fit draft: the largest same-operator count that
ends at or before the event's occupied start (`=2`, `=bugs2`, `=2-1`, `+K`,
`++K`, `--K`). A fit is offered only when `S` is before that start, so
starting inside a lead-in has none, and when no positive count fits it is
omitted. `--K` instead keeps the session inside the meeting, so it measures
from the meeting start. Chains warn per item and only for new conflicts, so
`= +2` fits the start first and warns if the explicit `+2` then runs into an event.

The message names where the overlap sits. When it lies wholly inside one
buffer it says so, with that buffer's size; when it runs into the meeting the
event carries its whole buffer after the meeting span:

```text
⚠ BOB 1110-1135 runs 5m into Lunch's −30m buffer (1200-1300) · =4 ends at 1130
⚠ BOB 1110-1215 runs 45m into Lunch (1200-1300 −30m) · =4 ends at 1130
⚠ BOB 1305-1330 runs 10m into Lunch's +15m buffer (1200-1300)
⚠ BOB 1150-1215 runs 15m into Standup (1200-1230) · =2 ends at 1200
```

The last line is an event without a buffer: its message is unchanged.

Capture JSON is unversioned; these fields are additive.
`pomodoro_start`, `pomodoro_adjust`, and
`pomodoro_shift` gain `event_conflict` when a warning fires:

```json
"event_conflict": {
  "event": {
    "title": "Standup", "time_range": "1200-1230",
    "line": 2, "off_clock": false, "untracked": false
  },
  "overlap_minutes": 15, "fit": "=2"
}
```

`more` is omitted when 0; `fit` is omitted when no positive count fits.
An event with a buffer adds two additive keys. `event.buffer` is
`{"before_minutes": 30, "after_minutes": 15, "time_range": "1130-1315"}`
(`time_range` is the buffered span; `event.time_range` stays the meeting
span), and `event_conflict.buffer_part` is `before` or `after` when the
overlap lies wholly inside one buffer. Both are omitted when they do not
apply, so unbuffered payloads are byte-identical.

A mid-meeting start adds `pomodoro_start.event_in_progress` when
`pomodoro_starts_during_event` fires. The message is
`⚠ BUILD 0805-0830 starts during Swings! (0800-0815)`; a buffered event
uses the same `event_with_buffer_label` as the run-past warning
(`Lunch (1200-1300 −30m +15m)`), and ` and N more` appends when later
meetings also contain `S`. The name falls back to `session`.

```json
"event_in_progress": {
  "event": {"title": "Swings!", "time_range": "0800-0815", "line": 27,
            "off_clock": true},
  "more": 1
}
```

`event` is the earliest qualifying event by meeting start, then line.
`time_range` is the meeting span. `buffer` (`EventBufferJson`) is present
only when the event has one. `more` is omitted when 0. This object does
not carry the deprecated `untracked` key.

`--dry-run` reports the
same warning and object without writing. Human output:

`⚠ BOB 1150-1215 runs 15m into Standup (1200-1230) · =2 ends at 1200`

### Closing the running Pomodoro

Capture a whole item `x` (lowercase `x` only) to close today's running
timed Pomodoro:

```bash
bob capture 'x'
bob capture 'x2'
bob capture 'x1!2'
bob capture 'x0'
bob capture '^bob:capture-stop=x'
bob capture '^bob:capture-stop=x!1'
printf -- '-2\n\nx\n' | bob capture
printf 'x\n\n=\n' | bob capture
```

Single-quote tokens that contain `!`, `*`, or `~`: shells glob `*` and
history-expand `!`. A bare `x` needs no `=`-word quoting.

#### Closing at a size

Glue one or two digits before the `x` (`2x`, `2x!2`, `2x0`) to close the
running session at exactly that many five-minute blocks from its start:

```bash
bob capture '2x'
bob capture '2x!2'
bob capture '2x wired the lexer'
bob capture '@bob:capture-stop=2x!1'
```

The number before `x` is the number of blocks Bob records, or Bob tells you
why not. Time goes before `x`; task numbers go after it. The prefix is never
a task selection: `2x` defers exactly what `x` defers, `2x!2` selects exactly
what `x!2` selects, and `2x0` closes while deferring every plain link (never
a reset). `02x` is valid (2 blocks, matching `=03` and `x=03`); after `x`,
the text must already be close-shaped. On a 25-minute session, `2x!2` writes
the same span and the same task outcomes as `-3 x!2`, but in one gesture and
with honest clocks: Work Log entries stamp at `C`, the earlier of the sized
end and now (so the `2x` @ 09:08 round-up stamps at wall time 09:08, not at
the 09:10 sized end).

Unlike `x`, a sized close may lengthen the session, and it never records time
that has not happened. Let the running session be `[S, E)`, `T` be now's
minute of day, and `N ∈ 1..=99`. Let `e = T − S` normalized into (−720, 720]
exactly the way `close_timing` normalizes `remaining`, and `m = 5N`:

| Condition | Result |
| --- | --- |
| The running row's time range does not parse | Refused with `pomodoro_close_size_unparseable`; plain `x` keeps its "left as written" warning, but a sized close cannot honor its number, so it refuses |
| The session has not started (`e < 0`) | Refused with `pomodoro_close_size_not_started` |
| The size has not elapsed (`m − e ≥ 5`) | Refused with `pomodoro_close_size_not_elapsed`; this allows exactly the five-minute round-up plain `x` already makes, and the message names the largest size that fits (`fits = ⌈e / 5⌉` blocks, 0 when `e = 0`) |
| Otherwise | Stage `E′ = (S + m) mod 1440` in the session's own clock key (`[t::]` or `[off::]`), and close at `C = now − max(e − m, 0)` minutes (seconds zeroed) — that is, `C = min(S + m, now)` — so the date stays right across midnight |

At `C`, `close_timing` sees `remaining = E′ − C ∈ [0, 5)`, so it never trims
again and never reports an overrun. Every refusal writes nothing: the whole
capture batch rolls back, and `--dry-run` previews the refusal before Return.

| Draft on `0900-0925` @ now | Result |
| --- | --- |
| `2x` @ 09:50 (closing late) | `0900-0910`, closed at 09:10 |
| `2x` @ 09:08 (inside the round-up) | `0900-0910`, closed at 09:08 |
| `7x` @ 09:50 (claiming an overrun) | `0900-0935`, closed at 09:35 |
| `5x` @ 09:40 | `0900-0925`, closed at 09:25, no `ran 15m over` |
| `2x` @ 09:03 | Refused: `1x` fits |
| `20x` @ 09:50 (typo for `2x`) | Refused: `10x` fits |
| `2x` on a non-grid `0902-0925` @ 09:30 | `0902-0912` (`-3 x` would give 8m) |
| `2x` on a MEET starting 13:00 @ 12:50 | Refused: not started; `x0` resets it |

Each refusal names the token, the fact, and one fix: a self-contained first
line, then the fix indented two spaces.

```text
error: `7x` asks for 35m, but BUILD has run 12m since 0900; nothing was written
  `3x` closes at 0915 · `x` closes now
error: `1x` asks for 5m, but BUILD started at 0900 and has run 0m; nothing was written
  `x0` resets it
error: `2x` cannot size MEET: it starts at 1300 and has not begun; nothing was written
  `x0` resets it
error: `2x` needs BUILD's time range, but it could not be parsed; nothing was written
  fix the range, or close with `x`
```

JSON errors carry the `code` above plus a top-level `close_size` member
(the internal `CaptureError.extra` map is flattened into the JSON object;
the wire format keeps `close_size` at the top level, not under `extra`)
(`{"raw":"7","blocks":7,"minutes":35,"elapsed_minutes":12,"fits_blocks":3}`;
`elapsed_minutes`/`fits_blocks` are omitted when not computed). The closed
caption reads from the sized span: shrink prints
`0900-0925 → 0900-0910 (10m · 2x, −15m)`, lengthen prints
`0900-0925 → 0900-0935 (35m · 7x, +10m)`, an equal size prints
`0900-0925 (25m · 5x)`, and an off-clock close prints
`0900-0925 → 0900-0910 (10m · off-clock · 2x, −15m)` — never a
`(ran Nm over)` line. When a human-output batch holds a `±k` adjust item
immediately followed by an unsized whole-item close of the same Pomodoro line
that kept the adjusted span at a size of 1–99 whole blocks, one dim line
follows the close block: `tip: 2x!2 closes at 10m in one step` (the close's
selection after its `x`, without Work Log text). Never in JSON, never for
shifts, link closes, or sized closes.

Hint: "Before `x`: 5-minute blocks · after `x`: task numbers". Mnemonic:
"`=` starts now, `x` stops now, `Nx` stops at N blocks, `x=` records what
already happened."

#### Closing a session that has not started

A MEET written with its event run's future start has not begun when `x` runs
before that start. The close never moves the end before the start: it records
a zero-length session (`1300-1300`, `0m`) and warns ``capture `x0` to reset it
instead``. After the start, `x` shortens by whole five-minute units as always.
Closing restamps the clock key from the Task Links the closed row keeps
(see [Which clock a session is on](#which-clock-a-session-is-on)), even when
the remaining time is under five minutes and the span itself does not
retime. Human output names the clock: `(60m · off-clock)`, or
`(60m · off-clock via love)` when every counted off-clock link inherited
from the same note.

#### Event Task links close by the clock

On a timed close, a plain Task Link to an Event Task in this daily note's
`## Events` section uses the event span and the session's start **S** and
close time **C**. A hand-written Event Task follows the same rule. A sized
close classifies at its sized end `C`, not at wall time. Task Links
to ordinary tasks or to Event Tasks in another note keep their existing
close behavior.

| Event class | Clock test | Default close outcome |
| --- | --- | --- |
| `ended_inside` | end ≤ C and end > S | Complete `[x]`, counted |
| `running` | start < C < end | In Progress, carried |
| `not_started` | start ≥ C | Deferred, carried, not counted or started |
| `ended_before` | end ≤ S | Deferred, carried, not counted or started |

An explicitly listed Event Task keeps the outcome you selected. The `!` and
`*` wildcards do not select a `not_started` Event Task; it stays deferred.
Wildcards otherwise keep their normal meaning. Unlisted Event Tasks keep the
clock defaults above even in explicit mode: for example, an unlisted running
meeting stays In Progress during `x!2~3`, and an ended-inside meeting
completes. Ordinary Task Links use the explicit-mode defer rule. Embedded
links and authored `#` deferrals also keep their current meaning.

The clock test uses the bare meeting span, never the buffered one: a MEET
closed at 1300 completes the 1200-1300 lunch even though its `+15` buffer runs
to 1315, and a `-30` lead-in never starts a meeting early. Widening the close
would carry a finished meeting through its travel time. (The
[shared close vectors](https://github.com/bobs-org/bob-cli/blob/master/tests/fixtures/event_task_close/vectors.json)
pin this.)

JSON adds `pomodoro_close.task_links[].clock` for Event Task links, with
`class` and the original `span` (for example
`{"class":"ended_inside","span":"0800-0830"}`). It is included even
when an explicit selection wins. Human output adds one dim caption: `ended
08:30`, `running until 11:00`, `starts 14:00`, or
`ended 07:30 · before this session`.

#### Close names follow the work

A close names the session it ends after the work actually done, and the session
it carries after the work still planned. This is the
[close-names rule](task-types.md#merged-pomodoros) (R6), which applies to any
named entry — single-type sessions may settle too. Every form of the close
agrees: whole-item `x`, `^route:id=x…`, and `<text> @route:id=x…`.

Each numbered Task Link has the type its task had _before_ the close (a task
this close completes still counts as its type) and its outcome. **Worked**
links are in progress, parked, or complete; **carried** links are in progress
or deferred.

- **The closed session settles.** The completed entry keeps its labels
  plus exactly the worked types: type components some worked link has
  stay, in the running name's order and spelling, and worked types the
  name does not hold append in link order in catalog spelling. A `— FIX`
  session that worked only BUILD closes as `— BUILD`; drift worked into
  `BUILD + FIX` closes as the drift type. When nothing typed was worked,
  or only untyped links were, the name is unchanged.
- **The carried session sheds, then agrees.** When the close _creates_ the
  next entry, it drops each type that had a link in the running entry and
  has no carried link. Finishing the last FIX task of `BUILD + FIX` leaves
  `BUILD`; a FIX link that was parked or dropped sheds FIX too. If that
  would drop every type, the base stays. The shed name then agrees over
  the continuation's carried children the way reconcile would, so the
  continuation is a fixed point of the agreement rule.
- **Nothing else renames.** Untyped entries, `MEET`, the
  `x0` reset, and a close that continues into an existing later entry keep
  their names.

`pomodoro_close.closed_name` is the completed entry's name after the close
(equal to `pomodoro_name` when nothing settles), present when the entry is
named. `pomodoro_close.next_pomodoro.name` is the continuation's name after
shedding and agreement, and `next_pomodoro.shed` lists the dropped types as
`ThemeRef` objects, omitted when none were shed. Successor links are named,
found, and reused through the continuation's name, so a later open entry
named `BUILD` is the destination after `BUILD + FIX` sheds FIX.

Human output settles the headline and says where the session came from,
`closed FIX 0920-0940 (20m) · from BUILD + FIX · 2026/20260928.md line 5`, and
names the shed types on the next line,
`next: BUILD (created) at line 7 · carries 1 link · shed FIX`.

#### Retired close spellings

Whole-item `=x…` and `=!…`, plus digit and marker `=*` forms (`=*1`,
`=*!2`, `=**`), are claimed teaching errors. They write nothing. Each
message names the typed token and the exact bare-`x` rewrite. Bare, letter,
`#`, and quote `=*` forms merge instead (see [Merging Pomodoros](#merging-pomodoros)).
Link and task suffixes keep `=x…`; only the short `=*` / `=!` aliases on
those suffixes retire, rewriting to `=x*` / `=x!`.

| You typed | Error |
| --- | --- |
| `=x` | `` `=x` is retired: close the running Pomodoro with a bare `x`, without the `=`; write `x` `` |
| `=X` | `` `=X` is retired: close the running Pomodoro with a bare `x`, without the `=`; write `x` `` |
| `=x2!1` | `` `=x2!1` is retired: close the running Pomodoro with a bare `x`, without the `=`; write `x2!1` `` |
| `=x wired the lexer` | `` `=x` is retired: close the running Pomodoro with a bare `x`, without the `=`; write `x wired the lexer` `` |
| `=x#bugs` | `` `=x#bugs` is retired: close the running Pomodoro with a bare `x`, without the `=`; write `x =bugs` `` |
| `=*1` | `` `=*1` is retired: close the running Pomodoro with a bare `x`, without the `=`; write `x*1` `` |
| `=*!2` | `` `=*!2` is retired: close the running Pomodoro with a bare `x`, without the `=`; write `x*!2` `` |
| `=!` | `` `=!` is retired: close the running Pomodoro with a bare `x`, without the `=`; write `x!` `` |
| `=!2` | `` `=!2` is retired: close the running Pomodoro with a bare `x`, without the `=`; write `x!2` `` |
| `=x =` | The `=x` token fails on its own range: `` `=x` is retired: close the running Pomodoro with a bare `x`, without the `=`; write `x` ``; the trailing `=` still parses as a start |
| `^bob:stop=*` | `` `=*` is retired: a link or task close spells the `x`; write `=x*` `` |
| `@r:id=!2` | `` `=!2` is retired: a link or task close spells the `x`; write `=x!2` `` |
| `==x` | `` `==x` is not a close: close the running Pomodoro with `x` `` |
| `==X1` | `` `==X1` is not a close: close the running Pomodoro with `x1` `` |
| `==*` | `` `==*` is not a close: close the running Pomodoro with `x*` `` |
| `==!2` | `` `==!2` is not a close: close the running Pomodoro with `x!2` `` |

Mid-body `Plan =x` stays ordinary prose. `=xx` and `=xa` are named starts in the grammar and CLI; in Mac Capture's editor, typing `xx` on a link-close suffix gives `=x!`, so a named start beginning `xx`/`xs` must be typed uppercase (`=XS…`) or as `=#xs…`. Capitalizing the
first letter (`X post about the launch`, `X11 forwarding`, `X *job:cleanup`)
is the escape for a task that must start with the word `x`.

This ports Obsidian's Ctrl+Enter Pomodoro completion (task-status-cycler's
`completeActivePomodoroTask`), not the Ctrl+Shift+Enter task-level pause:
the ledger ends up byte-identical to Obsidian's completion except for the
auto-decrement below, the deliberate atomicity divergences, and the
intentional capture-only `x0` reset exception (a note-free `x0` resets to
first future instead of completing; Obsidian completion remains separate). The
promise now includes [close names](#close-names-follow-the-work); the Task
Status Cycler adopts the same settling and agreement in the Bob Plugins
`obsidian-close-names` change, so until that ships the two differ by name only. A session
closed before its planned end is shortened to the stop time
(`BOB_NOW=2026-09-28 09:37:00` closing `0920-0950` writes `0920-0940 [t::
20m]`): `remaining = end − now` normalized into (−720, 720] minutes, and
when `remaining ≥ 5`, `units = floor(remaining / 5)`,
`new_duration = max(0, duration − 5·units)`,
`new_end = (start + new_duration) mod 1440`, rewritten in the same
clock key `+N`/`-N` writes: worked rows keep `[t:: Nm]`, off-clock rows
keep `[off:: Nm]`. Otherwise the range bytes
are untouched; plain `x` never extends a session (write `Nx` to close at a
stated size, longer or shorter — see [Closing at a size](#closing-at-a-size)),
and an overrun is reported
(`ran 7m over`). Closed at `09:49` or later, `0920-0950` stays unchanged.

The close's child lines are Work Log bullets, and one entry may sit on the
close line itself (or it shares its line only with other session operators;
see
[Chaining session operators on one line](#chaining-session-operators-on-one-line)
and [Logging work while closing](#logging-work-while-closing));
`xx`, `xa`, `x.`, `x-ray`, `xylophone`, capitalized `X…`, and mid-body
`Plan x` stay ordinary prose in the grammar and CLI, as does mid-body
`Plan =x` and `Plan =bugs`. In Mac Capture's editor, typing `xx` gives
`x!`.
Capitalizing the first letter is the escape for a task that must start with
the word `x`. `x more` logs the inline entry `more` to task 1, `x86 build`
claims task 86, and `x *job:cleanup` is refused as a Pomodoro-operator
relationship. (`==x` is a claimed near miss teaching the `x` close, never
prose.) A bare
`=` is now a whole-item start, not an incomplete state. When no session is
running but a future Pomodoro exists, the close diagnostic names it with a
`(start it with `=`)` hint. `@route:block-id=x…` and
`^route:block-id=x…` first put that existing task into the running session
(Ready/Blocked become Next; the Task Link moves or is appended into the
session's sub-bullet range) then close it; `<text>
@route:block-id=x…` creates the new Next task in the running session then
closes it. When the §13.5 link guard finds the existing-task target Blocked,
§13.5.1 drops its own prerequisites first when every safety gate passes, then
the ordinary link-and-close path runs. Otherwise the status stays as-is (a
Blocked task never rises on a history link) while the link still lands under
the closing entry as history; the open prerequisites rise and the result
reports `link_guard` with `drop_refused` when an own dependency reason kept
the prerequisites. Whole-item `x#name` fails (`` `x` always closes the running Pomodoro; remove `#name`, or write `x =name` to close it and then start that Pomodoro; `=name` swaps it in without closing the running session ``). Link `#name=x` fails (`` `=x` always closes the running Pomodoro; remove `#name` (drop `=x` to link under a named Pomodoro instead) ``). So do `%s<N>`/`%p<N>`, project-note `@` forms, and forced flags on a whole-item close. A `@@` declaration never applies to
close items.

Sub-bullet classification (after stripping 🍅 markers): fenced lines stay
untouched notes; `![[…#^id]]` embeds are closed recursively — except Depends-On
lines, which are never tree-closed, so closing a dependent never closes its
prerequisites — and retired to `~~[[…]]~~`; a body that is exactly one plain block link plus `#` is
deferred (removed from the session, carried without the `#`, target not
started); a body that is exactly one plain block link is worked-on (kept, one
`🍅 `, carried, startable: `[ ]`/`[*]` → `[/]`, stamping `[fresh:: TODAY]` in
the same write; a task that is already `[/]` keeps its line and is
[confirmed for the day](freshness.md#today-links)); a line mixing a link with other text
is a mention: kept as history in the closed entry, never marked, never carried,
never started; everything else stays as an uncarried note. Completing
a task (`!` selection → `[x]`) never stamps.
Carried lines (worked-on then deferred, in source order, at original
indentation) move into a new `- [ ] ()` (or `- [ ] () — NAME`) placeholder
inserted after the session's sub-bullet range, created iff something is
carried. When nothing carries and no later entry follows, `next_pomodoro` is
`null` and Bob leaves no empty placeholder. A same-capture bare start
(`x =`, or `x` then `=`) materializes that skipped continuation as a
childless headline and starts it. A later, separate bare `=` refuses with
today's "no future Pomodoro to start" message. Unnamed `x=` after a
last-entry `x` in the same capture refuses with
`no future Pomodoro to record; name one`. The one exception is a MEET close that carries later
meetings with an open Pomodoro below: its continuation goes last, after
the last open Pomodoro block (see [A MEET close carries later meetings to
the end](#a-meet-close-carries-later-meetings-to-the-end)). Direct-child qualifying links with descendants write stamped
Work Log entries under a `🛠️ **WORK LOG**` marker (newest on top) or append
one after the task's child block. All entries from the close use one stamp
from its write-time `now`; the day-file date remains the completion date.
Notes stay in the ledger (copied, not moved). Close-time recovery plus
successor **offers** run on every close
that completes tasks, per
[task-dependencies.md §12](task-dependencies.md#12-successor-offers)
and [§12.15](task-dependencies.md#1215-keep-moving-offers-leaf-projects):
picked successors go into the same-name continuation, created when
needed, and count as carried. Without `--pull-in`, capture recovers and
reports numbered offers (`not_selected`). The continuation rule is the
same-name entry search in §12.3: the created continuation first, else
the first open same-name entry after the closed one, else a new
placeholder at the continuation position. Completed-reference
retirement **outside** the session still stays with reconcile.

Diagnostics (all write nothing): a missing day file, a missing Pomodoros
section, no open timed entry (`` no running Pomodoro to close ``, plus
``; next up is NAME at line N`` when an open placeholder exists), several
open timed entries, and an unparseable-range warning that still closes
without decrementing. The start guards now append ``(close it with `x`)``.

Unversioned capture JSON reports kind `"pomodoro_close"` (link and
task forms keep their kind) with an additive `pomodoro_close` object
(timing, per-target transitions, carried links, notes, next session). A
whole-item `x` close also reports the closed session — and the next
session it names — in the batch-level `pomodoro_blocks` array; see
[Pomodoro blocks](#pomodoro-blocks).
Field notes:

- `pomodoro_close.off_clock` is `true` for an off-clock session and omitted
  otherwise; the closed row's `[t::]` / `[off::]` key follows
  [Which clock a session is on](#which-clock-a-session-is-on). Additive
  `pomodoro_close.clock_note` is the vault-relative path of the shared
  inherited note when the via rule applies, and is omitted otherwise.
- `pomodoro_close.raw` is the typed token exactly as typed: the bare token
  (`x`, `x1*2!3~4`) for whole-item closes, and the `=`-prefixed suffix
  (`=x!1`) for link and task closes.
- `pomodoro_close.in_progress` is the typed `<N>` list sorted ascending,
  `null` when no `<N>` was typed (`x0` reports `[]`, and `x*2` keeps `null`),
  `pomodoro_close.park` is the typed `*<P>` list (possibly empty, omitted when
  empty), `pomodoro_close.complete` is the typed `!<M>` list (possibly empty), and
  `pomodoro_close.drop` is the typed `~<K>` list, omitted when empty.
- `pomodoro_close.log` is the typed Work Log entries in typed order
  (bullets or the one inline entry;
  `[{ "index": 2, "text": "wired the lexer" }]`), omitted when empty.
  In `bob capture` JSON `index` is always the task the entry logged to,
  including for unnumbered bullets, which execution resolves positionally.
  Each entry carries `details`, the nested detail lines typed under it
  (`[{ "index": 2, "text": "wired the lexer", "details": ["chose a hand-rolled lexer"] }]`),
  omitted when the entry has none.
- `pomodoro_close.tasks[].typed_work_log` holds the stamped entries
  (`*YYYY-MM-DD HH:MM* — text`, a subset of `work_log`) that this capture's typed
  entries produced, in typed order, omitted when empty.
  `pomodoro_close.tasks[].typed_work_log_details` is aligned 1:1 with it:
  element _i_ lists the detail lines written under typed entry _i_ (undated
  sub-bullets of the stamped entry, never counted in `+N Work Log`), with an
  empty list for entries without details; omitted when no typed entry on
  the row has details.
- `pomodoro_close.task_links` is the numbered lineup, always present and
  possibly empty, in number order. Each entry carries `index` (1-based),
  `ledger_line` (the close's pre-image, after any link step), `block_link`
  (never including the `!`), `block_id`, `marker` (`plain`, `deferred`, or
  `embedded`: the line's marker before the selection), `outcome`
  (`in_progress`, `parked`, `deferred`, `complete`, or `dropped`), and `source`
  (`ledger` when
  the outcome comes from the line's own marker, `listed` when its number
  was typed, `unlisted` when a numbered list or wildcard left that link unselected).
- `tasks[].index` is the number of the numbered line that produced the row,
  or `null` for unnumbered rows (struck, mentioned, subtask, and
  Work-Log-only); when one task is numbered on several lines, its single
  row carries the lowest number. `tasks[].role` keeps its current meaning:
  it is the role after the selection, so a completed row is `embedded`, a
  deferred row is `deferred`, and a dropped row is `dropped`. A parked row
  stays `worked` (or its existing unresolved role): parking never changes task
  resolution or status semantics, only carry.
  A client joins `tasks[].index` to `task_links[index-1]` for
  `outcome`/`source`.
- `tasks[].carried` is true only when that target's line was actually
  carried into the new placeholder, and agrees with the top-level
  `carried` list, the next-session count, rendered blocks, and plan budget.
  Parked rows report `carried: false` with no other independently carried
  reference to that target.
- Link forms (`pomodoro_link`, `pomodoro_task`) keep the placement their
  non-close counterpart reports; only whole-item `x` uses
  `placement: "closed"`.
- Inside `pomodoro_close`, explicitly `null` (not omitted) appears for
  `tasks[].warning`, for `tasks[].relative_target`, `text`,
  `previous_status_symbol`, `previous_status_name`, `status_symbol`, and
  `status_name` on unresolved rows, for `next_pomodoro.time_range`, and for
  `next_pomodoro` itself when null — matching the top-level
  `route: null` / `scheduled: null` convention.
- Embedded and subtask row `text` omits the `#task` tag, like every other
  row.
- Whole-item `x` reports `created` as the clock's date string, as every
  other kind does.
- `pomodoro_close` carries the same `unblocked[]`, `still_blocked[]`,
  and `unblocked_check` fields as `task_complete` (see the
  task-complete result contract above): the same row shapes, the same
  `offer` object, the same `not_linked` reasons (`not_selected`,
  `no_destination`, `project_member`; never `breaker` or
  `not_planned_today`), the same `trigger` / `hide_removed` fields, and
  the same gate semantics over the close's completed set, plus the same
  `keep_moving[]` array as `task_complete` (always present, possibly
  empty; `trigger: "last_planned"`). Dry-run JSON equals real-run JSON
  with the same flags. The batch also carries top-level `pull_in` on
  every success.
  Relation events add `relation_successors[]`, `relation_held[]`, and
  `relation_check` to the same result (fields omitted when no configured
  edge or event applies); see
  [task-dependencies.md §12.5 and §12.18](task-dependencies.md#125-reporting-model).
- When the successor logic created the continuation, `next_pomodoro`
  reports it (`{line, name, time_range: None, created: true}`); picked
  successors count as carried.
- `pomodoro_close.next_pomodoro.placed_last` is `true` when a MEET close
  moved the created continuation after the last open Pomodoro below the
  closed entry (see [A MEET close carries later meetings to the
  end](#a-meet-close-carries-later-meetings-to-the-end)), omitted
  otherwise. Successor-created continuations omit it.
- `pomodoro_close.closed_name` is the completed entry's name after the
  close (settled, per [Close names follow the work](#close-names-follow-the-work)),
  present when the entry is named. `next_pomodoro.name` carries the agreed
  continuation name,
  and `next_pomodoro.shed` (an array of `ThemeRef`) lists the types the created
  continuation dropped, omitted when none.
- Added block lines that equal a surviving picked successor bullet carry
  `"reason": "unblocked"` (or `"keep_moving"` for a surviving
  keep-moving pick, or `"relation"` for a relation successor) in the
  `pomodoro_blocks` line objects; rows dropped by net batch reporting
  lose the reason.

Human output prints `closed NAME old → new (Nm, −Xm) · file line N` (or a
single range with no decrement, plus `(ran Nm over)` on overruns), always
naming the day file (a narrowed name adds `· from RUNNING NAME` before it); one line per task as `transition text route ^id`
plus `+N Work Log` counts; dropped rows read `dropped <K> [[T]]`
(with a `stays <status>` lane caption: a dropped task keeps its status) and a
`Dropped <K>` summary follows the rows; the same numbered `offer N` /
`linked` / `unblocked` / `still blocked` successor rows the `!` close
prints, after the task rows;
and the next session, which reads
`carries 1 link` in the singular. When picked successors rode along, `next:`
names them (`next: BOB (created) at line N · carries K links ·
1 unblocked`); shed types read `· shed FIX` after the carry count. When at least one row is numbered, every
task row is prefixed with a right-aligned index column (width = digits of
the highest number) plus one space; unnumbered rows get blanks of the same
width and Work Log preview lines indent to stay under the text. The index
is bold, colored by outcome (in progress uses the `/` color, complete uses
the `x` color, deferred is dim), and unlisted indices are dim too. With
zero numbered rows the output is byte-identical to before. The "switch tasks" batch
idiom is `x`, blank line, `^route:id=` — close the running session,
then start the next one through the existing start rules. The session
switch idiom is `x`, blank line, `=` (or `x =` on one line) — close the running session, then
start the next future Pomodoro. When that close was last and nothing
carried, the same-capture start writes a childless timed continuation of
the closed name rather than an empty `\t- ` stub.

Worked example (`BOB_NOW=2026-09-28 09:37:00`, day file
`2026/20260928.md`, TAB indentation):

```markdown
## Pomodoros

- [x] (**0830-0855** [t:: 25m]) — PLAN
	- 🍅 [[bob#^capture-stop]]
- [ ] (**0920-0950** [t:: 30m]) — CAPTURE
	- [[bob#^capture-stop]]
		- Designed the `x` grammar
			- chose `x` for done
		- Wrote the plan
	- [[bob#^web-capture]]#
	- ~~[[sase#^axe-restart]]~~
		- Restarted axe
	- quick note
- [ ] () — SASE
	- [[sase#^recovery-panel]]
```

`bob capture 'x'` rewrites the day file to:

```markdown
## Pomodoros

- [x] (**0830-0855** [t:: 25m]) — PLAN
	- 🍅 [[bob#^capture-stop]]
- [x] (**0920-0940** [t:: 20m]) — CAPTURE
	- 🍅 [[bob#^capture-stop]]
		- Designed the `x` grammar
			- chose `x` for done
		- Wrote the plan
	- ~~[[sase#^axe-restart]]~~
		- Restarted axe
	- quick note
- [ ] () — CAPTURE
	- [[bob#^capture-stop]]
	- [[bob#^web-capture]]
- [ ] () — SASE
	- [[sase#^recovery-panel]]
```

`bob.md` starts `^capture-stop` (`[*]` → `[/]`) with a `🛠️ **WORK LOG**`
of the two stamped design notes; `^web-capture` was deferred so it stays
`[*]`. `sase.md` prepends `*2026-09-28 09:37* — Restarted axe` under the
existing Work Log marker.

Other rows on the same fixture: `x` at 09:49 keeps `0920-0950 [t::
30m]`; `^bob:ready=x` appends after `quick note` (`linked`, carried
second); `^bob:ready=x3` does the same link step, then closes with the two
existing links deferred and the new `[[bob#^ready]]` in progress as number
3; `^sase:recovery-panel=x` moves the subtree from SASE
(`moved`); `^bob:capture-stop=x` is `already_current` and identical to
plain `x`; `^bob:capture-stop=x!1` is `already_current` and completes it;
`Draft docs @bob:draft-docs=x` creates the new task;
`Draft docs @bob:draft-docs=x0` creates it deferred;
`-2`, blank line, `x` decrements once (or `-2 x` on one line); `-2`, blank line, `x5` rolls back
the `-2`; `x`, blank line,
`^sase:recovery-panel=` switches tasks; `^bob:ready#capture=x` errors
with "remove `#capture`"; a second `x` reports "no running Pomodoro to
close… next up is CAPTURE at line 13"; `x more` logs the entry `more` to
task 1; `x3` is out of range on this fixture.

#### Choosing each Task Link's outcome

Close the running session with `[N]x[<N>][*<P>][!<M>][~<K>][@<N>]` (lowercase
`x` only, with `*`, `!`, `~`, and `@` in any order; an optional one- or
two-digit size prefix closes at exactly that many five-minute blocks — see
[Closing at a size](#closing-at-a-size)) to decide, by number, which of its
Task Links stay in progress, which are deferred, which are completed and
struck, and which are dropped — in one capture instead of editing the
`[[…]]#` / `![[…]]` markers by hand before Ctrl+Enter (single-quote the
argument: shells glob `*` and expand `!`):

```bash
bob capture 'x2'
bob capture 'x*2,3'
bob capture 'x!1'
bob capture 'x1*2,3!4,5'
bob capture 'x0'
bob capture 'x~4,5'
bob capture 'x1*2!3~4'
bob capture 'x0*2'
bob capture 'x*'
bob capture 'x!2'
```

Parking records normal In Progress work without carrying those links into
the next Pomodoro (`x*2` works on and parks 2; `x1*2,3!4,5` continues 1,
parks 2 and 3, completes 4 and 5). The five-link acceptance close
`'x1*2,3!4,5'` keeps normal `🍅` history for 1, 2, and 3, gives 1, 2, and 3
exactly the normal In Progress and Work Log effects, retires 4 and 5 as usual,
and carries only link 1 into the new placeholder. Parked rows read
`Parked · not carried` and preserve their actual status transition.

`<N>`, `<P>`, `<M>`, and `<K>` are comma-separated task numbers with no
whitespace. With no numbered list, unlisted links keep their ledger outcome.
Any task number typed in `<N>` (including `0`), `*<P>`, `!<M>`, or `~<K>`
makes the close explicit: only listed links are included, and other plain
links defer. Unlisted Event Tasks keep their clock outcomes, and authored
markers keep their meaning. A present `*` or `!` group without numbers is a wildcard for
every numbered link left after explicit in-progress, park, complete, and drop
assignments. Thus `x*` parks all links, `x1*` keeps task 1 in progress and
parks the rest, and `x*!2` parks the rest while completing task 2. Numbered
forms such as `x*1` and `x!1` act only on task 1 and defer the others. `x0*`
parks all links because `0` assigns none to in-progress; an empty lineup still
closes successfully. `x0!2`, `x0~2`, and `x0*2` have the same close behavior
as `x!2`, `x~2`, and `x*2`; `x0` by itself keeps its note-free reset behavior.
Two empty wildcards compete regardless of marker order; add task numbers to at
least one group. An absent group stays absent and `~` never
defaults. `*0`, `!0`, and `~0` are invalid. Empty comma elements never
select all (`x*,2` fails, `x*1,` dangles). Order inside a list does not
matter, and `*<P>`, `!<M>`, and `~<K>` may each appear at most once, in
any order after an optional initial `<N>`. `*` and `!` introduce outcome
groups; only omitting that group's numbers makes it a wildcard. A selection
is the marker edits the user would make by hand, applied to the numbered
lines, plus explicit carry metadata for parked links (normal work without
carrying), followed by the unchanged close — so plain `x` works byte for
byte as it always has.

Parking with `x*` can offer configured relation successors when the
parked task has no other live link today. This is the `parked` event in
[task-dependencies.md §12.18](task-dependencies.md#1218-relation-successors-starts-after).

**Numbering.** Every line of the running session's sub-bullet range whose
list-item body, after stripping 🍅 markers, is exactly one block link is
numbered in ledger order starting at 1, at any depth:

| Body shape | Marker | Outcome if nothing is listed |
| ---------- | ------ | ---------------------------- |
| `[[T]]` | plain | in progress |
| `[[T]]#` | deferred | deferred |
| `![[T]]` | embedded | complete |
| `![[T]]#` | embedded (the `#` is inert, as today) | complete |

Struck links (`~~[[T]]~~`, already done), lines that mix a link with other
text (the "mentioned" role: never carried, never marked, never started), notes,
and fenced lines are never numbered. `T` is any `path#^id` block link with an optional `|alias`,
copied verbatim. On link forms (`@route:block-id=x…`,
`^route:block-id=x…`, `<text> @route:block-id=x…`) the numbering is taken
after the link step: a newly linked or created task lands last and gets the
highest number, while an already-current task keeps its place.

**Outcomes.** For numbered line _i_ with marker _m_, the first matching row
wins:

| Condition | Outcome | Source |
| --------- | ------- | ------ |
| _i_ ∈ `<P>` | parked | listed |
| _i_ ∈ `<M>` | complete | listed |
| _i_ ∈ `<K>` | dropped | listed |
| _i_ ∈ `<N>` | in progress | listed |
| Remaining link selected by `*` / `!` wildcard (except a not-started Event Task) | parked / complete | listed |
| _m_ = plain and same-day Event Task | clock outcome (see Event Task links close by the clock) | unlisted with a numbered list or wildcard, otherwise ledger |
| Explicit mode and _m_ = embedded | complete (a hand transclusion is kept) | unlisted |
| Explicit mode | deferred | unlisted |
| otherwise | the ledger outcome of _m_ | ledger |

A number in two lists fails lexically, as does an out-of-range number.
Only numbered lines whose outcome differs from their marker's ledger outcome
are rewritten, in place, keeping indentation and list markers: in progress
becomes `[[T]]`, deferred becomes `[[T]]#`, complete becomes `![[T]]`, and
dropped becomes `~[[T]]` (a transient marker the ledger planner removes:
the line leaves the closed session, is not carried, and its task is never
started). 🍅 markers are dropped from rewritten lines (the close adds back
exactly one on worked lines); line count never changes and matching lines
stay byte-identical.

| Outcome | 🍅 in the closed entry | Carried to the next placeholder | Task effect |
| ------- | ---------------------- | ------------------------------- | ----------- |
| in progress (`N`, or the ledger default) | yes | yes | started `[/]` |
| parked (`*P`) | yes (same normal work history and child notes) | no | started `[/]` (same normal In Progress and Work Log effects) |
| deferred | no (removed) | yes | none |
| complete (`!M`) | embedded | no | closed |
| **dropped (`~K`)** | **no (removed)** | **no** | **none** — the task keeps its lane |

Parking is a close outcome, not a new task status: `[/]` keeps its In
Progress name, and the existing sticky-lane PENDING behavior provides the
waiting place. Carry suppression is explicit planner metadata, not a durable
Markdown marker. Unlisted plain links defer whenever any numbered list is
present, except Event Tasks, which keep their clock outcomes; unlisted embedded
links complete. For example, `x!2~3` defers every unlisted ordinary plain link.
Dropped links count as "not carried" when the close
decides whether to create a placeholder.

**Worked selections.** On the fixture above, the numbered Task Links are 1 =
`[[bob#^capture-stop]]` (line 6, plain, with nested notes) and 2 =
`[[bob#^web-capture]]#` (line 10, deferred).

`bob capture 'x2'` defers 1 and keeps 2 in progress:

```markdown
- [x] (**0920-0940** [t:: 20m]) — CAPTURE
		- Designed the `x` grammar
			- chose `x` for done
		- Wrote the plan
	- 🍅 [[bob#^web-capture]]
	- ~~[[sase#^axe-restart]]~~
		- Restarted axe
	- quick note
- [ ] () — CAPTURE
	- [[bob#^web-capture]]
	- [[bob#^capture-stop]]
```

`^capture-stop` stays `[*]` but still gets its two-entry Work Log;
`^web-capture` becomes `[/]`.

`bob capture 'x1!2'` keeps 1 in progress and completes 2:

```markdown
- [x] (**0920-0940** [t:: 20m]) — CAPTURE
	- 🍅 [[bob#^capture-stop]]
		- Designed the `x` grammar
			- chose `x` for done
		- Wrote the plan
	- ~~[[bob#^web-capture]]~~
	- ~~[[sase#^axe-restart]]~~
		- Restarted axe
	- quick note
- [ ] () — CAPTURE
	- [[bob#^capture-stop]]
```

`^capture-stop` becomes `[/]` with its Work Log; `^web-capture` closes
with the draft's minute left of the Tasks suffix (two spaces before
`[completion::`, as today's embedded close writes it):

```text
- [x] #task Add capture support for web URLs! [closed_at:: 2026-09-28T09:37] [created::2026-09-21]  [completion:: 2026-09-28] ^web-capture
```

Human output (`NO_COLOR`):

```text
✓ closed CAPTURE 0920-0950 → 0920-0940 (20m, −10m) · 2026/20260928.md line 5
  1 [*] → [/] Add support for `x` syntax! bob.md ^capture-stop +2 Work Log
      *2026-09-28 09:37* — Designed the `x` grammar
      *2026-09-28 09:37* — Wrote the plan
  2 [*] → [x] Add capture support for web URLs! bob.md ^web-capture
    [x] Restart axe sase.md ^axe-restart +1 Work Log
      *2026-09-28 09:37* — Restarted axe
  next: CAPTURE (created) at line 14 · carries 1 link
```

`bob capture 'x0'` defers everything:

```markdown
- [x] (**0920-0940** [t:: 20m]) — CAPTURE
		- Designed the `x` grammar
			- chose `x` for done
		- Wrote the plan
	- ~~[[sase#^axe-restart]]~~
		- Restarted axe
	- quick note
- [ ] () — CAPTURE
	- [[bob#^capture-stop]]
	- [[bob#^web-capture]]
```

Both tasks stay `[*]`, and `^capture-stop` still gets its Work Log. `x1`
equals plain `x` on this fixture (2 was already deferred); `x1,2`
un-defers 2 so both links get `🍅`, both tasks become `[/]`, and the
placeholder carries `[[bob#^capture-stop]]` then `[[bob#^web-capture]]`.

A note-free `x0` instead resets: it clears the current headline's
parenthesized session ledger to `()` (including `[t:: ...]`, legacy
duration notation, and range-local annotations), keeps the headline suffix
and every child byte, and moves the whole block before the earliest other
future placeholder so it becomes first future. No history row is created,
no task is started/completed/released, and no Work Log is copied. Nested
details under a dedicated task link stay with that task; any direct prose
note (including a note after a blank, an empty bullet with authored
descendants, or meaningful indented/fenced content outside a dedicated
subtree) keeps the existing close. Explicit modifiers (`x0*2`, `x0!2`,
`x0~2`, wildcards) always close. After a reset, `x0 =` restarts the reset
session and a second `x0` reports next-up.

**Diagnostics (all write nothing).** Out of range:
`` `x4` names task 4, but CAPTURE has 2 numbered Task Links (1–2) `` (`(1)`
for one link; `` `x1` names task 1, but CAPTURE has no numbered Task Links;
close it with `x` `` for none; an unnamed session reads "the running
Pomodoro"); several bad numbers are listed together. Conflicting duplicates:
``tasks 1 and 3 both link `[[bob#^a]]` but get different outcomes; give them
the same one`` (same-outcome duplicates are fine). Malformed lists fail
lexically: ``task 1 is listed twice in `x1,1` ``,
``task 1 cannot both stay in progress and park in `x1*1` ``,
``task 1 cannot both stay in progress and complete in `x1!1` ``,
``task 1 cannot both stay in progress and drop in `x1~1` ``,
``task 1 cannot both park and complete in `x*1!1` ``,
``task 1 cannot both park and drop in `x*1~1` ``,
``task 2 cannot both complete and drop in `x!2~2` ``,
`` `0` means no task stays in progress; use it alone, as `x0`, `x0*2`, `x0!2`, or `x0~2` ``
(for `x0,2`, `x0,`, and `x00`), `task numbers start at 1` (for `*0`, `!0`,
and `~0`), `` expected a task
number before `,` ``, `` expected a task number after `,` `` (for `x1,!2`), `` use one `*` list: `x1*2,3` ``, `` use one `!` list: `x1!2,3` ``,
`` use one `~` list: `x1~2,3` ``,
``` `x1a` is not a task list: write `x`, then comma-separated task numbers,
then optionally `*` and the numbers to park, `!` and the numbers to complete,
and `~` and the numbers to drop (for example `x1*2!3~4`) ```,
`task number 99999999999 is too large`, and
``write the task numbers right after `x`, with no spaces (for example
`x1*2!3~4`)``. Competing empty wildcard groups report
`` `x*!` has competing park-all and complete-all groups; add task numbers to at least one group ``.
A present-but-empty `*`/`!` group selects the remaining links (so `x!~2`
completes every link except dropped task 2, while `x*!2` parks every link
except completed task 2). Numbered forms such as `x*1` and `x!1` act only on
task 1 and defer other plain links. A token ending in a dangling separator (`x1,`, `x*1,`, `x~`, `x*~`, `x*2,`, `x!2,`) is an editing state: `bob capture` rejects it
(`` `x1,` is incomplete: type a task number after `,` ``) while
`capture-parse` reports mode `incomplete` needing `pomodoro_close_task`. A trailing `*`/`!` is valid, never dangling.
**Warnings** (shown on the row and top-level, never blocking): a listed
in-progress line whose task did not end In Progress
(``task 2 `[[bob#^x]]` is Blocked, so it was not started``) and a listed
complete line whose task did not end Done. In a batch, a selection failure
rolls the whole batch back.

#### Logging work while closing

##### One entry on the close line

```bash
bob capture 'x wired the lexer'
bob capture 'x1,3 3 fixed the flaky test'
bob capture 'x wired the lexer ='
bob capture 'x! * wrapped up the release'
```

The text after the close token is one Work Log entry, whitespace-normalized
like every capture line, executing byte for byte like its bullet form. With
no number it logs to the first task the close works (task 1 for plain `x`,
the first eligible top-level worked link for wildcard closes). A wildcard's
first eligible link depends on the resolved session lineup; one inline entry
creates one Work Log item, even when the wildcard selects several links. A
leading number names the task and
the rest is the text, so only the first token is an index and
`x 1 3 bugs fixed` logs `3 bugs fixed` to task 1. `0` and leading zeros
report `task numbers start at 1`, overflow reports `task number N is too
large`, and `x0` works no task so its entry has none to log to. The entry
sits right after the close with session operators trailing
(`x wired the lexer =` closes with the entry then starts); a trailing `+1`,
`-`, or `--` with no start or close before it stays text (`x got a +1`).
Entry text follows the bullet rules below and never ends with a Task Link.
A lone number (`x 2`) is incomplete: `capture-parse` needs
`pomodoro_close_log_text` and `bob capture` asks for the text (or `x2`).
A leading `*` token makes the entry a star: `x * <text>` logs the same entry
to every worked task, exactly like `x` plus `- * <text>`. Text after the star
is literal with no index parsing (`x * 2 bugs fixed` logs `2 bugs fixed`);
a lone `x *` is incomplete; a close that works no task fails; to log text
starting with `*`, write `x 1 * foo` (or `x * * foo` for every task).
An editor can move the entry onto its own bullet, because `capture-parse`
reports a `newline_edits` entry for the line, and Bob Mac Capture applies it
on Ctrl+J.

`%c` on the close line or on a Work Log bullet nests the clipboard as
undated sub-bullets under that stamped entry, after any authored details.
Those nested clip lines never count in `+N Work Log`. On a nested detail
(`  - benchmark %c`) the clip nests under that detail; a detail slot
(`  - %c`) splices clipboard lines as details of the owning entry at that
position. A bare slot (`x %c`, `x 1 %c`, `- 1 %c`, `- * %c`) logs each
clipboard line as its own stamped Work Log entry, as literal text:
`1 fixed it` never becomes a numbered entry. `x0 %c` and drop-only closes
refuse with the existing no-worked-task sentence. A star entry with `%c`
nests the same clip bytes under every worked task's copy from one
clipboard read. Session chains such as `+2 x Fixed %c =` keep the clip on
the close item. `--clip` still cannot combine with a close.

##### Several entries on bullets

Log work as child bullets under a whole-item close:

```text
x[<N>][*<P>][!<M>][~<K>]
- [<n>] <entry text…>
  - <detail text…>
- * <entry text…>
- [<m>] <entry text…>
```

```bash
printf 'x\n- 1 wired the lexer\n' | bob capture
printf 'x1,2\n- 1 wired the lexer\n  - chose a hand-rolled lexer\n- 2 sketched the URL parser\n' | bob capture
printf 'x\n- 1 wrote docs\n- 1 opened the PR\n' | bob capture
```

A whole-item close (`x` plus an optional selection, alone on its
parent line, or the `x` of a chain line) takes Work Log bullets as its
child lines, using exactly the authored-bullet rules: a first-level bullet
sits at column 0, a nested one has exactly two spaces, the marker is `-`,
`*`, or `+` plus a space or tab, marker-only rows are harmless
placeholders, and bad indentation or orphaned nested bullets fail with the
existing messages. A first-level bullet is numbered when its first
whitespace-separated token is all ASCII digits: the leading number is always
the task number `<n>`, and everything after it is the entry text. A
first-level bullet whose first whitespace-separated body token is exactly
`*` is a star bullet: everything after that token is the entry text. Only
the exact `*` token counts (`- *bold* text`, `- **x**`, and `- *2 foo` stay
ordinary unnumbered text). Every other first-level bullet is unnumbered and
its whole body is entry text. Star bullets are neutral in the numbered
all-or-none rule: they never fix the list's kind, a list may start with one,
and they may sit before, between, or after numbered or unnumbered bullets.
The first non-star first-level bullet fixes the list's kind. Without wildcard
intent, any numbered list makes the close explicit, and loggable tasks are
the numbers in `<N>`, `*<P>`, or `!<M>`; with no numbered list every number
≥ 1 is loggable except those in `~<K>`. Numbered bullets
and explicitly numbered selections are lexical with no vault access. Wildcard
numbered bullets and positional entries resolve after Bob stages the session
lineup; wildcard inline entries use the first eligible top-level worked Task
Link. Positions under a close without numbered lists resolve against the
running session at execution. A drop-only close such as `x~2` works no task,
so an unnumbered Work Log entry is rejected; `x!2` logs an unnumbered entry
to task 2.
Only the first token is an index, so `- 1 fixed 3 bugs` logs `fixed 3 bugs`
with no escape, and every backslash is literal. Entries keep typed order,
and the same number may appear on several numbered bullets, each a separate
entry. A two-space nested bullet is a detail of the nearest preceding
entry, numbered or not: it has no task number, so its text is entirely
literal, and it becomes an undated sub-bullet under its stamped entry in the
task's Work Log (never counted in `+N Work Log`).

Unnumbered bullets log in order to the close's worked tasks `W`. With any
numbered list and no wildcard, `W` is the lexical
`sorted(<N> ∪ *<P> ∪ !<M>)`; otherwise `W` is the running
session's numbered Task Links whose outcome after the selection is in
progress, parked, or complete and that sit at the session's top level
(`[[T]]#` defers, `![[T]]` completes, nested links never take entries). One
worked task takes every bullet; otherwise bullet `i` logs to `W[i]`, so a
single bullet logs to the first worked task, matching the inline default.
More bullets than worked tasks is an error, as is a close that works no
task. For example `x3,4` plus `- foo bar` plus `- baz bam` writes exactly
what `- 3 foo bar` plus `- 4 baz bam` writes; `x2` plus two bullets logs
both to task 2; and plain `x` plus `- wired the lexer` logs to the first
worked top-level link. A leading number is always a task number (`- 2 bugs
fixed` names task 2), so to log text that starts with a number, number every
bullet (`- 3 2 bugs fixed`).

A star bullet `- * <text>` logs the same entry (and its nested details) to
every task in `W` that no other entry in this close logs to. The close line takes the same star when it is the only entry (`x * <text>`). In Mac Capture,
typing `.` as the first token of a first-level Work Log bullet types the `*`
(see the Sigil alias contract below). Several star
bullets each log to that same remaining set, in typed order. Unnumbered
bullets are assigned with the existing positional rule, counting only
unnumbered (non-star) bullets, so `W=[1,2,3]` with `- a` plus `- * b` (or
`- * b` plus `- a`) gives `a`→1 and `b`→2,3. A leading number after the
star is text: `- * 2 bugs fixed` logs `2 bugs fixed`. `- * foo` used to log
the literal text `* foo`; to log text that starts with `*`, write
`- * * foo` (star) or `- 1 * foo` (numbered). `capture-parse` keeps the star
entry unexpanded (`"all": true`, no `index`); `bob capture` expands it to
one copy per remaining task, each with that task's `index` and `"all": true`.
A dangling `- *` is incomplete: `capture-parse` needs `pomodoro_close_log_text`
and `bob capture` asks for the text after `*`. When every worked task
already has its own entry, the star bullet fails
(``every task `x2` works (1 task: 2) already has its own Work Log entry, so `- *` has no task left to log to; drop the `- *` bullet``
lexically, or
``every task `x` works (2 of CAPTURE's tasks: 1 and 3) already has its own Work Log entry, so `- *` has no task left to log to; drop the `- *` bullet``
against the running session).

Entry and detail text are literal and whitespace-normalized like every
capture line: `@route`, `@@route`, `%s<N>`, `%p<N>`, `%`, `#`, and `:query`
are not markers here, plain wikilinks (`[[Design notes]]`,
`[[note#Heading]]`) are allowed, and the bullets never feed `@@`
declarations, item-wide markers, or `capture-rewrite` absorption. Two
things are rejected in entry and detail text alike because the close would
misread them: any block link or embed (`[[path#^id]]`, `![[path#^id]]`) and
text starting with a code fence (` ``` ` or `~~~`).

The close line holds at most one inline entry, which belongs to the close
it follows (a star inline entry suggests `- * <text>`). An inline entry plus any child bullet fails with the bullet to
write the inline entry on
(``an inline Work Log entry can't be combined with Work Log bullets; for several entries, put this one on its own bullet too: `- 1 wired the lexer` ``);
details need bullets too. Only the whole-item `x` takes an inline entry or
Work Log bullets; link-form closes keep
their current behavior (`^route:id=x` and solo `@route:id=x` reject
children, `<text> @route:id=x` writes them as the new task's sub-bullets).

Worked example on the fixture above:

```bash
printf 'x1,2\n- 1 wired the lexer\n  - chose a hand-rolled lexer\n- 2 sketched the URL parser\n' | bob capture
```

`- wired the lexer` (with `- chose a hand-rolled lexer` under it) is
appended under link 1 after `Wrote the plan`, `- sketched the URL parser`
under link 2, and `^capture-stop`'s Work Log ends with the stamped entry plus
its undated detail. Human output prints typed entries first, all of them,
not dimmed, each followed by its details indented two more spaces; JSON
reports `pomodoro_close.log`
(`[{ "index": 2, "text": "wired the lexer", "details": ["chose a hand-rolled lexer"] }]`,
`details` omitted when empty; `"all": true` on a star bullet, omitted when
false; `capture-parse` omits `index` on the unexpanded star entry, while in
`bob capture` JSON `index` is always the task the entry logged to, including
for unnumbered bullets and each expanded star copy) and each row's
`typed_work_log` subset plus
the aligned `typed_work_log_details`. Diagnostics (all
`invalid_pomodoro_close`, nothing written): mixed numbering
(``start each Work Log bullet with the number of the task it logs to; bullets are numbered all or none: `- 1 b` ``
for a numbered list with a later unnumbered bullet;
``Work Log bullets are numbered all or none, and the first one has no task number; …``
for an unnumbered list with a later numbered bullet),
too many unnumbered bullets
(`` `x3,4` works 2 tasks (3 and 4) but has 3 unnumbered Work Log bullets; …`` lexically,
or `` `x` works 2 of CAPTURE's tasks (1 and 3) but has 3 unnumbered Work Log bullets; …``
against the running session) and a close that works no task,
a non-loggable index
(``task 3 isn't worked by `x2`; list it (`x2,3`) or complete it (`x2!3`) to log to it``;
``task 2 is dropped by `~2`, so it can't take a Work Log entry``;
`task numbers start at 1`; `task number N is too large`),
a dangling bullet (`` `- 1` is incomplete: type the Work Log text after task 1 ``;
`` `- *` is incomplete: type the Work Log text after `*` ``;
`capture-parse` reports `incomplete` needing `pomodoro_close_log_text`),
a star bullet with no task left
(``every task `x2` works (1 task: 2) already has its own Work Log entry, so `- *` has no task left to log to; drop the `- *` bullet``
lexically, or
``every task `x` works (2 of CAPTURE's tasks: 1 and 3) already has its own Work Log entry, so `- *` has no task left to log to; drop the `- *` bullet``
against the running session),
a block link
(``a Work Log bullet can't contain the block link `[[bob#^x]]`; the close would treat it as a Task Link``),
and a fence (``a Work Log bullet can't start with a code fence``).

### Recording a past Pomodoro

The mnemonic is _`=` starts now, `x` stops now, `x=` records what already
happened_. A whole-item `x=` token writes a Pomodoro for finished work. It
does not start, restart, swap, or close the currently running session. The
recorded span ends at the next five-minute boundary, so the last few minutes
before that boundary remain part of the session.

The lowercase token must start a capture item or appear as a token in a
same-line session chain; `X=3` and mid-body `Plan x=3` remain prose. It has
this shape:

```text
x=E[s][!][=X] [work-log entry]
x=E[s][!][=X] @route:block-id [^route:block-id ...]
```

`E` is empty, a number of five-minute blocks, or a Pomodoro name.
With no number, the duration is 5 blocks (25 minutes). A count can precede
or follow a bare name: `x=2fix` and `x=fix2` both record 10 minutes. A count of
`0` records a session that [takes no time](#sessions-that-take-no-time).
Bare names start with an ASCII letter, contain no `-`, do not end in an
ASCII digit, and are not close-shaped. Use `#` only for names a bare spelling
cannot express, such as `x=#2fa`, `x=2#deep-work`, or the exact literal
`x=#"DEEP WORK"`. The optional segment suffix `s` places the session on
today's timeline (see below); without it the session ends at the next
five-minute boundary. A count cannot include an offset, and a dash after a
count is refused. `!` belongs to `E` and authorizes
edge repair against older closed rows. The optional second `=X` uses the
existing close selection grammar, including Work Log entries and task
outcomes; a task it completes gets the date alone, never a `[closed_at::]`
minute, because the recorded close ends the session, not the task. Before
the second `=` is when; after it are tasks. `~` steps back
along today's timeline; `+` hangs the session on the segment's far end.
An optional parent-line tail can instead contain one or more bare existing-task
links (`@route:block-id` or `^route:block-id`) and no other words. The two
forms cannot be mixed on the parent line. Existing inline Work Log text stays
valid; when a lineup also needs a Work Log, put it in child bullets below the
parent. Child bullets keep the normal close-log grammar, including `%c`.
A parent-line `%c` on an `x=` all-link tail (`x= @route:id %c`) refuses
with `put %c on a Work Log bullet beneath x=`; put `%c` on a child Work Log
bullet instead. `x= Fixed %c` is an inline Work Log entry and accepts the
clip. While you type, a
`:query` token in that tail is the task picker for the next link
(`x=lunch~1130 :lun`): the editor reports the item incomplete, completion
offers `task_link` rows, and `bob capture` refuses the unpicked query instead
of logging it.

| Typed | Meaning |
| --- | --- |
| `x=` | Record the next untimed placeholder for 25 minutes |
| `x=3` | Record an unnamed 15-minute session |
| `x=3!` | Same, and permit trimming a closed row's edge if needed |
| `x=build` | Record a 25-minute session named BUILD |
| `x=build2 x=fix3` | Record BUILD for 10 minutes, then FIX for 15 minutes |
| `x=2fix=*3 apollo agent` | Record FIX for 10 minutes, park task 3, and log `apollo agent` at the close time |
| `x=question0` | Record QUESTION as `2215-2215`, a session that takes no time |
| `x==1!2` | Record 25 minutes; keep task 1 in progress and complete task 2 |
| `x=lunch~1130=* @love:lunch` | Record LUNCH at 11:30, attach the existing task, and park it without moving another queued copy |
| `x=~1130 @love:lunch ^love:errands` | Record an unnamed session with both tasks, in that order |
| `x=meal=* @love:lunch` followed by `- 1 ate before pickup` | Attach LUNCH and log the note to its first task |

Each maximal consecutive run of `x=` items is one stack. Same-line tokens
and blank-line-separated items both count. Another operator or any ordinary
capture item ends the stack. If `T` is the current time rounded up to the
next five-minute boundary, the rightmost member ends at `T`; earlier
members fill adjacent windows backward in typed order. A 2-block member
followed by a 3-block member therefore occupies `[T−25m,T−15m)` and then
`[T−15m,T)`. A member closes at `C = min(window end, now)`, so earlier
members close at their own end and the last closes at the current time.
Work Log timestamps use that same close time.

#### Sessions that take no time

A count of `0` records work that took a minute or less, so the daily note still
has a link to it. The session starts and ends at the same minute:

```markdown
- [x] (**2215-2215** [t:: 0m]) — QUESTION
  - 🍅 [[sase#^some-question]]
```

If the task is already linked under the QUESTION placeholder, type
`x=question0`. To add the link yourself, type
`x=question0 @sase:some-question`. Task links, Work Logs, close outcomes, and
the off-clock stamp (`[off:: 0m]`) work as they do for any other count.

`0` is an ordinary place in the stack: it marks the minute the stack has
reached and does not move it. With BUILD closed 21:00–21:25, at 22:13:

| Draft | Records |
| --- | --- |
| `x=question0`, `x=0question` | QUESTION 2215–2215 |
| `x=0` | The next untimed placeholder, 2215–2215 |
| `x=fix1 x=build1 x=question0` | FIX 2205–2210, BUILD 2210–2215, QUESTION 2215–2215 |
| `x=fix1~ x=question0` | FIX 2125–2130, QUESTION 2130–2130 |
| `x=question0~` | QUESTION 2125–2125, where the last session ended |
| `x=question0~2140` | QUESTION 2140–2140 |
| `x=question0` while WORK runs | QUESTION 2215–2215; WORK is unchanged |

A session that takes no time overlaps nothing, so `!` on it is always an error.
It never opens, splits, or closes a gap, and it never prompts for a
[Gap Note](gap-notes.md#capture). It adds 0 minutes and one session to its clock.
When the stack ends at midnight, Bob writes `2355-2355` so that the row stays at
the end of today.

#### Placing it on today's timeline

The suffix `s` records past work against an edge of today's timeline: the
tail since the last closed Pomodoro, a closed Pomodoro, a gap, or the head
before the first row. With `BOB_NOW` 09:13 and `T` 09:15, PLAN 07:30–08:00
and BUILD 08:30–09:00 closed, and CHORE/READ as untimed placeholders:

```text
          head                 ~3 PLAN         ~2 gap          ~1 BUILD     tail
   |.......................|###############|...............|###############|.........|
  0000                    0730            0800            0830            0900      0915 = T
 ends here:                ~~              ~3+             ~2+             ~1+      x=
 starts here:              ~3              ~2              ~1              ~
```

| Suffix | Placement |
| --- | --- |
| `~` | Start where the last closed Pomodoro ended (the tail) |
| `~n` | Start at segment `n` (`~1` is the closed row that ended last) |
| `~n+` | End at segment `n` |
| `~~` | End where the first Pomodoro starts (the head) |
| `~HHMM` | Start at clock `HHMM` on the uncovered stretch that contains it |
| `~HHMM+` | End at clock `HHMM` on the uncovered stretch that contains it |

`n` is 1–99 with no leading zero. A four-digit `HHMM` (`0000`–`2359`) is a
clock pin: it records against the uncovered stretch that contains that
minute, including a gap immediately before a running row that has no `~n`.
Three digits or five-or-more stay teaching errors. Clock pins use the exact
current minute; numbered `~n` and unpinned `x=` still hang from `T`. The
suffix is last in `E`, before `!` and the second `=`. A plain `x=` stays
byte-for-byte unchanged.

Clock pins name minutes rather than segments. On the same day, the
uncovered stretches end at the exact current minute (09:13), not at `T`. A
start pin belongs to `[start, end)` of its stretch and an end pin to
`(start, end]`, so `~0830+` fills the gap that ends where BUILD starts
without claiming BUILD:

```text
        head stretch           PLAN           gap              BUILD       open tail
   |........................|############|..................|############|..........|
 0000                     0730         0800               0830         0900       0913 = now
 starts:  ~0000 →                        ~0800 →                         ~0900 →
 ends:              ← ~0730+                        ← ~0830+
```

The open tail has no end pin because it ends now. A day with no timed row
has no stretch to fill, so every clock pin refuses there.

A typed count is exact and may run past its segment into a neighbour (the
guard decides: `!` trims one edge; erase, split, or open overlap refuses).
An untyped numbered count stops at the segment's far edge (`min(25, room)`);
an untyped clock member consumes the remaining stretch in the placement
direction, including lengths that are not a multiple of five minutes. With
no room it refuses. Nothing records past now: numbered start-pinned windows
cut at `T` or at a running wall, clock start-pinned windows cut at the exact
current minute or at a running wall, and end-pinned starts below midnight
refuse through the midnight gate. Every cut is reported (`now`, `wall`, or
`segment`), and recorded minutes are the true `end − start` in `[t:: Nm]`.
The suffix never selects tasks from the session it carves.

A run hangs from one pin: a start suffix (`~`, `~n`, `~HHMM`) goes on the
run's first item and flows forward; an end suffix (`~n+`, `~HHMM+`, `~~`)
goes on the last and flows backward. Any other placement is an
`invalid_pomodoro_past` error. Each pinned run resolves against the staged
snapshot just before the run, so numbers never move within a run.

Empty days refuse with teaching copy: no closed rows, an empty tail, no
head, an out-of-range index (which lists `today has N segments: …`), no
room for an untyped member, or a start at/after the limit. A clock pin with
no timed row, a pin at or after now, a pin inside occupied time (even with
`!`), or a pin that matches no stretch refuses with the nearest executable
`x=~HHMM` token(s) when they exist. `!` still only trims one edge, and never
trims a row this capture already recorded.

At `BOB_NOW=2026-11-04 09:13`:

| Draft | Records | Side effects |
| --- | --- | --- |
| `x=~=!1` | CHORE 0900–0915 (15m, 25m cut at now), closed 0913 | completes CHORE task 1 |
| `x=read2~=!1` | READ 0900–0910, closed 0910 | completes READ task 1 |
| `x=2~1!=!1` | CHORE 0830–0840 | BUILD → 0840–0900; completes task 1 |
| `x=2~1+!=!1` | CHORE 0850–0900 | BUILD → 0830–0850; completes task 1 |
| `x=2~2=!1` | CHORE 0800–0810 | completes task 1 |
| `x=2~2+=!1` | CHORE 0820–0830 | completes task 1 |

| Draft | Result |
| --- | --- |
| `x=~~` | CHORE 0705–0730 |
| `x=~2` | CHORE 0800–0825 (default fits the 30-minute gap) |
| `x=6~2` | 0800–0830, filling the gap |
| `x=8~2` | refuses: takes 10m from BUILD; `add ! to take it: x=8~2!`, `or fit the gap: x=6~2` |
| `x=8~2!` | 0800–0840; BUILD → 0840–0900 |
| `x=~1` | refuses: would take 25m from BUILD; add `!`: `x=~1!` |
| `x=~1!` | 0830–0855; BUILD → 0855–0900 |
| `x=6~1!` | refuses: would take all of BUILD; `carve at most 5 blocks: x=5~1!` |
| `x=2~2!` | refuses: takes no time from another session; drop the `!` |
| `x=read4~` | READ 0900–0915 (15m, 20m cut at now) |
| `x=~` with WORK running since 0905 | CHORE 0900–0905 (5m, 25m cut at WORK) |
| `x x=2~1!` with BUILD running since 0830 | `x` closes BUILD at 0913; CHORE 0830–0840; BUILD → 0840–0913 |
| `x=read2~2 x=fix` | READ 0800–0810; FIX 0810–0830 (20m, 25m cut to fit ~2) |
| `x=email1 x=read2~2+` | EMAIL 0815–0820; READ 0820–0830 |
| `x=~0800` | unnamed 0800–0830 (30m) on a fresh row; CHORE/READ stay |
| `x=~0830+` | unnamed 0800–0830 from the end pin |
| `x=~0900` | unnamed 0900–0913 (13m to exact now) |
| `x=~0000` | unnamed 0000–0730 (450m) |
| `x=chore~0800` | CHORE 0800–0830 from its placeholder; its Task Links are recorded and carried |
| `x=2email~0800 x=read` | EMAIL 0800–0810 created; READ 0810–0830 from its placeholder |
| `x=email x=2read~0830+` | EMAIL 0800–0820 created; READ 0820–0830 from its placeholder |
| `x=8~0800` | refuses: takes 10m from BUILD; `add ! to take it: x=8~0800!` |
| `x=8~0800!` | 0800–0840; BUILD → 0840–0900 |
| `x=~0830` | refuses: inside BUILD; fill `x=~0800` or `x=~0900` |
| `x=~0913`, `x=~2359` | refuses: at or after now (0913) |
| `x=~4` | refuses and lists the segments |
| first row at 0020, `x=~~` | 0000–0020 (20m, 25m cut to fit ~~); `x=5~~` refuses at the midnight gate |

Single-quote captures in shells: `bob capture 'x=~'`.

Typing `x=2-` becomes `x=2~` with the caret after `~`; typing `x=build1.` becomes
`x=build1~`, and typing `x=~-` gives `x=~~` (`x=2~-` gives `x=2~~`). The `-` or `.`
swaps only inside an `x=` past token where the swapped text opens the segment picker;
after an index (`~2-`, `~2.`), after `!`, after the second `=`, in `x=#name` (where `-`
and `.` are name content), or in prose it stays literal. A `.` after a plain `#name`
stays name content; spell a dotted name with `x=#sase.md` (the vault holds a `SASE.MD`
session). A `pushd`-style `x=~1` shell expansion cannot be detected, so always
single-quote.

Typing `~` opens the segment picker (`capture-complete` context
`pomodoro_past_segment`). Rows come from today's timeline in tail,
`~1…~N`, head order, each with its suffix replacement, label, kind, edge,
span, minutes, and `needs !` for Pomodoro rows (never after a count of `0`,
which takes no time). Whole-gap clock rows join
them: the open tail and every gap of at least five minutes also get a
`~HHMM` row right after their legacy row, labelled with the whole stretch
(`~1130 gap 1130-1255 · whole 1h 25m`) and measured at the exact current
minute, including the gap just before a running row. A fillable gap with no
legacy row sits where its time falls, newest first. The time before your
first Pomodoro keeps only its `~~` row. Clock rows reuse the `tail` and `gap`
kinds, carry no `index`, and never need `!`.

An empty query lists every row; `~` lists only the head; digits
prefix-match both the index and the four-digit clock, including leading
zeros, so `~0`, `~08`, and `~113` are editing states that list matching
clocks even though `bob capture` still refuses them. Digits with `+` keep
the exact index as an end-edge `~n+` row and offer a gap's far-edge clock
(`~1255+`), never a zero-room `~1130+`; the open tail has no end row because
it ends now. Accepting a row replaces the suffix only, never adds `!`, and
keeps the count, name, repair, close selection, task links, and child logs.
Every offered clock resolves through the same uncovered-stretch helper as
execution, so `x=lunch~1130` dry-runs exactly the reported window.

Inside an all-link tail, completion changes only the token under the
caret: a `:query` offers `task_link` rows and accepting one rewrites the
whole token to `@route:block-id`; an `@` token completes its route or block
ID; a `^` token offers `active_task` rows for its `route:block-id` part.
Add the next link after a space. Child Work Log bullets and inline log text
keep their own completion.

An unnamed token uses the first open untimed placeholder. It does not use a
MEET placeholder. If none is available, name the session. A named token
resolves like `=name`: it reuses an open untimed placeholder, creates a new
row for a completed match or an unknown name, and refuses to target an open
timed row. In a clock-pinned run, a named member also reuses the open untimed
placeholder selected by its name (whole slug, then prefix). It records that
placeholder's Task Links and close outcomes in place and carries the remaining
links to its continuation. If only a running or completed namesake exists, or
there is no match, the named member creates a fresh row; a running namesake
does not refuse the clock pin or shadow a later placeholder. An unnamed clock
member remains a fresh unnamed row, even when a planned placeholder exists.
An all-link parent tail appends requested links after the reused placeholder's
lineup; it never relocates a matching Task Link from another placeholder. On
new rows, links attach to that recording's explicit row. `=*` parks the
recorded tasks without creating a carried continuation.
Resolve, link guards, schedule changes, close outcomes, logs, and ledger writes
share one transaction, so a missing or ineligible task leaves every file
unchanged. After close outcomes, the recording is stamped from the links it
keeps: all retained tasks off-clock gives `[off::]` and `◌ off-clock`; every
other lineup, including no links, gives `[t::]` and `Worked`. A mixed lineup is
Worked. `x=meet` uses the typed duration rather
than the calendar event run. A recorded row is inserted chronologically
among completed rows and before open rows. Carried links keep a continuation
at the source placeholder's slot; when nothing carries, Bob leaves no empty
replacement placeholder. Any running session stays in place and unchanged.
Any capture write leaves the day's timed closed rows in start-time order. For
example, closing a running row can move it above a later closed MEET.

Before recording the stack, Bob checks every member against all timed rows in
today's Pomodoros section. Intervals are half-open, so touching endpoints do
not overlap. The stack is checked as a whole, including its union of windows:

| History under a member's window | Without `!` | With `!` |
| --- | --- | --- |
| No overlap, including a touching endpoint and any count of `0` | Record | Error: `!` is unnecessary; remove it |
| Open timed row | Refuse and teach `x x=…!` | Refuse; `!` never changes open work |
| Closed row leaves one nonempty piece after the full stack is subtracted | Refuse and show the trim | Trim that edge, record, and warn |
| Closed row would be erased or split in two | Refuse | Refuse; `!` only trims an edge |

`!` is required only on members that overlap closed history; it is an error
on every other member. Bob stages the trims before recording any member.
A trim changes only the old row's time span and duration; its name, checkbox,
clock, ID, children, and links stay intact. Other day files are not checked.

Common teaching errors show the exact rewrite:

| Typed | Rewrite |
| --- | --- |
| `x=3-1`, `x=-2`, `x=3-`, `x=fix-`, `x=fix3-1`, `x=3-1fix` | `x=` takes no offset; to start at a segment write the suffix, to end now drop the dash (`x=3-1` → `x=3~1` or `x=3`, `x=-2` → `x=~2` or `x=`, `x=fix3-1` → `x=fix3~1` or `x=fix3`, `x=-` → `x=~` or `x=`, `x=3-` → `x=3~` or `x=3`) |
| `x=+2`, `x=3+`, `x=3+1` | `x=` takes no later offset; use a whole-item start such as `=+2`/`=3+1`, or remove `+` to record the past Pomodoro now |
| `x=fix+`, `x=fix2+`, `x=c++` | The same later-offset teaching, plus spell a name that ends in `+` with `#` (`x=#c++`) |
| `x=3#fix@2` | Give the count once: `x=3fix` or `x=fix2` |
| `x=#fix@3`, `x=#deep-work@3` | Retired `@` glued onto the name: write `x=fix3` or `x=3#deep-work` |
| `x=fix@3`, `x=build@`, `x=build@0` | Retired timing separator: write `x=fix3`, `x=build3`, or `x=build0` |
| `x=3#fix`, `x=#fix` | `#` is only for names a bare start cannot spell: write `x=3fix` or `x=fix` |
| `x=3#build` | Redundant `#`: write `x=3build` |
| `x=deep-work`, `x=deep~work` | A bare name cannot contain `-`; write `x=#deep-work` |
| `x=~0`, `x=3~0` | `~` already names the tail: write `x=~`, `x=3~` |
| `x=~+`, `x=~0+` | To end now write `x=`, `x=3`; to fill since your last Pomodoro write `x=~`, `x=3~` |
| `x=~~+`, `x=~~2` | `~~` already ends at your first Pomodoro and takes no number: write `x=~~` |
| `x=2~01` | No leading zero: write `x=2~1` |
| `x=2~123`, `x=2~08000` | Clocks are four digits (`0000`–`2359`); segments are 1–99 |
| `x=2~2460`, `x=2~0860` | Hours are 00–23 and minutes are 00–59 |
| `x=~2fix`, `x=~2#deep-work` | The suffix comes last in `E`: write `x=fix~2`, `x=#deep-work~2` |
| `x=2~1~2`, `x=2~~1` | One segment suffix per item |
| `x=3~1!+` | `+` belongs to the suffix, before `!`: write `x=3~1+!` |
| `x=2~1,3` | A comma list is a drop: write `x=2=~1,3` |
| `x=b~2` in `x=a x=b~2` | A run hangs from one place: a start suffix goes on its first item, an end suffix on its last; write `x=a~2 x=b` or capture them separately |
| `x=b~1!` in `x=a~2 x=b~1!` | A run hangs from one place; keep one suffix or capture them separately |
| `x=*3`, `x=build*3` | Put the task selection after a second equals: `x==*3`, `x=build=*3` |
| `x=question0!` | A count of `0` takes no time from another session: write `x=question0` |
| `x=/build`, `x=*build` | `x=` records one session; it cannot split or merge |
| `x=1!2`, `x=!2` | Put the task selection after a second equals: `x==1!2`, `x==!2` |
| `x=fix!2` | Put the task selection after a second equals: `x=fix=!2`; to also repair, write `x=fix!=!2` |
| `x=3x` | Close-shaped name: write `x=3#x` |
| `x=a$b`, `x=#"a$b"` | The `=name` name error: names follow the same byte rules as `=name` and `=#"…"` |

An unfinished name such as `x=#`, `x=3#`, or `x=#"DEEP` remains incomplete
and asks for `pomodoro_name`. A trailing `@` is a retired separator, and its
teaching rewrite glues the count to the name.
Close dangles such as `x==1,` and `x==~` need `pomodoro_close_task`, while
`x= 2` needs `pomodoro_close_log_text`. Oversized block counts use the
existing start-family “too large” wording.

Human output says `recorded` (or `would record` in a dry run), numbers stack
members as `1 of 2`, adds a segment clause (`at the start/end of …`, `since NAME`,
`before NAME`) and a cut note (`Nm cut at now/WORK`, `cut to fit ~n`), and prints
each trim once as a warning. JSON reports
each member as `kind: "pomodoro_past"` with `pomodoro_past` details for its
target, window (plus `requested_minutes`/`cut`/`wall`/`fit` when cut), segment (on the
suffix carrier), close time, line, trims, stack position (plus `pin` for pinned runs),
and existing close summary. A clock-pinned segment reports `kind: "clock"`, `raw`
(`~HHMM` or `~HHMM+`), `edge`, and the whole stretch's `start`/`end`/`minutes`; its
target `source` is `placeholder` when a named member reuses an open untimed match,
and `created` otherwise. The batch `pomodoro_blocks` marks `recorded` and `trimmed` rows;
each trim also has warning code `pomodoro_past_trim`. A past record has no
top-level `pomodoro_close`, because it is not a close of the running row.
See [Capture JSON](reference/json-capture.md#capture-and-protocol-helpers).

At `BOB_NOW=2026-11-04 09:21`, the boundary is 09:25:

| Draft | Result |
| --- | --- |
| `x=build` | BUILD 09:00–09:25, closed at 09:21 |
| `x=build2 x=fix3` | BUILD 09:00–09:10; FIX 09:10–09:25, closed at 09:21 |
| `x=3!` over closed PLAN 08:55–09:20 | Record 09:10–09:25; trim PLAN to 08:55–09:10 and warn |
| `x=3` while WORK is open 09:00–09:25 | Refuse; close first with `x x=3!` |
| `x=3` after starting a session at 09:21 | Touches its 09:25 start, so record 09:10–09:25 before it |
| `x=3` at 00:05 | Refuse because it would start before midnight |

Useful idioms are `x=3 =` to record the past and start the next session,
`x x=fix3!` to close the running session before recording a past FIX block,
and a typed timeline such as `x=email1 x=build3 x=fix2`. Single-quote
tokens containing `!`, `*`, or `~` in Zsh (for example,
`bob capture 'x=3!'`).

#### Filling gaps

[Gap Time](gap-time.md) is the time inside today's span that no session
recorded. To account for a gap afterwards, record it with a clock pin at
the gap's start. The whole-gap picker rows
(`~1130 gap 1130-1255 · whole 1h 25m`) and the `fill` tokens the
[`day_span` block](gap-time.md#fills) reports use the same `x=~HHMM`
spelling, and each records exactly the interval it reports. When that
stretch already has a [Gap Note](gap-notes.md), the picker label appends
`· ◦ <first note>`; the replacement stays `~1130`.

A start that settles a back-gap, an unplaced `x=` tail record, or a late
close can offer one Gap Note. Real captures print the offer's dim hint
and add additive `gap_note` JSON (`offer` plus `written: null`).
`-g/--gap-note TEXT` writes that pin in the same atomic batch and
reports `written` instead of an offer; it refuses `gap_note_unasked`
when there is no offer. A partial fill moves the note to the rest of its
stretch (`◦ gap note 11:55 → 12:10`), and a whole fill still warns
`gap_note_covered` (`fill 11:15–13:15 covers gap note "lunch" (kept, now
covered)`).

Most gaps are life rather than work, so keep standing tasks for meals,
family, errands, commute, and rest in an off-clock area note. `#off` on
each task works, and so does `offclock: true` (or a matching
`offclock_types:` list) on the area:

```markdown
---
type: [[area]]
offclock: true
---
## Standing
- [ ] #task Lunch ^lunch
- [ ] #task Family time ^family
- [ ] #task Errands ^errands
- [ ] #task Commute ^commute
- [ ] #task Rest ^rest
```

Then name the session, pin its clock, park the task, and link it:

```text
x=lunch~1130=* @love:lunch
```

This records LUNCH from 11:30 to the end of that uncovered stretch on a
fresh row, or in the open LUNCH placeholder with the standing task appended
after its lineup. `=*` parks it, so the task stays
open for the next meal and no continuation is carried. Because every kept
link is off-clock, the row is stamped `[off::]` and reported as
`◌ off-clock`: it covers the gap without adding Worked minutes. Put a Work
Log in child bullets (`- 1 Ate before the school run`), never on the
link-only parent line.

- **Counted links decide the clock.** A fill is off-clock only when every
  task it keeps after close outcomes is off-clock
  ([Which clock a session is on](#which-clock-a-session-is-on)). A mixed
  lineup is Worked, and so is an unlinked fill such as `x=lunch~1130`.
  `x=` has no task-free off-clock marker; link an off-clock task instead.
  `%o:off` marks only a new task.
- **Exact minutes.** Clock fills stop at the exact current minute: an open
  gap from 09:00 fills 13 minutes at 09:13, not the 15 a plain `x=` rounds
  up to, and nothing records past now. An untyped member takes the whole
  remaining stretch even when it is not a multiple of five minutes.
- **Placeholders stay put.** A clock fill always writes its own closed row.
  Planned `()` rows, their names, and their Task Links stay byte-identical,
  even when the fill's name matches one.
- **Tokens stay anchored.** A copied `x=~1130` fills what remains of the
  stretch at 11:30. Once another recording covers 11:30, it refuses and
  offers the nearest executable fills, if any; it never moves to a
  different gap.
- **Gap Time moves by the recording.** Filling an internal gap shrinks Gap
  Time by exactly the recorded minutes. Filling the open tail extends the
  span and tracked time together and adds no Gap Time.

### Chaining session operators on one line

The eight whole-item Pomodoro session operators — `+[N]`, `-[N]`, `++[N]`,
`--[N]`, `=`/`=<X>`, `=name`, `[N]x[<N>][!<M>][~<K>]`, and `x=E[s][!][=X]` — may share one physical line when
whitespace separates them (a sized close comes first on its line, after any
`+`/`-`/`++`/`--` moves: `x 2x faster` logs `2x faster` and `= 2x` stays task
text, while `--1 2x!2` and `2x =` still chain):

```bash
bob capture '+2 x'
bob capture 'x ='
bob capture 'x =bugs'
bob capture 'x =~2'
bob capture '=~2 +2'
bob capture 'x x=3!'
bob capture 'x=3 ='
```

Recognition: the line must hold at least two whitespace-separated tokens and
every token must be a session token — one the whole-item session parsers
would claim as a standalone one-line item, near misses included. A single
token is never a chain, so single-token behavior is byte-identical. Otherwise
the lead (maximal session-token prefix) splits at its last whole-item close
(the owner), the trail (maximal session-token suffix trimmed to begin with a
start or close token) runs after, and the entry is every token after the
owner before the trail. A line with no close in its lead is one item (`+2
more`, `=3 more`, and `++3 plan` keep their shape errors, `Plan +2 x` and
`- foo` stay prose). `-2 x wired the lexer` shortens then closes with the
entry, `x wired the lexer =` closes with the entry then starts, and `x got
a +1` keeps `+1` as text. `x 1,3` and `x1 !2` keep the no-spaces hint
because `1,3` and `!2` are not chain tokens.

Tokens run left to right exactly like blank-line items: `+2 x` extends then
closes, `x =/` closes then splits the next Pomodoro, `=/ =` splits then starts, `x =` closes then starts the next future Pomodoro (a session switch
in one line), `x =bugs` closes then starts the open `BUGS` session,
`x2 =3` closes keeping task 2 in progress then starts a
15-minute session, `= +2` starts then extends, `=bugs +2` starts `BUGS`
then extends it, `x =~2` closes then starts without link 2 of the next
lineup (while `x~2 =` drops link 2 of the running session and then
starts), `=~2 +2` starts without link 2 then extends, and `--2 +` shifts earlier
then extends. Staging, rollback, and `--dry-run` match blank-line batches:
later tokens see earlier staged edits through `CaptureBatchPlanner`, and any
failure rolls the whole batch back. Output is per token: one JSON/human
result per operator, and `capture-parse` reports one `items[]` entry per
token with per-token ranges sharing the physical line numbers.

Child lines attach to the line's `x` item — or to the last `x` when the
line closes twice — so `x =` plus `- 1 wired the lexer` logs the entry then
starts, and `-2 x` plus bullets shortens then closes. When the line has an
inline entry, children attach to its owner, so the mixing error fires.
With no `x` on the
line, children still attach to the last token's item and fail that token's
existing shape rule, so a chain line with children never becomes a prose
task — including bare-first chains such as `+ x` with a child bullet. A
chain whose `x` is not last nests its item ranges: the close item's range
runs from its token through its last bullet, so it contains the ranges of
the later tokens on the parent line. An inline owner never nests siblings:
its range runs from its token through the entry's end (or its last child).
Item ranges therefore nest or stay disjoint; they never
partially overlap.

Spacing is significant: `= -2` starts a 25-minute session then shortens it
by 10 minutes, while `=-2` is one start with a 10-minute offset; likewise
`=bugs +2` starts `BUGS` then extends it, while `=bugs+2` is one start of
`BUGS` 10 minutes later. Lines made
only of bare operators are newly recognized chains (`- -`, `+ -`, `= =`,
`-- --`, `- - -`); they used to be prose. Runtime guards apply per token in
order (`x -2` closes then fails because nothing is running; `= =` fails on
the second start), and forced `--route`/`--section`/`--task`/`--task-ref`/
`--drawer`/`--clip` fail on the first chain token.

Single-quote the argument: zsh expands a leading `=word`, so write
`bob capture '+2 x'`. Positional args are already joined with spaces, so
`bob capture +2 'x'` also works. Task/link forms, markers, `@@`, and prose
never chain, the JSON contract is unchanged (`schema_version` 1, no new
keys), and no SASE memory changes.

### Project notes

Use a leading or trailing `@<route>^<block-id>@` marker to create a brand-new
sub-project note instead of a task. A `#<pomodoro>` name after the seal
(`@<route>^<block-id>@#<pomodoro>`) picks the Pomodoro that ` :<id>` Task
Links go under. Task bullets name their IDs with a ` :<id>` (link
into the Pomodoro) or ` ^<id>` (name only) anywhere in the bullet's trailing
marker run: `- Draft the memo %s2 :draft-memo` schedules and names the
task, and a lone ` :` / ` ^` ending a bullet is its unfinished ID. A ` ^<id>`
on a nested line [names that line](#naming-a-requirement-or-note), while a
nested ` :` still belongs to the bullet. To also be offered the new
note's open tasks, write `@<route>:<block-id>@` instead; see
[Offer a new project's tasks](#offer-a-new-projects-tasks). For example:

```text
Finish the Google exit packet! @cash^goog-exit@#admin
- Draft the resignation memo :draft-memo
  - keep it short
- Call Morgan Stanley about the 401k :call-ms
- Collect the equity paperwork ^equity-docs
- **Future Work**
  - Revisit the severance terms
```

This creates `cash_goog_exit.md`:

```markdown
---
parent: "[[cash]]"
template: "[[new_project]]"
type: "[[project]]"
status: wip
created: 2026-09-29T14:31:07-0400
---

- [ ] #task #prj Finish the Google exit packet! #hide ^prj

## Tasks

- [*] #task Draft the resignation memo [type:: ADMIN] [created_at:: 2026-09-29T14:31] [created::2026-09-29] ^draft-memo
	- keep it short
- [*] #task Call Morgan Stanley about the 401k [type:: ADMIN] [created_at:: 2026-09-29T14:31] [created::2026-09-29] ^call-ms
- [ ] #task Collect the equity paperwork [created_at:: 2026-09-29T14:31] [created::2026-09-29] ^equity-docs

## Future Work

- Revisit the severance terms
```

In the same atomic write, it appends two links to the daily note's `ADMIN`
Pomodoro, in source order — creating the future placeholder
`- [ ] () — ADMIN` first when no open `ADMIN` Pomodoro exists:

```markdown
- [ ] () — ADMIN
  - [[cash_goog_exit#^draft-memo]]
  - [[cash_goog_exit#^call-ms]]
```

A named `#admin` keeps each linked ` :` task's type and adds missing types to
the destination name, using the same landing rule as other named captures. Without
`#admin`, each linked ` :` task places by its own effective type — a created
`— T` placeholder when the ledger holds no entry for it — the same
selection rule `@route:id` uses.

This mirrors the Obsidian Bob Navigation Hotkeys command **Create project
note from task**, so CLI-created notes are indistinguishable from
hotkey-created ones — including the `template: "[[new_project]]"` line, which
the Obsidian flow inherits from `_templates/new_project.md` and never strips.
The CLI renders the note directly and never reads that template.

The `@` seal sits immediately after the block ID, before any `#` component.
An `@` can never be part of a route, block ID, or Pomodoro-name prefix, so the
seal takes nothing away: block IDs accept only letters, digits, and `-`, and a
trailing `@` would otherwise be a hard error. `@sase:deep-fix#bugs+` stays a
valid Pomodoro-linked task naming the Pomodoro `BUGS+`.

The filename is `<route>_<block-id with every '-' replaced by '_'>.md` at
the vault root. The route arrives lower-cased from the marker parser; the
block ID keeps its authored case. `parent` is `"[[<route>]]"` — every capture
route is a vault-root file, so the `[[path|basename]]` form never applies.
`created` uses the `YYYY-MM-DDTHH:mm:ss±ZZZZ` shape the template's
`tp.file.creation_date` writes, controlled by `BOB_NOW` like every other
capture date.

The `^prj` line is `- [ ] #task #prj <body> #hide ^prj`, where `<body>` is
the item's normalized parent text, never truncated. It is `[ ]` normally and
`[?]` when a scheduled property was resolved; it is never `[*]` and never
linked. `bob task reconcile` reconciles derived Blocked state later, as it
does for every other capture.

`%p<N>` writes `[priority::<value>]` inline on the `^prj` line, before
`#hide ^prj`, and a rolled `%p<N>` date still writes its
`🗓️ **SCHEDULE LOG**` child under `^prj`. A resolved scheduled date itself
lands as `[scheduled:: YYYY-MM-DD]` on the `^prj` line, with the other task
metadata, and `^prj` keeps capture's documented `%s<N>` `[?]` rule.
`bob projects sync` never writes frontmatter `scheduled`.

Authored child bullets are re-routed into the new note rather than nested
under the captured line. A first-level whole-bold container with nested
authored bullets becomes a `##` section at the end of the note. Its title is
preserved verbatim, and its nested bullets are copied as `- <body>` lines.
Two sections whose titles normalize equally (trimmed, whitespace-collapsed,
casefolded) merge into one in source order. Plain uppercase container bullets remain ordinary content. A first-level bullet ending with a
task ID always takes the task branch instead — naming it states the intent,
so a bold container with a ` :<id>` / ` ^<id>` still renders as a task. Every
other first-level authored bullet becomes a
`- [ ] #task <body> [created_at:: YYYY-MM-DDTHH:MM] [created::YYYY-MM-DD]`
line inside `## Tasks` (a body that brings its own `[created::]` keeps it and
gets no `created_at`), with its
nested authored bullets rendered one indentation unit beneath it; an authored
checkbox status is preserved, and a plain uppercase bullet stays ordinary task content. An authored `TASKS` section merges into the generated
`## Tasks` section instead of adding a duplicate header. With no authored
task children, the note keeps the template's placeholder line
`- [ ] #task (REPLACE WITH TASK DESCRIPTION) [created::YYYY-MM-DD]` under
`## Tasks`, date-only. The `^prj` line carries no `created`, so it gets no
`created_at` either.

A task ID token is one whitespace-free token with a `:` or `^` sigil
followed by at least one character, where the first character after the sigil
is an ASCII letter or digit — so `:)`, `:-)`, and `:(` stay prose. It counts
only as the last word of a first-level bullet's text, after that line's
item-wide markers (`%s<N>`, `%p<N>`, `%…`, trailing `@route…`) are set aside:
`- Draft memo :draft-memo %s2` and `- Draft memo %s2 :draft-memo` both
schedule the task and write `^draft-memo`, because `%s2` is a line-owned
edge directive. The token is stripped from the rendered body
and appended as the last token of the rendered task, after `[created::…]`.
A `:` task renders as `[*]`, or `[?]` when the project resolved a scheduled
date, and gets its `[[<stem>#^<id>]]` Task Link — unless that date is in the
future, in which case the note is blocked (§13.3): the task renders `[?]`
plus `#prj_is_blocked` and stays unlinked, with a `not_linked`
(`project_schedule`) report; a `^` task keeps an authored checkbox status,
or `[ ]` without one. The ID must satisfy the shared
block-ID rule (`A-Z`, `a-z`, `0-9`, `-`); `prj` in any letter case is
reserved. A bare trailing `:` or `^` is an unfinished ID and fails with a
message naming the ` :<block-id>` / ` ^<block-id>` spelling.

#### Relationships on a new project's tasks {#project-task-relationships}

`&`, `*`, `~`, and `~~` modifiers at the end of a first-level task bullet
belong to that task, not to the project. They sit on either side of its task
ID, its `%` directives, and a seal typed on the same bullet, in the create and
offer forms alike. Task bullets are the ones that become `## Tasks` entries,
so a bold bullet with a task ID or a checkbox counts and a bold section does
not.

```text
Release @work^spring-clean@
- Draft notes ^notes &review:brief
- Proofread &-
- Publish :ship &^approval
- Get approval ^approval ~^notes|"related to"

Notify team @ops &^ship
```

This creates one project and one ordinary task. Draft notes waits on a vault
task, and Proofread waits on Draft notes. Publish waits on Get approval, so it
is saved Blocked with no Task Link, and Get approval rises to Next. Notify
team waits on Publish. The [pickers](#picking-project-tasks) write the `-` and
`^id` forms for you.

The draft-local forms work the same way:

- `-` is the first-level task bullet directly above. Notes and requirements
  nested under that bullet do not count. The first bullet has nothing above it
  (`local_ref_no_previous`). `-` does not skip over a bold section, a move, or
  a choice (`local_ref_not_a_task`); name the task and use `^id` instead.
- `^id` finds a task bullet's own ` ^<id>` or ` :<id>`, earlier or later, in
  this project, in another new project, or on another item. A moved task's ID,
  `prj`, and the project's slug are not targets.
- An ID must be unique in the note it lands in. The same ID in two notes is
  fine until a reference names it (`local_ref_ambiguous`).
- A new project's tasks wait while the project waits. So the project cannot
  wait on its own tasks, on a task filed into its note, or on a sub-project's
  tasks, directly or through other tasks (`local_dependency_cycle`).

A task that ends up blocked gets no Task Link and no offer. This holds for
` :<id>` tasks, for moved tasks, and for the offer form, wherever in the draft
the blocking `&` or `*` is written:

- The blocked task keeps its ID and its new prerequisite, and it is
  `[?] Blocked`. Ready prerequisites rise to Next, but a project's `^prj` does
  not. The project's other tasks are linked and offered as usual.
- A project that waits on another task links and offers none of its tasks.
- A link that is held back creates no Pomodoro entry.
- A later task bullet or item that closes the last prerequisite unblocks the
  task but does not link it.

The preview gives the reason under the project, and JSON reports it in
`task_link_guards[]`:

```text
⛔ ^hotel not linked (waits on [[home.md#^milk]]) · promoted home.md#^milk
```

Below that, the preview prints one line per dependency or relation. One project
can print lines for several tasks, so each line names the task bullet that owns
the modifier:

```text
⛓ "Book hotel" would depend on "Buy milk"  home.md ^milk  [ ] Ready
🧱 "Book hotel" would block "Old work"  work.md ^old  [ ] → [?] Blocked
🪢 "Pack bags" would link to "Call bank" · related to   home.md ^bank
🪢 "Old work" would now link to "Pack bags" · after   work.md ^old
```

The owner comes first, except on a `~~` line: there the other task holds the
link, so it comes first and the owner follows. When two owners in one project
have the same title, their lines add the block ID after it, as in
`⛓ "Same" ^same-2 would depend on "Buy milk"`. An ordinary capture has only one
owner, so its lines leave the owner out. JSON names both ends of every edge
either way.

A `~` or `~~` link does what it does for any other new task. Task bullets are
written from top to bottom, each one's `&`, then `*`, then its links, and
references to later items last:

- Both ends get their `LINKS` and `LINKED FROM` lines, and `||` hides the
  label once the capture is saved.
- A label that [cancels](task-relations.md#17-cancel-labels),
  [completes](task-relations.md#18-complete-labels), or
  [merges](task-relations.md#21-merge-labels) its source works through `~~`,
  whether that source is a vault task, another task bullet, a moved task, or a
  later item. Through `~` the new task would be the source, so it is refused.
- A task that one of its own project's bullets closes gets no Task Link and no
  offer. A bullet below that one can wait on the closed task and still be
  linked.

A modifier that cannot apply refuses the whole draft before anything is
written, in a dry run too. The `local_ref_*` codes are listed under
[Dependencies within one capture](#dependencies-within-one-capture). A finished
task bullet (`- [x] …`) cannot own `&` or `*`, and `*` cannot name one.

| Where the modifier is | Result |
| --- | --- |
| End of a first-level task bullet (`- Book hotel &home:milk ^book`) | Belongs to that task |
| Another item, naming a task bullet (`Call hotel &^book`) | Belongs to that item |
| A nested note or requirement, a bold section, or a bullet with no other text | `misplaced_project_relationship` |
| A `- ^<id>` / `- :<id>` move or a `- ^^` choice | `move_bullet_text` / `move_choice_text`, as for any other text |
| The project's own line | `dependency_unsupported_target` |

A project note with at least one ` :` task reads the daily note and needs a
`## Pomodoros` section; with none, it does not read the daily note for ledger
placement (the offer form also reads it when a task is eligible to be offered,
as described under [Offer a new project's tasks](#offer-a-new-projects-tasks)).
A move can still rewrite daily notes during vault-wide link repair, even when
the item creates no ` :` link. Missing
file, no eligible Pomodoro, multiple open timed entries, and "ledger already
contains `[[…]]`" errors reuse the existing Pomodoro-task messages. The note
and the daily note are staged together, so any failure writes nothing, and
later batch items see the staged daily note. Only one named Pomodoro may be
created per item, and every link lands under it in source order.

A `#pomodoro` name with no ` :` task or `- :<id>` move bullet is rejected:
`` `#admin` picks the Pomodoro for ` :<id>` task links, but no task bullet
ends with ` :<id>`; add one or remove `#admin` ``. A `- :<id>` move bullet
also satisfies the name. A task ID anywhere else in a project-note item —
on the parent line, or on a nested bullet — is rejected as misplaced: the
project's own task is always `^prj` and is never linked. Other violations
fail before any write: an invalid or reserved ID (`` task ID `draft_memo`
may use only A-Z, a-z, 0-9 or '-' ``), two IDs that compare equal in one item
(`` task ID `x` is already used on line 2; rename the task on line 4 ``), an
empty remaining body, or an authored checkbox on a `:` task (`` `:foo` makes
the task Next and links it, so it takes no `[x]` checkbox; remove the
checkbox or write ` ^foo` to keep it ``).

Retired forms fail with a message that teaches the new spelling.
`@cash^goog-exit+` →
`` `@cash^goog-exit+` is retired: a project note is sealed with `@`. Write
`@cash^goog-exit@`, or `@cash:goog-exit@` to also choose which of its tasks
to link (`@cash+goog-exit` adds a sub-bullet under that task) ``, and
`@cash:goog-exit+` →
`` `@cash:goog-exit+` is retired: a project note is sealed with `@`. Write
`@cash:goog-exit@` to choose which of its tasks to link, or
`@cash^goog-exit@` to link none (`@cash+goog-exit` adds a sub-bullet under
that task) ``. With a `#bugs` name, both suggestions keep it
(`@cash:goog-exit@#bugs`) and the sub-bullet hint is dropped. A misordered
`@` also teaches the fix: `@cash^goog-exit#bugs@` (or `@cash:goog-exit#bugs@`)
→ `` put the project-note `@` right after the block ID:
`@cash^goog-exit@#bugs` (an `@` after `#bugs` would be part of the Pomodoro
name) ``. Text after the seal is refused the same way (`@cash:goog-exit@x`,
`@cash:goog-exit@@`, and `@cash:goog-exit@+` →
`` the project-note `@` ends the marker: write `@cash:goog-exit@` or
`@cash:goog-exit@#<pomodoro>` ``), and `@cash+goog-exit@` explains that `+`
adds a sub-bullet while a new project note is `@cash^goog-exit@` (or
`@cash:goog-exit@`). `@cash^goog-exit#bugs` is refused; a task type needs a
separate `#bugs` token. To link a task under a Pomodoro, use
`@cash:goog-exit#bugs`. A leading `^cash:goog-exit@` is not a capture form
(`` `^route:block-id@` is not a capture form; create a project note with
`@route^block-id@` ``).

The parent note `<route>.md` must already exist and be an area or
non-terminal project note — the same rule `bob capture-targets` lists routes
by. A missing parent fails with
`cannot create a project note under <route>.md: note does not exist (run 'bob capture-targets' to list routable notes)`;
a parent that is neither area nor project fails with
`... note is not an area or project note`, and a done or canceled project
fails with `... note is a <status> project`. Parent reads see earlier batch
items, so a later item can parent onto a note an earlier item created. When
`<route>_<id>.md` already exists on disk or was already staged earlier in the
same batch, capture fails with `project note already exists: <path>` and
writes nothing. A move edits the parent only to remove the moved blocks and
repair their inbound links; it replaces the parent after the new note and all
other move destinations. The same atomic write lists the new note in the
parent's `## Projects` catalog (and retires a leftover
`- 🧩 **Sub-projects:**` line). A damaged `[!projects]` region refuses the
capture with `projects_catalog_damaged` and writes nothing.

Line-owned clips work on `## Tasks` rows, their nested lines, and bold
sections. On a `## Tasks` row the clip becomes children of that row; when
the row also owns requirements it is canonicalized into the row's
`**Notes**`. On that row's nested requirements and notes the clip nests
under them or splices at a slot. On a bold section (`- **Research**` /
`  - %c` or `- **Research** %c`) the clip lands under `## Research`.

These stay refused: the parent line `@route^id@ Title %c` (which has no
unambiguous home) and `--clip`, move bullets (`- ^a %c`, `- :a %c`,
`- ^^ %c`), and first-level task-minting slots (`- %c`). Forced destination flags
(`--route`, `--section`, `--task`, `--task-ref`, `--drawer`) keep
`@tokens` literal, so they never reach this family. `%s<N>` and `%p<N>` are
allowed and behave as described above. A `=<X>` / `=x` suffix is rejected on
project notes with a message naming `@<route>^<block-id>@`; `!` stays
reserved for the sub-bullet toggle and is not accepted on this family; a
`@@<route>^<id>@` or `@@<route>:<id>@` declaration fails with `invalid @@
declaration: @@ takes a route (@@foo)`; and an empty block ID
(`@<route>^@`, `@<route>:@`) fails with the family's existing "requires a
block ID" wording. A solo `@<route>:<block-id>@` with no body gets the
missing-text error; it is never read as a link.

#### Moving parent tasks in {#moving-parent-tasks-in}

A first-level bullet in a sealed project-note item can move an existing open
top-level task from the item's parent note into the new note. The `- ^` / `- :`
picker works with both the `@<route>^<id>@` and `@<route>:<id>@` seals. The sigil is the
whole bullet body, with no task text before or after it:

| First-level bullet body | Meaning |
| --- | --- |
| `<text> ^<id>` / `<text> :<id>` | Unchanged: create a new Ready / Next task with that ID |
| `^<id>` | Move the parent's open top-level task into this slot |
| `:<id>` | Move it, make it Next, and link it as `@<new-note>:<id>` would |
| lone `^` / lone `:` | Unfinished move; the editor opens a picker and `bob capture` refuses it |
| `^<id>` / `:<id>` followed by anything | Teaching error; put new-task text before a trailing ID instead |
| lone `^` / lone `:` followed by other words | Unchanged prose; it is not claimed as a move |

For example, this draft moves two tasks out of `cash.md`, keeping the first
task between the two newly authored tasks and linking the second under
`ADMIN`:

```text
Finish the Google exit packet @cash^goog-exit@#admin
- Draft the resignation memo :draft-memo
- ^equity-docs
- :call-ms
- Book the lawyer
```

The generated `cash_goog_exit.md` has those tasks in draft order under
`## Tasks`. Existing moved blocks keep their children, drawers, and IDs; task
links to moved tasks follow the new path. Each moved open task is stamped
fresh, like Ctrl+Shift+M, and move-only drafts do not leave the generated task
placeholder. The `:` move uses the existing-task link behavior: it becomes
Next and the link lands under `#admin`, or under the task's effective type
when the item has no `#name`. An already-linked task keeps its existing link
in place after path repair and does not gain a second link.

Only first-level `-`, `*`, or `+` bullets in a sealed project-note item are
move bullets. A sealed project-note bullet starting with `.` becomes `^`
(`- .` types `- ^`, `- ;` types `- :`, and `- ^.` types `- ^^`), and Undo
restores the literal key. IDs use the shared `A-Za-z0-9-` block-ID rule; `prj` in any
letter case is reserved. Moved IDs share a namespace with IDs authored in
the same item. A shared lexer claims move bullets from the raw line before
trailing task IDs are stripped, so item-wide modifiers cannot turn a line
into a move. Escapes, inline code, and wikilinks keep precedence: `- \^a`
creates a task whose text is `^a`. Nested `  - ^` lines, note lists,
`@route+id` items, and non-project-note items keep their existing meanings.
An item's `#pomodoro` name treats `- :<id>` and an unfinished `- :` as a
link for the unused-name rule; a complete `- :<id>` reports
`pomodoro_project_note` mode.

#### Choosing parent tasks in {#choosing-parent-tasks-in}

Use `- ^` when you know a task's ID. Use `- ^^` when you want to see the
parent's open tasks and sort several of them into the new project. `- ^^` is
one exact first-level bullet body in a sealed project-note item; the project
marker may be on the parent line or a sealing child line. It works with the
`@<route>^<id>@` and `@<route>:<id>@` seals. It is not a task ID or an
unfinished `- ^` picker query, and it adds no task by itself.

In Bob Mac Capture, Return opens a Move card before capture writes anything.
Nothing is selected initially; Escape returns to the draft without writing.
Each selected row is expanded server-side as if the matching `- ^<id>` or
`- :<id>` bullet had been authored at the `- ^^` line. `^` moves the task;
`:` moves it and links it into today's plan. The card's highlighted row is not
selected by focus. Picks are inserted at the `^^` slot in the order the tasks
appear in the parent note, regardless of the order they were selected. The
submitted draft is not rewritten.

The marker claims no block ID and contributes no task ID to the item's
namespace. On the create form, an unused `#name` counts as a possible link
(like an unfinished `- :`); capture checks the chosen answers and refuses if
the name still has no link. The capture remains one guarded batch: cancellation or any
refusal leaves notes and the daily ledger unchanged.

The grammar and teaching errors are:

| First-level bullet body | Meaning or diagnostic |
| --- | --- |
| `^^` | Move choice; complete parse, answered after Return |
| `^^ text`, `^^^`, `^^x` | `move_choice_text` |
| `[ ] ^^` (any checkbox) | `move_bullet_checkbox` |
| `^^` with nested bullets | `move_choice_nested` |
| A second `^^` in the draft | `move_choice_duplicate`, naming the first line |
| `::` | `move_choice_colon`; teaches `- ^^` and choosing `^` or `:` |
| `\^^`, `` `^^` ``, nested `  - ^^`, non-project items, `@file` lists, or `@route+id` items | Unchanged from today |

The four new diagnostics keep these messages (the sealed route supplies
`<route>`):

| Code | Message |
| --- | --- |
| `move_choice_text` | `` `- ^^` takes no other text; leave it alone on its line to choose tasks from cash.md `` |
| `move_choice_nested` | ``notes under `- ^^` are not supported; add them after capture`` |
| `move_choice_duplicate` | ``only one `- ^^` per capture; the first is on line 4`` |
| `move_choice_colon` | `` `- ::` is not a picker; write `- ^^` and choose `^` or `:` for each task `` |

`capture-parse` keeps this draft complete in `project_note` mode (or
`pomodoro_project_note` when an explicit `:` link exists), with no `needs`.
It adds a `project_task_move_choice_marker` span over both carets and an
additive `sub_bullet_move_choices` array beside `sub_bullet_moves`, at the top
level and per item. The array is omitted unless at least one choice exists;
within it, entries are `null` or `{range}` (the range covers both carets).
The `^^` line keeps an empty `sub_bullets` body, a null
`sub_bullet_task_ids` entry, and a null `sub_bullet_moves` entry, so older
clients do not mistake it for an unfinished `- ^`. Human parse output says
`move choice ^^`. The capture grammar revision advances from 10 to 11.

At a lone `- ^` with an empty query, `capture-complete` adds
`action_continuation_keys: ["^"]` and
`action_continuation_aliases: {".": "^"}`; the key is not offered for `- :`, a
non-empty query, or text outside a sealed project-note item. With the picker
open and an empty filter, typing `.` inserts `^` exactly as the continuation
key does, leaving `- ^^`. At `- ^^`,
including with the cursor on either caret, no `project_task_move` context is
returned and the picker stays closed.

The capture preview leaves the project unchanged and adds a moves-band line:
`↪ Asks about cash.md's 25 open tasks on ↩`. Its ghost hint is
`choose from cash.md's 25 open tasks on ↩`. The structured rows and their copy
are described in the [move-choice JSON contract](reference/json-capture.md#move-choice-results).
With 12 available parent tasks and no authored move bullets, `move_hint` is
`{parent, open_count: 12}` and the human hint reads: `hint: '- ^' moves one of cash.md's 12 open tasks into this project; '- ^^' lets you choose several`.

##### Choosing from a terminal

`-m, --move-in PICKS` answers `- ^^`; it is repeatable and unions its values.
Numbers resolve against the rows rebuilt at execution time. Keys are the
stale-safe row keys Bob returns (and are what editor clients send).
The option help reads: `Answer a - ^^ move choice: none, all, or a comma list of row numbers and keys; a leading : also links; repeatable`.

| Pick | Meaning |
| --- | --- |
| `3` or `cash.md#^call-ms` | Move that row |
| `:3` or `:cash.md@1a2b3c4d` | Move that row and link it |
| `^3` | Synonym for `3`; a leading `^` on a key also means move |
| `all` | Move every enabled, unlocked row without linking |
| `none` | Move nothing; the `^^` slot contributes no move |

With no picks, the `^^` line contributes nothing; the existing generated task
placeholder appears only if the new project has no other task bullets.

There is no `:all`. Quote `^3` in zsh when `EXTENDED_GLOB` is enabled.
Tokens outside these forms are usage errors. `none` or `all` mixed with any
other pick refuses with `move_choice_conflict`. A key or number that no longer
resolves refuses with `move_choice_stale` and fresh rows; a locked or disabled
row refuses with `move_choice_refused`. `-m` without a `- ^^` refuses with
`move_choice_unasked`.

`-p, --pull-in` answers successor offers and never answers the move slot.

`-x, --complete-offer` and `-X, --cancel-offer` resolve successor offers
in the same commit instead of pulling them in: `-x` marks rows Done,
`-X` cancels them with an optional inline reason (`-X 3=why`). Both are
repeatable; `-x` accepts a comma list and `-X` addresses one offer per
flag. Each closed row carries the draft's `[closed_at::]` minute, the
same minute as a reason's Cancel Log entry. A verdict counts as an
explicit pull-in choice, `-p all` skips
verdict rows, and one row in two of `-p`, `-x`, and `-X` (or `-X` twice
for one row) is the write-free `offer_verdict_conflict` refusal. See
[task-dependencies.md §12.14](task-dependencies.md#1214-cli-selection).

A dry run without `-m` is valid: it treats the choice as `none` and lists the
available rows. A real capture with `- ^^` always needs an answer, including
`-m none`; without an answer it refuses with `move_choice_required`. There is
no opt-in guard flag. If there are no selectable rows, a
dry run stays `ok: true` and reports a warning, while a real capture refuses
with `move_choice_empty`. These checks follow Pomodoro override and lexical
or move-bullet refusals, then run before `pull_in_choice_required` and
`inbox_route_choice_required`. Every refusal is write-free and carries the
move-choice payload so a client can reopen the card.

The remaining refusal is `unused_project_note_pomodoro`: when a `#name` needs
a link and no other `:` link exists, the answers must add a Task Link under
that name. A `:` choice with `adds_link: false` does not satisfy it. Capture's
exact refusal ordering and row fields are in the
[move-choice JSON contract](reference/json-capture.md#move-choice-results).

An unanswered terminal preview starts with:
`- ^^ on line N asks which of P's K open tasks move in:`

It then prints one numbered row for every listed task (there is no 20-row
limit). Rows show status, title, ID
or `adds ^<mint>`, and the `^` consequence suffix or lock/disabled reason. Its
answer hint reads `choose with -m 1,3 (move), -m :2 (move & link), or -m none`.
An answered preview and a real capture use the existing `would move` and
`moved` lines in draft order. The suffix following the consequence head matches
`project_note.moved_tasks[].detail`; it is null when there is no suffix.
For a named existing link, the `^` consequence adds `its` after the move head
while the detail remains `WORK link follows`; every other suffix is byte-identical.

The consequences reported for a choice use the planner's actual move and link
guard results. A `:` choice on a Ready or Blocked-by-own-prerequisites task
can become Next; Next and In Progress lanes stay as they are. Blocked rows
that the link guard cannot consume stay unlinked. A future-scheduled project
accepts only Blocked rows, and its `:` choice remains unlinked until the
project starts. Today's existing Task Link follows the move; it does not gain
a duplicate. An ID-less task receives the reported collision-free ID only if
it is picked. The table pins the card and planner copy:

| Row state | `^` consequence | `:` consequence |
| --- | --- | --- |
| Ready, unlinked | `Moves into cash_goog_exit.md` | `Moves in · becomes Next · links under ADMIN` |
| Next, unlinked | `Moves into cash_goog_exit.md` | `Moves in · links under ADMIN` |
| In Progress, unlinked | `Moves into cash_goog_exit.md` | `Moves in · links under ADMIN` |
| Linked today under WORK | `Moves into cash_goog_exit.md · its WORK link follows` | `Moves in · keeps its WORK link` (`adds_link: false`) |
| Blocked only by its own open prerequisites | `Moves into cash_goog_exit.md · stays Blocked` | `Moves in · drops 1 prerequisite · becomes Next · links under ADMIN` |
| Blocked only by its own future date | `Moves into cash_goog_exit.md · stays Blocked until Nov 9` | `Moves in · pulls Nov 9 forward · becomes Next · links under ADMIN` |
| Linked today under an unnamed Pomodoro | `Moves into cash_goog_exit.md · today's link follows` | `Moves in · keeps today's link` (`adds_link: false`) |
| Blocked for another reason | `Moves into cash_goog_exit.md · stays Blocked` | `Moves in · stays unlinked: waits on ^lawyer-call` (`adds_link: false`) |
| `[?]` into a project with a future `%s<N>` | `Moves into cash_goog_exit.md · stays Blocked` | `Moves in · stays unlinked until the project starts Nov 6` (`adds_link: false`) |
| ID-less row (either choice) | Append `· adds ^renew-the-passport` | Append `· adds ^renew-the-passport` |

Without `#name`, `links under ADMIN` reads `links into today's plan`. The
capture-complete picker uses the same consequence builder in status-only mode;
for `[?]`, its `:` copy says `Moves in · links only if Bob can unblock it`.
The picker keeps its existing `Needs an ID first · ⊕ ^…` prefix for an
ID-less row.

Moves require a movable root in the parent: a column-zero `#task` outside
frontmatter and fences, with open status `[ ]`, `[*]`, `[/]`, or `[?]`, and
not `^prj`. A task without a block ID can be selected in the editor after
Bob offers an ID suggestion. Closed, nested, missing, ambiguous, and `^prj`
tasks cannot move. A future `%s<N>` project can accept only `[?]` tasks;
an already Blocked `- :<id>` remains unlinked until the project starts.
Capture resolves moves against staged parent notes, so earlier items in the
same batch can create a parent for later moves. Any refusal leaves the whole
batch unchanged.

Lexical diagnostics and execution refusals keep stable codes. The lexical
messages below are shared byte-for-byte by `capture-parse` and `bob capture`;
the parent route and new-note name come from the item's seal:

| Code | Trigger | Message |
| --- | --- | --- |
| `move_bullet_text` | Words after a move token | `` `- ^call-ms` moves a task from cash.md and takes no other text; to write a new task, put the ID last: `- tweak it ^call-ms` `` |
| `move_bullet_marker` | `%s`, `%p`, `%`, `#type`, or `@…` after it | `a moved task keeps its own schedule, priority, and type; remove %s2` |
| `move_bullet_checkbox` | `- [x] ^id` | `a moved task keeps its own checkbox; remove [x]` |
| `move_bullet_nested` | Nested bullets under a move bullet | `notes under a moved task are not supported yet; add them after capture with @cash_goog_exit+call-ms` |
| `move_bullet_duplicate` | Same parent route and ID moved twice in one item | `` `^call-ms` is already moved on line 3 `` |
| `move_bullet_id_collision` | Move ID also appears on an authored task | ``task ID `call-ms` is moved from cash.md on line 3; rename the new task on line 5`` |
| `move_bullet_cross_note` | `- ^route:id` or `- :route:id` | ``moving from another note is not supported yet; `- ^<id>` moves from cash.md`` |
| `move_bullet_reserved` | `- ^prj` | `` `^prj` is a project's own task and never moves; pick one of cash.md's open tasks `` |
| `move_bullet_unfinished` | Lone sigil submitted to `bob capture` | `` `- ^` needs a task from cash.md; pick one or delete the bullet `` (`- :` works the same way) |
| `invalid_project_task_id` | Invalid ID characters, such as `- ^a_b` | Existing block-ID validation message |

Vault-dependent refusals use these codes and messages (the parent and new-note
names come from the item's seal):

| Code | Message |
| --- | --- |
| `move_task_missing` | ``cash.md has no open task `^draft-mem`; type `^` after `- ` to pick one of its open tasks`` |
| `move_task_closed` | `` `^pay-cc` in cash.md is done; only open tasks move into a new project `` |
| `move_task_nested` | `` `^sub` is nested under `^parent` in cash.md; move `^parent` to bring the whole block `` |
| `move_task_ambiguous` | ``cash.md has 2 tasks ending `^call-ms`; give one a new ID before moving it`` |
| `move_task_blocked_birth` | `` `%s3` starts cash_goog_exit on 2026-11-06, so it cannot take Ready task `^draft-memo` yet; drop `%s3` or move the task after it starts `` |
| `move_task_already_moved` | `` `^call-ms` already moved to cash_goog_exit.md in item 1 `` |
| `move_task_id_collision` | `` `^notes` under moved `^call-ms` collides with task ID `notes` on line 5; rename the new task `` |

The parser and completion commands expose the same draft shape:

- Grammar 11 added project-task move bullets. A complete `- ^id` has a
  `project_task_move_marker` span over `^`; `- :id` uses
  `project_task_move_link_marker` over `:`. `project_task_move_block_id`
  covers the ID, including a partial ID. A lone sigil is `incomplete`, needs
  `project_task_move`, and has both marker and `interactive_placeholder`
  spans; it no longer asks for `block_id`. `sub_bullet_moves` runs beside
  `sub_bullet_task_ids` at the top level and per item when any entry is
  non-null; entries are null or `{sigil, block_id, range}`, with `range`
  covering the sigil and ID and a null ID while unfinished. Move bodies are
  empty and their task-ID entry is null.
  Completed items report `project_note`, or `pomodoro_project_note` when a
  `:` move is present. Human output says `move ^id` or
  `move & link :id`. Grammar 12 added whole-item `x=` past Pomodoro records;
  grammar 14 glues start and past timing to bare Pomodoro names and retires
  `@` timing separators and redundant `#` prefixes; see
  [Recording a past Pomodoro](#recording-a-past-pomodoro).
- `capture-complete` serves `project_task_move` when the cursor is inside a
  move token, from its sigil through its ID. `query` is the typed ID prefix
  up to the cursor and
  `replacement` covers only the ID (an empty range after a lone sigil).
  Its picker descriptor is
  `{kind: "project_task_move", scope: "note", scope_token: "^"|":",
  note_target, destination, marker_range, trigger_removal_range,
  continuation, action_continuation_keys, action_continuation_aliases}`.
  `action_continuation_aliases` is present only alongside
  `action_continuation_keys: ["^"]`, as `{".": "^"}`; every other picker
  omits it. The continuation is a newline, the bullet's indentation and
  marker, and the same sigil, such as `"\n- ^"`. The response header reports
  `project_task_move: {parent, parent_route, destination, sigil, open_count,
  pomodoro_name}`. Rows use the `@route+` `TaskCandidate` fields
  `replacement`, `ref`, `block_id`, `route`, `requires_block_id`,
  `block_id_suggestions`, `status_symbol`, `status_name`, `status_type`,
  `text`, `section`, `line`, `child_count`, and `pomodoro`, plus
  `scheduled`, `hidden`, `consequence`, and `disabled_reason`. They include
  every movable parent root, including ID-less and `#hide` rows. Empty-query
  order is document order; a typed query uses the `@route+` ranking, with
  identified rows first on ties. `initial_selection` is the first enabled
  row. Missing parents yield no rows and a warning; shell completion offers
  only identified, enabled rows.
- `bob capture` keeps `schema_version` unchanged. `project_note.moved_tasks`
  reports each move in draft order with `sigil`, UTF-8 `draft_range`,
  `item_line`, `source`, `source_line`, landing `line`, `block_id`, `text`,
  previous and resulting status symbols and names, `fresh`, `planned`, `link`,
  `not_linked`, and Bob-authored `detail`. `move_summary` reports parent,
  moved count, repaired-link and note counts, and `needs_reconcile`;
  `repaired_files` records `path`, `link_count`, and
  `dependency_token_count`. Offer rows add
  `moved_from`, moved rows count in `project_note.tasks`, and a project with
  no move bullets can report `move_hint: {parent, open_count}` when its parent
  has movable tasks. Human output adds `· N moved from cash.md`, a
  `would move` / `moved` line for each task with its source line and landing
  ID, a `would repair` / `repaired` summary, and a `hint:` line when present. Dry-run
  output equals the real result except for `dry_run`.

**Move-bullet conformance vectors.** The implementing phases use these vectors
as their contract:

| ID | Draft / state | Expected |
| --- | --- | --- |
| MV1 | `@cash^x@` + `- ^a` (Ready) | `^a` lands in slot 1 and is stamped with keeps cleared; `cash.md` loses the block; links are repaired; dry-run JSON equals real JSON apart from `dry_run` |
| MV2 | `- New` / `- ^a` / `- Other` | `## Tasks` order is New, a, Other; an all-move draft writes no placeholder |
| MV3 | `^a` is `[*]`, linked under WORK | Link rewrites to `[[cash_x#^a]]`, stays under WORK, no duplicate link, and `planned` is reported |
| MV4 | `@cash^x@#admin` + `- :a` (Ready) | `^a` moves, becomes `[*]`, links under ADMIN, and satisfies `#admin` |
| MV5 | `@cash:x@` + `- ^a` + `- New` | Both are offered; `^a` has `moved_from`; `-p all` equals `- :a` + `- New :new` |
| MV6 | `^a` is closed, nested, missing, or duplicated in `cash.md` | `move_task_*` refusal; vault remains byte-identical |
| MV7 | Duplicate move, move plus authored `:a`, or imported descendant ID collision | `move_bullet_duplicate`, `move_bullet_id_collision` at parse/capture, or `move_task_id_collision` |
| MV8 | `- ^a tweak`, `- ^a %s2`, `- [x] ^a`, `- ^a` plus nested bullet, `- ^r:a`, or `- ^prj` | Matching `move_bullet_*` diagnostic |
| MV9 | `%s3` with Ready `- ^a`, Blocked `- ^b`, and Blocked `- :b` | `^a` refuses; `^b` moves; `:b` moves and remains unlinked with `project_schedule` |
| MV10 | Item 1 moves `^a`; item 2 moves `^a` from `cash` too | `move_task_already_moved`; whole batch rolls back |
| MV11 | Item 2 creates `cash_x_y` under `cash_x` and moves `^a` from it | Works using staged parent reads |
| MV12 | A repaired file changes during planning | `NoteChanged`; nothing is written |
| MV13 | Staged-file order includes a move | New note and every other destination are replaced before `cash.md`; injected failure rolls back |
| MV14 | `^a` depends on `[[#^b]]` left behind; `^c` stays and depends on `^a` | First link rebases to `[[cash#^b]]`; `^c` rebases to `[[cash_x#^a]]`; fields update |
| MV15 | Parent is an area | Same behavior as a project parent |
| MV16 | `- :a` moves a task Blocked only by its own open prerequisite | Prerequisite drops under the capture-link decision; `^a` becomes Next and links |
| MV17 | Project-note item has no moves; parent has 12 open roots | `move_hint {parent, open_count: 12}` and human `hint:` line |
| MC1 | `capture-complete` at `- ^` | `project_task_move` context; document-order rows including ID-less suggestions; `^prj` and closed rows absent; no `block_id` need |
| MC2 | `- ^dr` | Query is `dr`; replacement covers only `dr`; marker span remains |
| MC3 | Nested `  - ^`, `- ^` in non-project item, or `@file` list | Existing behavior is unchanged |
| MC4 | `- :` with `#admin` | Picker has `scope_token: ":"`, `continuation: "\n- :"`, and `Moves in · becomes Next · links under ADMIN` |
| MC5 | `@^x@` + `- ^`, or `@nope^x@` + `- ^` | No rows and the matching warning |
| MQ1 | Sealed project item with one first-level `- ^^` | Complete `project_note` (or `pomodoro_project_note` with a `:` link); no `needs`; `project_task_move_choice_marker` spans both carets |
| MQ2 | `- ^^ text`, `- ^^^`, or `- ^^x` | `move_choice_text`; checkbox and nested forms use `move_bullet_checkbox` and `move_choice_nested` |
| MQ3 | Two `- ^^` lines or a `- ::` line | `move_choice_duplicate` names the first line; `move_choice_colon` teaches `- ^^` |
| MQ4 | Escaped/inline-code `^^`, nested `  - ^^`, non-project item, `@file` list, or `@route+id` item | Existing meaning; no move-choice slot |
| MQ5 | Parse JSON for a draft with `- ^^` | `sub_bullet_move_choices` parallels `sub_bullet_moves`; the choice row stays null in both `sub_bullet_moves` and `sub_bullet_task_ids`; grammar is 11 |
| MQ6 | Dry run with no `-m` and one choice slot | `ok: true`, `answered: false`, no moves selected, and rows numbered in parent document order |
| MQ7 | Real run with a choice slot but no `-m` | `move_choice_required`; no note, ledger, or attachment writes |
| MQ8 | `-m 1,:2` and `-m none` | Row 1 moves; row 2 moves and links; `none` contributes no move. Repeated flags union their picks |
| MQ9 | `-m ^3`, `-m all`, or `-m :all` | `^3` means move; `all` moves every enabled, unlocked row; `:all` is a usage error |
| MQ10 | `-m` without `- ^^`, conflicting duplicate modes, stale row, or locked/disabled row | `move_choice_unasked`, `move_choice_conflict`, `move_choice_stale`, or `move_choice_refused`, respectively; every refusal is write-free |
| MQ11 | Empty parent or all rows locked/disabled | Dry run reports a warning and stays `ok: true`; real run returns `move_choice_empty` |
| MQ12 | ID-less row selected by number or key | The row reports `mint`; selection adds that ID in the same guarded batch; an unselected row gets no ID |
| MQ13 | Select rows in reverse order in the card and choose `:` for one | Picks land at the `^^` slot in parent order; `^`/`:` choices match authored move bullets, and focus alone selects nothing |
| MQ14 | `:` choice is Ready; Next; In Progress; own-dependency Blocked; other Blocked; or blocked by future project date | Planner and card copy match the consequence table; `adds_link` is true only when a new Task Link is actually added |
| MQ15 | `#name` needs a link; choice answers contain no `:` | `unused_project_note_pomodoro`; adding a `:` choice satisfies the name only when its link guard allows the link |
| MQ16 | A picked move would otherwise be offered as a successor | Choice rows are excluded from successor offers; authored move bullets and new tasks retain existing offer behavior |
| MQ17 | Multiple items, a later refusal, or a stale answer | The whole guarded batch writes nothing |
| MQ18 | Answered dry run and real run | JSON is identical apart from `dry_run`; successful choice moves report `via: "choice"` and the `^^` draft range |
| MQ19 | Unanswered terminal preview with over 20 rows | Prints every numbered row, status, title, ID or suggested ID, consequence or lock/disabled reason, and the `-m` answer hint |

#### Offer a new project's tasks {#offer-a-new-projects-tasks}

`@<route>:<block-id>@` creates exactly the note `@<route>^<block-id>@` would,
then offers that note's open tasks as **successors** of its new `^prj` task. It
is the same pull-in protocol a managed Done gesture uses
([task-dependencies.md §12](task-dependencies.md#12-successor-offers)): the
offers are numbered, keyed, and previewed, and **nothing is linked until you
pick it**. Tasks moved in through a `- ^^` answer are never offered as
successors, whatever their sigil; authored `- ^a` rows and the note's new
tasks remain eligible. Explicit ` :<id>` bullets keep linking exactly as they do under
`@<route>^<block-id>@`. For example, given an area `cash.md` and a daily note
with a Pomodoro:

```text
Finish the exit packet @cash:goog-exit@#admin
- Draft the memo
- Collect paperwork ^paperwork
- Call the bank :call-bank
- Private #hide reminder
```

Capture creates `cash_goog_exit.md`, links `:call-bank` under `ADMIN`, and
offers the first two task rows in note order. The `#hide` row is folded, and
the lifecycle `^prj` task and the generated
`(REPLACE WITH TASK DESCRIPTION)` placeholder are never offered or linked.
A dry run reports each offer unselected (excerpt):

```json
{
  "kind": "project_note",
  "project_note": {
    "basename": "cash_goog_exit.md",
    "form": "offer",
    "task_links": [
      { "block_id": "call-bank", "block_link": "[[cash_goog_exit#^call-bank]]", "text": "Call the bank", "task_line": "- [*] #task Call the bank [created_at:: 2026-09-20T14:31] [created::2026-09-20] ^call-bank" }
    ],
    "successors": [
      {
        "note_path": "cash_goog_exit.md",
        "block_id": "",
        "line": 13,
        "text": "Draft the memo",
        "previous_status_symbol": " ",
        "status_symbol": " ",
        "inbox": false,
        "hide_removed": false,
        "unblocked_by": [
          { "note_path": "cash_goog_exit.md", "block_id": "prj", "text": "Finish the exit packet" }
        ],
        "trigger": "project_created",
        "offer": {
          "key": "cash_goog_exit.md@f5985784",
          "n": 1,
          "group": "project",
          "selected": false,
          "block_id_needed": true,
          "project": "cash_goog_exit.md",
          "destination": {
            "day_file": "day.md",
            "entry_name": "ADMIN",
            "entry_role": "typed",
            "fallback": false
          }
        }
      }
    ]
  },
  "pull_in": {
    "supported": true,
    "offer_count": 2,
    "choice": null,
    "picked_count": 0,
    "groups": [
      {
        "group": "project",
        "project": "cash_goog_exit.md",
        "folded": { "hidden": 1, "already_planned": 1, "sub_projects": 0 }
      }
    ]
  }
}
```

The human dry run prints a `New project cash_goog_exit.md` header over
numbered `offer N` rows (`-p 1,2`):

```text
[dry-run] ok would link   /…/day.md
  under ADMIN (created)
  - [[cash_goog_exit#^draft-memo]]
  - [[cash_goog_exit#^paperwork]]
  - [[cash_goog_exit#^call-bank]]
  New project cash_goog_exit.md
  offer 1  would link [ ] → [*] Draft the memo  cash_goog_exit.md ^draft-memo → new ADMIN session · added ^draft-memo
  offer 2  would link [ ] → [*] Collect paperwork  cash_goog_exit.md ^paperwork → ADMIN
```

Choose with the normal pull-in flags:

- Without `-p`, or with `-p none`, the project note is created and only the
  explicit ` :call-bank` link is written; both offers stay unselected.
- `-p 1,3` selects offers by number, `-p cash_goog_exit.md#^paperwork`
  selects one by key, and `-p all` selects every offer. Numbers run `1..k`
  in note order and continue after any other offers in the same draft, so a
  `!` completion that offers a dependent comes first (the project's offers
  sort after recovered-project offers). A key is `<basename>#^<id>` for a
  row that already has a block ID and `<basename>@<digest>` for one that does
  not. Keys come from the note as rendered **before** any pick, so a
  preview's keys still match on submit after IDs are minted or tasks
  retyped.
- A stale, unknown, or out-of-range pick is a teaching error that lists the
  current offers and writes nothing.
- `--require-pull-in-choice` with no `-p` refuses when offers exist, with
  `code: pull_in_choice_required` and the flat `offers` array, and writes
  **neither** the project note **nor** the daily note, so a client can ask
  before anything is written.

Every pick is exactly an authored ` :<id>` bullet. `-p all` writes the same
files, byte for byte, as `@<route>^<block-id>@` with every offered bullet
authored as ` :<id>`, using the IDs the pick minted:

- The picked task becomes Next (`[*]`, or `[?]` under a resolved
  `%s<N>` schedule, exactly as ` :` tasks do), is linked into the Pomodoro
  its type places (or the `#pomodoro` one), and is retyped by `#name`. A
  row with no ID is given one, chosen so it never collides with an authored
  ID, with `prj`, or with another minted ID.
- The pick is stamped `[fresh:: …]`, like every new task
  [linked into Today](freshness.md#today-links). Rows left unpicked are not.
- A picked row appears twice in the report on purpose: once in
  `project_note.successors` with `offer.selected: true` and a `link`, and once
  in `project_note.task_links`, because it is a ` :` link. Count it once.

What is offered is conservative. Only open Ready (`[ ]`), Next (`[*]`),
and Pending (`[/]`) rows from `## Tasks` (including a merged authored `TASKS`
section) are offered, with their ` ^<id>` kept as the offer's ID. Blocked,
completed, canceled, and unknown-status rows, section headings, and
note-only bullets are not offered. Tasks that already end in ` :<id>`
count under `already_planned`, and `#hide` tasks under `hidden`, in the
`pull_in.groups` fold (`sub_projects` is always `0`). A project with
nothing to offer reports `"successors": []`, and without an explicit ` :`
task it never reads the daily note.

Each offer's `destination` previews where its link would land, using the
usual vocabulary: `typed` when the task's type or the `#name` chooses an
existing Pomodoro, `created` when that Pomodoro would be created, and
`implicit` (with `fallback: true`) when it falls back to the current or next
open Pomodoro. Placement is sequential, so with `#admin` and no `ADMIN`
Pomodoro yet, the first offer is `created` and the next is `typed`. A named
Pomodoro placeholder is written **only when a link actually lands there**: an
unpicked offer never creates one. Because the preview needs the destinations,
a draft with an eligible offer reads the daily note even under
`-p none`, and fails with the usual missing-file or no-eligible-Pomodoro
error when it cannot. A `#admin` name on a note with neither an open task to
offer nor an explicit ` :` task is refused:
`` `#admin` picks the Pomodoro for this project's task links, but it has no
open task to offer or ` :` task to link; add a task bullet or remove
`#admin` ``.

A **blocked project** offers nothing. When `%s<N>` puts the project's
schedule in the future, the existing `project_schedule` link guard applies:
`successors` is `[]`, the `link_guard` reports `project_schedule`, and
explicit ` :` tasks stay unlinked, even under `-p all`. When the project waits
on another task, the reason is `project_dependency` instead.

A task that waits on another task is not offered either. See
[Relationships on a new project's tasks](#project-task-relationships).

Offers take part in the batch like any other successor. A later item that
closes, blocks, or links a task this item created drops that task's offer
(and a pick survives only when its final task and link do), and the whole
draft stays atomic: a failure in a later item, an unknown pick, or a
refusal writes nothing, including the project note.

### Record notes

A Record Note is one durable thing defined by an album schema, such as a
restaurant in `eat/`. The album owns its noun and directory. A leftover
`records:` key in host configuration is ignored. Record Notes are not Task
Types (`#fix`, `bob types`). See [Record notes](records.md) for schema,
rendering, and `bob records`.

When an album owns a folder, a leading or trailing `@dir/` or `@dir/^stem`
claims the item as record creation **before** dependency, directive, type,
task-ID, or ordinary task-bullet parsing. Only a
[`>` transfer](#moving-and-merging-tasks-with) claims first: `@a+x > @eat/` is a
transfer, while `Rating > 5 @eat/` is still a record.
Route-first (`@eat/ Ramen Nagi`) and title-first (`Ramen Nagi @eat/`) are
the same claim. A bare `@eat/` needs a title (`record_title`); it is never
a task-list header or a note pull. In Bob Mac Capture, typing `/` after an
album route keeps `@eat/`, and an item that starts with `@eat/` lists the
album's records, whether typed or accepted from the route menu. In Bob Mac Capture, `.` at an empty item start types `@`, so
`.eat/` starts the route without Shift. `%t` expands across record rows. A local
record route wins over a draft-wide `@@route`; sibling tasks still inherit
that declaration.

```text
Ramen Nagi @eat/
- status:: liked
- category:: Ramen
- location:: Clark
- visited:: today
- Spicy tuna was great.
```

This creates `eat/ramen_nagi.md` through the records planner and the
existing no-replace installer. First-level `key:: value` bullets become
field inputs (unknown keys stay fields so validation can teach the
correction). Other first-level bullets become notes. A whole-bold
container with nested bullets becomes a `##` group with its authored title
preserved; plain uppercase group bullets remain ordinary content. A plain
first-level note after a bold group goes to `## Notes` and keeps its dated-note
stamp. A first-level `- #section` or `- #"Exact title"` with nested bullets
also selects or creates a record `##` section. The record-section menu lists
this record's H2s on updates, `Notes`, a create row, and `#hide`; accepting a
section inserts its canonical whole-bold form and a nested bullet when needed.
An unquoted selector is normalized like a section slug, while a quoted title
is preserved verbatim. A childless selector, trailing text, an unquoted
near-match, or duplicate normalized H2s refuse. The exact `- #hide` remains a
hidden-note root; use `- #"hide"` or a bold group for an H2 named `hide`.
Field values are opaque: URLs, wikilinks, and task
sigils inside a `key:: value` are schema-checked only. Nested
bullets under a field refuse with `record_field_nested`. A first-level
`key: value` with one colon stays a note and warns
`record_field_single_colon`.

Only an album folder claims creation. An existing non-record folder yields
`record_folder_not_record`. An album noun used as the folder (`@restaurant/`)
yields `record_type_as_folder` and names
the real directory. Unknown `@notafolder/` stays literal task text. A broken
album yields `album_schema_invalid` with file, line, and key path; incomplete
discovery yields `record_discovery_incomplete`. Album failures are isolated
per route. Unrelated capture keeps working. A bare album route (`Blaze @eat`) refuses with
`album_holds_no_tasks` and a safe `@eat/` rewrite limited to the route token
(when the owner resolves); other task-home routes (`-P`, move, inbox) teach
the owner the same way. Album creates write `parent: "[[<album>]]"` and
`type: "[[record]]"`, carry album metadata through parse, items, and
note_files, and complete field/shell targets album-aware.

Each album-backed record create plans the title-order ring from the final
capture overlay. Bob puts the new record's walk line in its first body slot and
stages only pre-existing neighbours whose canonical lines change in the same
guarded transaction. The additive top-level `walk_files[]` gives those
neighbours' `path`, exact `before`, and exact `after` Markdown; a damaged line
is skipped with a `record_walk_damaged` warning. Record updates do not write
walk lines. The created `note_files[].body` stays the authored body, while
`note_files[].markdown` contains the final bytes Bob writes.

`@eat/ramen_nagi` without a caret is an existing-record update. `capture-parse`
reports mode `record_update`, resolves the exact stem, and shows the stored
title, current field values, proposed values, and historical warnings. Parent
text is the first note; authored bullets remain notes or `key:: value` field
inputs. Record notes carry the italic write-minute stamp
(`- *YYYY-MM-DD HH:MM* — body`); the whole draft shares one clock read, so
every record it creates or updates carries the same minute. When the host
config lists `agent.name_env` and one of those variables names the running
agent, first-level notes in `dated_notes: true` albums are signed
(`- *YYYY-MM-DD HH:MM · 🤖 HOST.NAME* — body`), exactly as `bob records` signs
them (see [Agent-signed notes](records.md#agent-signed-notes)). The signer
resolves once per capture and only for drafts with record items, so every
record in the draft carries one name, and dry-run, the Mac preview, and the
commit show the same signed bytes. Nested notes, `- #section` children, and
notes that already carry an italic lead stay as typed. When a bullet was
signed, capture JSON adds a top-level `agent` (`{"name", "source"}`; absent
otherwise), human runs print one dim `🤖 signed as NAME (VAR)` stderr line,
and `agent_config_invalid` / `agent_name_invalid` join `warnings`. Only explicitly supplied fields are validated, so old missing or
invalid fields do not become required inputs. `bob capture` stages the update
through the same preimage-checked writer as other edits: dry-run and commit
share the planned Markdown, later updates in the same draft see earlier staged
bytes, and a no-op does not rewrite the note. Album-backed creates and updates
also stage the album's records-index edit in the same transaction: one album
file change per affected album, rendered from every final postimage and guarded
by the album preimage, so a concurrent album edit refuses the whole batch and
installs nothing. Forced-destination flags
(`--route` and friends) and escaped `\@eat/` keep the text literal. `%c` on a
record's parent line files clipboard rows into `## Notes`; on a note bullet it
nests rows under that note, and a note bullet containing only `%c` is a slot the
rows replace. A bold section header files its clipboard rows under that
`## <Section>`. `--clip` behaves like parent-line `%c`. Clipboard checkbox rows
are escaped so imported content stays inert. On a record note bullet, the exact
lowercase tag `#hide` stays as note text and is not offered as a task type.
On a record note bullet, nested note, or an update's parent-line text, `+stem`
links a sibling record in the same album: capture writes
`[[<album>/<stem>|<Title>]]` when the stem matches exactly one existing
record. Digit-leading stems such as `+787_coffee` count. Glued forms (`C++`,
`a+b`, `Ctrl+C`), numeric tokens (`+1`, `+5`, `+1.5`), a lone `+`, escapes
(`\+stem`), and `+` inside field values, code, comments, wikilinks, or URLs
stay prose. A `+stem` in a create title refuses `record_ref_in_title`; an
unknown, ambiguous, or self stem refuses the whole batch; `+album/stem` refuses
`record_ref_cross_album`. `capture-parse` reports `record_ref` spans with
`state` (`resolved`, `unknown`, `self`, `ambiguous`, `in_title`,
`unsupported`, `cross_album`) and, when resolved, `path` and `title`. Parse
JSON adds `record.links`; dry-run and commit JSON add `record_note.links` and
`note_files[].links`. Other
task markers outside field values (`#TYPE`, `%s<N>`, `%p<N>`, `%n`,
`%l`, `&`, `*`, `~`, `!`, `:`, session operators, task-ID bullets)
refuse with `record_marker_unsupported`.

A duplicate create refusal (`record_exists`) offers one `Add to it` rewrite
when the colliding path resolves to exactly one existing or earlier staged
record. The rewrite removes the create title and changes the route to the
record's exact `@dir/stem`, leaving authored bullets and neighboring draft
items untouched. Ambiguous stems and non-record filesystem collisions have
no rewrite. This is the same create-to-update rewrite used by the later
Similar records picker; accepting a `record_target` row below keeps authored
parent text as the update's first note.

`Blaze @eat` refuses with `album_holds_no_tasks` and offers a rewrite that
replaces only the route token with `@eat/`. Applying that rewrite parses as
record creation. Heading, task-ID, escaped, and forced-literal routes do not
get the refusal.

`bank.md` is the untyped bank hub under cash and holds no tasks. A task routed
at `@bank` — `--route bank`, a draft-wide `@@bank`, an inline `@bank`, or a
Pomodoro-link/snooze drop at `@bank` — refuses with `bank_holds_no_tasks`
("bank.md is the bank hub and holds no tasks — capture money tasks with @cash")
and writes nothing. `capture-parse` reports the same code with an `@cash`
rewrite. Money tasks go to `@cash`.

The [vault root](reference/vault-format.md#vault-root) (`root.md` by default,
configured by [`vault.root_file`](reference/configuration.md#vault)) is untyped
and holds no tasks. A task routed at the vault root — `--route <root_file>`, a
draft-wide `@@<root_file>`, an inline `@<root_file>`, or a Pomodoro-link/snooze
drop there — refuses with `root_holds_no_tasks`
("`<root_file>.md` is the vault root and holds no tasks — capture to an area, a project, or @mac_inbox")
and writes nothing. `capture-parse` reports the same code with an `@mac_inbox`
rewrite. Identity is the configured route, whatever the file's frontmatter says
and whether or not the file exists, so it can never fall through to a nested
namesake. When `vault.root_file` is not `root`, `@root` is an ordinary capture
route and can create top-level `root.md`.

A prose note (`type: "[[prose]]"` or legacy `type: "[[article]]"`) holds no
tasks. A task routed at that note — `--route`, a draft-wide `@@route`, an
inline `@route` (leading or trailing), or a Pomodoro-link/snooze drop —
refuses with `prose_holds_no_tasks`
("essay.md is a prose note and holds no tasks — capture a section bullet with @essay#section <text>")
and writes nothing. `capture-parse` reports the same code with an `@essay#`
rewrite. Identity is the destination note's frontmatter, from a bounded read
of that one file. Section bullets (`@prose#section …`), Note Go To, and other
non-task kinds keep working.

An [idea note](idea-notes.md) (`type: "[[idea_note]]"`) takes no new content of
any kind. Tasks, section bullets, project notes, reading-queue links, and `>`
destinations there refuse with `idea_note_holds_no_captures`
("sase_ideas holds parked tasks; use @sase"), and `capture-parse` offers the
owner's route as the rewrite. Name a task in it by the owner instead:
`@sase+id`, `@sase:id`, and `note:id` markers
[find the task in either note](idea-notes.md#finding-a-task), and an ID that
both notes use refuses with `task_in_both_notes`. Every task picker
[lists parked tasks under the owner](idea-notes.md#in-the-pickers).

`--dry-run` prints `would create` or `would update` plus the exact Markdown
that commit writes. Album-backed drafts also print the staged album index
edit after the record card; a committed run names each updated album.
Success names the type emoji, `new restaurant` or
`updated restaurant` (or the configured label), path, field displays, and
appended note count. JSON adds top-level `note_files` (omitted when empty)
with `path`, `action` (`"create"` or `"update"`), `record_type`,
`properties`, `body`, and `markdown`; updates also include `before` /
`before_display` on properties and the existing block-diff `lines`. JSON also
adds top-level `album_files` (omitted when empty) with `path`, `state`,
`before`, and `after`. Dry-run
and commit share those bytes. Each property has a canonical JSON `value` and
a separate human `display`: choices use schema value plus label (`"liked"` /
`"Liked"`), lists keep JSON arrays (for example `["hot", "soup"]`), and
numbers stay numeric (`4.5`, displayed as `"4.5"`). Empty optional fields
omit both. `kind` is `"record_note"` on create and `"record_update"` on
update. Incomplete records exit 2 without prompting and print a
ready-to-copy draft; a later-item failure rolls the whole batch back,
including earlier tasks. Collisions use `record_exists` and never suffix a
filename. Record-only drafts do not touch the daily note or `mac_inbox.md`.

Exact token forms live in
[Capture syntax](reference/capture-syntax.md#record-notes). Wire examples
live in [JSON outputs](reference/json-capture.md#record-notes).

#### Guided fields

`bob capture-complete` walks a claimed record item through its required
fields. A local `@` route menu offers the collection as
`🍽️ New restaurant · 92` (emoji, lowercased label, indexed count). At an
item start, accept inserts `@eat/` and asks for ordinary completion (the
`record_target` list). After a title, such as `Ramen Nagi @eat`, it inserts
`@eat/ ` and asks for the first missing required field. `-n/--next-missing-field` is the same
request at an explicit cursor: satisfied defaults count as present; an
explicit empty required field stays missing; a complete record, non-record
item, or separator returns empty success. `-F/--record-field KEY` is
mutually exclusive with `-n` and targets a declared field on that same
item even when no bullet exists. The named-field value menu is unfiltered
(caret-based completion still filters by the authored value). A missing
field inserts at the end of the field block; a set field uses the existing
value/member replacement, taking the list member under the caret when the
caret is in that value and otherwise the final authored member. Named-field
responses include `record.edit`, Bob's explicit edit-in-draft action:
an absent field gets an empty `- key:: ` bullet, a defaulted field
materializes the server's default spelling, and an authored field keeps its
bytes with the caret in the selected value. On an update item with no
authored bullet, `record.edit` pre-fills the snapshot's current value in
capture spelling; a field without a current value keeps the empty insert,
and a value that cannot be spelled losslessly (invalid under the schema or
a list member containing `,`) omits `record.edit`. An untouched pre-filled
edit changes no bytes. `record.edit` carries ordinary
value-completion continuation (`next_missing_field: false`) even when
value suggestions are empty; clients must not apply it merely because a
response refreshed. Unknown fields and non-record cursors stay read-only and
never fall through to a task completion context.

With the caret in an album `@dir/` route or partial existing stem,
`record_target` offers existing notes from that folder's lazy index. Exact
and prefix matches on stem or title rank before fuzzy title matches, with
stable title/stem ties. Only grammar-addressable stems are offered, so a
note such as `eat/Ramen Nagi.md` has no row. Each row carries `route`,
`stem`, `title`, `status`, `fields[{key,label,value}]` (up to the first two
nonempty fields marked `suggest` in schema order), `replacement`,
`cursor_after`, and `continuation`. Accept replaces only the route with the
canonical `@dir/stem` and continues through the ordinary missing-field
request; authored parent text and bullets remain in place. Explicit-new
`@dir/^stem` routes do not open this menu.

With the caret on `+stem` in record note text, `record_ref` offers sibling
records from the same album folder before `task_parent` ever runs. The
current record is never offered. Rows reuse the `record_target` shape plus
`group {key,label}` from `walk_by`, `detail` from the first suggested text
field, and an `already_linked` badge (still selectable, computed from the
current record body on updates). Accept inserts the compact `+stem` with the
caret right after the stem and no trailing space; commit expands it to the
titled wikilink. An empty query lists the current record's group first, then
walk order; typed queries rank exact stem or title-slug, then stem or
title-word prefix, then alias prefix, then subsequence, with same-group ties
first, then walk order. A bare `+` opens with `initial_selection: "none"`;
`record_ref` never auto-applies, emits no `parent_task` picker, and carries
no `,` continuation alias.

With the caret on a mid-line `#` in record note text, `record_tag` offers
only the `#hide` utility row while the query prefixes `hide` without being
exactly `hide`; every other query is an empty success with no task-type rows
and no unique-prefix expansion. Create titles and non-link field values open
nothing; a link-list value such as `companions:: [[k` keeps its `record_value`
menu. A first-level `- #` opens the record section menu. In record note text,
`[[` note, heading, and block wikilinks and `((` Task Wikilinks keep
completing through their normal editor-assist paths. Other unclaimed positions
inside a claimed record item are empty successes and never fall through to
`task_parent`, `task_type`, or the drawer probe; a broken album route returns
the album diagnostic instead.

Update field rows and named-value responses use the target note's snapshot.
Field candidates may include a `current` display, and value responses include
`record.current` for the selected field. Existing values do not count as
missing, create defaults never apply to updates, and `-n` does not turn
untouched historical required-field gaps into a questionnaire. Explicitly
empty required edits remain in the next-field walk; explicitly invalid edits
can be corrected from their field-value menu.

On `Ramen Nagi @eat/`, `-n` offers status choices in schema order. Accepting
`Liked` inserts `- status:: liked` after the field block (or after the
parent when none exists), then opens category, then location. The last
required value omits `continuation`. `-F visited` on the same draft opens
the date menu and `record.edit` that inserts `- visited:: `. A fresh
first-level `- ` offers field names, required first, then optional keys
still available for override (defaulted keys stay listed and marked
defaulted). A caret inside an existing `key:: value` opens that field's
value menu without previous menu state. List members replace only the
member under the caret. All replacements are ordinary visible draft edits.

Value menus follow the field kind: choices in schema order after query
filter; suggested open text as collapsed folder values (Westfield and
`[[nj_towns#^town|westfield]]` share one row that inserts the most-used
original); dates as `today` then `yesterday`; links as used folder links
then existing notes; `values: area` as live non-inbox Area notes; `values: root` as open roots; URL, number, and nonsuggested text keep the field
context even with zero suggestions. Typed values remain allowed. A
near-spelling such as `Cheeseteaks` next to a more frequent `Cheesesteaks`
adds a nonblocking `record_value_near` warning in parse and complete, with
no rewrite.

#### Choice-field rules {#choice-field-rules}

Album schemas may attach `rules: { set, require }` to a single-value choice
and `always_sets` to a single-value Choices field. See
[Choice-field rules](records.md#choice-field-rules).

On create and capture, an omitted `set` target is filled and stored as YAML.
`capture-parse` and `bob capture` JSON keep each field's `state` in
`"set" | "default" | "missing" | "invalid" | "none"` and add `source: "rule"`
plus additive `rule_by: {field, field_label, choice, choice_label}` when a
rule filled it. An explicit value that matches the normalized `set` is
accepted; a contradicting or explicit empty value refuses
`record_rule_mismatch`. A choice that `require`s an empty target keeps that
target in `missing` with effective `required: true`, so `-n` prompts for it
instead of treating the draft as complete.

`capture-complete -n` / `-F` evaluates the hypothetical draft after each
choice candidate before computing `continuation.remaining_missing`.
Unresolved controlling choice fields sort ahead of the targets they `set`
or `always_sets`. Choice candidates carry additive `rule_effects`
(`effect: "set" | "require"`, `field`, `field_label`, optional `value` /
`display`) so clients can preview `→ <value>` and `✦ <field>`. Updating a
record through `@album/stem` uses the same cascade, lock, and require
rules as `bob records update`.

#### Area fields {#area-fields}

A root album's required `area` field (`values: area`) completes against live
non-inbox Area notes. Candidates list top-level life areas in vault-root
forest order first, then nested sub-areas in AreaGraph outline pre-order.
Each row inserts a canonical `[[stem]]` wikilink and may carry `detail`
(breadcrumb such as `Love › Fun`), `description` (the area's summary),
`depth`, `hue`, and an album usage `count`. Query matches stem, title,
alias, or breadcrumb. Inbox notes never appear. See
[Root albums](records.md#root-albums).

#### Root fields {#root-fields}

A root album may use a required `root` field (`values: root`) instead. It
completes against open roots: each area, followed by the projects under it that are
their own [root parent](pomodoro-homes.md#r2-root-parent), by title. Projects with no
area come last. Rows have the same shape as area rows, with `kind: "root"`, and
match the same way. A project's `detail` is its full breadcrumb, such as
`Dev › SASE`. Closed projects, sub-projects, and inboxes never appear. Typing a
closed project is allowed; the others refuse with a code from
[Root fields](records.md#root-fields).

The `@eat#` section menu on an empty query starts with highlighted
`🍽️ New restaurant · eat/` (`kind: "record_create"`). Accepting it replaces
the whole `@eat#` token with `@eat/ ` and begins the same field chain.
Existing heading rows still resolve their headings; the JSON replacement
range covers the entire local route/section token so every row is a
complete token (`@eat/ ` or `@eat#Ideas`). Typed queries omit the create
row. Global `@@eat#`, transfer/merge destinations, and notes that are not
record collections never offer it.

Typed record field values own `%`, `#`, `@`, `~`, URLs, and `((` before
task pickers. Link-kind values reuse note/heading/block sources while
keeping record edit ownership. Template argument rows are not record items.
Ordinary drafts with no `@dir/` or collection route skip the record catalog.

### Notebook notes

A notebook destination makes the item a note. The item-local route wins;
otherwise an eligible item inherits the one draft-wide `@@route`. A notebook
route claims before task, reference-job, and URL interpretation, so
`https://example.com/post @dev_tools` files a plain URL note with no
reference job, and a `%t` row that routes to a notebook uses this same
resolver. Standalone `%n`, record routes, and explicit local operation modes
keep their existing meanings.

Top-level and section notes append after the last note's whole block in the
target region, preserving nested details. The pre-H2 region preserves
frontmatter, the early H1, and preamble; a section ends at the next H2 or
higher heading. A sub-note appends after its parent's existing nested block
with no `[created::]` stamp. IDs stay unique across real blocks and earlier
writes in the same draft; fenced examples are never parent candidates.

```text
Try mergiraf @dev_tools
Try mergiraf @dev_tools#git
Try mergiraf @dev_tools^mergiraf
Faster with -j @dev_tools+mergiraf
```

Notebook section lookup uses exact title or whole slug. Two or more headings
that tie at that step refuse with `notebook_section_ambiguous` and name every
matching line (`dev_tools.md has 2 sections titled “Git” (lines 9 and 23);
rename one, then capture again`). An unquoted selector that prefixes an
existing slug or is within edit distance two refuses with
`notebook_section_near_miss` and suggests the existing heading; quoted
selectors create their exact title. Other missing selectors create a `##` at
EOF, keeping typed capitals in any word that contains an uppercase letter
(`#API-keys` → `API Keys`, `#git` → `Git`, `#coc.nvim` → `Coc.nvim`). A later
glued `@nb#` in the same draft lists sections already on disk plus sections
earlier valid items create. `#section^id` works on every route: a caret
inside a quoted title stays literal title text, while a caret outside the
closing quote names the note. Each item carries `kind: notebook_note` or
`notebook_sub_note` plus a `notebook` object with `route`, `title`,
`breadcrumb`, `section`, `section_action` (`existing`, `create`, or null),
`block_id`, and `parent_block_id`. Human `@nb` list summaries count notes
(`list  dev_tools.md · 4 notes`). Human output is
`📓 Note → Title › Section`, `📓 Note → Title › new section Name`, or
`📓 Note → Title › ^id`. Notebook notes have no Similar-tasks band; mixed
task/record drafts keep theirs. `bob capture-targets` and route completion
list notebook rows after projects with `kind: notebook`, `title`,
`summary`, `owner`, and `breadcrumb` through the opt-in scanner. A first-level
`- #` under a notebook note is opaque detail: it opens no drawer menu.

A route-only `@nb` list or a `@parent^id@ %n` body treats a first-level
`- #Section` as a section bullet. Nested one-line notes file into that `##`;
the selector line is never a note; optional trailing `^id` on a nested note
is preserved. Plain first-level siblings stay in the top region in source
order even when they sit between or after section groups. Repeated `#`
groups merge in source order. Unquoted create words keep typed capitals
(`#API-keys` → `API Keys`). Quoted titles stay verbatim. `#1`, `##`, and
`#-` stay prose. `- \#git` writes a literal `#git` note. Whole-bold
first-level bullets with children become `%n` section seeds with their titles
preserved; plain uppercase bullets remain ordinary content. In
`@nb` lists, bold titles stay plain notes with detail. A complete selector
without nested notes is `incomplete` with `needs: ["section_notes"]` in
the editor and `empty_section_bullet` at capture. Bare `- #`, `Note @nb#`,
and an `@nb#` header need `section`. Same-line leftover text is
`section_bullet_text`; a third-level line under a section child is
`section_bullet_depth`. Notebook section spans cover `#` through the
selector and add `section_action` (`existing` or `create`).

```text
@dev_tools
- #Git
  - Use worktrees ^worktrees
- Prefer fd over find
  - Keep this detail with the top note
```

writes the plain note and its detail before the first H2, then the Git
note under `## Git`.

A complete `@parent^id@` caret seal plus `%n` creates a notebook named
`<parent>_<id>.md` in the same capture transaction: `Neovim config notes
@dev^nvim@ %n` writes `dev_nvim.md`, seeds whole-bold first-level
bullets as verbatim `##` sections and `- #Section` groups through the same
body plan, updates owner catalogs, and lets later items in
the same draft write notes into the new route. JSON `kind` is
`notebook_create`; human output is `📓 New notebook dev_nvim.md · in dev`.
The new file is in top-level `note_files[]` with `action: "create"`. An
empty summary stays `notebook_create` in the editor and refuses at plan
with `notebook_summary_required`. A colon seal, incomplete caret, or
`#name` suffix plus `%n` stays `pomodoro_note_conflict`. `@parent^id@`
without `%n` stays a project-note create or `notebook_project_seal`.

`%c` is line-owned on notebook notes, lists, sub-notes, and creation.
`@nb %c` and a first-level `@nb` / `- %c` splice clipboard lines as
stamped notes; `@nb#Git %c` and `- #Git` / `  - %c` file them in that
section; a sub-note slot `@nb+id` / `- %c` replaces the slot. On create,
`@parent^id@ Summary %n %c` seeds those clipboard lines as top-level notes
after authored top notes and before sections; `- Tip %c` nests unstamped
detail under Tip; `- %c` splices stamped top notes; `- **Keys**` /
`  - %c` lands stamped notes under `## Keys`. `--clip` injects a parent-line
site when no line already has `%c`. Clipboard leading checkboxes still
refuse with `notebook_holds_no_tasks`; a `%c` slot with nested children
refuses with `slot_with_children`.

Forced destinations follow the same resolver: `bob capture -r dev_tools`,
`--section T`, `--task ID`, and clipboard composition all land as notebook
notes. See [Notebooks](notebooks.md#capture) for the full destination table
and refusal codes.

### Sub-bullets under existing tasks

Use a leading or trailing `@<route>+<block-id>` marker to capture an ordinary
child bullet beneath an existing task, without creating a note or changing the
parent task. For example,
`bob capture '@cash+goog-exit' 'Called Morgan Stanley today.'` writes:

```markdown
- [*] #task Finish Google Exit Packet! [created::2026-07-31] ^goog-exit
  - *2026-07-31 11:22* — Called Morgan Stanley today.
```

The note leads with the minute it was added, because the task already existed;
see [Task-note stamps](#task-note-stamps).

The same child-note placement applies when `@<route>:<block-id>` or
`^<route>:<block-id>` links that task into today's Pomodoro and is followed by
authored bullets; see [Linking and starting existing tasks](#linking-and-starting-existing-tasks).

For a zero-req task, an implicit note uses the authored slot: after a leading
Cancel Log, answer, managed links, requirements, and authored children, before the
first drawer or trailing log. The slot keeps the note and its complete
subtree together. It stops at the first drawer even when a drifted note or
pinned Gmail wire appears later. A loose note with a child therefore stays
above a drawer.
When the selected task already has a direct-child Schedule Log, Work Log,
Rotten Log, Reopen Log, or Agent Log, the complete new child — including any authored
children, clipboard children, or a `%p<N>`-generated Schedule Log nested
under that child — is inserted in the authored slot before the earliest of
those trailing logs. A Schedule Log is the `🗓️ **SCHEDULE LOG**` child that
records schedule changes; a Work Log is the `🛠️ **WORK LOG**` child that
records work summaries; a Rotten Log is the `🥀 **ROTTEN LOG**` child that
records keep history; a Reopen Log records a reopened task; an
[Agent Log](task-anatomy.md#agent-log) records finished agent runs. Nested or
lookalike log markers do not move the insertion point. With no leading child,
the authored slot is before the first child or at the end of an empty block.

A task that owns a [requirement](task-requirements.md) keeps its notes in a
`NOTES` drawer instead: a captured note files at the end of that drawer, and the
drawer is created (first among the task's drawers) only when a note lands in
it. A task with no requirements keeps the placement described above.
This applies to CLI note capture; the Obsidian headline and managed-line
shortcut still prefers an existing Notes drawer. An explicit `#notes`
selector also uses it. Inserting into an existing task does not reorder its
other children; use `bob task tidy` to repair open-task drift.

The marker composes with terminal `%s<N>`, `%p<N>`, and `%c` in
either order. Scheduled properties are still rendered for consistency even
though Obsidian Tasks does not read them from an ordinary bullet. Existing child
indentation is copied; otherwise capture uses the note's dominant tab-or-two-space
indentation and falls back to a tab. Line endings are preserved. The note and
task must
already exist, block IDs must be unique, and non-task block IDs are rejected.
Missing IDs include a close-match suggestion when possible and direct callers
to `bob capture-tasks -r <route>`.

The same marker accepts an optional trailing `#<drawer>` selector, as in
`@cash+goog-exit#notes` or `@foo+bar#future-work`. The selector names a task
drawer by key, by its normalized key:
a slug (`#future-work`) or a quoted literal (`#"Future Work"`). Matching
is exact by key, with reserved, near-duplicate, and ambiguous refusals, and a
missing drawer is created as `- **Title**` using the catalog's explicit
spelling or the notebook create-title rule (`#api-keys` → `API Keys`,
`#git` → `Git`; quoted `#"TITLE"` keeps the authored capitalization), using
the drawer's child indentation (a created
`Notes` drawer goes first among the task's drawers; any other new drawer goes
before the managed logs). The captured block is appended at the end of
that drawer's own block — before the next direct child of the parent task, and
before a managed log nested under the drawer. On the project note's own
`^prj` task the selector instead names one of the note's eligible `##`
sections, appending the block after that section's last nonblank line and
creating a missing `##` section with that same title rule; structural
headings (Tasks, the status-group titles, Pomodoros, Events, and
Highlights) are never drawers. `@route+id#` with an empty selector is
incomplete and reports need `drawer`; it does not mean "any drawer". A second
`#`, or `#` before `+`, is not this family (`@foo#bar+baz` remains a
note-bullet).

For example, `bob capture 'Postgres 17 minimum @foo+bar#notes'` against

```markdown
- [ ] #task Upgrade Postgres [created::2026-07-31] ^bar
	- NOTES
		- existing
	- FUTURE WORK
```

appends the new bullet inside `NOTES` rather than at the end of the
task:

```markdown
- [ ] #task Upgrade Postgres [created::2026-07-31] ^bar
	- NOTES
		- existing
		- *2026-07-31 11:22* — Postgres 17 minimum
	- FUTURE WORK
```

#### Task-note stamps {#task-note-stamps}

A note added to a task that already exists leads with the minute it was added,
as `*YYYY-MM-DD HH:MM* — `. The minute is local time. Every note in one draft
shares it, across targets and with any task log written by the same run.
Obsidian shows the stamp as a [shorthand](date-marks.md#stamps); the stored
bytes do not change.

| Note | Stamped? |
| --- | --- |
| Top-level note filed under an existing task, in one of its drawers, or in a `^prj` note's `## Notes` or other section | Yes |
| Each top-level clipboard row (`%c`, `--clip`) filed there, including image embeds | Yes |
| Note opened in Obsidian directly under an existing requirement | Yes |
| Bullets nested under a note | No; they belong to that note |
| Requirements and any bullets written under them in the same gesture | No lead; a requirement root added to an existing task records its own [birth minute](#requirement-birth-minutes) as a trailing field instead |
| Drawer headers, managed links, logs, and subtasks | No |
| Notes written in the same draft that creates their task or project note | No |
| Plain note filed in the minute its task's `created_at` records | No; see [the birth minute](#a-note-in-its-tasks-birth-minute) |
| A note whose whole text is a saved-mail wikilink or one Gmail URL | No; it is a Gmail wire |
| Notebook notes, Pomodoro notes, Gap Notes, and Google-owned event description bullets | No |
| Notes moved by a move, merge, tidy, promotion, or first-requirement scoop | Bytes unchanged |

A task that an earlier item in the draft only moved or merged still counts as
existing. Nothing is backfilled: older notes keep their bytes.

##### A note in its task's birth minute {#a-note-in-its-tasks-birth-minute}

A task's [`created_at`](task-instants.md) already records the minute it was
born, so a plain note filed on it in that same minute needs no stamp of its
own. Capture at 19:15 `@work^dentist Call the dentist`, then, still at
19:15, `Ask about Friday @work+dentist`:

```markdown
- [ ] #task Call the dentist [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^dentist
	- Ask about Friday
```

At 19:16 the same note is written `*2026-12-14 19:16* — Ask about Friday`.
The rules, in order:

1. A note written with its task (the same draft, or Obsidian's note scaffold
   opened right after `O` opened the task) is never stamped, even across a
   minute rollover.
2. A lead that carries information stays: a `YYYY-MM-DD:` backdate is
   written as its stamp, an existing stamp is kept, and an agent run still
   signs.
3. A task with no valid `created_at` (every task born before birth minutes,
   or one whose companion is invalid) is stamped, as before.
4. Otherwise a plain note is unstamped only when the draft's minute equals
   the recorded minute exactly. 19:15 yesterday is a different minute, and
   there is no grace minute.

The owning task is the one the note is filed on. A note under a requirement
reads its task's `created_at`, and a `^prj` note's `## Notes` (or any other
section) reads the `^prj` line's. The same gate runs when Obsidian finishes
a note opened with `o`, `O`, or the note key; without bob-ledger-tools,
Obsidian stamps every such note. Shared vectors NS18–NS36 in
`tests/fixtures/note_stamp/` pin the rule for both.

Start a note with a date to backdate it, as on
[record notes](records.md#the-note-bob-writes). Typed at 15:02 on 2026-12-13:

| Typed | Written |
| --- | --- |
| `Ping Alice` | `*2026-12-13 15:02* — Ping Alice` |
| `2026-12-01: Talked to Bob` | `*2026-12-01 00:00* — Talked to Bob` |
| `2026-12-01 18:30: Dinner` | `*2026-12-01 18:30* — Dinner` |
| `*2026-12-01 18:30* — Dinner` | unchanged |

In a one-line capture, type that last lead as `\*2026-12-01 18:30* — Dinner`,
because a leading `*` opens the blocked-task picker. As its own bullet under
`@route+id` it needs no escape.

In JSON, `text` stays the typed text; `task_line`, note rows, clip rows, and
`task_blocks` carry the stamped bytes. A dry run shows exactly what a commit at
the same minute writes. Agent runs also sign the stamp; see
[Agent-signed notes](records.md#agent-signed-notes). When a stamped note
becomes its own task, [Task Split](task-split.md#2-what-it-writes) drops the
stamp from the title, alias, and ID. A stamped requirement that becomes a task
through [project](projects.md) or [book](books.md) promotion loses the stamp
from its title too.

##### Requirement birth minutes {#requirement-birth-minutes}

A requirement added to a task that already exists records the minute it was
added too, as one trailing
[`[created_at:: YYYY-MM-DDTHH:MM]`](task-instants.md#requirements) field
rather than a lead. Obsidian shows it as a quiet `+ 19:24` after the
requirement ([Requirement marks](date-marks.md#requirement-marks)). Capture
at 19:24 `@work+dentist [ ] Bring the X-rays` on a task born at 19:15:

```markdown
- [ ] #task Call the dentist [created_at:: 2026-12-14T19:15] [created::2026-12-14] ^dentist
	- [ ] Bring the X-rays [created_at:: 2026-12-14T19:24]
```

The note-less `@route+id` requirement groups, the same-line
`@route+id [ ] text` form, and the authored bullets after an existing-task
link all gate each requirement root they insert with the draft's one minute,
the minute its notes are stamped with. The rules, in order:

1. Only the root of each written requirement subtree is gated. The
   requirements and notes nested under it were born with it and stay plain.
2. A requirement written in the draft that created its task, or the project
   note whose `^prj` line owns it, stays plain, even across a minute
   rollover.
3. A requirement under a recurring (`[repeat::]`) task stays plain.
4. A root that already carries any `created_at`, valid or not, keeps its
   bytes.
5. Otherwise the root stays plain only when the draft's minute equals the
   task's valid `created_at` exactly. A task with no valid `created_at`, or
   the same clock time on another day, gets the field. There is no grace
   minute.

Requirements in a new task's block are never stamped: they are born with the
task. A merge into an existing task (`>`, a merge label or `~~`, and
`bob task merge`) writes the source's title as a new requirement root on the
target the same way, at the merge's minute; the requirements and notes it
carries keep their bytes. A `<` merge-in folds sources into the task its
draft creates, so their roots stay plain. See
[Task merge](task-merge.md#2-the-fate-of-everything-a-merge-touches).

In JSON, `text` and `sub_bullets` stay as typed; `task_line` and
`task_blocks` carry the written field, and a dry run shows exactly what a
commit at the same minute writes. Every other reader shows the requirement's
text without the field
([Requirement readers](task-instants.md#requirement-readers)). The rule and
its shared vectors live in [Task birth and close minutes](task-instants.md#write-gate).

#### Several notes at once

A note-less `@route+id` (or `@route+id#drawer`) item files each first-level
bullet as its own note. Plain bullets become notes under the task; drawer
bullets (a leading `#slug` or a whole-bold header with nested notes) file into
that task's drawers. Plain uppercase bullets remain ordinary content. For example,

```text
@foo+bar
- Ping Alice about the cutover
- **Notes**
  - Postgres 17 minimum
- **Future Work**
  - Try logical replication
- Benchmarks look fine
  - p99 under 40 ms
```

writes

```markdown
- [ ] #task Upgrade Postgres [created::2026-07-31] ^bar
  - *2026-07-31 11:22* — Ping Alice about the cutover
  - *2026-07-31 11:22* — Benchmarks look fine
    - p99 under 40 ms
  - **Notes**
    - 2 GB RAM
    - *2026-07-31 11:22* — Postgres 17 minimum
  - **Future Work**
    - *2026-07-31 11:22* — Try logical replication
```

Plain notes land in the authored zone in draft order, before the first drawer
or trailing Schedule, Work, Rotten, Reopen, or Agent Log. Drawer bullets naming an
existing drawer append at that drawer's end; naming a missing drawer creates
it at the drawer slot, before the first trailing log. `NOTES` comes first
among all drawers. New task blocks are canonicalized at creation; capture on
an existing task inserts new content at its slot and leaves old drift for
`bob task tidy` to repair on open tasks. A childless bold
container is refused with `empty_drawer_bullet`, and a childless drawer
shortcut is refused because capture never creates an empty drawer. On a
`^prj` target drawers are the note's `##` sections. With a glued
drawer and no note text (`@route+id#drawer` + bullets) every bullet files
inside that drawer. A same-line note (`@route+id <note>` + bullets) still
nests, and plain uppercase stays literal there. Item-wide `%s<N>` and
`%p<N>` are refused on this form, while a separate `#type` retypes the
target and `&`, `*`, `~` keep it as owner. `%o:<tag>` [tags the
task](#tags) and one [recipe edit](#sase-recipes) can share the item.

`%c` is line-owned here too. A note's, requirement's, or drawer bullet's
`%c` files the clipboard beneath that line, a slot (`- %c`) files it in
place, and a header `%c` (or `--clip`) files it as clip notes on the task,
or inside a glued drawer. On a zero-req task, parent clips follow loose
authored notes and stay before drawers; clips owned by a drawer stay nested
there. See [Clipboard notes](#clipboard-notes). The screenshot draft
`@route+id` +
`- [ ] Fix issue %c` adds the requirement with the clipboard nested under
it. With adjacent targets every task receives identical bytes from one
clipboard read.

The modifiers do exactly what they do beside a single note. A configured
complete label (`~other:id|"implemented by"`) completes the owner, and a
configured cancel label cancels it; with `~~` the picked source is the one
completed or cancelled. When the label moves dependents, those open tasks
wait on the target before the close
([moving dependents](task-relations.md#23-moving-dependents)). Today's
ledger link, successors, and keep-moving offers follow. A complete label
on a recurring source writes the next occurrence. A cancel label on one
refuses the whole draft. The item's `parent_line`, `parent_text`,
`parent_status_symbol`, and `parent_status_name` describe the parent after
every staged effect (a `&` block, a `*` lane change, a relation close, or a
same-note mirror that moved its line), and agree with its `task_blocks`
entry and the file bytes.

#### Clipboard notes

A note-less `@route+id` (or `@route+id#drawer`) whose only extra is `%c`
(or `%c<N>`, or `--clip`) files the clipboard lines as notes directly under
that task (or drawer), with no wrapper bullet. The parent's status, Task
Links, schedule, and freshness stamp never change, and the daily note is
untouched. With first-level bullets the header clip lands after the
authored notes; with a relationship (`@route+id &dep %c`) it lands after
the new **DEPENDS ON** line; on a non-close link (`@route:id %c`) it lands
on the linked task once the link stages.

With adjacent targets, Bob reads the requested clipboard values once and
places the same notes beneath each task. A long identical value reuses one
snippet file across the run.

Clipboard lines land in the authored slot in clipboard order, using the
task's child indentation. The slot follows a leading Cancel Log, answer, managed
links, requirements, and authored children, before the first drawer or
trailing log. A counted `%c<N>` flattens every entry in order.
With `@route+id#drawer`, every line files inside that drawer: an existing
drawer appends at its end, a missing drawer is created at the plain-child
anchor. On a `^prj` target the selector names a `##` section. A separate
`#type` retypes the target in the same transaction, exactly as it does beside
a single note. `bob capture --clip '@route+id'` matches `@route+id %c`
byte for byte. So does `bob capture --clip '@route+id %o:agent'`: it files the
clipboard and [tags the task](#tags). Leave `--clip` off to add only the tag.

Each top-level clipboard row gets its own [task-note stamp](#task-note-stamps).

Item-wide `%s<N>` and `%p<N>` are refused on this form with the
`multi_note_marker` teaching error. `--dry-run` previews the insertion
placement and exactly the lines that would be written; with
`--dry-run --no-clip` it reports
`clip: {"status": "not_read", "count": N}`, validates the parent and drawer,
stages no bytes, and exits 0. JSON reports `kind: "sub_bullet"` with empty
`text` and `task_line`, and `clip.lines` at the task's child level with no
leading indent unit.

See [Clipboard](#clipboard).

Sub-bullet batches and existing-task tag edits report affected tasks once, in
final state, in the batch-level `task_blocks` array; see
[Task blocks](#task-blocks).

#### Moving and merging tasks with `>`

Move or merge whole tasks without retyping them. A transfer line names one or
more complete `@route+id` sources, a standalone `>` arrow, and one
destination. Always quote the draft so the shell keeps the `>`: an unquoted
`bob capture @a+x > @c` is a shell redirect, and bob sees only `@a+x`. To
fold existing tasks into the task a line creates, use `<` instead; see
[Merging tasks into a new task with `<`](#merging-tasks-into-a-new-task-with).

```bash
bob capture '@inbox+bench @work+pgdump > @db'
bob capture '@inbox+bench @work+pgdump > @db+upgrade'
bob capture '@inbox+bench > @db+upgrade#future-work'
bob capture '@mac_inbox+ws-proto > @dev#future-work'
bob capture '@dev+ref-disks > @question/disk_life'
bob capture '@dev+noodle > @lab#ideas'
```

The destination determines whether `>` moves or [merges](task-merge.md).
Only a bare area or open project (`wip` or `waiting` with no closed `^prj`)
accepts a move. Every `>` source needs a block ID. For a task without
one, [`bob task merge`](task-merge.md#no-id) accepts a key when filing
into a note or section.

| Destination | Verb | Effect |
| --- | --- | --- |
| `@c` | Move | Each source moves into `c.md`'s Tasks area through the move engine, keeping its `^id` with repaired links, relocated Task Links, and freshness stamps. A source already in `c.md` is refused (`move_same_note`). |
| `@c+id` | Merge into task | Each source becomes a requirement on `^id` in typed order, with its notes copied beneath it. The cancelled source links to the target using the [merge label](task-merge.md#8-merge-labels-summary). |
| `@c+id#drawer` | Merge into drawer | The task's drawer receives a title bullet with the source's notes beneath it. `#future-work` matches `FUTURE WORK`. Quotes allow spaces (`#"Future work"`). Drawers use whole-bold headers or, on `^prj`, an `##` section. Bob creates missing drawers and refuses near-duplicates. |
| `@c#section` | Merge into section | In an area or project, the title bullet goes under an eligible `##` heading. Use the full title or slug. Bob creates missing headings in Title Case unless quoted (`@c#"iOS ideas"`). [Reading tasks](task-merge.md#readings) contribute a reference link and stay unchanged. |

Records, notebooks, and prose notes hold no tasks, so a task lands there as
plain notes. Each destination is spelled as plain capture spells it, and the
notes go where plain capture puts them:

| Destination | Verb | Effect |
| --- | --- | --- |
| `@album/record` | Merge into record | Each source becomes a note in the record's `## Notes`, dated and signed when the album [dates its notes](records.md#the-note-bob-writes). |
| `@album/record#section` | Merge into section | Each source becomes a plain note in that section, created when missing. |
| `@notebook` | Merge into notebook | Each source becomes a top-level note with its `[created::…]` stamp. |
| `@notebook#section` | Merge into section | The same note in that section, created when missing. |
| `@notebook+note` | Merge beneath a note | Each source goes beneath that note, with no stamp. |
| `@prose#section` | Merge into section | Each source becomes a plain bullet in that section, created when missing. |

The task's notes follow it, nested beneath the new note. A checkbox among them
becomes a plain bullet there and stays a checkbox on the retired task. A
[reading task](task-merge.md#readings) contributes only a link and keeps its status.
[Merge tasks into notes](task-merge.md#notes) is the full contract.

These destinations are refused before anything is written:

| Destination | Code | Name instead |
| --- | --- | --- |
| `@album` | `transfer_destination_album` | One of its records, `@album/record` |
| `@album/^new` | `transfer_destination_record` | A record that exists; `>` creates none |
| `@album/track`, `@album/record+id`, `@ref/…`, `@done/…` | `transfer_destination_record` | A record, or one of its sections |
| `@album/record` with no such record | `record_not_found` | The nearest record, which the message offers |
| `@prose`, `@prose+id` | `transfer_destination_prose` | A section, `@prose#section` |
| `@notebook+note#drawer` | `transfer_destination_notebook` | The note or a section |
| `@notebook+note` with no such note | `notebook_parent_not_found` | The nearest note |
| A reference, daily, bank, mail, archive, or untyped note | `merge_note_unsupported` | A task or section of the note's home |

When a source of a refused line does not exist, `bob capture` reports the
missing source instead (`task_not_found` or `move_missing_note`).

A transfer claims its line before notebook, record, and target-run parsing,
whatever its destination, so it never becomes a note, never fans out, and
never runs Ensure Next. One source is enough. Once claimed, a malformed or
partial right-hand side never becomes note text: it is an `incomplete` draft
(needing `transfer_destination`, `task_parent`, `block_id`, `drawer`, `section`,
or `record`) or a teaching error with an exact byte range. A terminal `> +` or
`> +query` opens the vault-wide task picker for a merge target. Accepting a row
inserts its `@route+id`; `bob capture` refuses the unresolved selector.

A transfer item carries nothing else. Child bullets, body text, schedule
(`%s<N>`), priority (`%p<N>`), type (`#`), clipboard (`%`), dependency (`&`),
blocking (`*`), relation (`~`), completion (`!`), and any trailing text all
fail with `transfer_extra_text`. Other malformed shapes have their own codes:
glued arrows (`transfer_arrow_spacing`), a source with `#drawer` or `!`
(`transfer_source_suffix`), a source written `@route:id`, `@route^id`, or
`^route:id` (`transfer_source_marker`), and any other destination shape
(`transfer_destination_marker`). `\>` at the arrow position escapes the
transfer and writes a literal `>` (dropping the backslash), in record and
notebook text too: `@a+x \> look @album/record` adds the note `@a+x > look`.
Elsewhere `\>` stays verbatim. Mid-line comparisons (`called Bob > 3 times`),
line-initial blockquotes, and code stay unchanged, because a line is a transfer
only when every word before the `>` is a task source. Forced `-r`/`--task`/`--drawer` keep
every `@` literal, a `@@` declaration never applies to a transfer item, and
list bullets under a lone `@route` header, including a notebook's, refuse
transfers with `list_bullet_marker`.

Sources resolve in typed order against the staged snapshot. Naming the same
task twice is refused (`duplicate_capture_target`; the planner also catches
aliases that resolve to one `(path, id)`), a destination task that is also a
source is refused (`transfer_destination_is_source`), and a source nested
inside another source is refused (`transfer_overlapping_sources`).

Execution is atomic with the rest of the draft. Bare-note moves run through
the move engine one source at a time; merges run through the merge engine
with Explicit gesture semantics and the first configured merge label (falling
back to `merged into`), preserving write order (target, dependents, repairs,
daily note, then sources). Later draft items see the staged move or merge,
`--dry-run` plans identically except for `dry_run`, an unchanged re-run
writes nothing, and any parse, plan, or guarded-commit failure rolls the
whole batch back. Merge warnings and successor offers flow through the
existing draft-level `pull_in`: offer T once at the earliest lost
source-link slot, and `-p` picks link, raise to Next, and stamp fresh through
existing pick semantics.

When a `--dry-run -f json` fails because a transfer destination is unfinished,
the ordinary failure envelope also includes `transfer_pending`. Its 1-based
`item` identifies the failing transfer in a multi-item draft; `need` is
`transfer_destination`, `block_id`, `drawer`, `section`, or `record`; and
`sources` lists each typed source with its resolved `path`, `line`, `title`, and task status.
A source that cannot resolve has an `error: {code, message}` instead. `forms`
lists the note, task, drawer, section, record, and notebook destination
spellings, with `active` marking the form currently being completed. The payload is read-only and only
appears on dry-run JSON failures; human output and live failures keep their
existing shape.

Human output prints `↪ Moved N tasks into <note> › Tasks` for moves and
`⤵ merged N tasks into “<target>”` for merges (with `Would move` / `would
merge` under `--dry-run`; `linked N readings in “<target>”` for readings sent
to a section), plus per-task lines, dependent repoints,
prerequisite warnings, and offer rows. A merge into a record, notebook, or prose
note names the note, then lists each source and what becomes of it:

```text { .no-copy title="Output" }
⤵ Merge 1 task into 📓 Lab › Ideas  lab.md
   Try the noodle place  dev.md:8 · Ready → Cancelled · 2 notes copied
   ℹ 1 checkbox becomes a plain bullet
```

The live run says `Merged`, a reading says `Link` or `Linked`, and a second run
says `Already merged into …`.

`capture-parse -f json` reports mode
`task_move` or `task_merge` with an additive `transfer` object (`sources[]`
with `start`, `end`, `marker`, `route`, `block_id`; `arrow` with `start`,
`end`; `destination` with `start`, `end`,
`kind: note|task|drawer|section|notebook|note_bullet`,
plus `route`, `block_id`, `drawer`, or `section`), `transfer_source`,
`transfer_arrow`, and `transfer_destination` spans, and the legacy
`route`/`block_id` fields describing the destination. A record's `route` is
`album/record`, its kind is always `section`, and a bare record has no `section`
key. Only a bare area or project is `task_move`. `bob capture -f json`
adds `moves[]` (the `bob task move` record shape, including `destination_line`,
`destination_section`, `status_symbol`, and `status_name`) or `merges[]` (the
merge record shape with status names, target status, container-created flags,
and Bob-authored `consequences[]` sentences) plus item `merge_offers` (the
merge hand-off offer rows, omitted when empty) and `repaired_files[]`;
ordinary items omit the empty fields. When the destination is a record,
notebook, or prose note, or a source is a reading, the item adds
`transfer_copy: {action, preview, committed, unchanged}`: Bob's button (`Merge`
or `Link`) and the headline for before the capture, after it, and a run with
nothing left to do. Merge-only offers get their own Pull-In
copy (`Link “T” in place of “S”` / `Link “T” in place of N merged tasks`), and
the CLI's dependent rows print titles from `consequences`.
`capture-parse` and `capture-complete` report grammar revision 70.
Grammar 70 lets [note bullets](#authored-sub-bullets) nest as deep as they
are indented, each at most one level below the bullet above it. Before, only
requirement chains could pass two levels.
Grammar 69 accepts [`%sase:auto`](#machine-menu) and `sase @auto` in draft
fences. Bob reports the chosen machine and writes its name when saving.
Grammar 68 adds the bullet `- record:: no` beneath a [question](questions.md#draft-decline), which closes it without a record; `record::no` was a plain detail there before. Grammar 67 accepts `0` as an `x=` block count, for a past session that [takes no time](#sessions-that-take-no-time). Grammar 66 admits a [SASE recipe line](#sase-recipes) — a line beneath a task's first line starting, after any indentation, with `%sase:` or exact `%sase!` — equal in parse, preview, and written bytes to the inline form. Typing `%sa`, picking the CAPTURE AS `%sase:` row, or chaining `auto_apply.lead` after `%o:a` now writes the recipe on its own indented line (`\n  %sase: ` or `\n  %sase:`); typing `%sa` alone on a line beneath a task indents it in place, and typing `- %sa` turns a child bullet into a recipe line. A bulleted child `- %sase: …` stays `invalid_sase_block` and carries a diagnostic rewrite (`Make recipe line`). Grammar 65 lets a trailing `^id` [name the requirement or nested note it ends](#naming-a-requirement-or-note) in every task draft. In a task list or a new project that was `misplaced_project_task_id`, and a lone `^` there asked for the task's ID instead of the row's. An ID the note or the draft already uses is refused as `block_id_in_use`, and task IDs that differ only by case are duplicates now. Grammar 64 parses every line as before, but `bob capture` refuses a task tagged `#agent` without [a home and a name](#agent-homes). Grammar 63 replaces the `topic::` [answer bullet](questions.md#drafts) by `root::`, which most answers can leave out; `topic::` is an `invalid_question_answer` error now. Grammar 62 lets a `>` transfer merge into a record, a notebook, or a prose section, which grammar 61 refused; it adds the destination kinds `notebook` and `note_bullet` and the need `record`. Grammar 61 lets a `>` transfer line claim its item before notebooks and records do, and refuses record, album, notebook, and prose destinations by name; `@a+x > @album/record` used to file the whole line as a note in that record. Grammar 60 makes whole-draft `/query` and `//query` ordinary capture text, which earlier grammars refused as Go To searches; [`capture-complete --goto`](#capture-complete-goto) serves those rows instead. It also changes two typing aliases at an empty item start: `/` types `#` and `\` types `%`, as they do everywhere else. Grammar 59 lets a [tag](#tags) and one [recipe edit](#sase-recipes) share an item with notes for the same `@route+id` task. Earlier grammars refused the pair. A finished existing-task item that still can't take its tag shows `task_tag_not_applicable`. Grammar 58 lets a `!note:block-id` that names a question task take [answer bullets](questions.md#drafts); bullets under every other task stay `invalid_task_complete`. Grammar 57 adds a final `*` to the live `%c` spellings: `%c*` asks an editor to [read the clipboard now](#expand-a-clip-while-you-type). Its span reports `clip.source: "pending"`, and one that was never expanded is a `clip_not_expanded` error. Earlier grammars refused it as `unknown_directive`. Grammar 56 adds [saved clips](#saved-clips): `%c:<name>` and `%c:<name>!`, refused as `unknown_directive` before. Every complete `%c` span also carries `clip: {source, file, count?}`. Grammar 55 adds the `!` file modifier to `%c` and `%c<N>`: `%c!` saves the clipboard text [as a linked file](#clipboard-as-a-file). Its `directive` span covers the whole token, and `count` still reports only N ≥ 2. Earlier grammars refused it as `unknown_directive`. Grammar 54 lets `%sase:<machine>` name a configured machine, reported as a `sase_machine` span, and leaves the recipe after its one separating space. With two or more configured machines, typing `%sa` or picking its CAPTURE AS row stops at the colon, where the [MACHINE menu](#machine-menu) opens. Grammar 53 admits draft-local reference targets: `&`, `*`, `~`, and `~~` accept `-` for the previous task item and `^id` for a named draft task, reported as `draft_ref` with the resolved item, text, and span, and a trailing `^id` on a standalone task item without an inline `@route` names the new task. `bob capture` wires draft refs in both directions before any write exactly like the matching explicit locators (referenced tasks mint their `^id` at birth, JSON reports `in_draft` with the draft item, and human previews read `· this capture`). Grammar 53 also retires `#agent_plan` and `#agent_research` from capture, refuses their `%o:` directives with `retired_agent_tag`, and teaches the recipe replacement without rewriting the draft. It also paints `%sase:`, `%sase!`, and unfinished `%sase` as `directive` spans over the marker bytes, expands typing `%sa` on an eligible task line to an empty `%sase:` recipe, and offers that same row from the CAPTURE AS menu after Tag. Grammar 52 accepts `%sase: <tail>` and standalone child ```` ```sase ```` fences as opaque SASE recipe payloads on new tasks, and set/replace/clear edits on an explicit open `@route+id` target. The writer places recipes in Zone 3; dry-run previews include the prior block state and exact changed task rows. `capture-parse` exposes `sase_block_payload` spans over payload bytes only, with zero-based half-open UTF-8 offsets and a `sase_payload_source` mapping for structural indentation and line endings. Completion and rewrites stay inert inside recipe payloads. Grammar 51 admits marker-only `@route+id %o:<tag>` as mode `task_tag`, a guarded tag-only edit of one open existing task. It preserves task status and all other task data; bare `@route+id` remains Ensure Next. Grammar 50 replaces `%o` and `%a` with one `%o:<tag>` task directive (see [Tags](#tags)), which writes a catalog tag onto the new task its line creates in typed order. Bare `%o` no longer writes `#off`: it and an empty `%o:` are incomplete (`needs: ["task_tag"]`; `incomplete_task_tag`, with a `%o:off` rewrite on bare `%o`). `%a` refuses with `retired_agent_marker` and rewrites to `%o:agent`. The `off_clock` and `agent_request` spans become `task_tag_sigil` plus `task_tag`, and the new codes are `tag_not_configured`, `tag_bob_owned`, `incomplete_task_tag`, `retired_agent_marker`, `retired_agent_tag`, `tag_conflict`, and `misplaced_task_tag`. Grammar 49 adds the `%a` agent request task directive, which writes `#agent` onto the new task its line creates (previously `%a` was an unknown directive), and reserves the exact `#agent`, `#agent_plan`, and `#agent_research` tags at the item edge so they are never task types. Grammar 48 makes an exact `+stem` at the token end open with no row selected and returns record-ref `group` as a label with a separate `group_key`. Grammar 47 claims first-level record `- #selector` section groups, reports their `record_section` spans and needs, and resolves or creates the matching record H2; `/` aliases this menu at the bullet start. Grammar 46 recognizes configured single-digit route scopes at ordinary local route slots, reports `route_scope` spans needing a route, and refuses unresolved scopes before capture writes. Grammar 45 claims `record_ref` for `+` on record note text before `task_parent`, gives `,` its own `record_ref` alias id, and stops the task-type, `/`, and `=` relation menus from opening on record note text. Grammar 44 admits `+stem` record refs in record note text; previously a `+` token there was `record_marker_unsupported`. Grammar 43 restores whole-draft `/query` and `//query` as Go To and makes `\query` and `\\query` ordinary capture text. The item-start alias keys are rewrite-only: an empty task-item start's `\` types `#` and `.` types `@`; `/` is not an alias at an empty task-item start (see the Sigil alias section below). Grammar 42 moved Go To Tasks to a whole-draft `\` and Go To Notes to `\\`, retired slash queries, and made an empty-item-start `/` type `#`. Grammar 41 scopes `%c` to its physical line: every line's clipboard request files beneath its own anchor, and a bullet holding only `%c` is a slot the clipboard rows replace; previously `%c` was item-wide and every child site folded onto the parent line. Grammar 40 admits the inline Work Log star `x * <text>` (and the incomplete `x *`) on close and past lines; previously a leading `*` was a stray-marker error and a lone trailing one opened the Blocks picker. Grammar 39 admits all-link tails (`@route:id` or `^route:id`) on past recording parent lines, with route and block-ID spans in the editor. Link-local session modifiers are refused; Work Log text stays in authored child bullets. Grammar 38 admits four-digit clock pins (`x=~HHMM` / `x=~HHMM+`) on past recordings; three-or-more-digit suffixes were previously reserved. Grammar 37 adds the `%o` off-clock task directive, which writes `#off` onto the new task its line creates; previously `%o` was an unknown directive. Grammar 36 adds the fresh `%f` / `%f0` task directives, which previously were unknown. Grammar 35 moves schedule, priority, and snooze to line-owned `%s` / `%p` / `%z` task directives, retiring trailing `s:<N>`, `$<N>`, and `z:<when>` with rewrites. Grammar 34 admits authored child bullets under note-less existing-task links as notes, drawers, and requirements. Grammar 33 adds the terminal `%z<when>` task snooze marker. Grammar 32 retires ALL-CAPS drawer structure: plain uppercase bullets remain ordinary content, while `capture-parse` can report the nonblocking `caps_drawer_retired` warning for a catalog-key match. Grammar 31 claims a whole-draft `@route^id` as mode `task_goto` with an additive `goto` payload. Grammar 30 admits whole-bold container drafts for task drawers, project-note sections, `%n` notebook seeds, and record groups; it adds `drawer_marker` and title-only `drawer_bullet` spans. Grammar 29 admits [requirement bullets](#requirement-bullets) with `req_marker` spans and the `req_in_drawer`, `req_parent`, `req_state`, and `req_depth` refusals. Grammar 28 claims whole-draft `//query` as Go To Notes. Grammar 19
refuses an operator-only first-line body after an existing-task link start,
teaching a glued later-start `+` for a single `++[N]` operator. Grammar 18
treats trailing `+` after a bare start name as later-start timing (`=fix2+`,
`=bugs+2`) and uses `#` for names that end in `+` (`=#c++`). Grammar 17
adds signed later offsets to whole-item, named, and linked Pomodoro starts,
with `later_units` added only when nonzero. Grammar 11
added the move-choice markers; grammar 12 adds the `x=` past-Pomodoro syntax; grammar 15 adds `<` merge-in grammar, editor parse, and teaching refusals. Complete clauses execute atomically through the explicit merge engine.
`schema_version` stays 1 (see [Capture-language
revision](reference/compatibility.md#capture-language-revision)).

When stdout is a regular file whose basename starts with `@`, capture refuses
before planning with `shell_ate_transfer_arrow`: `your shell ate “>”: quote
the draft (bob capture '@a+x > @c') and delete the empty file “@c”`. Pipes,
TTYs, and the Mac panel are unaffected.

#### Merging tasks into a new task with `<`

`T < @a+x @b+y` creates one open task T exactly as its left side says, then
runs the existing explicit task merge of `S₁ … Sₙ` into T, in typed order,
inside the same all-or-nothing capture. It is the complement of
[Moving and merging tasks with `>`](#moving-and-merging-tasks-with): `>`
folds sources into an existing task, drawer, or section, while `<` folds
them into the task this line creates. The label is the first configured
`relations.merge_labels` entry, falling back to `merged into`; an empty
`merge_labels` list never disables `<`. T owns its fields: nothing is
inherited from sources (status, type, priority, schedule, prerequisites);
lost prerequisites are warned as `prerequisites_left`. Equivalence:
`T @n^t < @a+x @b+y` writes the same vault bytes as the two-item draft
`T @n^t` plus `@a+x @b+y > @n+t`. A bad source, a refusal, or a later
failing item in a bulk draft leaves no T and no retired source.
`--dry-run` equals the commit except `dry_run`, and `bob task reconcile`
afterwards is a no-op. T gets a block ID automatically when none is typed
(existing minting), shown in the preview; a dry run persists nothing. T's
route is never inferred from the sources.

A standalone arrow is a token that is exactly `<` with whitespace on both
sides. Scanning left to right, the first standalone `<` whose following
token is claimable claims the line. Claimable means: nothing (terminal
`<`), a source-like token (`@…` containing `+`, `:`, or `^`), a bare route
`@route`, or a `+`/`+query` parent-task selector. Anything else (a word,
number, or operator) leaves that `<` as prose and the scan continues. After
the first source token, every following token must be a complete source,
except that the final token may be a partial (`+query`, `@route`,
`@route+`); anything else is `merge_in_extra_text`. Glued spacing errors
are claimed only when the glued `<` touches a source-like token, so `<=`,
`=>`, and autolinks stay prose.

| Draft | Result |
| --- | --- |
| `New outcome @foo^great < @foo+f @bar+b` | Valid: create one task, merge two sources in typed order |
| `New outcome < @foo+f` | Valid: T routes normally (inbox) and gets a minted ID |
| `New outcome @foo^great <` | Incomplete (`merge_in_source`): calm hint “type + to pick tasks to merge in”; submit refused with `incomplete_merge_in` |
| `New outcome < +fla`, `< +`, `< @foo+`, `< @foo+f @bar+` | Incomplete: vault or note-scoped picker; complete sources stay listed |
| `New outcome < @foo` | Incomplete: a note is never a source; type `+` to pick a task from it |
| `New outcome < @foo:f`, `< @foo^f`, `< @foo+f#d`, `< @foo+f!` | Invalid: reused transfer source marker/suffix codes |
| `New outcome < @foo+f @foo+f` | Invalid: `duplicate_capture_target` on the second occurrence |
| `New outcome < @foo+f %s3`, a second `<` | Invalid `merge_in_extra_text`; rewrite moves the extra tokens before `<` (a stray `<` is dropped) |
| `text<@a+x`, `text <@a+x`, `text< @a+x` | Invalid `merge_in_arrow_spacing`; rewrite adds the spaces |
| `@foo+t < @bar+b` | Invalid `merge_in_needs_new_task`; rewrite to `@bar+b > @foo+t` |
| `< @a+x` (nothing before the arrow) | Invalid `merge_in_needs_new_task`: “name the new task before <” |
| `Latency < 50ms`, `a < b`, `<=`, `<<`, `<https://…>`, `` `a < @b+x` `` | Unclaimed: unchanged prose |
| `Escaped \< @foo+f @work` | Escaped: the backslash is dropped and everything from `<` to the end of the parent line stays literal task text |

Escape: `\<` at the arrow position escapes the whole clause. Everything
before it parses exactly as it would alone; everything from `<` to the end
of the parent line stays literal, so nothing after it routes or fans out.
`Escaped \< @foo+f @work` creates the inbox task `Escaped < @foo+f @work`.

The left side is parsed as an ordinary item from a masked view of the draft
(the clause bytes from the arrow to the end of the parent line replaced by
spaces, so every byte offset is preserved). The clause is valid only when
that left parse yields exactly one item that creates one task still open at
commit:

| Left side | `<` |
| --- | --- |
| Plain text, `@route` text, `@@`-inherited route, `@route^id` text, `%c` clip, `%t` row as expanded | Valid (`task` / `task with block ID`) |
| `text @route:id` (Pomodoro-linked new task) | Valid (`pomodoro_task` with no start and no close; the merge offer is then suppressed) |
| First-level bullets under a lone `@route` task-list header | Valid per bullet (unlike `>`, which refuses there with `list_bullet_marker`) |
| T with authored child bullets or drawers, `&`, `*`, `~`, `%s<N>`, `%p<N>`, `#type` | Valid; T's authored notes land first, merged groups after |
| `:id=` start or `=x` born closed | Refused `merge_in_needs_new_task`: “the new task must stay open to take in other tasks; start or close it in a later item” |
| Project-note creation `@r^id@` / `@r:id@` and its bullets | Refused `merge_in_needs_new_task`: “a new project keeps tasks as tasks: list them as - ^id bullets to move them in” |
| Existing-task lines (`@c+id` toggles, sub-bullets, target runs, dependency-only items) | Refused `merge_in_needs_new_task`, plus the `>` rewrite when the left is exactly one valid `>` destination token |
| Note/section bullets, URLs/refs, Pomodoro operators, everything else | Refused `merge_in_needs_new_task`: “this line creates no task” |

The `>` rewrite applies whenever the whole left side is one token the
destination parser accepts (`@c`, `@c+id`, `@c+id#drawer`, `@c#section`):
`@foo+t < @a+x @b+y` rewrites to `@a+x @b+y > @foo+t`, and `@db < @a+x`
rewrites to `@a+x > @db`.

Bob authors every refusal string. Each refusal carries the item number and
the offending UTF-8 byte span.

| Code | When | Copy |
| --- | --- | --- |
| `merge_in_needs_new_task` | Left names an existing task, creates no task, is empty, starts/closes a session, or creates a project | “< merges into the task this line creates” plus the context-table copy above |
| `merge_in_extra_text` | Tokens after the sources, or a second `<` | “everything about the new task goes before <; only @note+id tasks follow it” |
| `merge_in_arrow_spacing` | Glued arrow next to a source | “put spaces around <: New task < @a+x” |
| `incomplete_merge_in` | Submit with a terminal `<`, a bare `@route`, or an unresolved picker | “pick tasks to merge in after <, or write \< to keep it” |
| `merge_in_source_also_marked` | `&`/`*`/`~`/`~~` on the item names a source, or the item carries any merge-label `~~` | “that source merges into the new task; it can't also be its prerequisite/dependent/relation” |
| reused | `transfer_source_suffix`, `transfer_source_marker`, `duplicate_capture_target`, `transfer_overlapping_sources`, `merge_source_closed`, `merge_source_recurring`, `merge_project_open_work`, `merge_source_open_subtasks`, `merge_dependency_cycle` | Unchanged, except `merge_source_closed` names an existing merge |

Structured rewrites: `capture-parse` diagnostics gain one additive,
optional key, omitted when absent:
`"rewrite": {"start": N, "end": M, "replacement": "…", "label": "…"}` — a
half-open UTF-8 byte range in the exact draft, Bob's replacement text, and
Bob's button label. This is emitted for `merge_in_needs_new_task` (label
`Use >`, only for the one-destination-token case),
`merge_in_extra_text` (label `Move before <`), and
`merge_in_arrow_spacing` (label `Add spaces`). Clients apply it only as an
explicit draft edit; Return never changes it.

Editor contracts: `capture-parse` keeps the item's own `task` /
`pomodoro_task` mode whenever the clause is valid or pending. A pending
clause adds need `merge_in_source` plus the usual
`interactive_placeholder` span on the partial token and no error
diagnostic. New span kinds are `merge_in_arrow` and `merge_in_source`
(one span per whole source token; `transfer_*` spans are never reused).
One additive item object appears only when the line has a clause, with
`arrow: {start, end}` and `sources[]: {start, end, marker, route,
block_id}`. Grammar is 15; `schema_version` stays 1.
`capture-complete` in a `<` source slot opens the vault-wide `task_parent`
picker in a new merge-in source role (`< +` / `< +query`), or the
note-scoped task context for `< @route+`; `< @` completes routes. Rows are
mergeable only, excluding already-typed sources and aliases. ID-less
mergeable rows stay, with `requires_block_id: true` and their `route`, so
the existing Add block ID flow returns `parent_replacement`
(`@route+id`). Accepted rows return `continuation: " +"` so `,` opens the
next picker. Each row carries Bob-authored `detail` such as
`⤵ merge in · 2 notes` (`⤵ merge in · title only` when no notes would be copied).
When the draft names a [question](questions.md) as T, an answer that T would
[adopt](task-merge.md#1-the-rule) is not one of those notes.
`capture-rewrite` in a `<`
source slot switches `+` typed right after `@route:id` or `@route^id` to
`@route+id`, exactly as on a `>` line; `:`/`^` after a source `+id` stays
literal. `capture-related` lists every task named in the item's `<` clause
under `linked` with `link: "merge_in"` and never in `matches`; the
similarity query uses the left side's body only; `marker_at` sits before
the arrow.

JSON and human output: a `<` item keeps `kind: "task"` /
`"pomodoro_task"` and gains the existing flattened `merges[]`,
`merge_offers`, and `repaired_files[]`; offers join the draft-level
`pull_in` and its numbering. `merges[].target.created` means “the
container did not exist before this capture”: a created drawer or section,
or a task created by this item or an earlier item of the same draft.
`task_blocks`: T appears with roles `["merge_target"]` and `created:
true`; each source appears with `merge_source`. New additive `origin` on
`task_blocks[].lines[]` rows names the source identity
`"<relative_path>#^<block_id>"` on every row a merge in this capture
landed under its target (also for `>` merges); omitted elsewhere. New
additive `merge_in_pending` on dry-run JSON failures whose code is
`incomplete_merge_in` mirrors `transfer_pending` (`item`, `need`, and
`sources[]` with resolved `path`, `line`, `title`, status, and
`mergeable` — an unmergeable row adds the refusal execution would give as
`mergeable_code` and `mergeable_message` — or `error: {code, message}`).
Human output prints the merge block whenever `merges[]` is non-empty; for
a capture-born target the header reads
`⤵ Merged 2 tasks into new “T” · foo.md` (`⤵ Would merge … into new “T”`
on dry run).

Shell guard: when draft arguments are present and stdin is a regular file
whose basename starts with `@`, capture refuses with
`shell_ate_merge_in_arrow`: “your shell ate “<”: quote the draft (bob
capture 'New task < @a+x')”. Pipes, TTYs, and the Mac panel are unaffected.

### Task Link toggle

A capture item that is exactly `@route+block-id`, with no body text and no
authored child bullets, updates that existing task instead of writing a child
bullet. `bob capture '@cash+goog-exit'` is the default Ensure Next operation:
it makes the task Next and relocates its existing Task Link. The route note and
daily note are planned together before either file is written, so a failure
leaves the whole batch unchanged.

An adjacent target run applies this marker-only operation to each member in
marker order, using the shared staged daily ledger. The human target header and
JSON `fanout` context identify the whole run and each member.

A separate `#type` token on `@route+block-id` retypes the existing task
in the same transaction; a marker-only item also ensures Next, and the task's
Task Link moves to the placement selected by that type. When the item has body
text, `@route+block-id#drawer <text>` keeps its child-bullet meaning and selects
a task drawer by key. A glued `@route+block-id#` with no drawer name is
incomplete and needs a drawer.

The link-presence toggle, including Pomodoro-link insertion and
all-open-link removal, is reserved for the terminal `@route+block-id!`
spelling. To retype during an explicit toggle, write `@route+block-id! #type`;
`@route+block-id#drawer!` is refused with a message showing the correct order.
The ledger decides the
direction: no matching link under an open Pomodoro links the task, and any
matching link unlinks it. No toggle path ever lowers a lane.

Link presence for `@route+block-id!` is:

| Linked under an open Pomodoro today? | Status | Result |
| --- | --- | --- |
| no | Ready `[ ]` / Blocked `[?]` | Next `[*]`, with `[[route#^block-id]]` linked under the Pomodoro the task's type places — unless the §13.5 link guard consumes it; §13.5.1 first drops its own open prerequisites when every safety gate passes |
| no | Next `[*]` / In Progress `[/]` | Link inserted under the Pomodoro the task's type places; status unchanged |
| yes | any open status | Every matching link under every open Pomodoro removed; status unchanged |
| — | done, canceled, or unknown | Error: `task ^<id> is <Status Name>; only Ready, Blocked, Next, and In Progress tasks can be toggled` |

Unlinking a Pending `[/]` task whose last live link is removed offers
sources of configured successor relations at the removed-link slot (see
[task-dependencies.md §12.18](task-dependencies.md#1218-relation-successors-starts-after)).
Unlinking a Next or Ready task stays silent. The item itself carries
`relation_successors[]`, `relation_held[]`, and `relation_check` (omitted
when the event does not apply); there is no sub-object. Obsidian unlink
hand-offs ship in v1.1.

When an unlinked task links with `!`, Bob inserts the task
link under the Pomodoro the task's type places unless that entry already
has the same link. In that idempotent case no duplicate is written and JSON
reports `pomodoro_already_linked: true`. The destination carries the
additive `type` object and the day-file row appends ` · <label>`, the same
contract as whole-item links. Matching duplicate links under later
still-open Pomodoros are removed. Completed Pomodoros are not cleaned up.
When a linked task unlinks, every matching link under every open Pomodoro is
removed and the route note is left untouched. Neither unsuffixed marker-only
form can enter that insertion or removal cleanup.

If the task line has exactly one valid future `[scheduled::YYYY-MM-DD]` field
and the link direction sets the task to Next, Bob removes that scheduled field.
Unlinking never touches the task line, so it never retires a schedule. When
the task already owns a direct-child `🗓️ **SCHEDULE LOG**`, Bob prepends a
dated entry under it:

```markdown
- _2026-07-10 09:05 · 2026-07-20 → 2026-07-10_ — 🍅 pulled into today's Pomodoro
```

The pull-forward entry keeps its `_` emphasis and stamps the same run
minute as the rest of the gesture's entries.

No Schedule Log is created for a task that does not already have one, and past,
today, invalid, or multiple scheduled fields are left alone. When the link
direction rewrites the task line, Bob stamps `[fresh:: TODAY]` before the
trailing Tasks fields in the same write (see `docs/freshness.md`); unlinking
never touches the task line and never stamps. A Next or In Progress link that
retires no future schedule only
[confirms the task for the day](freshness.md#today-links); once it is
confirmed, linking it again leaves the note untouched.

Task lookup errors match sub-bullet capture: unresolved route notes, missing
block IDs, duplicate block IDs, non-task block IDs, close-match suggestions,
and the `bob capture-tasks -r <route>` hint are reused. Daily-ledger errors
match Pomodoro-linked capture: `Bob daily note does not exist: <path>`, `Bob
daily note has no Pomodoros section`, `Bob daily note has no eligible open
Pomodoro`, `Bob daily note has multiple open timed Pomodoros`, and invalid
Pomodoro names with ``Pomodoro name must contain only A-Z, 0-9 or `& ' ( ) + , . / -` and must start with a letter or digit``. A task toggle (`@route+block-id!`) also
rejects forced destination flags with `task toggle capture cannot be combined
with <flags>`, `--clip` with `task toggle capture cannot be combined with
--clip`, `%c` with `task toggle capture cannot be combined with %c`, `%s<N>` with `task toggle capture cannot be combined with %s<N>`,
`%p<N>` with `task toggle capture cannot be combined with %p<N>`, and authored
child bullets with `task toggle capture cannot have authored child bullets`.
A marker-only `@route+id` with `%c` or `--clip` files [Clipboard notes](#clipboard-notes)
instead of toggling.

The marker-only `@route+block-id` form, with or without a separate `#type`, is an
Ensure Next operation. Ready `[ ]`, Blocked `[?]`, In Progress `[/]`, and
Next `[*]` are eligible: Ready and a task Blocked only by its own
prerequisites rise to Next after a §13.5.1 drop, while Next and In
Progress keep their lane. Other Blocked targets stay unlinked (see the
link-guard paragraph below). Like the `!` link direction, Ensure Next stamps
`[fresh:: TODAY]`, even when the task is already Next and linked (see
[Pulling a task into Today](freshness.md#today-links)). Done, canceled, unknown, missing,
non-task, and duplicate-ID targets keep actionable errors. This default
reverses the initial `!` implementation: use the unsuffixed forms for
idempotent relocation, and use `@route+block-id!` only when you intentionally
want to toggle the link itself — add a missing link, or remove every
open-Pomodoro link with the lane unchanged.

The destination is the Pomodoro the task's effective type places: the
running exact entry, else the first open exact entry, else the first open
entry whose name contains the type, else a created `— T` placeholder at the
named-creation insertion point. With no effective type (no default
configured), the legacy implicit current/next open Pomodoro is used unchanged:
the single open timed entry when present, otherwise the first open entry in
document order. A missing Pomodoros section, no eligible open implicit entry,
multiple open timed entries for implicit selection, or an invalid Pomodoro
name is an atomic error. The command never creates a missing Task Link; if
no dedicated Task Link exists under an open Pomodoro, it fails write-free and
tells the user to use `@route+block-id!` to add one. More than one movable
occurrence is also a write-free invariant error. Completed Pomodoros are
historical and are never edited. A link embedded in surrounding prose is not
a dedicated Task Link.

When the sole link is already under the selected destination, the daily file
is left byte-for-byte unchanged. The task-side plan is independent: a Ready
or Blocked status still becomes Next and a single future schedule is still
retired when an existing Schedule Log is present — unless the §13.5 link
guard finds the target Blocked. If §13.5.1 can safely drop its own open
prerequisites, Ensure Next proceeds and reports them; otherwise the task line
stays unchanged, any existing live links to that task are removed from today's
open ledger, the open prerequisites rise, and the result reports
`link_guard` (human output prints `stays <Status>` plus the guard sentence).
An already-Next task whose
link is already at the destination is a true no-op. When relocation is
needed, Bob moves the dedicated link bullet and its complete descendant
subtree, adapting only the root indentation to the destination's established
child indentation.

Human output says `would ensure` / `ensured` rather than `would toggle` /
`toggled`, distinguishes "set Next" from "already Next" and "stays In
Progress", and prints either
the source-to-destination Pomodoro move (naming both Pomodoros, and naming a
created destination) or `Task Link already in <name>; no ledger change.` /
`Task Link already in current/next Pomodoro; no ledger change.` JSON is
unversioned, with kind `"task_toggle"` and `toggle_direction: "next"`.
Additive fields let new clients render the outcome precisely while old
clients ignore them:

- `toggle_behavior: "ensure_next"` (omitted for the `!` toggle)
- `status_changed: true|false`
- `pomodoro_link_action: "moved"|"already_current"`
- `pomodoro_link_source` and `pomodoro_link_destination` objects with
  one-based `line` plus optional `name` and `time_range`
- `pomodoro_name` set to the resolved canonical destination name
- `creates_pomodoro: true` only when this operation created the named entry
- `pomodoro_already_linked: true` only for the already-at-destination no-op
- `removed_pomodoro_links: 0` with no `pomodoro_selector_unused` clearing story

A terminal `!` on the same marker-only shape, `@route+block-id!`, opts into
the link-presence toggle. It is accepted only as the final byte of that
exact marker: not on `@route+id#type`, body-bearing items,
authored children, clipboard, schedule, priority, or forced destination flags.
Ordinary `!` in capture prose stays literal. An unlinked Ready `[ ]` task,
or a Blocked `[?]` task whose own open prerequisites §13.5.1 can drop,
becomes Next `[*]` and uses the existing link-insertion path; other Blocked
targets stay unlinked. An unlinked Next `[*]` or In Progress `[/]` task
links with its status unchanged; a linked task of any open status unlinks
with its status unchanged.
Done, canceled, and unknown states keep the normal toggle errors.

Human output says `would toggle` / `toggled` and prints a link summary:
`linked ^id under NAME · set Next`, `linked ^id under NAME · stays Next`,
`linked ^id under NAME · stays In Progress`, `not linked ^id · stays
<Status>` plus the guard sentence when consumption replaced the link, or
`unlinked ^id from N open Pomodoros · stays <Status>`, followed by the day
file and ledger lines. A Pending unlink that offers relation successors
then prints the §12.18 group header, offer rows, and fold line. A successful
dependency drop adds a dim
`⛓️ dropped dependency on [[route#^id]]` line after the status line (or
`⛓️ dropped N dependencies: …` for several). JSON is unversioned with kind `"task_toggle"`.
Successful link and unlink actions include `toggle_direction: "link"` or
`"unlink"`, `status_changed`, `removed_pomodoro_links` for unlink, and the
existing insertion fields for link. A consumed `@route+block-id!` keeps kind
`"task_toggle"` but omits `toggle_direction`, `block_link`,
`creates_pomodoro`, `pomodoro_already_linked`, `pomodoro_selector_unused`,
`pomodoro_link_placement`, `pomodoro_name`, and `pomodoro_link_action` plus
its source/destination endpoints. It reports `link_guard` (`reasons`,
`promoted`, `detail`, and `drop_refused` when an own dependency reason kept
the prerequisites); successful drops report `dropped_dependencies` in line
order and stage the dependent's removal from each dropped prerequisite's
BLOCKS line (`blocks_line_updates`). `removed_pomodoro_links` remains present, and
`day_file` is present only when cleanup removed at least one live link. A
`^prj` whose only reason is its own future schedule is refused with "move
the project date from the `^prj` Schedule action".

Compatibility fields: `pomodoro_name` is the resolved destination name when
one exists, `creates_pomodoro` is `true` only when this Ensure Next created
the named destination, `pomodoro_already_linked` is `true` only for the
already-current outcome, and destination placement is reported only for an
actual move. Relocation is never described as later duplicate removal through
`removed_pomodoro_links`.

### Pomodoro notes

Append a bare `%n` marker to capture the item as a plain-text
sub-bullet on a Pomodoro instead of a task. For example,
`bob capture 'remembered to bump the timeout %n'` writes:

```markdown
- remembered to bump the timeout
```

as a child of the selected Pomodoro. It renders as `- <text>` with no
`[created::YYYY-MM-DD]` stamp, no `#task` marker, and no block ID. The daily
note file is selected the same way as `@<route>:<block-id>` captures:
`BOB_DAY_FILE` when set, otherwise `<bob-dir>/YYYY/YYYYMMDD.md`. Unlike
`@<route>:<block-id>`, a Pomodoro note may attach to a completed entry.
Capture prefers the single open top-level entry with a recognized time
range, otherwise the last completed top-level entry, and otherwise the
first open top-level entry. A ledger with only completed entries therefore
succeeds and attaches to the last one. Multiple open timed entries are
an invariant error. The new bullet is appended at the end of the
selected entry's child block, reusing existing child indentation when
possible.

The marker composes with `%c` and `--clip` in either terminal order, since
"capture what I just copied onto this Pomodoro" is a plausible use, but it is
rejected alongside `%s<N>`, `%p<N>`, any `@route` token, and `--route`, since
a plain Pomodoro bullet has no field for a schedule, priority, or routed
destination. A bodyless `%n %c` writes the clip lines directly as Pomodoro
notes with no wrapper. The one route exception is a complete `@parent^id@`
caret seal, which creates a notebook (see [Notebook notes](#notebook-notes)):

| Marker                                                         | With `%n` |
| ---------------------------------------------------------------| -------- |
| `%c`, `%c<N>`, `--clip`                                         | allowed  |
| `%s<N>`                                                         | rejected |
| `%p<N>`                                                         | rejected |
| `@parent^id@` (complete caret seal)                            | creates a notebook |
| `@route`, `@route#Sec`, `@route:id`, `@route:id#name`, `@route^id`, `@route+id`, `@route+id#sec` | rejected |
| `--route` / `--section` / `--task` / `--task-ref` / `--drawer` | rejected |

Only a `%n` is recognized; a leading `#` or a `#` in the middle
of the body stays literal text, and `#<section-prefix>` keeps its existing
meaning as a bullet-section marker (see below) rather than a Pomodoro note.

### Section bullets

Append `#<section-prefix>` or a bare `#` to an `@route` token, as in
`@notes#Ideas` or `@notes#`, to capture an ordinary Markdown bullet instead of
a task. It renders as `- <text> [created::YYYY-MM-DD]` and is placed in a
non-`Tasks` section whose heading title starts with the prefix (compared case
insensitively), or any non-`Tasks` section when the marker is a bare `#`. The
status-group headings `bob task reconcile` generates under a `Tasks` heading belong to
that Tasks section: `Review`, `In Progress`, `Next`, `Next & In Progress`, `Blocked`,
and `Done & Canceled`. They are never bullet targets, so `@note#` and `@note#Bl` skip
them. A section with one of these titles anywhere else is a normal target. The
bob-written `## Notebooks` catalog heading is skipped the same way (see
[the catalog](notebooks.md#the-catalog)): section completion omits it, and a
selector that can only mean it (`@note#notebooks`) refuses with
`notebooks_section_generated`. The bob-written `## Albums` catalog heading is protected the same
way (see [owner catalogs](records.md#albums)): `@body#albums` refuses with
`albums_section_generated`. The bob-written `## Projects` catalog is protected
too: `@body#projects` refuses with `projects_section_generated`. So is the
bob-written `## Areas` catalog (see [the catalog](areas.md#the-catalog)):
`@love#areas` refuses with `areas_section_generated`. A matching
non-H1 section is preferred; a matching H1 heading is used only when no
non-H1 heading matches. If no heading matches, capture creates the section
(see [Creating a missing section](#creating-a-missing-section)); a bare `#`
never creates one. When the destination note is a prose note
(`type: "[[prose]]"` or legacy `type: "[[article]]"`), selectors also match on heading identity: the title
with bob's section-number token removed, compared case-insensitively with
whitespace collapsed, and with emphasis, inline code, and wikilink markup
stripped. A prefix selector matches when it is a prefix of that identity, so
`@sase_blog_contents#agent` still finds `## 1.3 Agent CLIs` after numbering. An
exact `--section` title matches when its de-numbered identity equals the
heading's identity, so both `--section "Agent CLIs"` and a stale
`--section "1.4 Agent CLIs"` land on `1.3 Agent CLIs`. Raw title matching still
runs first, so `@note#1.3` prefers `## 1.3 Agent CLIs` over `### 1.3.1 Nested`
in document order. A non-exact selector that matches no heading title (and, on
a prose note, no heading identity) then matches the heading's `selector_slug`
(trim, collapse whitespace, ASCII-lowercase, join with `-`): whole-slug
equality first, then slug-prefix, with the same non-H1 preference, so
`@sase#future-work` reaches `## Future Work`. Quoted `#\"Title\"` selectors
and `--section` stay exact title (or prose identity) matches and never
slug-match. An unterminated `@route#\"…` is incomplete (`needs: ["section"]`,
no diagnostic) and `bob capture` refuses it with zero writes. Notes that are
not prose notes keep the raw-title then slug behavior. `#section^id` adds an
authored block ID on every route, ordinary and notebook alike: a caret inside
a quoted title stays literal title text, while a caret outside the closing
quote names the note. Within the chosen section
the bullet is inserted after the last existing top-level bullet, otherwise just
below the heading. Unindented text on the line below that last bullet belongs to
it, so the new bullet goes below the text. Text or a table on the line below the
heading gets a blank line above it, so it stays apart from the bullet. A bare
`@route#` in a note with no eligible heading uses the text above the first
heading instead, after any YAML frontmatter. The
suffixed route token may lead or trail the body, so `@notes#Ideas jot idea` and
`jot idea @notes#Ideas` both capture into `notes.md`. A standalone terminal
`#<section-prefix>` marker not appended to an `@route` token, such as
`note #Ideas @foo`, is still not accepted and fails with a usage error; a
standalone bare `#`, such as `note @foo #`, is an incomplete type marker (add
`#fix`, or write `\#`).

A `--route` target keeps `@tokens` literal. Add `--section TITLE` with
`--route` to force bullet mode and place the bullet in a non-`Tasks` heading
whose title matches `TITLE` exactly, compared case insensitively. Generated
status-group headings under a `Tasks` heading are skipped here too. If no heading
matches, capture creates `## TITLE` as spelled, under the rules in
[Creating a missing section](#creating-a-missing-section). This exact
section path is intended for picker integrations; typed `@route#prefix` tokens
keep the prefix-matching behavior described above. Without `--section`,
`--route` captures a task.

With `--route`, `-t, --task BLOCK-ID` selects sub-bullet mode while keeping
every `@token` in the text literal. Add `-D, --drawer TITLE` to nest the
new bullet under a task drawer whose key matches `TITLE` exactly, compared
case insensitively. `--drawer` also works with
the hidden `--task-ref` option below; the command requires `--route` and
either `--task` or `--task-ref`. Unlike a typed `#<drawer>` selector it is
never slug-matched, so `--drawer future-work` does **not** match
`Future Work` while `--drawer "Future Work"` does. On the project note's own
`^prj` parent it matches the note's eligible `##` sections instead, creating
a missing section with the supplied title spelling. Picker
integrations may instead use the hidden `--task-ref <line>:<digest>` option,
which also reaches parents without block IDs and recovers when unrelated edits
shift the selected task's line.

#### Creating a missing section

When a named section matches no eligible heading, capture appends
`## Title` at the end of the note, then a blank line and the bullet. One blank
line separates the heading from the text above it, existing trailing blank lines
stay, and the note keeps its line endings. A new or empty note starts with the
heading. Later items in the same draft find the new section and join it.

- An unquoted selector becomes a title: hyphens turn into spaces and each word
  gets a leading capital, except that a word with typed capitals keeps them
  (`#future-work` → `Future Work`, `#API-keys` → `API Keys`).
- `#"Title"` and `--section Title` keep your spelling.
- The item reports `placement: "appended"` (`created` for a new note), and its
  [`preview_rows`](#input-stdin-and-json-output) start with the heading.

An existing match always comes first, in this order: raw title, prose identity,
whole slug, slug prefix. So `#Bl` still reaches `## Blog Ideas` when the note
also holds a generated `### Blocked`.

A refusal stops the whole draft before anything is written:

| Code | When |
| --- | --- |
| `areas_section_generated`, `notebooks_section_generated`, `albums_section_generated`, `projects_section_generated` | The title is a bob-written catalog heading, whether or not the note has one, or an unquoted prefix of a catalog in this note |
| `section_reserved` | Bob manages the title (`Tasks`, a status group, `Pomodoros`, `Work Log`, and similar), however it is spelled; or an unquoted selector is a prefix of, or one edit from, this note's `Tasks` or status-group heading |
| `section_near_miss` | An unquoted selector is one edit from an eligible heading: `#Notess` beside `## Notes` |
| `section_unwritable` | The title is blank or spans lines, or the new heading would not read back as that section: an unclosed code fence or frontmatter, a title such as `Title ##` whose closing hashes Markdown drops, or `#future--work`, which formats to a title it cannot select |

Quoted and `--section` titles skip the near-miss checks, so `@p#"Notess"`
creates `## Notess`. The message shows that spelling when it would work.

### Command-line options

Useful options:

- `-b, --bob-dir DIR`: Bob vault root; defaults to `BOB_DIR` or `~/bob`
- `-c, --clip`: force a clipboard read as if `%c` were written
- `-d, --dry-run`: plan and report without writing notes or clipboard files
- `-E, --expand`: print a `%t` template draft's expansion and exit before vault
  access or planning
- `-f, --format human|json`: human confirmation or stable JSON for callers
- `-g, --gap-note TEXT` explains a [gap in today's timeline](gap-notes.md#capture).
  The capture must offer a gap to annotate.
- `-T, --took ANSWER` [records past work](#recording-a-past-pomodoro-with-took)
  for one whole-item `!note:id` close. `0` completes without a session.
- `-k, --carry PICKS` turns selected [requirements](task-dependencies.md#1225-requirements-on-the-successor-card)
  into separate tasks. Separate picks with commas or repeat the option.
- `-j, --jump-offer N|KEY` reports where to find one offer or requirement
  after capture, regardless of its outcome.
- `-i, --inbox-route ANSWER`: route an inbox task this capture changes:
  `<N|KEY>=<NOTE>` moves it, `<N|KEY>=` keeps it in its inbox, `keep` keeps
  every otherwise unanswered candidate; repeatable. See
  [Routing inbox tasks out](#routing-inbox-tasks-out)
- `-X, --cancel-offer N|KEY[=REASON]`: cancel one successor offer
  (`REASON` goes to its Cancel Log); repeatable, one offer per flag
- `-x, --complete-offer PICKS`: mark successor offer(s) Done
  (`PICKS` is a comma list of offer numbers and/or keys); repeatable.
  See [task-dependencies.md §12.14](task-dependencies.md#1214-cli-selection)
- `-y, --copy-text`: render each new task through `capture.copy_template`
  and return the strings in `copy_text`; refuse before writing when the
  draft creates no task, the template is unset or invalid, or a needed
  block ID is missing. Bob never writes the clipboard. See
  [Copying new tasks' text with `--copy-text`](#copying-new-tasks-text-with-copy-text)
- `-A, --agent-todos DIGEST`: confirm `#agent` on tasks that still have TODOs;
  `DIGEST` is the 12-hex value from a dry-run's `agent_todo.digest`. A real run
  that would arm such a task refuses without a matching digest. See
  [Confirming #agent on tasks with TODOs](#confirming-agent-todos)
- `-C, --mail-close DIGEST`: confirm closing Gmail Tasks; `DIGEST` is the
  12-hex value from a dry-run's `mail_close.digest`. A real run that would
  close a Gmail Task refuses without a matching digest. See
  [Confirming email-task closes](#confirming-email-task-closes)
- `-m, --move-in PICKS`: answer a `- ^^` move choice with `none`, `all`, or a
  comma list of row numbers and keys; a leading `:` also links the row;
  repeatable. See [Choosing parent tasks in](#choosing-parent-tasks-in)
- `-n, --no-clip`: never read the clipboard, even when `%c` is written; a dry run reports `clip.status: not_read`, and a real capture refuses. [Saved clips](#saved-clips) still file
- `-R, --no-ref`: keep bare links as inbox tasks instead of refusing them
  for a missing parent
- `-p, --pull-in PICKS`: select successor offers to link (`all`, `none`,
  or a comma list of offer numbers and/or keys; see
  [task-dependencies.md §12.14](task-dependencies.md#1214-cli-selection)).
  Offers come from managed Done gestures and from a `@route:id@` project
  note ([Offer a new project's tasks](#offer-a-new-projects-tasks));
  numbers continue across the whole draft.
  Hidden `--require-pull-in-choice` (no short alias, absent from
  `--help`) refuses write-free with `code: pull_in_choice_required`
  when offers exist and no `--pull-in` was given
- `--refuse-override`: hidden guard (absent from `--help`) that refuses a
  whole-item restart or swap with `code: pomodoro_override_refused`; Bob Mac
  Capture sends it when the matching on-screen preview has not shown the
  override warning. Example refusal:

  ```json
  {"code":"pomodoro_override_refused","error":"capture item 1 starting on line 1: refusing capture: `=` would restart the running CAPTURE (0920-0945) and --refuse-override is set; capture `x =` to close it first","ok":false}
  ```
- `-r, --route NAME`: force `NAME.md` and keep any `@tokens` in the text literal; a notebook route forces a notebook note
- `-s, --section TITLE`: with `--route`, force a bullet into the exact section, creating it when missing; a notebook route forces a notebook section note the same way
- `-t, --task BLOCK-ID`: with `--route`, append beneath the identified task; a notebook route appends an unstamped child under that note
- `--task-ref LINE:DIGEST`: hidden picker option; with `--route`, append beneath
  the task identified by that stale-safe ref from `capture-tasks` or
  `capture-complete`. Conflicts with `--task`. Not listed in `--help`.
- `-D, --drawer TITLE`: with `--route` and `--task` or `--task-ref`, nest
  under the exact task drawer title; conflicts with `--section`

### Input, stdin, and JSON output

If `TEXT` is omitted and stdin is piped, `bob capture` reads the complete
piped stdin stream, so a multi-line authored-bullet draft survives a pipe:
`printf 'parent\n- child\n' | bob capture`. Put options before text, or use
`--` when the task itself starts with a hyphen; a multi-line draft passed as
an argument needs its own shell quoting, for example
`bob capture -- "$(printf 'parent\n- child\n')"`. Before draft text begins,
an unknown alphabetic `--flag` is rejected with exit 2
(`unexpected argument '--flag' found`, JSON `ok: false` under `-f json`)
and writes nothing. The same applies to unknown short options such as `-o`,
including an unknown letter in a mixed short cluster. After `--` or an earlier
text argument, flag-looking text stays literal:
`bob capture -- --anything` and `bob capture hello --world` both capture text.
A leading digit form (`-2` or `--2`) and a bare `-` also begin
text. Embedded newlines inside a
single `TEXT` argument stay intact; multiple `TEXT` arguments are still
joined with single spaces, never newlines. Editor clients such as Bob Mac Capture should
call `bob capture --format json -- <text>` and parse the JSON object, whose
stable fields include `ok`, `dry_run`, `routed`, `route`, `route_label`,
`relative_target`, `target`, `text`, `task_line`, `kind`, `created`,
`placement`, optional `preview_rows`, `open_notes`, `jump` (when `-j` is used), `pull_in`,
`inbox_route`, `move_choice`
(`supported: true` on every success; see [Routing inbox tasks out](#routing-inbox-tasks-out)
and [Choosing parent tasks in](#choosing-parent-tasks-in)),
`copy_text` (`supported: true` on every success; with `-y` also `template`
and `texts` — see [Copying new tasks' text with `--copy-text`](#copying-new-tasks-text-with-copy-text)),
`mail_close` when the plan would close a Gmail Task
(see [Confirming email-task closes](#confirming-email-task-closes)),
and on a dry run `question_close` when the plan would finish a question whose answer is
not filed (see [Finishing a question](#finishing-a-question)) and `agent_todo` when it
would arm a task that has a TODO
(see [Confirming #agent on tasks with TODOs](#confirming-agent-todos)).
`agent_handoff` is on every success and says what each newly tagged task still needs and
what today's note gets for it (see [JSON of a capture](agents.md#today-capture)).
`open_notes` is a batch-level array on every success (dry-run and real run
alike); see [Open notes](#open-notes). A successful real capture that
offers or writes a Gap Note also adds additive top-level `gap_note`
(`threshold_minutes`, `offer`, `written`); dry runs and silent captures
omit it. See [Gap Notes](gap-notes.md#capture). The
item also has additive `preview_rows[]` when it writes one new contiguous
block. Each row is `{text, depth, role}`: `text` is the exact line including
indentation, `depth` is relative to the block's first line, and `role` is
`section`, `parent`, `authored`, `clip`, `log`, or `managed`. The `section`
rows are the `##` heading a section bullet
[creates](#creating-a-missing-section) and the blank line below it; only the
item that creates the heading has them, before its other rows, and
`task_line` stays the bullet. Joining row text with `\n`
reconstructs the exact inserted block, without the blank line that separates a
new heading from earlier text. Clients should prefer these rows as
the preview authority; they already include Bob's canonical requirement and
Notes-drawer ordering. Items that only edit existing blocks omit
`preview_rows` and use `task_blocks`, `pomodoro_blocks`, or `section_blocks`.
Human output also prints the rows once, tinting `clip` rows violet; clip
lines printed without `preview_rows` take the same violet tint.
Rows of a new task with an unfinished TODO also have `todo_marks` and `todo`: see
[TODO marks in results](#preview-todos).

The
template path additionally returns `template: {line, field_count, row_count}`
and `template_row: {row, line}` on each expanded item, including the legacy
top-level result for row 1. A successful real template capture also saves the
block to the shelf (see [Saved templates](#saved-templates)): the `template`
object then gains `saved: {id, status}` (`new`, `updated`, or `replaced`),
or `not_saved: "<reason>"` when the best-effort save failed. Both are absent
on `--dry-run` and when saving is off. Human output appends `· saved`
(`· saved, replacing <origin-id>` for `replaced`, naming the checked-out
origin that was removed) or `· not saved` to the template summary line. `-E, --expand` prints the expanded draft in human
mode; with `-f json` it returns `expanded` and the same `template` summary. On
drafts without `%t` it returns the original text. The
`kind` field is `"task"`, `"bullet"`, `"pomodoro_task"`, `"task_tag"`,
`"pomodoro_note"`, `"sub_bullet"`, `"task_toggle"`, `"project_note"`,
`"pomodoro_adjust"`, `"pomodoro_shift"`, `"pomodoro_start"`,
`"pomodoro_close"`, `"pomodoro_link"`, `"note_pull"`, `"task_dependency"`, `"task_complete"`, `"task_move"`, `"task_merge"`, `"record_note"`, `"record_update"`, or `"ref"`, and
`task_line` holds the rendered line for any kind — for `"project_note"` it is
the rendered `^prj` line, for `"record_note"` and `"record_update"` it is empty
(the file lives in `relative_target` and `note_files`), and for `"pomodoro_link"` it is the linked task's
post-image line. For a single-note existing-task capture, `text` remains the
authored body and `task_line` carries the stamped rendering; note-less
multi-note captures keep their empty `task_line` and put rendered rows in
`notes[].task_line`. See the [task-note stamp contract](#task-note-stamps).
A `task_tag` result reports `block_id`, `previous_task_line`, and the final
`task_line`, with `placement: "updated"` or `"unchanged"`. Its final task
block carries role `tag_edited`; the result has no toggle direction or
ledger action.
<a id="task-edit"></a>When [notes share an item](#tags) with a tag or recipe
edit, the kind is `"sub_bullet"`, the notes read as usual, and `task_edit`
describes the rest:

```bash
bob capture --dry-run -f json -- '@work+prep %o:agent %sase: #plan
- Start from the draft agenda.'
```

```text { .no-copy title="Output (selected fields)" }
{"kind":"sub_bullet","task_edit":{"summary":"would add #agent and update SASE block on `@work+prep`","added_tags":["#agent"],"sase_block":"updated"},"existing_sase_block":{"state":"absent"},"inferred_route":"work"}
```

- `summary` is Bob's own sentence for the edit. Show it as written.
  `bob capture` prints it under the notes.
- `added_tags` lists the tags this edit adds. It is empty when the task already
  had them.
- `sase_block` is `updated`, `removed`, `unchanged`, or `preloaded` (an empty
  `%sase:` tail in a dry run). It is absent without a recipe edit.

`previous_task_line` holds the task line from before the edit. The `task_blocks`
entry shows the task with everything applied, and its `roles` include
`sub_bullet` with `tag_edited` or `sase_block_edited`. An item without notes, or
without an edit, has no `task_edit`.

A record create or update also adds batch-level `note_files` (omitted
when empty); see [Record notes](#record-notes). On JSON-mode failures, stdout is still a
single object with `ok: false` and an `error` string. Template framing and
refusal errors include their stable `template_*` code. `code` also appears on
`pull_in_choice_required`, `offer_jump_stale`,
`inbox_route_choice_required`, `inbox_route_stale`, `inbox_route_refused`,
`ref_parent_required`, `agent_home_required`,
move-choice refusal codes, `mail_close_confirmation_required`,
`mail_close_confirmation_mismatch`, `question_answer_required`,
`relation_label_undescribed`, `agent_todo_confirmation_required`,
`agent_todo_confirmation_mismatch`, `copy_template_unset`,
`copy_template_invalid`, `copy_needs_task`, and `copy_needs_block_id`.

A reference item (`kind: "ref"`) uses `placement: "queued"` or
`"unchanged"`, leaves `task_line` empty, and carries the additive `ref`
object: `url`, `cleaned_url`, `dedupe_key`, `display`, `route_hint`
(`"article"`, `"pdf"`, `"arxiv"`, `"podcast"` for a Spotify episode or
short link, `"audiobook"` for an Audible book link, or `"video"` for a
supported YouTube single-video link), `library` (`verdict`
plus the known `path`, `title`, `reading_state`, or `message`), `job`
(`id` and `state`, only on a real run that queued), and `fallback`
(`relative_target` and the exact `task_line` the failed clip writes, only
when queued). A dry run's
output equals the real run's apart from `dry_run` and `job`.

A capture with authored sub-bullets additionally includes a `sub_bullets`
array of the exact rendered child lines, including their target-selected
indentation, in source order; it is omitted entirely for an ordinary
capture with no authored children. Where `preview_rows` is present, it is
the complete ordered block and supersedes stitching `task_line`,
`sub_bullets`, `clip.lines`, and `schedule_log.lines`. A project-note capture always omits
`sub_bullets` — authored children are re-routed into the new note's
`## Tasks` and `##` sections, and the `project_note` summary below replaces
it.
A capture item that wrote requirements adds `requirements`: one object per
owner, `{owner, added,
notes_filed, notes_created, summary}`, omitted when empty. `owner` is the
task description; `added` counts the requirements this item wrote, nested
ones included, on a new block and on an existing task alike;
`notes_filed` / `notes_created` describe the `NOTES` filing; `summary` is
the human line (`◇ added {k} requirement(s) to “{S}”`, plus
` · filed {n} note(s) under NOTES` when notes moved; dry runs use `adds` /
`files`). Human output prints each `summary` after the authored children.

A Task Link whose block ID resolves only to a requirement anchor refuses
with `req_link` and names the owning task. Link the task itself, or carry the
requirement into a task first.

A note-less `@route+id` (or `@route+id#drawer`) item files each first-level
bullet as its own note. Its item JSON keeps `kind: "sub_bullet"` with
`text: ""` and `task_line: ""`, omits `sub_bullets`, and adds `notes` (one
entry per note in draft order, each with `text`, `task_line`, optional
`sub_bullets`, and `drawer` with `title`, `key`, `marker`, and `created` or null) plus
`drawers` (every drawer the item filed into, in first-touch order). `drawer`
is that single entry when exactly one drawer received every note, else null.
Human output mirrors the draft order with drawer titles and `new drawer`
tags.

A `%p<N>` capture additionally includes `priority` (the written value, such as
`"high"`) and `priority_label` (the configured label, such as `"P1"`); a
capture without `%p<N>` omits both fields.

A `%p<N>` capture that actually rolled the scheduled date additionally
includes a `schedule_log` object: `reason` (the `🎲 …` text) and `lines` (the
exact rendered `🗓️ **SCHEDULE LOG**` marker and entry lines, in note order).
The entry line opens with the run's write stamp (`*STAMP · DATE* — …`). The
schema is unchanged; the reason text records the exact selected day count
in bold and the configured range in parentheses. `schedule_log` is omitted
when `%p<N>` was not given, or when `%s<N>` won the scheduled date and no roll
happened.

Clipboard captures additionally include a `clip` object. A dry run under
`--no-clip` reports only `{"status": "not_read", "count": N}`. A clip that
was read reports `"status": "read"` plus `mode` (`"inline"`, `"lines"`,
`"attachments"`, `"snippet"`, or `"history"`), `lines` (the exact rendered
child lines), `attachments`, and `entries`. Leaf clips emit `entries: []`.
Each attachment has `source`, vault-relative `saved`, `kind` (`"image"`,
`"video"`, or `"file"`), `reused`, and `size_bytes` fields. Large
attachments add `warnings[]` entries with code `attachment_large`; refused
attachments use `attachment_too_large` or `attachment_not_synced`. Snippet
results also include the vault-relative `snippet` path and
`snippet_preview: {lines, total_lines}`: up to four opening lines of the
clipboard text and how many lines it has. The lines never include the code
fence of a `%c!` file. A line over 120 characters is cut to 120, the last one
being `…`. A dry run and a reused file report the preview too, and the link
itself stays in `lines`. There is no `header` field.

Counted histories above one use `mode: "history"`, flattened `lines`, and
attachment records aggregated in entry order. Their `entries` array contains
one ordinary clip object per requested value, keeping entry boundaries and
any owning `snippet` path and `snippet_preview` explicit. The aggregate omits
both of those fields and adds `history: {provider, entries}`. The provenance entries align
with the requested clip entries and contain `age_seconds` and `app`, each
`null` when the provider does not report that value. Ages are nonnegative
integer seconds measured against the real wall clock. The human result prints
one provider line with the newest and oldest known ages. `%c1` uses the
single-capture shape. `task_line` remains the parent line only, and
non-clipboard JSON omits `clip`.

A [saved clip](#saved-clips) reports the same object as the live clip it
replaces, plus `pinned: {name, at}`: the name typed after `%c:`, and when the
clip was saved, as an RFC 3339 UTC time to the second. Its counted history keeps
the provider, ages, and apps recorded at that time.

When several `%c` sites land on one item, `clip` is the aggregate of those
sites: concatenated `lines` in draft order, attachments deduped by saved
path (first wins), `snippet` (with its `snippet_preview`) / `history` /
`pinned` only when every site shares that value, and empty `entries` so the aggregate never impersonates a history
clip. Mixed modes fall back to `"lines"`. When `--no-clip` leaves live sites
unread beside saved clips, the aggregate covers only the saved ones, and each
unread site still has its own `clips[]` row. Additive `clips[]` lists each
site as `{site, anchor, target, clip}` in draft order. `site` is the
source ordinal (the parent line is `0`). `anchor` is `{line, kind, text}`
with `kind` one of `task`, `note`, `requirement`, `drawer`,
`existing_task`, `slot`, or `work_log`. `target` is the same destination
the `%c` menu row names (the menu `detail` without the leading `→ ` and
without the trailing `· %cN …` count hint). A single site keeps `clip` byte-identical to
that site and still emits the one-element `clips[]`. Items without `%c`
omit both. Clip rows written into an existing block carry the additive
`clip: {item, site}` field on `task_blocks`, `pomodoro_blocks`, and
`section_blocks` rows (see [Task blocks](#task-blocks)).

ID-only task results use kind `"task"` and additionally include `block_id`.
They omit `day_file`, `block_link`, and `pomodoro_link_placement`.

Pomodoro-linked results use kind `"pomodoro_task"` and additionally include
`block_id`, `day_file`, `block_link`, `pomodoro_link_placement`,
`pomodoro_name` (the resolved destination name), `creates_pomodoro`,
and `pomodoro_link_destination` (with its `role`; see
[Plan budget and strict mode](#plan-budget-and-strict-mode)). The touched
Pomodoro also appears in the batch-level `pomodoro_blocks` array; see
[Pomodoro blocks](#pomodoro-blocks).

Successful solo-link results use kind `"pomodoro_link"` with `placement: "linked"`,
`routed: true`, and `text: ""`. They carry the post-image `task_line`, the
`block_id`, `day_file`, `block_link`, `previous_task_line`,
`previous_status_symbol` / `previous_status_name`, `status_symbol` /
`status_name`, `status_changed`, `removed_scheduled`, `schedule_log` (when
written), `pomodoro_name`, and `creates_pomodoro` fields; they add
`pomodoro_link_action` (`"linked"`, `"moved"`, or `"already_current"`),
pre-image `pomodoro_link_source` (only when a link existed), post-image
`pomodoro_link_destination` (with its `role`; see
[Plan budget and strict mode](#plan-budget-and-strict-mode)),
`pomodoro_link_placement` (when a link was
inserted or moved), and `pomodoro_start` (only with `=<X>`). They emit no
`toggle_direction` / `toggle_behavior`, so older clients degrade to a neutral
preview instead of a wrong one. Every touched Pomodoro also appears in the
batch-level `pomodoro_blocks` array; see
[Pomodoro blocks](#pomodoro-blocks).
When the guard consumes `@route:id`, the result uses kind `"link_guard"`
and omits `block_link`, `creates_pomodoro`, `pomodoro_link_action` and its
source/destination endpoints, `pomodoro_link_placement`, and
`pomodoro_name`. It includes additive `removed_pomodoro_links` and `day_file`
only when existing live links were removed. The `link_guard` object carries
the outcome; when a local dependency reason prevents a drop, it also carries
`drop_refused` (`project_blocked`, `project_task`, `schedule`, or
`dependency_line`) and `detail` says why the prerequisites were kept. Any
existing live-link cleanup also appears in `pomodoro_blocks`.

A successful dependency drop keeps kind `"pomodoro_link"` and adds
`dropped_dependencies` in Depends-On line order. Each row has the prerequisite
`note_path`, `block_id`, exact `link`, clean `text`, `status_symbol`, and
`status_name`. The same staged batch removes the dependent from each dropped
prerequisite's `🧱 **BLOCKS:**` line (`blocks_line_updates`; see
[task-dependencies.md §14](task-dependencies.md#14-blocks-lines)). Human
output prints `⛓️ dropped dependency on [[route#^id]]`
or `⛓️ dropped N dependencies: …` after the status line (`would drop` in a
dry run). The batch-level `task_blocks` entry for the dependent includes role
`"dependency_dropped"` and shows the changed task and Depends-On lines.

An item that only relates existing tasks has kind `"task_dependency"`.
A new task with a relation has kind `"task"`. Both can include
`relation_updates[]` (`{direction, source, target, label,
previous_label, action: added|relabeled|unchanged}`, with
[`agent_wait`](task-relations.md#new-links) when the label holds agents),
`linked_from_line_updates[]`, `minted_relation_block_ids[]`, and
`mirror_skipped[]` (`{reason:
archived_target|previous_daily_target|malformed_line|disabled}`), all
omitted when empty. For a new `~` source, `minted_relation_block_ids[]`
reports any ID Bob adds for the mirror. Mention mirrors use the same arrays.
`linked_from_line_updates[]` gains `mentions_added` /
`mentions_removed` (omitted when empty), and a source minted only for
a mention reports `reason: "mention"` on
`minted_relation_block_ids[]`. An existing task whose LINKS line changed is
reported as a task block with role `relation_source`; mirror-only
changes report rows, not task blocks. Human output prints the `🪢`
rows shown in [Linking tasks with '~' and
'~~'](#linking-tasks).

Project-note results use kind `"project_note"` with `placement: "created"`.
`route` stays the parent route (`cash` for `@cash^goog-exit@`), so
route-based clients keep working, while `relative_target` and `target` point
at the new project note (`cash_goog_exit.md`). `route_label` is the written
file name (`cash_goog_exit.md`) — the one capture kind where `route_label`
is not `<route>.md`, because the project note is what a notification should
show as the destination. `block_id` is `"prj"`, and `task_line` is the
rendered `^prj` line. A new `project_note` object reports `basename`,
`parent_route`, `parent_link` (for example `"[[cash]]"`), `tasks` (the count
of `## Tasks` lines written, including the placeholder when it is kept),
`sections` (the ordered array of rendered section titles, excluding
`## Tasks`), optional additive `parent_catalog` (`{path, action}` for the
parent `## Projects` edit), and `task_links` — always present, possibly empty — with one
`{"block_id", "block_link", "text", "task_line"}` entry per `:` task in
source order. `block_link` is `[[<stem>#^<id>]]` and `task_line` is the task's
line as the whole draft leaves it. `task_links` lists only links that were
written. A task that stays unlinked because it waits on another task is in the
optional `task_link_guards` instead, with one
`{"block_id", "reasons", "promoted", "detail"}` entry per task, whose last
three fields mean what they mean in `link_guard`. When the whole project is
blocked, the item's `link_guard` gives the reason. The offer form
(`@<route>:<id>@`) adds two optional fields, both omitted for the `^` form:
`form: "offer"` and `successors`, an array (possibly empty) of rows in the
`task_complete.unblocked` shape, one per eligible task in note order, each
with `trigger: "project_created"`, `inbox: false`, `hide_removed: false`,
`unblocked_by` naming the new `^prj`, and an `offer` object whose `group` is
`"project"` and whose `project` is the new basename. A picked row carries
`offer.selected: true`, its final status, line, and `block_id`, and a normal
successor `link`; it is **also** listed in `task_links`, so clients must not
count it twice. The project's fold is reported under
`pull_in.groups` (`{group: "project", project, folded}`), and the
rows join the batch's numbered offers, refusals, and `offers` payloads. See
[Offer a new project's tasks](#offer-a-new-projects-tasks). When at least one link was written, the
result also reports the top-level `day_file`, `pomodoro_link_placement`
(from the first insertion), `pomodoro_name` (canonical, when named), and
`creates_pomodoro` fields with their `pomodoro_task` meanings.
Project-note results omit the top-level `block_link`, which used to be the
`^prj` link; `block_id` stays `"prj"`. `scheduled`, `priority`,
`priority_label`, and `schedule_log` keep their existing meanings, and
`sub_bullets` is omitted as described above. Human output prints the
created note, its `parent` link, the `^prj` line, a `<N> <task|tasks> ·
sections <titles>` line, then — when links were written — `✓ linked
<day_file>` (dry-run: `would link`), an `under <NAME>` line with
` (created)` when a named Pomodoro was created, one dim `- [[stem#^id]]`
line per link, a `wrote`/`updated` (dry-run: `would write`/`would update`)
line for the parent's Projects catalog, and the hint that this capture lists
the new note there while `bob task reconcile` reconciles Blocked state. The
optional `project_note.parent_catalog` object (`{path, action}`) names that
parent edit and is omitted when the catalog already matches. The offer form prints a `New project <basename>`
header over its numbered `offer N` rows before that hint, and a dry run adds
the usual `-p 1,2 · -p all` hint when nothing was picked, followed by
`· -x N done · -X N[=why] cancel` when an unresolved offer supports a
verdict. When links were written, their Pomodoro also appears
in the batch-level `pomodoro_blocks` array; see
[Pomodoro blocks](#pomodoro-blocks).

Sub-bullet results additionally include `parent_line`, `parent_text`,
`parent_status_symbol`, and `parent_status_name`. They reuse `block_id` for the
parent's ID, omitting it when a task-ref selected a parent without one.
Every sub-bullet item carries a `drawer` object
(`{title, key, marker, created}`) for a drawer capture, or `null` for a plain
child. `marker` is `bold` or `section` for the destination.
On a `^prj` parent the drawer title is the matched `##` section title, with
`created` true when the `##` was appended. A separate `#type` on a body-bearing `@route+id` child retypes
the target in the same transaction; human and dry-run output show
`new drawer` when `created` and the type row together. Drawer refusals carry
a JSON `code` (`invalid_drawer`, `drawer_text`, `drawer_bullet_text`,
`drawer_bullet_position`, `empty_drawer_bullet`, `ambiguous_drawer`,
`reserved_drawer`, `drawer_near_duplicate`, `drawer_toggle`), and creating a
drawer near a catalog name emits the `drawer_near_catalog` warning.
The batch-level `task_blocks` array carries the same parents in full; see
[Task blocks](#task-blocks).

Task-toggle results use kind `"task_toggle"`, `placement: "toggled"`,
`routed: true`, `text: ""`, and `task_line` set to the resulting task line.
They additionally include `toggle_direction` (`"link"` or `"unlink"` for the
`!` toggle, `"next"` for Ensure Next), `status_changed`,
`previous_task_line`, `status_symbol`, `status_name`,
`previous_status_symbol`, `previous_status_name`, `block_id`, `day_file`,
`block_link`, `removed_pomodoro_links`, `removed_scheduled` when a future
scheduled date was retired, and `schedule_log` when that retirement wrote an
entry under an existing Schedule Log. Link-direction toggles also report
`pomodoro_link_placement` when a link was inserted, `pomodoro_name` when a
named entry was selected or created, `creates_pomodoro`,
`pomodoro_already_linked`, and any later-link removals. Unlinking with `!`
reports the all-open-Pomodoro cleanup count and leaves the route note
untouched. `pomodoro_selector_unused` is always `false` and is not part of the
Ensure Next contract. Toggle results omit `sub_bullets`, `clip`, `priority`,
`priority_label`, `parent_*`, and `scheduled`. Ensure Next results add
`toggle_behavior`, `pomodoro_link_action`, and the
source/destination endpoint objects described under
[Task Link toggle](#task-link-toggle). An Ensure Next destination — and
any Pomodoro a link-direction toggle insert or unlink cleanup touches — also
appears in the batch-level `pomodoro_blocks` array;
see [Pomodoro blocks](#pomodoro-blocks).

Transfer results use kind `"task_move"` for a bare area or open project and
`"task_merge"` for tasks, drawers, sections, records and notebooks, with
`placement: "updated"`. The legacy `route`/`block_id` fields
describe the destination. A move adds `moves[]` (one `bob task move` record
per source in typed order, with `destination_line`, `destination_section`,
and final `status_symbol`/`status_name`) and a merge adds `merges[]` (one
merge record per source in typed order, with `consequences[]`) plus item
`merge_offers[]` (omitted when empty) and `repaired_files[]`; ordinary items
omit the empty fields. Merge warnings and successor offers join the
batch-level `pull_in` offers like any other offer source. Human output prints
`↪ Moved N tasks into <note> › Tasks` for moves and `⤵ merged N tasks into
“<target>”` for merges (dry-run: `Would move` / `would merge`), with per-task
lines, titled dependent repoints from `consequences`, titled prerequisite and
successor warnings, and offer rows; see [Moving and
merging tasks with `>`](#moving-and-merging-tasks-with).

When the link guard consumes a link or Ensure Next gesture, `link_guard`
describes why the target stayed unlinked and which prerequisites rose. For
`@route+block-id!`, the result omits `toggle_direction`, `block_link`,
`creates_pomodoro`, `pomodoro_already_linked`, `pomodoro_selector_unused`,
`pomodoro_link_placement`, `pomodoro_name`, `pomodoro_link_action`, and the
source/destination endpoints. Ensure Next keeps
`toggle_behavior: "ensure_next"` and omits the same insertion-only fields,
including `pomodoro_link_action` and its source/destination endpoints. For
both forms, `removed_pomodoro_links` and `day_file` report any cleanup at the
top level and are absent from the nested `link_guard` object.

Link-then-close is different: its Task Link lands under the Pomodoro being
closed as history, so the result retains both `block_link` and
`pomodoro_link_action` even when the task-side link guard reports a blocked
target. The standalone `@route:id` guard uses kind `"link_guard"`, so older
clients render it neutrally instead of claiming a link succeeded. Whenever
consumption removes live links, the top-level `removed_pomodoro_links`,
`day_file`, and batch-level `pomodoro_blocks` diff report that cleanup.

Task-complete results use kind `"task_complete"` with `placement:
"completed"`, `routed: true`, `route: null`, and `text: ""`.
`relative_target`/`target`/`route_label` name the task's note,
`task_line`/`previous_task_line` carry the post- and pre-images,
`block_id`, `previous_status_symbol`/`previous_status_name`,
`status_symbol`/`status_name`, and `status_changed` describe the root
transition, and the additive `task_complete` object reports `raw`, `note`,
`note_path`, `block_id`, `action` (`"completed"` or `"already_done"`),
`completion_date` (omitted when already done), `text` (the root task's
clean display text with the configured global filter, inline fields, and
trailing block ID removed; the same string the human output prints),
`subtasks` and `subtasks_left_open` (each with `note_path`, `block_id`,
`line`, `text`, status fields, and `reason` on left-open rows), `ledger`
(omitted when the daily note was untouched: `day_file`, `struck` count,
`struck_in` with one `line`/`name`/`status` entry per entry struck in
place, `moved` with `from`/`to` entry `line`/`name`/`status`,
`deduplicated` count, `dropped` with one `from`/`to` entry pair per
deduplicated bullet, and `removed_placeholders`), the extended
`unblocked[]` (each row adds `inbox`, `unblocked_by` with one
`note_path`/`block_id`/`text` entry per predecessor closed by this item,
`link` with `day_file` (vault-relative), `entry_name` (`""` when
unnamed), 1-based `entry_line` and `line`, `entry_created`, `next_up`,
`block_link`, and `block_id_created` — non-null exactly when this item
linked a picked offer — additive `offer` with `key`, `n`, `group`
(`hand_off` / `project` / `project_finished`), `project` on the project
group, or `relation` for successor-label offers; `destination`
`{day_file, entry_name, entry_role, fallback}`
(`entry_role` is `slot` / `closing` / `implicit` / `created` / `typed`),
`selected`, and `block_id_needed`, `not_linked` with one of
`already_planned`, `project_task`, `project_member`, `hidden`,
`disabled`, `not_selected`, or `no_destination` (typed placement has
no eligible destination; the key is omitted
when linked; `breaker` and `not_planned_today` are never emitted
again), `trigger` `"dependency"` or `"project_empty"` (a missing key
means an older bob), and `hide_removed` true when this item
removed a whole-token `#hide`), `still_blocked[]` (one `note_path`/
`block_id`/`line`/`text`/`status_symbol` row per open dependent that
stays blocked, including muted project-offer residents, with `reason`
`waits_on`, `scheduled`, or `project` (`project` carries the note's
vault-relative `project` path, plus `scheduled` when the project date
blocks), `waits_on` counting the open prerequisites left, `scheduled`
set only for `scheduled`, and the same `trigger` field), and
`unblocked_check` (`"checked"` when the lookup ran or the `[id::]` gate
proved it unnecessary, `"unavailable"` when the dependents snapshot
could not be built). Offered rows are emitted even when the status did
not change. `block_id` holds the minted ID when one was minted
(SL10), and `""` when the dependent has none and none was minted
(unpicked rows never mint). Additive relation arrays are omitted when
the gate or event does not apply: `relation_successors[]` uses the
successor row shape with `trigger: "relation"`, `offer.group:
"relation"`, the relation label/key/event and event targets; a row in
another group may carry the same relation as a second reason.
`relation_held[]` reports held sources with reason and waiting-target
details, and `message` for a source that an agent has, and `relation_check` is `checked` or `unavailable` when the
source lookup ran. A Pending `@route+id!` unlink reports those fields
on the capture item itself (toggles have no sub-object). See
[task-dependencies.md §12.5 and §12.18](task-dependencies.md#125-reporting-model).
`struck_in` and `dropped` are always present (possibly empty)
whenever `ledger` is present; `struck` and `deduplicated` keep their count
meaning. Entry `status` is `running`, `queued`, or `completed`; when an
entry has no name, `name` is `""`. The item's top-level `day_file` is the
absolute day file path whenever the item changed the day file (`ledger`
present or a successor linked); previously it was always `null`. After
all items are planned, net batch reporting drops any offer whose later
item linked, completed, re-blocked, or dropped it, or whose task is no
longer open (SL20). Every successful capture JSON (dry-run too) carries
top-level `pull_in` with `supported: true`, `jump: {supported: true}`,
`offer_count`, `choice`
(`null` / `"all"` / `"none"` / `"subset"`), `picked_count`, and one
group entry per offered group, each with bob-authored `copy`; folded
counts apply where defined. Dry-run JSON equals real-run JSON with the
same flags. When `-j, --jump-offer <N|KEY>` is supplied, the batch adds a
top-level `jump` object with the stable `key`, number `n`, display `label`,
derived `outcome` (`pulled_in`, `done`, `cancelled`, or `left`), and a
`landing` using the `open_notes` shape. Bob re-finds the landing in final
staged text by routed move, block ID, then cleaned description and settled
ordinal for ID-less tasks. A missing target sets `landing: null` without
failing the capture. Dry-run and real-run JSON have the same jump object;
see [task-dependencies.md §12.24](task-dependencies.md#1224-js-jump-successor-contract-and-vectors).
For an ordinary close, the batch-level `task_blocks` array marks the root
and each closed subtask with `"completed"`. For a recurring close, read
`task_line` for the closed occurrence and
[`task_complete.recurrence`](reference/json-capture.md#recurring-closes)
for the next one. Other [task block](#task-blocks) roles include
`"unblocked"` for recovered or picked dependents, `"keep_moving"` for
keep-moving picks, and `"relation_successor"` for picked relation successors.
Human output prints
`✓ completed [*] → [x] <text>  <note> ^<id>` (dry-run: `would complete`),
one indented row per closed subtask and left-open descendant, a `ledger`
line in struck, moved, dropped, removed order ending with the day file
(an unnamed entry prints as `line N`), numbered `offer N` rows under
group headers (including a `Keep <N> moving · <T> was its last task
planned today (ready tasks, not dependents)` header for keep-moving
groups; see
[`docs/task-dependencies.md`](task-dependencies.md#1215-keep-moving-offers-leaf-projects)
§12.15); relation groups read `Starts after “T” · it is parked (your
🪢 links, not dependents)` or `it is done (…)`, and their linked and
held rows name the relation label. One `linked` row per picked successor
(`linked [?] → [*] <text>  <note> ^<id> → <destination>`,
dry-run: `would link`, with destinations `→ FIX`, `→ FIX (next up)`,
`→ new BOB session (next up)`, `→ new session`, and `→ line 37`, plus
`· added ^<id>` when an ID was minted and `· keeps <N> moving` for a
keep-moving pick), one `unblocked` row per recovered-but-unlinked
dependent (with suffixes `· already planned`, `· not pulled in`,
`· no open Pomodoro`, `· project task`, `· project member`, `· hidden`,
`· linking off`), one `surfaced` row per project pull-in that removed
`#hide` without linking or changing status (dry-run: `would surface`;
every project row puts `· project has no open tasks` before any reason
suffix; see [`docs/task-dependencies.md`](task-dependencies.md) §12.10),
one `not offered` fold row per keep-moving group with only folds
(`not offered  2 blocked · 1 scheduled later · 1 hidden`), and one
`still blocked` row per remaining blocked dependent (`· waits on N more`,
`· until YYYY-MM-DD`, `· project <path>`). A dry-run hint shows
`-p 1,2 · -p all`, followed by `· -x N done · -X N[=why] cancel` when an
unresolved offer supports a verdict; a real run without a pick says the
offers were not pulled in. A left-open descendant or unblocked dependent with no
block ID prints only its note path with no trailing ` ^`. Already-done
tasks print `✓ already done [x] <text>  <note> ^<id> · nothing to change`.

Pomodoro-note results use kind `"pomodoro_note"` with `routed: false`, `route:
null`, and `target`/`relative_target` set to the daily note. They additionally
include `day_file`, `parent_line`, and `parent_text` describing the selected
Pomodoro's ledger line and text, but omit `block_id`, `block_link`,
`pomodoro_link_placement`, `parent_status_symbol`, and `parent_status_name`,
since the ledger checkbox is not an Obsidian task. Human output prints an
`under <parent_text>` line without a status marker, then the rendered
`- <text>` bullet. The noted Pomodoro also appears in the batch-level
`pomodoro_blocks` array; see [Pomodoro blocks](#pomodoro-blocks).

#### Pomodoro blocks

`bob capture -f json` (dry run and real run alike) gains one additive,
batch-level top-level key. It sits next to `plan_budget`, never appears per
item or inside `captures[]`, and is omitted when empty:

```json
"pomodoro_blocks": [
  {
    "relative_target": "2026/20260930.md",
    "line": 5,
    "name": "CLEANUP",
    "time_range": "0620-0735",
    "status": "running",
    "created": false,
    "roles": ["adjusted"],
    "lines": [
      {"text": "- [ ] (**0620-0735** [t:: 75m]) — CLEANUP", "depth": 0,
       "change": "changed", "before": "- [ ] (**0620-0710** [t:: 50m]) — CLEANUP"},
      {"text": "\t- [[sase#^re-launch-failed]]", "depth": 1, "change": "unchanged"}
    ]
  }
]
```

Field rules:

- `relative_target` is the day file relative to the vault, `line` is the
  1-based headline line in the final staged day file, and `name` /
  `time_range` (plain `HHMM-HHMM`) come from the final ledger scan. Each is
  omitted when the entry has none. When `removed` is true, `line` is the
  1-based headline in the item's pre-state day text, so an earlier edit
  in the same item (N linked above T's consumption) does not shift it.
- `off_clock` is `true` for an off-clock session and omitted otherwise;
  deprecated `tracked: false` remains for compatibility.
- `status` is `"completed"` for a completed entry, `"running"` for an open
  entry with a time range, and `"queued"` for an open entry without one.
- `created` is true when the entry did not exist before the batch.
- `removed` is true when this capture deleted the entry; omitted when
  false. A deleted entry's `lines` all carry `change: "removed"`.
- `roles` is an informational, deduplicated list in first-touch order. The
  vocabulary is `"adjusted"`, `"shifted"`, `"split"`, `"started"`, `"closed"`,
  `"reset"` (a demoted swap session or `x0` reset), `"next"`,
  `"linked"`, `"unlinked"`, `"removed"` (the entry this capture emptied),
  and `"changed"` (auto-detected);
  clients must not depend on it.
- `lines` is the block in document order — the headline plus every
  following line up to the first non-blank zero-indent line or the end of
  the `## Pomodoros` section, trailing blanks trimmed — with removed lines
  interleaved where they used to be. `text` is the verbatim line with no
  terminator; `depth` is the nesting level relative to the headline (the
  headline is 0, its direct children are 1, a non-list continuation line
  takes its parent list item's depth + 1, a blank line is 0); `change` is
  `"unchanged"`, `"added"`, `"removed"`, or `"changed"`; and `before` holds
  the old text only on `"changed"` rows. A created block's lines are all
  `"added"`. A deleted block's lines are all `"removed"`. Rows a `%c` site
  wrote add `clip: {item, site}` as described under
  [Task blocks](#task-blocks).

Blocks appear in first-touch order across the batch. A chain such as
`+2 x` touches the same session twice but reports it once, in its final
state, with the cumulative diff against the ledger before the capture.
Whole-item adjust, shift, split, start (including named starts), and close report
their sessions; link and task forms report theirs through auto-detection
until they carry explicit refs. Every `PomodoroBlockRef::removed`
producer reports the deleted entry this way, not just consumption.
Dry-run JSON equals real-run JSON except
for `dry_run`. Human output names a deleted session on the structured
`−` consumption lines
([Blocking existing tasks with '*'](#blocking-existing-tasks-with)).

#### Task-type changes

When an explicitly named Pomodoro capture changes a task's `[type::]`
field, or when a `#<type>` marker types a task, that item
gains this additive `task_theme` object. For named captures it is omitted
when the type does not change: a container destination, a consistent type, a
guard that consumes the gesture, or a field that already holds the chosen
value. A marker always reports. The field edit is included in the same
staged capture transaction as the task and Pomodoro changes.

```json
"task_theme": {
  "action": "set",
  "theme": {"key": "fix", "name": "FIX", "hue": "blue", "hue_source": "config"},
  "previous": null,
  "inherited": {
    "theme": {"key": "write", "name": "WRITE", "hue": "magenta", "hue_source": "config"},
    "source": "note",
    "label": "from sase"
  }
}
```

`action` is `"set"`, `"cleared"`, or `"kept"`. `theme` is the selected
`ThemeRef`, or null when cleared. `previous` is the valid task type before
the edit, or null when the field was absent or needed repair. `inherited` is
the suggestion that the task inherits apart from its own field, or null when
there was no suggestion. A clear removes every type field; a set writes
the catalog spelling before trailing task metadata; a keep writes nothing
because the task already has or inherits the marker type. The human output
includes a type row `type   → FIX · <stem> suggests BUILD` /
`type   cleared · <stem> suggests BUILD` /
`type   ■ FIX · from <stem>` (kept). Dry-run JSON reports the same
post-image and summary without writing files.

When an existing-task `#<type>` retype moves the live Task Link, the item also
gains this additive `type_relocation` object (omitted when the ledger needs
no change):

```json
"type_relocation": {
  "outcome": "rename_entry",
  "from": "BUILD",
  "to": "FIX"
}
```

`outcome` is `"rename_entry"`, `"append_component"`, `"move_to"`,
`"rename_placeholder"`, or `"create_below"`. `from` is the source entry
name (omitted when unnamed) and `to` is the destination entry name. The
human output renders it as a ledger row: `ledger  BUILD → FIX · running
entry renamed` / `ledger  BUILD → BUILD + FIX · running entry shared` /
`ledger  moved under FIX` / `ledger  BUILD → FIX · planned entry renamed` /
`ledger  moved under new FIX`.

Existing-task examples:

```markdown
^sase:fix-x #fix
@sase:fix-x #fix
@sase+fix-x #fix
@sase+fix-x! #fix
^sase:fix-x &sase:other-y #fix
```

#### Task blocks

`bob capture -f json` (dry run and real run alike) gains one additive,
batch-level top-level key next to `pomodoro_blocks`. It never appears per
item or inside `captures[]`, and it is omitted when empty:

```json
"task_blocks": [
  {
    "relative_target": "sase.md",
    "route": "sase",
    "line": 1,
    "block_id": "capture",
    "text": "Port capture to PIW sase-core",
    "status_symbol": "/",
    "status_name": "In Progress",
    "created": false,
    "roles": ["sub_bullet"],
    "lines": [
      {"text": "- [/] #task Port capture to PIW sase-core [created:: 2026-09-30] ^capture", "depth": 0, "change": "unchanged"},
      {"text": "\t- NOTES", "depth": 1, "change": "unchanged"},
      {"text": "\t\t- existing", "depth": 2, "change": "unchanged"},
      {"text": "\t- Should reuse as much of PIW sase-core code as possible!", "depth": 1, "change": "added"},
      {"text": "\t- 🗓️ **SCHEDULE LOG**", "depth": 1, "change": "unchanged"},
      {"text": "\t\t- 2026-10-01 moved", "depth": 2, "change": "unchanged"}
    ]
  }
]
```

Field rules:

- One entry per distinct parent task the batch touched — sub-bullet
  parents, dependency writers, and whole-item `!` completions (roots,
  closed subtasks, and recovered dependents) — in first-touch order, in
  its final state.
- `relative_target` and `route` name the note. `line` is the 1-based task
  line in the final staged note. `block_id` is the parent's trailing block
  ID, omitted when it has none (a picker task-ref parent).
- `text`, `status_symbol`, and `status_name` describe the parent in the
  final state, with the same meanings as the per-item `parent_text`,
  `parent_status_symbol`, and `parent_status_name`.
- `created` is true only when the parent task did not exist before the
  batch. This happens when this item or an earlier item in the same draft
  created it, as in `Task @sase^new` followed by `note @sase+new`, and for
  every `<` merge-in target. A created block's lines are
  all `added`. A `>` transferred task keeps `created: false`; its source
  before-image is used even when the destination note never held it.
- `moved_from` appears on moved tasks as `{relative_target, line}`, naming
  the source note and 1-based source line before the move.
- `roles` is informational and deduplicated: `"sub_bullet"` for captured
  children, `"dependency"` / `"dependency_target"` for prerequisite writes,
  `"dependency_dropped"` when a capture link drops the task's own prerequisites,
  `"merge_target"` for a merge destination, `"merge_source"` for each merged
  tombstone, and `"moved"` for each task moved by `>`. It also includes
  `"completed"` (the completed root and each closed subtask) / `"unblocked"`
  (each recovered dependent) for whole-item `!` completions. Clients must not
  depend on it. A `dependency_target` block's `lines` include the staged BLOCKS
  child when that mirror changes; the item also carries additive
  `blocks_line_updates` and `minted_dependent_block_id` when a mint happens
  ([task-dependencies.md §14.11](task-dependencies.md#1411-outputs-and-warning-kinds)).
- `lines` uses exactly the `pomodoro_blocks` line schema: `text`
  (verbatim, no terminator), `depth` (relative to the task line, computed
  by the same helper), `change` (`unchanged` / `added` / `removed` /
  `changed`), and `before` (old text on `changed` rows only). Removed
  lines are interleaved where they used to be. Requirement head lines
  add `req: {depth, state}` from the recognizer (`depth` 1 is a direct
  child of the owner; `state` is `pending`, `met`, `moot`, `dropped`,
  `carried`, or `excluded`). Unchanged, added, and changed rows use the
  after-write snapshot; removed rows use the before-write snapshot, so
  owner-done → `met` and owner-cancelled → `moot` follow automatically.
  A req with a valid [birth minute](task-instants.md#requirements) adds
  `req.created_at` (`YYYY-MM-DDTHH:MM`), omitted otherwise; the row's
  `text` stays the verbatim line.
  Notes, drawers, and the task line itself omit `req`. The same object
  appears on `section_blocks[].lines[]` and `note_files[].lines[]` when
  those lines are requirements. Clients draw the diamond from `req` and
  never infer it from `[ ]`.
- Additive `answer: {text}` marks the row of a `task_blocks` task that holds its
  [answer](task-anatomy.md#answer), read from the same snapshots as `req`. `text` is
  the row after its bullet and emoji, from `**ANSWER:**` on. Clients draw the
  answer's mark in their place and never look for the emoji.
- The diff is cumulative against the note before the capture. If the same
  draft also rewrites the parent's task line (for example, a task toggle
  of the same task), the task line shows as `changed` with its `before`
  text.
- Additive `origin`: on every row a merge in this capture
  landed under its target, `lines[]` rows carry
  `origin: "<relative_path>#^<block_id>"` matching `merges[].source`;
  omitted on every other row. Applies to `>` and `<` merges alike.
- Additive `clip`: every row a `%c` site in this capture wrote carries
  `clip: {item, site}`, omitted on every other row. `item` is the 0-based
  index into `captures[]` (item 0 is also the top-level result) and `site`
  matches that item's `clips[].site`, so a fan-out names each member's
  copy. The same field appears on `pomodoro_blocks[].lines[]` (Work Log
  entries and Pomodoro notes) and `section_blocks[].lines[]`. Like
  `origin`, it follows the row through later edits to the same note in the
  draft, including a later insert above it and requirement/drawer
  reordering; `removed` rows never carry it.
- Additive `todo_marks` and `todo`: the row's unfinished TODOs, and the count on a
  task's own line ([TODO marks in results](#preview-todos)). `removed` rows never
  carry them, and on `changed` rows they describe `text`, not `before`.
- Additive `marks` (and `link_range` on dedicated `pomodoro_blocks` Task Links):
  [task marks in results](#preview-marks). `removed` rows never carry them.
- Additive `merge_in_pending`: on dry-run JSON failures
  whose code is `incomplete_merge_in`, the failure envelope also carries
  `merge_in_pending: {item, need, sources[]}`, mirroring
  `transfer_pending`. See
  [Merging tasks into a new task with `<`](#merging-tasks-into-a-new-task-with).
- Dry-run JSON equals real-run JSON except for `dry_run`. Human output
  does not change. Per-item `parent_*` fields stay as they are.

#### Transfer section blocks

A successful transfer merge into a section, a notebook, or a notebook's note
adds one batch-level `section_blocks` entry for that place. The key is omitted
when there was no such merge. The payload uses the task-block line schema and follows
first-touch order. A linked reading adds this entry but no `task_blocks` entry,
because its task does not change:

```json
"section_blocks": [
  {
    "relative_target": "db.md",
    "route": "db",
    "line": 40,
    "heading": "Future Work",
    "created": false,
    "roles": ["merge_target"],
    "lines": [
      {"text": "## Future Work", "depth": 0, "change": "unchanged"},
      {"text": "- Existing idea", "depth": 0, "change": "unchanged"},
      {"text": "- Benchmark logical replication", "depth": 0, "change": "added"}
    ]
  }
]
```

`line` is the 1-based heading line in the final staged note. The section
diff starts at its heading and ends before the next heading at the same or
higher level. A newly created H2 has `created: true`, and every line is
`added`. For a notebook, `heading` is its title (`📓 Lab`) and the lines are the
notes above its first `##`. For one of its notes, `heading` is that note's text
and the lines are the note and what it holds; `line` is where the first of them
is. A re-run whose transfer outcomes are all `unchanged` emits neither
transfer task blocks nor section blocks.

#### TODO marks in results {#preview-todos}

The task text in a result shows its unfinished [TODOs](task-todos.md) with the
[agenda's fields](#discovery-commands): `todo_marks` on each line that has one, and
`todo` (`count`, `armed`) on the line of each task that does, nested tasks included.

| Where | Fields |
| --- | --- |
| `preview_rows[]` | `todo_marks` and `todo`, on the rows of a new task |
| [`task_blocks[].lines[]`](#task-blocks) | `todo_marks` and `todo`, on every row but `removed` ones |
| The item itself | `task_line_todo_marks` for its `task_line`, and `todo`, when it creates a task without `preview_rows`, such as a new project's `^prj` |

- Byte ranges point into the exact `text` (or `task_line`), indentation and bullet
  included.
- Marks and counts come from the note as the capture leaves it. A later item of the
  same draft counts, and so do the task's rows that a preview folds. A `%%` comment
  opened above the task hides what is inside it.
- A task's count shows once. When the task has an entry in `task_blocks`, its count is
  there and not on the item.
- Bob leaves out marks it can't place for certain, for example when a later item
  changed one of two equal lines. `before` text, ledger and section lines, and the
  tasks listed under a new project never have any.
- Empty fields are omitted, so a result without a TODO has none of them.

The human output is the same with or without a TODO.

#### Task marks in results {#preview-marks}

Rows about a task in `bob capture -f json` (dry run and real run alike) carry
`marks` in draw order using the shared
[task-link-marks field table](task-link-marks.md#mark-fields). Empty `marks`
lists are omitted, so unmarked rows stay byte-identical.

| Where | Snapshot & rules |
| --- | --- |
| [`pomodoro_blocks[].lines[]`](#pomodoro-blocks) | Final staged notes. Dedicated direct-child (`depth == 1`, non-removed) Task Links get `marks` (`event_time`, `in_progress`, `agent`, `todo`, `off_clock`) plus `link_range`: a half-open UTF-8 byte pair `[start, end]` in `text` that includes surrounding `~~` and excludes leading `🍅 ` and trailing ` #` (omitted when `marks` is empty). Skips removed rows, embeds (`![[…]]`), prose, deeper bullets, frontmatter, fenced blocks, and `%%` comments. `in_progress` (`◐`) requires an unstruck link under today's open Pomodoro and a `[/]` task; `event_time` and `off_clock` also apply to struck links and closed sessions ([Event link times](event-link-times.md), [Off-clock link chips](off-clock-link-chips.md)). Link TODO pills say `TODO N` (`style: "todo"`), reserving `⚠ TODO N` (`todo_armed`) for the armed task itself |
| [`task_blocks[].lines[]`](#task-blocks) | Final staged notes. Non-removed task lines get `marks` (`agent`, `todo` with `todo_armed` on armed tasks) |
| `preview_rows[]`, item-level `marks`, and project links | Final staged notes (`agent`, `todo`): newly created tasks' `preview_rows[]` (deduplicated against `task_blocks` like [TODO marks in results](#preview-todos)), item-level `marks` for `task_line` when a new task has no `preview_rows` (such as a new project's `^prj`), and `project_note.task_links[]` / `project_note.moved_tasks[]` after project moves settle |
| Card, unblocked, and offer rows | Pre-change facts captured before each close, start, toggle, link, completion, or `-x`/`-X` offer verdict mutates the task (`agent`, `todo`): `pomodoro_close.tasks[]`, `pomodoro_past.close.tasks[]`, `pomodoro_start.tasks[]`, `pomodoro_start.dropped[]`, item-level `marks` on `task_toggle` and `pomodoro_link` (without close), `task_complete` (`marks`, `subtasks[].marks`, `subtasks_left_open[].marks`, including `relation_completes[].task_complete`), and unblocked / still-blocked / relation-held / offer rows (`unblocked`, `keep_moving`, `relation_successors`, `relation_held`, `still_blocked`, `project_note.successors`, `note_pull.successors`, `merge_offers`) |

- Marks reuse batch-staged reads and read untouched target, agent, and
  clock-policy notes from disk at most once per batch.
- Marks are display-only: they never appear in vault writes and never enter
  confirmation digests (`agent_todo.digest`, `mail_close.digest`, `offer.key`).

#### Open notes

`bob capture -f json` (dry run and real run alike) always includes a
batch-level `open_notes` array next to `task_blocks` / `pomodoro_blocks`.
It never appears per item or inside `captures[]`. An empty array means
nothing to open (for example a queued link). When the key is absent, the
`bob` is older than this field. Clients should pass the entries through
rather than re-derive paths, lines, or digests.

```json
"open_notes": [
  {"path": "/Users/bryan/bob/mac_inbox.md", "relative_path": "mac_inbox.md",
   "role": "note", "label": "inbox", "line": 42, "ref": "42:35a733bd"},
  {"path": "/Users/bryan/bob/2026/20261017.md", "relative_path": "2026/20261017.md",
   "role": "day", "label": "Today", "line": 18, "ref": "18:0c1d2e3f"}
]
```

Selection: process items in source order. For each item, open its
`target` (skipped when empty, as for a queued link). Then open the day
file if this batch changed it (a staged text file whose
`updated_target != original_target`; the day file is the one
`pomodoro::day_file_for` returns). Deduplicate by path; the first item
to touch a path decides
where that note lands. Incidental writes do not open: BLOCKS mirrors,
the closed tasks' notes on `x`, and prerequisite notes.

Landing: prefer batch-level `task_blocks` / `pomodoro_blocks` lines
(already in final coordinates) and the `^block_id` task line found with
the existing task-line helpers. Otherwise fall back to the last exact
full-line match of `task_line` in the file's final text (the helper
behind `locate_new_task_ref`). Never use per-item line numbers; a later
item in the same draft can shift them. "First touched Pomodoro block"
means the first batch-level `pomodoro_blocks` entry for that file whose
role is not `removed`, in first-touch order; its `line` is the headline.

| Item kind | Where its note lands | Where the day note lands |
| --- | --- | --- |
| `task` (new task, any route or `^id`) | The new task line | First touched Pomodoro block |
| `bullet` (`@route#Section`) | The new bullet line | — |
| `sub_bullet` | The first added child line | — |
| `task_toggle`, `link_guard`, `pomodoro_link`, `pomodoro_task` | The task line carrying `^block_id` | First touched Pomodoro block |
| `pomodoro_start`/`_adjust`/`_shift`/`_close`/`_reset` (target is the day file) | First touched Pomodoro block | (same entry) |
| `task_complete` (`!`) | The completed task line (`task_blocks` role `completed`) | First touched Pomodoro block |
| `task_dependency` (`&`, `*` owner) | The owner task line (`task_blocks` role `dependency`) | — |
| `project_note` | The `^prj` line of the new note | First touched Pomodoro block |
| `ref` already in the library or intake | No line: open the note or PDF | — |
| `ref` queued | Nothing opens (empty target) | — |

Field rules:

- `path` is always absolute. A relative `BOB_DAY_FILE` is joined onto
  the vault directory.
- `relative_path` is vault-relative when the file is under the vault,
  otherwise the absolute path.
- `role` is `"day"` when the path is the batch's day file, else
  `"note"`. Clients must tolerate unknown roles.
- `label` is `"Today"` for the day file. Otherwise the contributing
  item's `route_label` when non-empty, else `relative_path` without
  `.md`.
- `line` is optional. A 1-based line in the file's final text (staged
  text for touched files, on-disk text for untouched ones). Omitted
  when bob cannot land.
- `ref` is present exactly when `line` is: `<line>:<digest>`, with the
  digest computed from that final line exactly as `note_tasks`
  computes it.
- `block_id` is optional. Present when the landed line carries
  `^block_id`.
- Dry-run JSON equals real-run JSON except for `dry_run`. Human output
  does not change.

#### Dependency updates and consumed links

Per-item additive fields on `bob capture -f json` (unversioned).
Omitted when empty. Dry-run JSON equals live JSON apart from `dry_run`.

- `dependency_updates[]`: every dependency update the item made. The
  item's own `&` update comes first (`role: "dependent"`), then one
  entry per `*` target in typed order (`role: "blocked_task"`). Present
  whenever at least one update exists, so `&`-only items carry it too.
  The singular `dependency_update` stays and equals
  `dependency_updates[0]`. For `N *T` that is therefore T's update
  (dependent T, prerequisites [N]), which older Mac builds already
  render truthfully. Each entry keeps today's `dependency_update`
  shape (`dependent_note`, `dependent_block_id`, `dependent_text`,
  `new_task`, `added`, `already_present`, `open_prerequisites`,
  `prerequisites[]`, `dependent_status`, `dependent_status_name`,
  `status_changed`) and gains:
  - `role`: `"dependent"` or `"blocked_task"`
  - `previous_status` and `previous_status_name`
  - `blocked_residents`, the count of `^prj` residents newly blocked
    (omitted when 0)
  Each `prerequisites[]` row keeps `note`, `block_id`, `link`,
  `status_symbol`, `status_name`, `text`, and `open`. `status_symbol`
  and `status_name` are the post-write values. Additive fields:
  - `already_present`: `true` when this prerequisite was already on
    the Depends-On line (omitted when false)
  - `previous_status` and `previous_status_name`: present only when
    this write changed the prerequisite's status
- `absorbed_plain_links[]`: one row per plain LINKS entry removed because
  the dependency joins that pair. Rows use `{path, line, source, target,
  dependency}` with task endpoints `{path, line, block_id, text}`;
  `dependency` is `source_waits_on_target` or
  `target_waits_on_source`. Omitted when empty. Writable generated
  LINKED FROM removals appear in `linked_from_line_updates[]`.
- `consumed_links[]`: one row per live Task Link this item consumed.
  Fields: `{day_file, line, link, note, block_id, text, action,
  pomodoro: {line, name?, time_range?, status, removed}}`.
  `action` is `"removed"`, `"token_removed"`, or `"notes_kept"`.
  `status` is `"running"` or `"queued"`. `line` values are 1-based in
  the item's pre-state day text. `&` consumption emits the same array.
- `minted_blocker_block_id {path, line, block_id}`: present only when
  N's ID was minted for `*`. Never reuse `minted_dependent_block_id`,
  which names the ID minted so an `&` BLOCKS mirror can point at N as
  a dependent.
- Batch `pomodoro_blocks` entries for deleted sessions carry
  `removed: true` and role `"removed"`; see
  [Pomodoro blocks](#pomodoro-blocks).
- The legacy `warnings[]` string
  `removed N live Pomodoro link(s) to newly Blocked task(s)` stays for
  older clients. Human output prints the structured `−` lines instead,
  so the same fact is never printed twice.

See [Blocking existing tasks with '*'](#blocking-existing-tasks-with)
for the human lines and a full JSON example.

### Copying new tasks' text with `--copy-text`

`-y, --copy-text` asks bob to render each **new** task this capture creates
through `capture.copy_template` and return those strings in batch-level
`copy_text`. Bob never writes the system clipboard; clients such as Bob Mac
Capture copy the returned strings.

Every successful `bob capture -f json` includes `"copy_text": {"supported": true}`
whether or not `-y` was passed. That constant is the Mac's positive capability
proof and reads no config, so a dry-run preview stays cheap. With `-y`, the
object also carries:

- `template`: the configured `capture.copy_template` string
- `texts`: an ordered array of `{item, text, relative_path, block_id?}`, where
  `item` is the 0-based index into `captures[]` (or `0` for a single-item
  result whose item is flattened)

Human output prints one `⧉ {text}` line per entry after the summary.

The template uses the Copy card grammar (`{path}`, `{absolute_path}`,
`{file_name}`, `{note_name}`, `{block_id}`, with `{{` / `}}` for literal
braces). `{path}` uses `~/…` only at a real home-directory boundary.
`{block_id}` is the bare ID, so write `^{block_id}` in the template.
See [`capture.copy_template`](reference/configuration.md#capture).

With `-y`, after planning and every existing refusal and **before any write**
(dry runs included):

1. An unset `capture.copy_template` refuses with `copy_template_unset` and
   names the config path.
2. A non-string, empty, or grammatically invalid template refuses with
   `copy_template_invalid`.
3. Each capture item that creates a new task line contributes one entry, in
   draft order: kind `task` (including a `<` merge-in that created its
   target), kind `pomodoro_task`, and the `^prj` task of a new
   `project_note`. Authored child bullets never get their own entry. Items
   that only touch existing tasks or Pomodoros contribute nothing.
4. If nothing created a task, refuse with `copy_needs_task`.
5. Each entry uses the task's **final** location after inbox-route answers
   and routed landings (the new note for a project note).
6. If the template uses `{block_id}` and an entry has no block ID, refuse
   with `copy_needs_block_id`, naming the task and a free suggested rewrite
   such as `@mac_inbox^call-the-bank`. Nothing is written.

Dry-run JSON with `-y` matches a real run except for `dry_run`.

### Interactive editor markers

Bob Mac Capture (Control-Shift-Command-I by default) also supports incomplete
interactive markers. Use `<task> @:` to choose an area or project and then enter
a block ID, `<task> @route:` to prompt only for the block ID, or
`<task> @:block-id` to prompt only for the destination. A complete
`<task> @route:block-id` request captures immediately. The panel validates
each supplied or prompted component, emits only the canonical colon marker,
and retains staged values when validation or capture fails. Existing `@`,
`@#`, and `@route#` picker flows are unchanged.

Supported terminal `%c`, `%c<N>`, `%s<N>`, and `%p<N>` markers may
appear on either side of these interactive `@...` tokens and survive the
target, section, block-ID, or task picker. For example, `<task> @sase# %c`
opens the section picker for `sase.md`; the panel consumes only `@sase#`, and
`bob capture` still owns clipboard, schedule, and priority interpretation
after the section is chosen.

A `#<type>` marker types a new task or its existing target.
`capture-parse` emits a `task_type` span over the whole marker (with one
`ThemeRef` over the name content) and a `task_type` need when the name is
incomplete; `body` excludes the marker. The editor paints the marker dimmed
with the type pill. Unknown marker names are refused before any write.

Sub-bullet capture has the matching four-way `+` family. Use `<text> @+` to
choose a destination and then one of its open tasks, `<text> @route+` to choose
only the task, or `<text> @+block-id` to choose only the destination. A complete
`<text> @route+block-id` request captures immediately. The task chooser shows
each task's literal checkbox with status color and searchable status, block ID,
section, and child-note details; picker selections use stale-safe task refs.

Editor clients that speak the versioned JSON interfaces also support the
ordinary task-with-ID `^` family. Use `<task> @^` to choose a destination and
then author a new block ID, `<task> @route^` to prompt only for the new block
ID, or `<task> @^block-id` to prompt only for the destination. A complete
`<task> @route^block-id` request captures immediately as an ordinary task.
The right-hand block ID is user-authored and must be new, so completion is
deliberately route-only and never offers existing task block IDs for that side.
Appending the `@` seal carries the project-note intent through the same
pickers: `<task> @^block-id@` still prompts only for the destination, while
`@^<id>@` reports the project-note mode with `needs: ["route"]` and a bare
`<task> @route^block-id@` is complete. The `:` family seals the same way:
`<task> @route:block-id@` is a complete offer-form project note (mode
`pomodoro_project_note`), `@:<id>@` needs a route, and a completed seal
offers no picker. A `%n` after a complete `@parent^id@` caret seal creates
a notebook; a `%n` after a colon seal, an incomplete caret, or a `#name`
suffix is `pomodoro_note_conflict`.
A missing route, ID, or name keeps that mode and reports `route`,
`pomodoro_id`, or `pomodoro_name` in `needs`, and `bob capture` refuses a
route-less sealed marker (`@:<id>@`, with or without a `#name`) with the
Pomodoro route error before it writes anything.
The retired `<task> @:block-id+` spelling offers nothing. Once the project note is addressed, typing ` :` or
` ^` at the end of a first-level task bullet, or ` :` at the end of one of its
nested lines, opens the New ID flow for that task. The `project_task_block_id`
completion scopes to the project
note stem, suggests IDs from the owning task, and reports that task's line
and a `splice` that puts the accepted ID on its bullet while preserving the
nested line and returning the caret to where the ID was typed. Its used list
contains `prj` and the other task IDs in the project note; the owner's own
current ID is left available for its replacement. Accepting a row inserts
the ID after the typed sigil — `:` names the task Next and links it into the
Pomodoro, `^` names it only — with no teaching line.

Typing ` ^` at the end of a nested line opens the same flow for
[that line](#naming-a-requirement-or-note), in a new project, a task list, or
any single task: the suggestions come from the line's own words and the ID
goes in where it was typed.

A solo leading `^` opens the active-task picker instead of creating a task.
Typing `^` lists In Progress and Next tasks with block IDs, ordered by
today's open-Pomodoro Task Links (queued tasks in ledger order, then
unqueued In Progress, then unqueued Next); accepting a row inserts the full
`route:block-id` in one step. A typed `#name`/`=<X>`/`=x` suffix survives the
accept. `^`, `^fragment`, and `^route:` report `incomplete` with
`needs: ["active_task"]`, `^route:block-id#` needs `pomodoro_name`, and a
complete `^route:block-id[#pomodoro][=<X>]` reports `pomodoro_link` and links
the existing task on capture. A solo leading `:` opens the task-link picker
instead of creating a task: any single-token, single-line item starting with
`:` — `:`, `:dee`, even `:)` — reports `incomplete` with
`needs: ["task_link"]`, an empty body, `route`/`section`/`block_id` all
`null`, no diagnostics, and one `interactive_placeholder` span over the whole
token, sigil included. Multi-token (`: dee`), multi-line, and non-leading
(`Buy :dee`) shapes stay prose. A whole-item `x` close keeps the `pomodoro_close` span
out of completion gating, and typing `x` with nothing running surfaces the
`no running Pomodoro` diagnostic both in the CLI and in the Mac preview.

Bare-plus parent-task selectors report `incomplete` with
`needs: ["task_parent"]` and an `interactive_placeholder` over the full
`+query` token. This applies to a leading `+query`, prose-terminal `+query`,
and an eligible authored child line such as `- note +`. The exact lone `+`
stays `pomodoro_adjust` so the established five-minute action remains valid.
The editor completion endpoint still offers its dual-use parent picker for
that lone token. `bob capture` refuses unresolved plus selectors with a task
selection error; an accepted `@route+block-id` marker uses the existing
append/Ensure Next capture behavior.

## `bob capture-parse`

```bash
bob capture-parse [-f|--format human|json] [-R|--no-ref] [--] [TEXT]...
```

Reports the authoritative capture grammar's reading of `TEXT` so an editor can
highlight capture syntax and Obsidian wikilinks while the user is still typing.
Success JSON includes top-level `grammar: 70` while keeping `schema_version: 1`. Drafts that start with `/`, `//`, or `\` are ordinary capture text.
It shares the tokenizer, terminal-marker extraction, and `@token`
classification with `bob capture`. Parse consults local metadata but never
executes the draft; a successful parse does not guarantee a successful
capture. Wikilink highlighting is syntax-only and additive; it does
not change capture routing or diagnostics.

When a whole-item `x` close or `x=` past line holds one cleanly lexed inline
Work Log entry and no child bullets, JSON may include an additive
`newline_edits` array. Each entry has `rule: "close_log_entry_bullet"`, an
inclusive UTF-8 caret window (`caret_min` through `caret_max`), a half-open
`range` (`start` / `end`) from the owning token's end to the end of the
line's content, a `replacement`, and a `cursor` offset into the edited draft.
Pressing the editor's start-the-next-bullet key (Bob Mac Capture's Ctrl+J)
with a collapsed caret in that window replaces `range` with `replacement`
and parks the caret at `cursor`. `caret_min` is the end of the line's last
non-whitespace byte; `caret_max` is the end of the line's content, before
its terminator, so the caret must end the line with only spaces or tabs after
it. `replacement` keeps a trailing session chain on the head line, uses the
draft's preferred line terminator (`\r\n`, else `\r`, else `\n`), and for a
complete entry adds a fresh `- ` row. A dangling number or star (`x 2`,
`x *`) moves the token onto `- N |` or `- * |` with no extra placeholder
row. bob emits an edit only after re-parsing the edited draft with the same
lexical editor parse: the edited parse keeps the same items and modes, the
owning item keeps the original `needs` and close selection, and a complete
entry's log matches (an unnumbered inline entry becomes a positional bullet
whose `index` is omitted). The field is omitted when empty, so every other
draft's JSON stays byte-identical, and the grammar revision is unchanged.

Grammar 68 adds the [answer bullet](questions.md#draft-decline) `record:: no`, with `record_field_key` and `record_field_value` spans. Another value, or a filled `root::` or `title::` beside it, is an `invalid_question_answer` error. Without the space, `record::no` was one of the answer's details before. Grammar 67 accepts a typed `0` as an `x=` block count (`x=question0`), reported as `blocks: 0` and `minutes: 0`; it was an `invalid_pomodoro_past` error. Grammar 66 adds standalone indented `%sase:` / `%sase!` [recipe lines](#sase-recipes) beneath a task's first line, changes `expand_sase_directive` and `auto_apply.lead` to write that line, and adds a `Make recipe line` rewrite on child `- %sase: …` bullets. Grammar 65 lets a trailing `^id` name the requirement or nested note it ends. Grammar 64 changes no parse result. `bob capture` refuses a task tagged `#agent` without [a home and a name](#agent-homes) as `agent_home_required`. Grammar 63 replaces the `topic::` [answer bullet](questions.md#drafts) by `root::`, which most answers can leave out; `topic::` is an `invalid_question_answer` error now. Grammar 62 lets a [`>` transfer](#moving-and-merging-tasks-with) merge into records, notebooks, and prose sections, with the destination kinds `notebook` and `note_bullet` and the need `record`. Grammar 61 lets a `>` transfer claim its line before notebooks and records, with the diagnostics `transfer_destination_record`, `transfer_destination_album`, `transfer_destination_notebook`, and `transfer_destination_prose`. Grammar 60 makes a whole-draft `/query` or `//query` ordinary capture text. Grammar 59 lets `%o:<tag>` and one SASE recipe edit share an item with [notes for the same `@route+id` task](#tags), as mode `sub_bullet`. It adds the editor diagnostic `task_tag_not_applicable`. Grammar 58 lets a `!note:block-id` that names a question task take [answer bullets](questions.md#drafts). Grammar 57 adds a final `*` to the live `%c` spellings, reported as `clip.source: "pending"` with a `clip_not_expanded` error. Grammar 56 adds the saved clip tokens `%c:<name>` and `%c:<name>!`, and `clip: {source, file, count?}` on every complete `%c` span. Grammar 55 adds the `!` file modifier to `%c` and `%c<N>`. Grammar 41 scopes `%c` to its physical line: every line's clipboard request files beneath its own anchor, and a bullet holding only `%c` is a slot the clipboard rows replace. Grammar 40 admits the inline Work Log star `x * <text>` (and the incomplete `x *`) on close and past lines. Grammar 39 admits all-link tails (`@route:id` or `^route:id`) on past recording parent lines. Grammar 38 admits four-digit clock pins (`x=~HHMM` / `x=~HHMM+`) on past recordings. Grammar 37 adds the `%o` off-clock task directive. Grammar 36 adds the fresh `%f` / `%f0` task directives. Grammar 35 moves schedule, priority, and snooze to line-owned `%s` / `%p` / `%z` task directives. Grammar 34 admits authored child bullets under a note-less existing-task link
(`@route:id` or `^route:id`) as task notes, drawers, and requirements; link
closes continue to refuse children. Grammar 33 adds the terminal `%z<when>` task snooze marker. A recognized
marker adds one full-token `spans[]` entry with `kind: "snooze"`; its
half-open `start` and `end` are UTF-8 byte offsets into the original draft.
The parser keeps the raw time grammar shared with capture and reports the
same incomplete or incompatible marker diagnostics; time validation against
today's clock happens when capture plans the transaction. See
[Snoozing until later today](#capture-snooze).

Grammar 8 added move bullets to sealed project-note items. Grammar 9 adds
target runs. Grammar 10 adds `>` transfer lines: a complete transfer reports
mode `task_move` or `task_merge` with the `transfer` object and the
`transfer_source`, `transfer_arrow`, and `transfer_destination` spans, and the
legacy `route`/`block_id` fields describe the destination (see [Moving and
merging tasks with `>`](#moving-and-merging-tasks-with)). A `<` merge-in
clause keeps the item's own `task` / `pomodoro_task`
mode, with an additive `merge_in` object (`arrow`, `sources[]`), new
`merge_in_arrow` / `merge_in_source` spans, need `merge_in_source` on
pending clauses, and an additive `rewrite` diagnostic key; see
[Merging tasks into a new task with `<`](#merging-tasks-into-a-new-task-with).
`targets` is present only for two or more selected members and
contains `[{start, end, marker, mode, route, block_id, section}, ...]` with
absolute UTF-8 byte ranges. The legacy `mode`, `route`, `section`, and
`block_id` describe the first member; `needs` is the ordered union of member
needs, and member spans and diagnostics retain their original byte ranges.
Partial members are included. `duplicate_capture_target` and
`split_capture_targets` diagnostics use the same codes and messages as strict
`bob capture` refusals. Single-marker output is unchanged apart from the
intentional grammar revision. See
[Moving parent tasks in](#moving-parent-tasks-in) for the `sub_bullet_moves`
shape, move-marker and ID spans, shared lexical diagnostics, and human output.

A lone `@route` header reports mode `note_pull`, the resolved `route`, no
needs or diagnostics, and the header's usual route spans. It retains the
per-item list summary (`kind: "tasks"`, `count: 0`, `header_line`, and
`header_range`) so an editor can still offer to start a task list. A lone
`@route#section` remains an `empty_list` refusal; an `@route` followed by
bullets remains a task list.

When that lone `@route` names a [notebook](notebooks.md#capture), it reports
mode `notebook_note`, `needs: ["notebook_note"]`, the notebook route span, the
same `count: 0` list summary, and no diagnostics. Blank lines and empty `- `
bullets below the header keep that state. `bob capture` still refuses such a
draft with `notebook_holds_no_tasks` and writes nothing.

The command is read-only and does not read the clipboard or contact the
network; it takes no `--bob-dir`. Unless `--no-ref` is set, it reads the URL
routing policy from the config file (`BOB_CONFIG_FILE`, otherwise
`$XDG_CONFIG_HOME/bob/config.yml`, otherwise `~/.config/bob/config.yml`) so a
bare link's `ref`/`task` classification matches capture. `-R, --no-ref`,
`highlights.url_routing.capture: false`, and an invalid config all keep
links as tasks. An invalid config is silent here. `bob capture`,
`bob gkeep list`, and `bob gkeep pull` print `URL routing is off: …` for
the same invalid file; `capture: false` and `gkeep: false` stay silent on
those commands too. A missing config file uses the defaults. Running
`capture-parse` with a Pomodoro-name span best-effort reads the configured
vault's theme catalog and adds a `themes` array to that span. If the catalog
is missing or unavailable, parsing still succeeds and omits those refs. The
catalog read never writes to the vault. A nonexistent `BOB_DIR` and a `%c`
directive still succeed. If `TEXT` is omitted and stdin is piped, it reads the
complete piped stdin stream, like `bob capture`. Only a missing `TEXT` or a
bad flag is an error (exit 2); every other input succeeds.

For an album, a claimed `@dir/` record draft adds a
`record` object to the result and its item row. The object includes `action:
"create"`, the type, label, emoji, `dir`, destination `path` and `stem`,
`stem_source` (`title` or `explicit`), title, missing required fields, count of
ordinary note bullets, and schema-ordered `fields`. Each field reports its
kind, required/list flags, state (`set`, `default`, `missing`, `invalid`, or
`none`), value, display text, and source. A single typed value has a `range`;
repeated values use separate `value_ranges[]` so intervening note bullets are
never included. Incomplete titles retain the schema fields, leave `path` null,
and need `record_title`; missing required values need `record_value`, and a keyless first-level bullet needs `record_field`. A
`key: value` bullet stays a note and produces `record_field_single_colon`; use
`key:: value` to set a declared field. The parser resolves defaults and
validates typed values through the records planner without writing a note.
See [Record notes](#record-notes) and
[JSON outputs](reference/json-capture.md#record-notes).

`bob capture-targets` lists inbox, area, project, and notebook routes, then
album record folders sorted by folder.
JSON notebook rows have `kind: "notebook"`, `title`, `breadcrumb`, and optional
`summary` and `owner`. Record rows have `kind: "record"`, `type`, optional
`emoji`, and an indexed note `count`; their route is the directory followed by `/`.
Here `type` is the album's record noun, such as `restaurant`.
Album rows also carry `title`, optional `summary` and `owner`, and `breadcrumb`.
Human output groups them under “Notebooks” and “Record folders”. Invalid album
claims hide only their own routes; incomplete discovery hides all record routes.

### TODO marks {#parse-todo-marks}

A draft with an unfinished [TODO](task-todos.md) adds `todo_marks`, one entry
per marker in draft order. For this draft:

```text
Ship 🚀 TODO: pick [[host]] %o:agent
- [ ] TODO
```

```json
"todo_marks": [
  { "header_range": [10, 15], "body_ranges": [[16, 20]] },
  { "header_range": [45, 49], "body_ranges": [] }
]
```

The entries have the shape that [`bob capture-pomodoros --tasks`](#discovery-commands)
uses, but every range here is a zero-based, half-open UTF-8 byte range of the whole
unmodified `input`. `header_range` covers the marker, and `body_ranges` the parts of
the text after it that a client warms. A header is always one unbroken run, no range
crosses a line break, and no two ranges overlap. The marks are a layer of their own:
they can overlap `spans` and never change them. The key is omitted when there is no
mark, and terminal output does not mention it.

Bob reads each item as the task text it would write, under the
[TODO contract](task-todos.md):

- **Counted:** task titles on any route, in a list, or for a Pomodoro; notes,
  requirements, checklist rows, and drawer contents, under a new or an existing
  task; the task rows of a new project note; and a valid SASE recipe, including a
  draft that only edits the recipe.
- **Left plain:** drawer names, moves, section and Pomodoro notes, record and
  notebook drafts, Work Log lines, answer rows, and an unfinished or invalid recipe.
  A title that says only `TODO` is prose.

While a marker is still being typed, the text beside it keeps its marks. A TODO on a
finished `- [x]` row of a new project note adds `"faded": true`. Parsing never opens
the vault for this, so a custom Tasks global filter has no effect.

In a [template draft](#template-drafts), a marker in the template's own text appears
once, and only when every row agrees on it. A marker inside a row value points at its
typed bytes, even in a quoted value with escapes. Placeholders stay plain, and so does
a marker that only exists once a value is filled in.

### Spelling words {#parse-spelling-words}

Every parse ends with `spelling`, the words of the draft that are worth a spelling
check. Bob does not check them. A client gives each one to its own dictionary, so it
never has to work out which text is capture syntax. For this draft:

```text
Ask teh dentist @health#Teeth %p1
```

```json
"spelling": { "words": [[0, 3], [4, 7], [8, 15]] }
```

Each pair is a zero-based, half-open UTF-8 byte range of the whole unmodified `input`.
The ranges are in order, never overlap, and never cross a line break. The key is
always present: a draft without words has `"words": []`, and only an older `bob` leaves
`spelling` out. Terminal output does not mention it.

| Read | Left out |
| --- | --- |
| Text no span covers: titles, bullets, notes, and requirements | Every marker, route, ID, type, tag, directive, and URL span |
| Drawer titles (`drawer_bullet`) | `#name` drawer and section shortcuts |
| Work Log text (`pomodoro_close_log_summary`) | Code, comments, struck text, inline fields, and a trailing block ID |
| Relation labels and wikilink aliases | Link targets, headings, and `((` queries |
| The text of `[text](url)` | Its URL, and embeds |
| A record field's value when the field holds free text | The value of every other field |
| A template's own text | Placeholders, text that touches one, and row values |
| | [SASE recipes](#sase-recipes) |

In the text that is read, a word is found this way:

- Take each run without spaces, and drop the punctuation around it.
- Skip the whole run if it holds a digit, or one of `_ / \ @ # : . = ~ ^ | < >` inside
  it. So `foo_bar`, `p95`, `main.rs`, `and/or`, and `note:id` hold no words.
- Split it at hyphens, dashes, and any other punctuation. Drop the parts of a
  hyphenated word that are shorter than three letters, such as `re-`.
- Skip words in capitals (`API`) and words with a capital inside (`iPhone`).
- Keep an inner apostrophe (`don't`), but leave a final `'s` out of the range.
- Skip single letters, and words with a letter outside the Latin script.

These rules lean towards silence: Bob would rather miss a typo than offer a file name
to a dictionary. Parsing never opens the vault for this.

### Template drafts

See [Bulk templates](#bulk-templates) for the `%t` grammar. For
`capture-parse`, the `%t` token is a `directive` span with `directive:
"template"`, each `{N}` is a
`template_placeholder` span with its zero-based `field`, and every lexed row
value is a `template_field` span with its field index. Field spans include
quotes when a value is quoted. The JSON `template` object reports the
`directive` (token range and line), template block range and line bounds, `field_count`, and `rows`. Each row has
its one-based row number, source line and range, fields, and (when expansion
succeeded) the expanded capture `mode` and `body`. Rows of a one-placeholder
template can share a `line`, and each row's `range` is its value's range.

`items[0]` is the template parsed through a same-length masked copy. Each
expanded row follows as an item with mode `template_row`, the row's typed
range and source line, its expanded body and capture markers, and
`needs: []`. Its `template_row` value mirrors the corresponding entry in
`template.rows`. A row that cannot expand still has an item and its field
spans, but no expanded `mode` or `body`. If the template has no rows, the top-level `needs` includes `template_row`.

Template-language diagnostics include `template_directive_misplaced`,
`template_missing_rows`, `template_needs_separator`,
`template_missing_placeholder`, `template_invalid_placeholder`,
`template_placeholder_gap`, `template_row_bullet`,
`template_unterminated_quote`, `template_row_arity`,
`template_global_declaration`, `template_too_large`,
`template_clipboard`, and `template_session_operator`. A validly expanded row
that still has picker needs or parses as `incomplete` adds
`template_row_incomplete`. Without `%t`, a first item containing `{N}`
followed by another item adds the `template_directive_missing` warning, which
teaches `%t`; capture continues to treat those items normally.

Template and masked-parse ranges point into the typed draft because masking
preserves byte offsets. Per-row diagnostics use the expansion source map:
literal-template errors point to the template, an error touching one row field
points to that whole field (including its quotes), and an error touching
multiple fields points to the row. Repeated literal errors are deduplicated by
code, range, and message. A placeholder that changes a token's meaning per
row, such as `${0}`, is highlighted according to how the masked template
parses it; each row's expanded parse still reports any real problem.
`global_destination` is omitted for template drafts. Drafts without `%t`
keep their existing JSON shape, except for the `template_directive_missing`
warning when that hint applies.

`TEXT` accepts the same batch draft `bob capture` does: one or more blank or
whitespace-only physical lines separate capture items, and each item keeps the
existing parent-plus-authored-bullets grammar. Within an item, the first
physical line is the parent, later column-zero `-`/`*`/`+` lines become
first-level authored children, and later lines prefixed by exactly two ASCII
spaces become nested authored children. Separator rows themselves have no
marker completion or highlighting. Incomplete
interactive markers are valid input rather than errors, so `@`, `@#`,
`@#Ideas`, `@route#`, `@^`, `@route^`, `@^id@`, `@+`, `@route+`, `@route+id#`,
`@:`, `@route:`, `@route:id#`, `@route:#name`,
and the legacy `@!` aliases all parse on any line. A valid `=<X>` start
suffix on a `@<route>:<block-id>[#<name>]` marker (including the short `=name` suffix, e.g. `@work:outline=bugs`) parses as `pomodoro_task`
with a `pomodoro_start` object (`raw` plus 5-minute `duration_units`, earlier
`offset_units`, and nonzero `later_units`) and a `pomodoro_start` span covering the `=` and `<X>`
bytes; the Pomodoro-name span always ends before the `=`, even on incomplete
markers such as `@<route>:=3`. On a link item the suffix name emits `pomodoro_start [13,14)` plus `pomodoro_name [14,18)` spans (e.g. `@work:outline=bugs`). An invalid suffix is an
`invalid_pomodoro_start` diagnostic, including the name-once error (`@work:outline#bugs=focus`) and the link drop-list error (`@work:outline=bugs~2`: a link start takes a timing and a name, not a drop list). A whole-item `+[N]`/`-[N]` adjustment
(for example `+5` extends by 25 minutes, `-` shortens by 5 minutes) parses
as `pomodoro_adjust` with a `pomodoro_adjust` object (`raw` plus sign and
5-minute `units`, defaulting to 1 when the count is omitted) and a
`pomodoro_adjust` span covering only the signed token; the parse stays
purely lexical and never guesses current ledger times. A whole-item
`++[N]`/`--[N]` shift (for example `++3` moves 15 minutes later, `--` moves
5 minutes earlier) parses as `pomodoro_shift` with a `pomodoro_shift`
object (`raw`, direction as `later`, and 5-minute `units` defaulting to 1)
and a `pomodoro_shift` span covering only the operator token. A `@@`
declaration still routes ordinary items in the same draft but never turns
an operator into a task. Invalid standalone counts (`+0`, `++0`, overflow)
and malformed operator-first items (extra text, markers, or child lines)
report an `invalid_pomodoro_adjustment` (one sign) or
`invalid_pomodoro_shift` (two signs) diagnostic. A whole-item `=`/`=<X>`
start (for example `=` is 25 minutes, `=3` is 15 minutes, `=+2` starts 10
minutes later, and `=3+1` starts a 15-minute session 5 minutes later) parses as
`pomodoro_start` with a `pomodoro_start` object (`raw` excludes `=`, plus
5-minute `duration_units`, earlier `offset_units`, nonzero `later_units`, and the additive `drop` list) and a
`pomodoro_start` span covering the whole token (only `=<X>` when a `~<K>`
drop part is present, with a `pomodoro_start_drop` span covering `~<K>`
including the `~`); the human `start` line reads `=3bugs~1,3 (15m, offset
0u · drop 1, 3)`. A claimed token (counted or drop-carrying) with extra
text, an exact token with child lines, or an oversized suffix reports
`pomodoro_start` plus an `invalid_pomodoro_start` diagnostic (the extra
text, the child line, or the token for overflow). A trailing `~<K>` drop
list parses with the sorted list in the spec; a dangling `~`/`,` reports
mode `incomplete` needing `pomodoro_start_task` with the partial spec, the
spans typed so far, and one `interactive_placeholder` span over the
separator. A whole-item `=name` named start (for example
`=bugs` is 25 minutes, `=3bugs` is 15 minutes, `=bugs~2` starts
`BUGS` without link 2) parses as
`pomodoro_start` with the same `pomodoro_start` object (`raw` excludes `=`,
so `=3bugs` reports `"3"`), `section` carrying the typed name, a
`pomodoro_start` span covering the `=` plus `<X>` bytes (`[0,1)` on `=bugs`), and a `pomodoro_name` span
covering the name (`[1,5)` on `=bugs`). A bare token emits a `pomodoro_start`
span for `=` and any leading timing, a `pomodoro_name` span over the name,
and a separate `pomodoro_start` span for trailing timing when present; only
the `~<K>` drop-list span remains after the name. Modes, needs, specs, and
diagnostic codes are the same for bare and escaped non-bare names. `=<X>#`
with an empty name is an editing state, never a mistake: mode `incomplete`
needing `pomodoro_name`, with the partial spec, the `pomodoro_start` span
typed so far, and one `interactive_placeholder` span over the `#`. Every
other named-start near miss reports
`pomodoro_start` plus an `invalid_pomodoro_start` diagnostic reusing
`bob capture`'s exact wording: an empty name with extra text or child
lines, a link-form order (`=bugs=3`, ranged on the name), invalid name
characters (ranged on the name), an oversized suffix (ranged on `=<X>`), or
extra text, markers, or child lines on a well-formed token (ranged on the
extra text or the child line, with the join-with-`-` hint when the extra
text is all name characters; a dashed bare name teaches its escaped form (`=deep work` → `=#deep-work`, `=#deep work` → `=#deep-work`)). An exact-name literal (`=#"DEEP WORK"`) parses the same way with `section` carrying the decoded name: the `pomodoro_name` span covers the whole literal including its quotes (`[2,13)` on `=#"DEEP WORK"`), and the same holds for literal link suffixes (`[14,24)` on `Do work @r:id#"SASE V18"`). Retired separator and redundant-hash spellings teach the corresponding glued timing rewrite; `=2fa` is a valid 10-minute start of FA, while `=#2fa` selects the name 2FA. A `@@` declaration never applies to named
starts either. A claimed `==` start form is retired: `capture-parse` reports
`invalid_pomodoro_start` with the same teaching message as `bob capture`,
including a rewrite that removes one leading `=`. For example, `==` reports
`` `==` is retired: `=` restarts or swaps the running Pomodoro by itself; write `=` ``.
A bare `==` followed by prose stays prose, protecting Obsidian highlights
(`==important== thing`, `==foo`, `== foo`, `===`, and mid-body `Plan ==3`).
The claimed close near misses `==x`, `==X1`, `==*`, and `==!2` report that
they are not closes and teach the corresponding lowercase `x` form. In a
chain such as `x ==`, the `==` token fails on its own range with the retired-
form diagnostic. Parse output does not carry an override flag because
restarting or swapping depends on the staged daily ledger, which only
`bob capture` reads. A whole-item `x[<N>][*<P>][!<M>][~<K>]` close
(lowercase `x` only, with `*`, `!`, and `~` in any order) parses as
`pomodoro_close` with a `pomodoro_close` object (`raw` plus the additive
`in_progress` list, `null` when no `<N>` was typed, the `park` list,
the `complete` list, the `drop` list, additive `park_all` and `complete_all` booleans, and the
`log` entries (`index`, `text`, `details`) in typed order; wildcard groups keep
their lexical lists empty while the close summary resolves them to concrete
ascending task indices; `index` is omitted for unnumbered bullets under a close
with no numbered lists or with wildcard intent, which `bob capture` resolves
after staging the running session lineup) and
spans covering the one-byte `x` token (`pomodoro_close`), the `<N>`
list including its commas (`pomodoro_close_in_progress`), the `*<P>` list
including the `*` (`pomodoro_close_park`), the `!<M>` list
including the `!` (`pomodoro_close_complete`), the `~<K>` list including the
`~` (`pomodoro_close_drop`), and each numbered entry index
(`pomodoro_close_log_index`; positional entries get no index span, and entry
and detail text render as neutral prose
but keep wikilink spans); the human `close` line reads
``x1,3!2~4 (in progress 1, 3 · complete 2 · drop 4 · defer the rest)``, with
`in progress none` for `x0`, a bare `x` for a plain close, and
`x!2 (complete 2 · defer the rest)` or `x~2 (drop 2 · defer the rest)` for
numbered modifier lists,
`log 2 "wired the lexer" (+1 detail)` for typed entries with details
(`log "wired the lexer"` with no number for entries resolved at execution).
One entry may sit on the close line (`x wired it` logs to task 1 with `body`
`x`, to the first eligible top-level worked link under wildcard intent, or to
the first listed worked task for an explicit numbered list; an explicit
number gets a `pomodoro_close_log_index` span while a runtime-resolved default
gets none); a dangling inline number (`x 2`) reports mode
`incomplete` needing `pomodoro_close_log_text` with the partial spec and a
placeholder over the number. Several entries use child bullets below the
close (`- [<n>] <text>`: bullets are numbered all or none, and unnumbered
bullets log in order to the close's worked tasks); a dangling bullet (`- 1`)
reports mode `incomplete` needing `pomodoro_close_log_text` with the partial
spec (lists plus every complete entry with its details) and a placeholder
over each dangling number instead of its index span, while a bad bullet (mixed
numbering, too many unnumbered bullets, a close that works no task,
a non-loggable index, a bad number, a block link, a fence) reports
`pomodoro_close` plus an `invalid_pomodoro_close` diagnostic on the precise
range, as does a bad inline entry. Every malformed list (a
duplicate, an overlap, a misplaced `0`, a second `!` or `~`, a bad
character, an oversized number, or a space inside the lists, which gets the
no-spaces hint) reports the same. A token ending
in a dangling separator (`x1,`, `x~`, `x!2,`)
reports mode
`incomplete` needing `pomodoro_close_task`, with the partial spec typed so
far, the spans typed so far, and one `interactive_placeholder` span over the
separator. A same-line chain splits into one `items[]` entry per operator,
with child lines attaching to the line's `x`; a chain whose `x` is not
last nests its item ranges, so they never partially overlap. Other
`=`-prefixed tokens (`= foo`, `= bugs`)
and mid-body `x`/`=3`/`=bugs` stay ordinary prose. A bare token never emits the `interactive_placeholder` that the empty `=#` uses; lone `=` stays a complete start. On link items the
`=x…` suffix spans the same four span kinds instead of `pomodoro_start`:
`@r:id=x1!2` and `^r:id=x1` stay `pomodoro_link` (or `pomodoro_task` with body
text) and carry the spec, `^r:id=x1,`, `^r:id=x1!`, and `^r:id=x1~` report
`incomplete` needing `pomodoro_close_task`, while `#name=x…`,
`%s<N>`/`%p<N>`/`%` conflicts,
project-note `=x`, and malformed lists report `invalid_pomodoro_close` on
the conflicting component or the precise list range. A `@@` declaration
never applies to close or `=`/`=<X>` items, and neither is ever rewritten.
A start token or a close token requests no completion: a cursor on that
token, including anywhere inside the task-number lists or a dangling
separator, returns an empty success. In Work Log text under or on the
close line, marker and block-link completion are suppressed and note and heading
completion keep working. The entry summary alone carries the
`pomodoro_close_log_summary` capture-parse span, only for summaries without
`[[`. At that span, `capture-complete` returns context `work_log`, queries the
summary text up to the cursor, replaces only the summary, and offers up to
eight matching Work Log phrases after two non-space characters before the
cursor. The phrase exactly matching the whole summary is dropped, and when
nothing matches there is no `work_log` answer. The response has
`initial_selection: "none"`. The picker's in-progress
`@^`, `@route^`, `@^id`, `@:`, `@route:`, and `@:id` spellings are unchanged,
and `@^id@` and `@:id@` carry the project-note intent with `needs: ["route"]`
(the `:` form reports `pomodoro_project_note`, and keeps it while its ID or
name is still missing). A retired `:` project-note
spelling (`@:id+`, `@route:id+`, `@route:id+#name`) is a
`retired_project_note_marker` diagnostic teaching both `@`-sealed forms. The retired
`@route::...` spelling is a diagnostic directing users to `@route^...`;
it is not an incomplete Pomodoro marker. A `%n` directive is a complete
`pomodoro_note`, not an incomplete section marker. Complete and in-progress Obsidian links such as `[[sase`,
`![[sase]]`, `[[sase#Design|Spec]]`, and `[[#^block-id]]` also parse for
semantic highlighting. An invalid marker component, a malformed continuation
line, an orphaned nested bullet, an item emptied by marker removal, or a
duplicate item-wide marker across lines becomes a diagnostic instead of a
failure, while `bob capture` keeps its strict execution errors for the same
text.

JSON output is a single versioned object:

```json
{
  "ok": true,
  "schema_version": 1,
  "grammar": 27,
  "input": "Call bank @Cash+",
  "body": "Call bank",
  "mode": "incomplete",
  "route": "cash",
  "section": null,
  "block_id": null,
  "needs": ["task"],
  "spans": [
    { "start": 10, "end": 15, "kind": "sub_bullet_route" },
    { "start": 15, "end": 16, "kind": "interactive_placeholder" }
  ],
  "diagnostics": []
}
```

Gmail URLs add a `gmail_url` span over the URL bytes (excluding angle or
Markdown wrappers). Its optional `key` is the decoded thread hex, `title` is
the saved label, and `gmail: {verdict, date_hint?}` contains offline metadata.
Schema version stays 1; grammar 16 introduces these spans and saved-thread
substitution on submit. Gmail links never become `ref` items.

`input` is the raw text as received, before whitespace normalization. `body` is
the normalized capture body after terminal `%s<N>`, `%p<N>`, and applicable
`%c` directives and the recognized `@...` token are removed, matching what `bob capture` would
write for any input it accepts. `mode` is `task`, `bullet`, `pomodoro_task`,
`pomodoro_note`, `sub_bullet`, `task_toggle`, `project_note`,
`pomodoro_project_note`, `pomodoro_adjust`, `pomodoro_shift`,
`pomodoro_link`, `pomodoro_close`, `pomodoro_start`, `pomodoro_split`,
`pomodoro_merge`, `task_dependency`, `task_complete`, `ref`, or `incomplete`, describing whichever line resolved a marker
first -- the parent's leading or trailing form, or else the first child line
with a trailing marker. A whole-item bare link reports mode `ref` with one
`ref_url` span covering the whole token, `<>` included. In an eligible URL
reference, exact `URL %l` adds
`ref_listen: true` and a `directive` span over `%l`; `-R` keeps it a
`task` so parse and capture always agree. A complete `%c` span, in any spelling,
has kind `directive` with `directive: "clip"` (and `count` when N > 1) plus an
additive `anchor: {line, kind, text}` naming the item that owns the site. It also
carries `clip: {source, file, count?}`. `source` is `"live"`, `"pinned"` for a
saved clip, or `"pending"` for a `%c*` that no editor expanded, and `file` is
true when the token has a `!`. This `count` is always given for a live or pending
clip (1 for `%c`) and omitted for a saved one, because parsing never opens it. A malformed token has no `clip`.
Grammar 41 anchors each clip span to its owning line: the parent line's anchor for a parent `%c`, and the child bullet's own `{line, kind, text}` anchor for a child-line `%c`. A bare
`%` span is kind `directive` with need `directive`. A solo `@route:block-id…` item reports
`pomodoro_link` with the `pomodoro_route` / `pomodoro_block_id` /
`pomodoro_name` / `pomodoro_start` spans (or `pomodoro_close` plus the two
list spans for an `=x…` suffix); the `^` spelling reports the same
mode with `active_task_route` (covering `^route`) and `active_task_block_id`
spans plus the existing name and start/close spans. A whole-item `x…`
reports `pomodoro_close` with its spans and spec (a dangling `,`/`!`
reports `incomplete` with the partial spec instead), and a
whole-item `=`/`=<X>` reports `pomodoro_start` with a `pomodoro_start` span
and spec, both with `needs: []` (the incomplete close needs
`["pomodoro_close_task"]`). A whole-item `=<X>#pomodoro` reports
`pomodoro_start` with the `pomodoro_start` / `pomodoro_name` spans, the
spec, and `section` set to the typed name, also with `needs: []`, while
`=<X>#` reports `incomplete` with `needs: ["pomodoro_name"]`. Lone `^`, `^fragment`, and
`^route:` report `incomplete` with `needs: ["active_task"]` and one
`interactive_placeholder` span over the token, while `^route:block-id#` needs
`pomodoro_name`. Near misses and solo-link conflicts report an
`invalid_pomodoro_link` diagnostic; the additive `pomodoro_start` spec is
unchanged. The `project_note` / `pomodoro_project_note` split
mirrors the `task` / `pomodoro_task` one, so a client can tell whether the
daily note is involved: a project note with at least one ` :` task is
`pomodoro_project_note`, and a `^`-only one stays `project_note`. The `:`
(offer) form always reports `pomodoro_project_note`, even with no ` :` bullet,
because it reads the ledger to place its offers. A lone
`:` or `^` ending a first-level bullet is an unfinished ID: mode
`incomplete` with `needs: ["block_id"]` and an `interactive_placeholder`
span over the sigil, never a diagnostic. A `%n` directive reports `pomodoro_note` with
`route`, `section`, and `block_id` all `null` and an empty `needs` list. Combining
that marker with `@route`, `%s<N>`, or `%p<N>` on the same item still reports
mode `pomodoro_note` plus a `pomodoro_note_conflict` diagnostic; `bob capture`
rejects the same input. A trailing `#n` or `#no` is an incomplete task-type marker at an eligible
task edge. `route`, `section`, and `block_id` are the
resolved components, or `null`; `block_id` carries the ID-only task, Pomodoro,
sub-bullet, or project-note ID, whichever applies — for a project-note marker
it is the authored block ID the filename suffix derives from. For a Pomodoro
marker, `section` carries
the Pomodoro name when one was typed — the same "whichever applies" reuse
`block_id` already has, and `mode` disambiguates — and the same holds for the
`^` project-note form, where `section` is the `#pomodoro` name. `needs` lists what a picker
still has to supply, in the
order `route`, `section`, `block_id`, `pomodoro_id`, `pomodoro_name`, `task`, `drawer`, `drawer_notes`, `section_notes`, `task_type`, `active_task`, `task_link`, `task_parent`, `pomodoro_close_task`, `pomodoro_close_log_text`, `pomodoro_start_task`, `task_dependency`, `blocked_task`, `dependency_target`, `task_complete`; it is an independent
completion hint, so the executable `@route#` bullet reports mode `bullet` and
needs `["section"]`, an unterminated `@route#"…` reports mode `incomplete` and
needs `["section"]` with no diagnostic, while `@route+id#` with an empty drawer name reports mode
`incomplete` and needs `["drawer"]`, a first-level `- #` under a task reports `["drawer"]`, a
complete childless `- #future-work` reports `["drawer_notes"]`, a first-level
`- #` under a route-only notebook list or `%n` reports `["section"]`, a
complete childless `- #Git` there reports `["section_notes"]`, and `@route:id#` reports mode
`incomplete` and needs `["pomodoro_name"]`. A complete
`@route+id#drawer <text>` sub-bullet populates `route`, `block_id`, and
`drawer` together. A complete `@route:id#name` Pomodoro marker populates
`route`, `block_id`, and `section` the same way; the mode says that `section`
is a Pomodoro name.

`relationship_needs_text` is an error diagnostic, not a picker need. It is
ranged on the `%p<N>` or `%s<N>` token
when a bare existing-task owner has relationships but no task text; the
diagnostic message is identical to the `bob capture` refusal. See
[Relating existing tasks with `&` and `*`](#relating-existing-tasks).

`sub_bullets` is an optional array, omitted when empty, of every other valid
physical line's normalized body -- its source `-`/`*`/`+` marker and any
item-wide markers already removed -- in source order. These are semantic
parse bodies for an editor's own preview, not rendered Markdown: they carry
no target-selected indentation or `- ` marker, unlike `bob capture`'s own
`sub_bullets` output field. When `sub_bullets` is present,
`sub_bullet_depths` is an aligned optional array of authored levels (`1`,
`2`, `3`, and so on), one per
body, so version-tolerant clients can preserve hierarchy without a breaking
schema change. Older clients may ignore the additive field; clients
talking to an older `bob` that omits it should treat every body as depth `1`.
`sub_bullets` bodies exclude the ID token: `- Draft the memo :draft-memo`
parses as body `Draft the memo`. A parallel `sub_bullet_task_ids` array,
emitted at the top level and per item only when at least one entry is
non-null, carries `null` or `{"block_id", "link"}` per body (`link` is true
for `:`). Human output shows each sub-bullet with its ID, as ` ^id` or
` :id`. This remains schema version 1.

For a multi-item draft, `items` is an ordered optional array, omitted for a
single item. A same-line session-operator chain reports one `items[]` entry
per token: each `range` covers its token, and all entries share the physical
line's `line_start`/`line_end`. Each entry has a one-based `index`, a `range` with global UTF-8
`start`/`end` offsets into `input`, `line_start`/`line_end` physical line
numbers, the item's `body`, `mode`, `route`, `section`, `block_id`, `needs`,
and optional `sub_bullets`/`sub_bullet_depths`/`sub_bullet_task_ids`/`sub_bullet_moves`/`pomodoro_start`/`pomodoro_adjust`/`pomodoro_shift`/`pomodoro_close`/`dependencies`/`blocked_tasks`/`dependency_target`/`task_complete`. Real item indices and ranges
exclude declaration-only `@@` lines but still index the original draft. Top-level and
per-item `route`, `mode`, and `block_id` are the item's effective destination
after inheritance. The legacy top-level fields continue to describe the first
item so older clients retain a useful preview. A list (see
[Lists](#lists-several-tasks-or-notes-at-once)) reports one `items[]` entry
per bullet (`range` covers the bullet's block); each entry carries its
normal `mode` (`task`, `pomodoro_task`, `bullet`, `incomplete`), the same
`list` object, and `header_range`. The additive `list` object is
`{kind: "tasks"|"notes", route, section, header_line, position, count}`:
`section` is the typed selector or null, `header_line` is the 1-based draft
line of the header, and `position` is 1-based within the list.
`header_range` covers the header's physical line. The header token gets
exactly the spans a leading `@route`/`@route#section` marker gets, and
list-bullet IDs get `project_task_link_marker` / `project_task_block_id`
spans. A header with no bullets is one `incomplete` item with
`needs: ["list_item"]` and `list.count: 0`. A cursor or diagnostic on a
header line resolves to the list's first item. `blocked_tasks` is the `*`
twin of `dependencies[]`: the same `{raw, note, block_id, quoted, range}`
shape, emitted at the top level and per item, omitted when empty. Never put
a direction flag on `dependencies[]`. A partial `*` needs `blocked_task`;
see [Blocking existing tasks with '*'](#blocking-existing-tasks-with).

`relations[]` is the `~` / `~~` analogue: `{raw, direction: "to"|"from",
note, block_id, quoted, label, label_range, range}`, emitted at the top
level and per item, omitted when empty. Labels come from `|label` /
`|"label text"` suffixes and are validated against the
[relation label rules](task-relations.md#32-labels). A partial `~` /
`~~` needs `relation_target`; a label position needs `relation_label`.
An ownerless item reuses `dependency_target`, mode stays
`task_dependency`, and `relationship_needs_text` covers `~` / `~~`
exactly as it covers `&` / `*`. Span kinds `relation_sigil`,
`relation_note`, `relation_block_id`, `relation_label_separator`, and
`relation_label` mark each part. Top-level `relation_grammar: 1`
appears whenever the draft contains a `~` byte; drafts without `~`
are byte-identical to today, and relations never appear in
`dependencies[]` or `blocked_tasks[]`. See
[Linking tasks with '~' and '~~'](#linking-tasks).

When the draft has a `@@` declaration, `global_destination` is an optional
object with the declaration `range`, one-based physical `line`, effective
`route`, and `needs`. It is omitted when no declaration is present, so schema
version 1 stays additive.

`pomodoro_start` is an optional object, omitted for every input without a
start suffix or whole-item start, with the typed `raw` `<X>` text (excluding
`=` on whole-item starts, so `=3` reports "3" and `=` reports "") plus
5-minute `duration_units`, earlier-only `offset_units`, and nonzero
`later_units`, so schema version 1 is
unchanged for older inputs. It describes only the typed start; override
state is derived by `bob capture` from the staged ledger and appears in its
`pomodoro_start.override` result object. Multi-item drafts report each
item's own `pomodoro_start` alongside the top-level preview of the first
item; start items never inherit a `@@` declaration.

`pomodoro_adjust` is an optional object, omitted for every input without an
exact adjustment, with the typed signed `raw` token plus its sign (`plus`
true for `+[N]`, false for `-[N]`) and 5-minute `units` (so `+5` is 25
minutes and `-` is 1 unit), so schema version 1 is unchanged for older
inputs. Multi-item drafts report each item's own `pomodoro_adjust`
alongside the top-level preview of the first item; adjustment items never
inherit a `@@` declaration.

`pomodoro_shift` is an optional object, omitted for every input without an
exact shift, with the typed operator `raw` token plus its direction
(`later` true for `++[N]`, false for `--[N]`) and 5-minute `units` (so
`++3` is 15 minutes later and `--` is 1 unit earlier), so schema version 1
is unchanged for older inputs. Multi-item drafts report each item's own
`pomodoro_shift` alongside the top-level preview of the first item; shift
items never inherit a `@@` declaration.

`pomodoro_close` is an optional object, omitted for every input without a
close, with the typed `raw` close text exactly as typed (`x` or `x1,3!2~4`
for a whole-item close, `=x!1` for a link suffix), the `in_progress` list
(`null` when no `<N>` was typed, `[]` for `x0`, otherwise the typed
numbers sorted ascending), and the `complete` and `drop` lists. The `drop`
field is omitted when no `~<K>` list was typed, so older closes keep their
version 1 shape. In `x0~2`, `0` is the entire in-progress list; task 2 is
dropped. An incomplete close (`x1~`) reports the partial lists typed so far.
A lexically invalid close
token reports no `pomodoro_close` object at all, only the
`invalid_pomodoro_close` diagnostic. Multi-item drafts report each item's
own `pomodoro_close` alongside the top-level preview of the first item;
close items never inherit a `@@` declaration.

`pomodoro_reset` is an optional object, mutually exclusive with
`pomodoro_close`, for a note-free plain `x0` that returns
the current Pomodoro to the first future placeholder. The parser still
reports the syntactic close input (it cannot know the vault-dependent
outcome), so `capture-parse` keeps describing `x0` while `bob capture`
resolves it to `pomodoro_reset` or `pomodoro_close`. Whole-item resets report
`kind: "pomodoro_reset"` with `placement: "updated"`; attached link/new-task
forms keep their link/task kind and placement and add `pomodoro_reset`. The
object carries `raw`, `day_relative`, optional `pomodoro_name`,
`previous_pomodoro_line`, `pomodoro_line`, `previous_entry_line`,
`entry_line`, `previous_time_range`, `time_range: null`,
`created_pomodoro: false`, and `moved`. Batch-level `pomodoro_blocks` shows
the reset block with a `reset` role in its final open/untimed state. Schema
version stays 1; older clients ignore the additive key and fall back to
generic capture/block presentation.

`spans` are UTF-8 byte offsets into `input`, half-open `[start, end)`, ordered,
non-overlapping, and always on a character boundary. Each `kind` is one of
`route`, `section`, `task_block_id_route`, `task_block_id`,
`pomodoro_route`, `pomodoro_block_id`, `pomodoro_name`, `pomodoro_start`, `pomodoro_adjust`, `pomodoro_shift`, `pomodoro_close`, `pomodoro_close_in_progress`, `pomodoro_close_park`, `pomodoro_close_complete`, `pomodoro_close_drop`, `active_task_route`, `active_task_block_id`, `pomodoro_note`, `project_note_marker`, `project_note_offer_marker`, `project_note_separator`, `sub_bullet_route`,
`sub_bullet_block_id`, `drawer`, `drawer_marker`, `drawer_bullet`, `task_toggle_route`,
`task_toggle_block_id`, `task_toggle_explicit_toggle`, `task_type`, `global_route`,
`schedule`, `priority`, `clipboard`,
`ref_url`, `gmail_url`, `ref_listen`,
`interactive_placeholder`, `project_task_link_marker`, `project_task_block_id`, `dependency_sigil`, `dependency_note`, `dependency_block_id`, `blocked_task_sigil`, `blocked_task_note`, `blocked_task_block_id`, `task_complete_sigil`, `task_complete_note`, `task_complete_block_id`, `wikilink_delimiter`, `wikilink_target`,
`wikilink_heading`, `wikilink_block_id`, `wikilink_alias`,
`wikilink_task_delimiter`, or `wikilink_task_query`. A first-level
`- #future-work` shortcut is a `drawer` span with lexical `title` and `key`.
Each opening and closing `**` in a bold container is a `drawer_marker` span;
the title alone is a `drawer_bullet` span. A notebook section selector is a `section` span
with `notebook: true`, the resolved or to-be-created `title`, and optional
`section_action` (`existing` or `create`); unrelated spans omit the field. A placeholder
marks the part of a marker the user has not filled in yet: the trailing `+` in
`@cash+`, the `%n` in `@cash:id#`, a task-type span in
`@cash+id#`, the dangling `,` or `!` in `x1,` or `x!`, a lone `:` or `^` ending a project-note task bullet, or the whole `@+` /
`@@` when the route is still empty too. For example, `x1,3!2` gives
`[0,2) pomodoro_close`, `[2,5) pomodoro_close_in_progress`, and
`[5,7) pomodoro_close_complete`; `x1,3!2~4` adds
`[7,9) pomodoro_close_drop`. Link forms put these spans after the route and
block-ID spans. A project-note marker adds a `project_note_separator` span
covering the `^` or `:` byte and a seal span covering the `@`: `project_note_marker`
for the `^` (create) form and `project_note_offer_marker` for the `:` (offer)
form. Its route and block-ID components keep their base-family span kinds
(`task_block_id_route` / `task_block_id` for `^`, `pomodoro_route` /
`pomodoro_block_id` for `:`), and its `#name` keeps the `pomodoro_name` span
(with its `themes` metadata, and no modifier). Every span of the marker token
except the Pomodoro name — route, separator, block ID, seal, and any
`interactive_placeholder` standing in for a missing route or ID — carries the
optional span field `"project_note": "create"` or `"project_note": "offer"`;
it is omitted everywhere else, so other drafts stay byte-identical. For
`Finish it @cash:goog-exit@#admin` (UTF-8 byte offsets):

| Bytes | Text | `kind` | `project_note` |
| --- | --- | --- | --- |
| 10–15 | `@cash` | `pomodoro_route` (`task_block_id_route` for `^`) | `offer` |
| 15–16 | `:` | `project_note_separator` | `offer` |
| 16–25 | `goog-exit` | `pomodoro_block_id` (`task_block_id` for `^`) | `offer` |
| 25–26 | `@` | `project_note_offer_marker` (`project_note_marker` for `^`) | `offer` |
| 27–32 | `admin` | `pomodoro_name` (with `themes`) | — |

Older clients that do not know the modifier or the new kinds still see the
base-family route and block-ID kinds, so route and block-ID completion keep
working, and an unrecognized seal kind is a neutral span. An accepted task ID on a project-note
bullet adds a `project_task_link_marker` span over the `:` sigil only, plus a
`project_task_block_id` span over the ID for both sigils; the `^` sigil gets
no span, just as other separators never do. Wikilink spans cover syntax only;
unresolved note targets are not errors.

Each entry in `diagnostics` has `severity` (`error`, `warning`, or `info`), a
stable snake_case `code`, a `message` reusing `bob capture`'s exact wording,
and a nullable `range` given as a two-element `[start, end]` byte array.
Today's codes are `invalid_task_block_id_route`, `invalid_task_block_id`,
`retired_task_block_id_marker`, `invalid_sub_bullet_route`,
`invalid_sub_bullet_block_id`, `invalid_drawer`, `drawer_bullet_text`,
`drawer_bullet_position`, `empty_drawer_bullet`, `caps_drawer_retired`,
`reserved_drawer` (a Bob-managed drawer name selected by a first-level
shortcut, ranged on the bullet's name; a catalog-matching plain bullet can report the warning `caps_drawer_retired`; structural `^prj` headings and
near-duplicates stay commit-time, because only the vault knows),
`invalid_pomodoro_route`, `invalid_pomodoro_block_id`, `invalid_pomodoro_name`, `invalid_pomodoro_start` (a malformed `=<X>` suffix, one on a project-note `@` form, a whole-item start near miss such as `=3 more` or `=3x`, or a whole-item named-start near miss such as `=bugs=3`, `=deep work`, or `=3bugs more`, with the range on the extra text, child line, name, or token for overflow), `invalid_pomodoro_adjustment` (a zero magnitude, an overflow, or extra text/markers/child lines on an adjustment-first item), `invalid_pomodoro_shift` (a zero magnitude, an overflow, or extra text/markers/child lines on a shift-first item), `invalid_pomodoro_close` (a leading selection-shaped token with extra text/markers/child lines, a malformed task-number list, `#name=x…`, a project-note `=x`, or an `%s<N>`/`%p<N>`/`%` conflict on a close item, with the range on the extra text, child line, offending list part, `#name`, or conflicting marker), `invalid_pomodoro_link` (a near miss or conflict on a solo `@route:block-id…` / `^route:block-id…` item, such as extra text, authored children, terminal markers on a complete shape, or an operator-only first-line body after a link start; the operator-only case ranges the operators and teaches the glued `+` spelling for one `++[N]` token), `invalid_project_note_marker` (a project-note shape error: a misordered `@`, a `#name` without its `@` seal, text after the seal, or an `=` suffix), `retired_project_note_marker` (a `+` project-note spelling, teaching both `@`-sealed forms), `misplaced_project_task_id` (a task ID on the parent line, a ` :id` on a nested bullet, or a nested bullet that holds only an ID), `block_id_in_use` (a [named row](#naming-a-requirement-or-note) whose ID its note or the draft already uses, with a free name to try), `misplaced_project_relationship` (a `&`, `*`, `~`, or `~~` modifier in a new project on a line that is not a first-level task bullet), `invalid_project_task_id` (a malformed, reserved, empty-body, or checkbox-bearing ` :` / ` ^` task ID), `duplicate_project_task_id` (two tasks with one ID in a list or item, ignoring case and naming both lines), `empty_list` (a list header with no bullets), `list_header_marker` (item-wide markers on a list header line, which stands alone), `list_bullet_marker` (a route-changing marker on a list bullet), `list_bullet_checkbox` (a non-open checkbox on a list bullet), `template_list` (a list header in a `%t` template body), `unused_project_note_pomodoro` (a `^`-form `#name` with no ` :` task, ranged on the name; the `:` offer form is never flagged at parse time, and `bob capture` refuses its `#name` only when the note has nothing to offer or link), `unsupported_explicit_toggle`, `retired_priority_marker` (a typed `p:<N>` token, teaching `%p<N>`),
`pomodoro_note_conflict` (a `%n` directive on the same item as `@route`,
`%s<N>`, or `%p<N>`),
`invalid_child_line` (a later physical line is neither blank nor an authored bullet indented two
spaces per level, skips a level, or nests deeper than its host allows),
`orphaned_nested_bullet` (a nonempty nested item has no bullet above it to
attach to), `empty_child_after_markers` (an authored bullet has no text
left once its capture markers are removed),
`duplicate_capture_marker` (a later line in the same item resolves a route,
schedule, priority, or `%c` a prior line already resolved),
`invalid_global_destination` (unsupported or malformed `@@` declaration),
`duplicate_global_destination` (a later `@@` declaration after the first),
`global_destination_shadowed` (warning: an item-local marker overrides the
declaration token on that same item), and `missing_capture_item` (a declaration
with no capture item). Human output
prints the same information without color escapes when piped — including a
`start` line such as `=3 (15m, offset 0u)`, `=3+2 (15m, offset +2u)`, or
`=3-2 (15m, offset -2u)` when a suffix or whole-item start is present
(whole-item `=` reports `= (25m, offset 0u)`), an `adjust` line such as
`+5 (25m, 5 units)` (or `- (5m, 1 unit)`) when an adjustment is present, a
`shift` line such as `++3 (15m later, 3 units)` (or `-- (5m earlier, 1 unit)`)
when a shift is present, and a `close` line such as
`x1,3!2 (in progress 1, 3 · complete 2 · defer the rest)` when a close is
present (a plain close prints a bare `x`) — plus a
`Sub-bullets` section listing `sub_bullets` with indentation from
`sub_bullet_depths` when it is nonempty. On a missing `TEXT`, JSON mode prints
a single `{"ok": false, "error": "..."}` object on stdout and keeps stderr
clean.

## `bob capture-lexicon`

```bash
bob capture-lexicon [-b|--bob-dir DIR] [-f|--format human|json] [-m|--min-notes N]
```

This read-only command scans the Bob vault in parallel and lists lowercase prose
words that appear in at least `--min-notes` Markdown notes (default `3`). It
never writes the vault or maintains a cache; capture clients call it on launch
and about once a day so personal vocabulary already established in the vault is
not underlined as misspelled.

It walks ordinary `.md` notes across the vault, including `done/`, while
skipping symlinks, dot-directories (`.bob`, `.git`, `.obsidian`, and any other
directory starting with `.`), `_conflicts`, `_generated`, `_templates`, and
generated album track projections (`<album>/tracks/`). Unreadable notes are
skipped with a warning on `stderr`, while a missing or unreadable vault root
exits `1`.

Each note skips strictly closed YAML frontmatter (`---` … `---`) and fenced
code blocks (```` ``` ```` and `~~~`, including indented fences), then splits
every remaining line with the same inline mask and word rules used for
[`spelling.words`](#parse-spelling-words). Code, comments, struck text, inline
fields, trailing block IDs, URLs, embeds, and wikilinks are left out; the text
of `[text](url)` stays visible. Words are folded to lowercase NFC and counted
once per note (never by raw frequency inside a single note).

**JSON contract.** Success uses `schema_version: 1`:

```json
{
  "ok": true,
  "schema_version": 1,
  "min_notes": 3,
  "count": 2,
  "words": ["pydantic", "vimium"]
}
```

`words` is unique and sorted. An empty vault returns `"count": 0` and
`"words": []`. Passing `--min-notes 0` exits `2` as a usage error. In `-f json`
mode, usage and vault-root errors print `{"ok": false, "error": "…"}` on
`stdout`.

## `bob capture-related`

```bash
bob capture-related [-b|--bob-dir DIR] [-d|--days N] [-e|--exclude NOTE:LINE[:DIGEST]]... [-f|--format human|json] [-l|--limit N] [-q|--query TEXT] [-- DRAFT...]
```

This read-only command shows existing tasks that a capture draft may duplicate
or relate to, plus same-folder record notes for record-create items. Draft mode
follows the capture editor grammar and examines items that create tasks
(`task`, `pomodoro_task`, `project_note`, and `pomodoro_project_note`) and
items that create records (`record_note`). For a project-note item it matches
the title; for a record item it matches the record title against the same
folder's titles. Record-update items (`record_update`) are never eligible. A
`%t` template draft and a draft with no task-creating or record-create items
return an empty `items` array before Bob scans the vault.

Open candidates are tasks in routable inbox, area, and active project notes.
Closed candidates are tasks completed or canceled in the last `--days` days,
including recent `done/` archives. Checklist rows, recurring tasks in closed
state, and daily notes are excluded. A task already named by a draft
dependency, blocked-task marker, relation, task destination, or parent-task
destination is listed under `linked` and omitted from the matches. Record
candidates are the same folder's record notes, excluding the exact colliding
stem (already refused as `record_exists`).

Each item is tokenized with Bob's task-title rules and ranked against its
candidate set. The bands are `same_title`, `possible_duplicate`, `similar`,
`closed_duplicate`, and `hold`; same-title matching is case-insensitive and
ignores punctuation, tags, fields, and emoji. Titles that name different
numbers, such as `Part 1` and `Part 2` or `2025` and `2026` (or `30 Burger`
and `31 Burger`), can be
`similar` but are never `possible_duplicate` or `closed_duplicate`. The
exact score bars and default action mapping can change without a
schema-version bump. Draft JSON never includes scores. The separate
`--query TEXT` harness ranks one task title and includes numeric scores for
calibration.

`-e|--exclude NOTE:LINE[:DIGEST]` leaves out one task before scoring, ranking
and `--limit`, for example `--exclude dev.md:42`. Repeat it for more tasks. A
[duplicated task](#capture-draft-place) would otherwise match its own copy. The
note is vault-relative and the line is 1-based. With the digest from a task
picker's `ref`, a task that only moved is still found, and a ref that matches no
task, or two alike, leaves out nothing. Another task with the same title still
matches. A task that the draft names stays under `linked`. Record rows are never
left out. With `--query`, this lets a leave-one-out evaluation see recently
closed matches that the query task itself would suppress.

**Draft JSON contract.** Success uses `schema_version: 1` and returns
`ok`, `warnings`, and `items`. Each item contains:

- `index`: its 0-based position in the full capture draft;
- `mode`: its task-creating capture mode (`record_note` for record creates);
- `range`: the item's half-open UTF-8 byte range in the original draft;
- `marker_at`: the UTF-8 byte offset where an action marker can be inserted
  on the parent line before a trailing Pomodoro suffix (for a `<` clause,
  it sits before the arrow so verified splices land on the left side and
  stay valid);
- `route_range`: the item's own destination-token range, omitted when absent;
- `discard_range`: the item and one adjacent blank-line separator. Ordinary
  items with authored children omit it; task-list items always get one for
  the bullet block, and a single-bullet list includes the shared header so a
  discard removes the whole list safely;
- `matches`: ranked candidate rows;
- `linked`: resolved candidate keys already referenced by this item, with
  `link` set to `relation`, `dependency`, `blocked_task`, `parent`, or
  `merge_in` (every task named in the item's `<` clause; never in `matches`;
  the similarity query uses the left side's body only).

Every range is half-open and indexes UTF-8 bytes in the exact draft passed to
Bob. `marker_at` and ranges are splice anchors for that draft only; clients
must discard them after an edit.

For task-list items, `route_range` points to the shared route token on the
list header, while `marker_at` points to the owning bullet's task line. Those
items get a `discard_range` for their bullet block even when it has nested
lines; if the list has one bullet, that range also includes the header. A
`note` action is omitted for list items because changing the shared header
would change the route for every bullet. The parser rechecks list-aware
anchors before offering an action.

A match row contains `key`, `band`, clean `title`, `matched_ranges`, `kind`,
`status_symbol`, `status_name`, `status_type`, nullable `closed`, `route`,
`locator`, `note_path`, `target`, `line`, `ref`, nullable `block_id`,
`requires_block_id`, `block_id_suggestions`, `actions`, and `default_action`.
`matched_ranges` are half-open `[start, end]` UTF-8 byte pairs in `title`.
`closed` is `null` for an open task or `{ "status": "done" | "canceled", "date": "YYYY-MM-DD",
"days_ago": N }`. An optional `closed_at` (`YYYY-MM-DDTHH:MM`) sits beside it
when the task line carries a valid close minute
([Task minutes](task-instants.md#json)). `kind` is `task`, `project`, or `reading`. `key` is the
stable note-path-and-block-ID identity, or a digest for an ID-less task.
`target` and `line` can be passed to Obsidian's task Go To URL; `ref` is the
stale-safe task reference.

<a id="related-marks"></a>

An open task row with an active agent or armed `#agent` request adds `marks`
containing its [agent mark](task-link-marks.md#capture-panel) (the same shape
and rules as [agenda rows](#agenda-marks)). `marks` is omitted when empty, on
closed matches, and on record rows. Both draft mode and `--query` include it,
and `title` already leaves out line-borne agent links.

Rows with block IDs include Bob-authored `replacements` for `relation_to`,
`parent`, `dependency`, and `blocked_task`. ID-less rows omit `replacements`,
set `requires_block_id: true`, and include `route`, `note_path`, `ref`, and
suggested IDs; the existing `capture-task-id` flow supplies replacements
after the user chooses or enters an ID.

Record rows carry `scope: "record"` with `record_type`, `stem`, a `status`
display, and up to two `fields` displays (`{key, label, value}`), plus a
Bob-authored `add_to` rewrite (`{start, end, replacement}`) equal to the
`record_exists` fix. Their `kind` is `"record"`, `route` and `locator` are the
record folder, `key` and `note_path` are the vault-relative note path,
`target` is the absolute path, `line` is `1`, and `task_ref` is empty. They
omit `replacements`, `requires_block_id`, and `block_id_suggestions`.

`actions` contains only edits that Bob verified by applying the replacement
to a copy of the draft and parsing it again. Open rows may offer `relate`,
`note`, `needs`, and `blocks`, plus `open` and `discard` when their anchors
allow those actions. Closed rows offer only `open` and `discard`. Record rows
offer `add_to`, `open`, and `discard`. The default
is `discard` for an exact title, `note` for a possible duplicate, `relate`
for a similar or held row, and `open` for a non-exact closed duplicate;
record rows default to `add_to` for a possible duplicate and `open` otherwise
(`same_title` still discards).
Return remains the capture submit action; these are explicit draft edits and
never create a link by themselves.

```bash
bob capture-related -b ~/bob -f json -- 'Install new UPS battery @dev'
bob capture-related --query 'Install UPS battery' --format json
```

The first command emits draft item anchors and actions but no score. The
second uses the evaluation harness and adds a score to each match. Human
draft output groups matches by item and shows their status, highlighted title,
band, and locator. It omits empty bands entirely; there is no “no duplicates”
row. Unreadable candidate notes appear as bounded `warnings` while other
matches remain available. Usage errors exit nonzero and JSON errors use the
usual `{"ok": false, "error": "…"}` envelope.

## `bob capture-rewrite`

```bash
bob capture-rewrite [-c|--cursor N [-C|--expand-clip]] [-f|--format human|json] [--] [TEXT]...
```

Applies the capture grammar's automatic draft rewrites -- the
task-tag colon insertion, block-ID separator toggle, relation-label pipe attach,
sigil aliases, global destination collapse, relation direction toggle,
requirement marker expansion, drawer marker expansion, and bare `@@` absorption
-- and reports the
resulting edits, cursor, and a human summary. It takes no `--bob-dir`. Without
`--expand-clip` it is read-only, and rewrites are lexical
except for bounded route-policy reads.
When the byte before `--cursor` is `/` at a first-level bullet start
(`- /`), it reads notebook route frontmatter from the configured vault
(`BOB_DIR`) to decide whether `- /` becomes `- #`. When the byte before
`--cursor` is `/` or `#` glued to a single-`@` route (`@eat/`), it reads
that one album head to decide whether `/` stays literal. When the cursor
follows the space in a dash-bullet `- [ ` start, it reads notebook route
metadata and, when the draft contains a record route, record route metadata
so the shared resolver can decide whether that checkbox is a requirement.
When the cursor ends a lone-star bullet body (`- *`, or `- **` with the
caret between the pair), it reads the same route metadata so the shared
editor parser can decide whether that position admits a drawer container.
When the byte before `--cursor` is `,` or `+` and the draft has a record
route (`@album/stem`), it reads that album's head so a comma on record-note
text aliases `+` as `record_ref` and a typed `+` teaches the `record_ref`
tip. When an exact `%sa` ends at `--cursor` where the marker could expand, it
reads the config and the notes the draft's routes name, exactly as the
`capture-complete` menu does. Every other rewrite never opens the vault, never
reads the
URL routing config, and never touches the filesystem. Only `--expand-clip`, which
does nothing else, reads the clipboard. `bob capture-parse` reads that config unless
`--no-ref` is set; see [above](#bob-capture-parse).
If `TEXT` is omitted and stdin is piped, it reads the complete piped stdin
stream. Missing `TEXT`, invalid options, or a cursor outside `TEXT` or
inside a UTF-8 character return exit 2. Other draft text succeeds, with
`changed: false` when nothing needed to change. Exact-name `#"…"` literals
are never rewritten: they keep their quotes and spelling byte-for-byte.

Template drafts are never rewritten: `capture-rewrite` returns
`changed: false`, with no rule or edits, so it cannot absorb `@@` or toggle a
template marker.

**Requirement marker expansion.** With `--cursor`, the space in an authored
dash-bullet start `- [ ` is replaced with ` ] ` only when probing the result
through the shared editor parser produces the matching `req_marker` span.
This makes the capture resolver authoritative for task, requirement-chain,
notebook, record, drawer, and depth eligibility. The returned draft contains
`- [ ] `, the cursor lands after its trailing space, and the rule is
`expand_req_marker`. The rewrite is one edit over the typed space. It does not
run on pasted text, templates, `bob capture`, or `bob capture-parse`.

Editor clients handle the next keys locally: when `]` and then a space
overtype the inserted marker, absorb those keystrokes instead of inserting
duplicates. Backspace with the cursor immediately after `[ ] ` deletes the
whole four-byte marker in one edit, whether it was produced by this rewrite or
was already present. For example, a marker span over `[ ] ` lets a client make
Backspace leave the original `- ` bullet prefix intact.

**Drawer marker expansion.** With `--cursor`, a lone star ending a
first-level bullet body (`- *`) is expanded into the incomplete `****`
drawer-marker state only when probing the draft -- that line as
`- **Drawer Probe**` plus a nested note -- through the shared editor parser
produces the matching `drawer_bullet` span. This makes the editor parser
authoritative for every eligible creation family (new and note-less existing
tasks, project-note sections, notebook seeds, record groups) while route-only
notebook lists, nested notes, plain bullets, checkboxes, mid-line stars
(multiplication, emphasis, the `*task` blocking sigil), and structural
ineligibility stay literal. A closing star already supplied by editor
auto-pairing (`- **` with the caret between the stars) expands the same way.
The returned draft contains `- ****`, the cursor lands parked between the
pairs (`**|**`), and the rule is `expand_drawer_marker`. The rewrite is one
insert edit at the caret. It does not run on pasted text, templates,
`bob capture`, or `bob capture-parse`.

Editor clients handle the next keys locally: a typed `*` that overtypes the
inserted pair is absorbed instead of inserting a duplicate. Backspace
immediately after the expansion deletes all four marker bytes as one edit,
whether or not this rewrite created them. For example, a `drawer_marker`
span pair over `****` with an `interactive_placeholder` between them lets a
client keep Backspace leaving the original `- ` bullet prefix intact. The two
`drawer_marker` spans cover the opening and closing `**`; the `drawer_bullet`
span covers the title bytes only.

**Block-ID separator toggle.** Typing `^` immediately after a complete
plain `@route:id` or `@route+id`, `:` after `@route^id` or `@route+id`, or `+`
after `@route:id` or `@route^id` consumes that character and switches the
separator. A plain `@route+block-id` can switch back to `@route:id` with `:`
or to `@route^block-id` with `^`. A glued `.` toggles between `:` and `^`:
`@route:id.` becomes `@route^id`, and `@route^id.` becomes `@route:id`. After
`@route+id`, a glued `.` acts like `^` (`Do work @foo+bar.` becomes
`Do work @foo^bar`, and a second `.` gives `@foo:bar`); in a `>` transfer slot
it stays literal. For example,
`Create sase-gallery! @sase:sase-gallery.` becomes
`Create sase-gallery! @sase^sase-gallery`. On a `>` transfer line, `+` after
`@route:id` or `@route^id` in a source or destination slot switches to
`@route+id` (`@inbox:bench+ > @db` becomes `@inbox+bench > @db`, and
`@a+x > @c:tid+` becomes `@a+x > @c+tid`); `:` or `^` after a transfer
`+id` stays literal, since it would break the transfer. In a `<` source
slot, `+` after `@route:id` or `@route^id` switches to
`@route+id` exactly as on a `>` line; see
[Merging tasks into a new task with `<`](#merging-tasks-into-a-new-task-with).
A glued `,` after `@route:id` or `@route^id` switches to `@route+id` just like
`+`, including `>` transfer and `<` source slots. For example,
`Create sase-gallery! @sase:sase-gallery,` becomes
`Create sase-gallery! @sase+sase-gallery`. After `@route+id`, `,` still
inserts ` +` for the next parent pick, and after a seal it stays literal.
A sealed
project-note marker toggles
between its two forms instead: `:` typed right after `@route^block-id@` gives
`@route:block-id@` (create becomes offer), and `^` after `@route:block-id@`
gives `@route^block-id@`. The same separator, or `+`, after a seal stays
literal; a glued `.` toggles between the two sealed forms. Nothing toggles
once a `#name` follows the seal: `@route:id@.` becomes `@route^id@`, and
`@route^id@.` becomes `@route:id@`. `--cursor` is
required: only the token ending at
that caret is examined, so the command never searches the draft for a toggle.
The new key must sit against the ID with no intervening whitespace and must
end the token (end of input or a following whitespace boundary). Inserting it
inside an ID does not toggle a prefix.

```text
Do work @file:id^
```

becomes `Do work @file^id`, with the cursor placed just past the unchanged
ID. Typing `+` after `@file:id` or `@file^id` gives `@file+id`; typing `:` or
`^` after that plus form switches to `@file:id` or `@file^id`. For example:

```bash
bob capture-rewrite -c 17 -f json -- 'Do work @file:id+'
bob capture-rewrite -c 17 -f json -- 'Do work @file^id+'
```

In Bob Mac Capture, Undo immediately after a successful `@route:id+`,
`@route^id+`, or glued-dot / glued-comma rewrite restores the literal post-key draft. Solo markers,
leading markers, a trailing marker before later body text, a trailing marker
on an authored child line, and one item in a blank-line batch are eligible
wherever the shared grammar already recognizes that token as the item's
destination. A token that, once switched, becomes a member of a `@route+id`
target run is also eligible: `@work+a @dev:b+` becomes `@work+a @dev+b`,
`note @work:a+ @dev+b` becomes `note @work+a @dev+b`, and `@work:a+ @dev+b`
becomes `@work+a @dev+b`. Route and ID spelling, surrounding whitespace, CRLF,
schedule/priority/dependency markers, and other items stay byte-for-byte.
Suffixes already inside the marker (`#name`, `=...`), `@@`, `@!`, standalone
`^route:id`, `&note:id`, `!note:id`, incomplete or malformed markers,
same-separator repeats, `+` after a sealed `@route^id@` / `@route:id@` marker,
and marker-looking prose the contextual parser does not select are left
unchanged. On task-list and project-note task bullets, typing the opposite
sigil immediately after a complete ID switches `:id` to `^id` or `^id` to
`:id`; a glued `.` toggles between those two forms and consumes the trigger.
The shared task-bullet parser validates the
candidate, including IDs on nested lines.
This is an editor assist: `bob capture` and `bob capture-parse` keep the
literal `@file:id+` text.

**Task-tag colon insertion.** With `--cursor`, typing lowercase `o`
immediately after `%` inserts `:` where the bare `%o` opens the TAGS menu, so
`Review %o` becomes `Review %o:` with the caret after the colon, the TAGS menu
open, no selection, and no trailing space; typing `h` next gives
`Review %o:hide`. The backslash alias still supplies the `%`, so typing
`Review \oh` reaches `Review %o:hide` the same way. The bare token must end at
`--cursor` and Bob's completion grammar must prove the TAGS menu there; a caret
inside `%o:hide` keeps its longer replacement, so no second colon is inserted.
Escaped `\%o`, glued `50%o`, mid-line `Buy %o milk`, `%O`, `%off`, existing
suffixes, protected code spans, wikilinks, quoted names, fenced code, record
field values, and template drafts stay literal. The rule is
`insert_task_tag_colon`, carries no alias object or tip, and runs before the
sigil aliases below. `bob capture` and `bob capture-parse` keep the literal
text. For example:

```bash
bob capture-rewrite --cursor 9 --format json -- 'Review %o'
```

returns `changed: true`, `rule: "insert_task_tag_colon"`, one zero-width edit
`[9,9)` inserting `:`, the caret at 10, and the text `Review %o:`. Without
`--cursor` the rule is skipped rather than searching the draft.

**SASE recipe marker expansion.** With `--cursor`, typing lowercase `a`
immediately after `%s` replaces `%sa` with an indented recipe line directly
beneath an eligible task's first line (using the draft's line ending and two
spaces more than the first line's indentation), so
`Fix @work:demo %o:agent %sa` becomes
`Fix @work:demo %o:agent \n  %sase: ` with the caret after the space. A single
trailing separator space is reused (the replacement drops its own trailing
space and the caret advances over the existing one). Typed alone on a line
beneath the task, `%sa` expands in place and adds only the missing indentation;
typed as a whole child bullet (`- %sa`), the edit covers the bullet's
indentation, bullet prefix, and `%sa` so the bullet becomes the recipe line (a
first-level bullet of an `@route` task list is never stripped). `%s` and
`%s3` stay Schedule; `%SA`, `%salt`, `%sas`, mid-token carets, following
text, templates, protected code, and a second recipe or child fence stay
literal. So does a line whose target is unfinished (`@work+`, a bare `@`) or
whose route holds no recipe (a notebook, a record). `%sa` expands exactly where
`capture-complete` offers the `%sase:` row, from the same config and the same
notes the draft's routes name.
The rule is `expand_sase_directive`, carries no alias object or tip,
and runs before the other typing assists. `bob capture` and
`bob capture-parse` keep the literal text. For example:

```bash
bob capture-rewrite --cursor 27 --format json -- 'Fix @work:demo %o:agent %sa'
```

returns `changed: true`, `rule: "expand_sase_directive"`, one edit
`[24,27)` replacing `%sa` with `\n  %sase: `, the caret at 34, and the text
`Fix @work:demo %o:agent \n  %sase: `. Without `--cursor` the rule is skipped
rather than searching the draft. With two or more `agents.machines`, the rule
replaces `%sa` with `\n  %sase:` (or missing indentation plus `%sase:` on a
later line) and leaves the caret at the colon, in the
[MACHINE menu](#machine-menu). With capacity pacing on, the reply can add
[`fill`](#machine-fill), a second edit that writes `auto` there. `text`,
`edits`, and `cursor` never include it.

**SASE recipe separator.** With `--cursor` and two or more `agents.machines`,
typing `#`, `%`, `+`, or `{` right after `%sase:` inserts one space before it:
`Fix sink %sase:#` becomes `Fix sink %sase: #`, which keeps the default
machine. The recipe bytes stay as typed. The rule is `space_sase_recipe`.
Without a choice of machines the glued form is left alone.

**Clip expansion.** With `--cursor` and `-C/--expand-clip`, a whole `%c*`,
`%c<N>*`, `%c!*`, or `%c<N>!*` that ends at the cursor reads the clipboard once
and becomes bullets or a saved clip, as
[Expand a clip while you type](#expand-a-clip-while-you-type) describes. The rule
is `expand_clip`. It returns one edit and a `summary`, and the cursor lands after
the last bullet or the saved clip's name:

```bash
bob capture-rewrite -C -c 15 -f json -- 'Fix it @dev %c*'
```

```json
{
  "ok": true,
  "schema_version": 1,
  "input": "Fix it @dev %c*",
  "text": "Fix it @dev\n- copied line",
  "changed": true,
  "cursor": 25,
  "rule": "expand_clip",
  "edits": [
    { "range": { "start": 11, "end": 15 }, "replacement": "\n- copied line" }
  ],
  "summary": "Added 1 bullet from the clipboard"
}
```

This mode applies no other rewrite, and no other mode expands a star. Pass `-C`
only when the user types the star or picks a menu row whose
[`continuation.rewrite`](#bob-capture-complete) is true. Never pass it for pasted
text or on every keystroke, because it reads the clipboard and can save a clip.

An escaped star (`\%c*`), a mid-line one, and one in code, a recipe, or a record
field value are text, so the reply is an ordinary `changed: false`. When a star
can't be expanded, the reply also has a `notice_code`, and `notices` say what
happened and what to do. The draft is unchanged and nothing is saved:

| `notice_code` | Meaning |
| --- | --- |
| `clipboard_empty` | The clipboard holds no text |
| `clipboard_unavailable` | The clipboard command failed or took too long |
| `clipboard_history_…` | A counted read failed; see the [history codes](#clipboard) |
| `clip_unusable`, `attachment_too_large` | Bob can't file the value, such as a copied path that no longer exists |
| `clip_not_saved` | The saved clip couldn't be written |
| `clip_not_placed` | A saved clip wouldn't land where `%c` would |
| `clip_in_open_text` | The star follows an unclosed `[[` or `` ` `` |
| Any other code | `%c` is refused there with the same code, and nothing was read |

**Sigil alias.** With `--cursor`, typing `.` immediately after `@route`
becomes `^`, and typing `;` there becomes `:` when the candidate opens the
same Block ID picker as the real sigil. A `.` glued to a complete
`@route:id`, `@route^id`, or `@route+id` marker switches its separator as described above;
`@errands.` still becomes `@errands^`. A whole-item `;` becomes `:` when
the candidate opens the Task Link picker. A `- .` or `- ;` first-level bullet
in a sealed project-note item becomes `- ^` or `- :` where the Move picker
would open, and `- ^.` becomes `- ^^`. A `;` typed right after an edge `%o`
becomes `:` where the swapped `%o:` opens the TAGS menu at the token's end
(alias id `task_tag_colon`, `where` `right after %o`): `Buy milk %o;` becomes
`Buy milk %o:`. A later `;` in the token (`%o:ag;`), an escaped `\%o;`, and
a glued `50%o;` stay literal; `bob capture` refuses a typed `%o;agent` with a
rewrite to `%o:agent`. Typing `.` after a space or tab that
follows body text becomes `@` wherever a bare `@` would open route completion
and the item is not already routed. At an empty item start, `.` becomes `@`
where the swapped `@` opens route completion; the same guard covers the blank
draft, later blank-line items, and spaces or tabs after the caret. Other later
lines of the same item stay literal. Bullet-body starts stay literal except
for the first-level Work Log star alias below; checkbox starts, glued words,
unclosed backtick spans, wikilinks, and positions with no route field stay
literal. For example, `Buy milk .` becomes
`Buy milk @`, while `@errands.` still becomes
`@errands^` as the first `.` rule. Once the item already owns a route marker,
or is a task-list bullet that its header routes, a spaced `.` tries `&` first
and falls back to `@` only where `&` cannot open; otherwise a spaced `.` that
does not become `@` becomes `&` wherever a
bare `&` would open the Depends On picker. A spaced `;` that does not become
`:` becomes `*` wherever a bare `*` would open the Blocks picker; both follow
the same literal positions. For example, `@home .` becomes `@home &`,
`Buy milk @foo:bar .` becomes `Buy milk @foo:bar &`, and `Buy milk ;`
becomes `Buy milk *`. `@@route` declarations and transfer/merge-in slots
keep their current route behavior. Typing `/` becomes `#` wherever bob's completion grammar would open a
`#` menu: task type, section, notebook section bullet, drawer and drawer
bullet, Pomodoro name, named-start and past-session name, split type, merge
destination, and wikilink heading. At an empty item start it becomes `#`
wherever the swapped `#` opens the task-type menu. A space or tab immediately
after the caret may be followed by existing title text; `/ stranded` becomes
`# stranded`, preserving the suffix. The start of a continuation line, a slash
glued to following text (`/usr`, `/#fix`), a doubled slash, or a position where
`#` would not open a menu stays literal. A slash glued to a single-`@` album
route stays literal (`@eat/` keeps the record route). A mid-line `/` on
record note text stays literal, because no `#` menu worth aliasing opens
there any more; a first-level `- /` keeps today's behavior until record
sections land. A slash in a field
(the `=/` split, wikilink note paths, section and Pomodoro names) also
stays literal. The notebook-section and album-route checks are the same two
bounded vault reads described above.

A typed slash and a typed `#` converge on the same menu. For a typed
`- #` in a notebook body the typing tip proves the slash alias after the
same notebook check; for a typed `@eat#` after an album route it stays silent.
For example, `Buy milk /` becomes `Buy milk #` and
`@cash+goog-exit/` becomes `@cash+goog-exit#`, while `=/` stays a split.

Typing `.` never becomes `#`. At an empty item start,
`.` becomes `@` wherever the swapped `@` opens route completion; spaces or
tabs may follow the caret. That alias reports lesson id `route_item_start`
with `key: "."`. In the editor, Undo or a fast second `.` restores the dot.
Typing `\` becomes
`%` wherever a bare `%` would open the directive menu: at either edge of an
item line, with only other markers between it and that edge. That includes an
empty item start and an empty continuation line. Glued to a word (`\word`,
`\#fix`), doubled after another backslash, or anywhere the swapped `%` would
not open that menu stays literal. For example, `Buy milk \` becomes
`Buy milk %`, and a lone `\` becomes `%`.

At an empty item start, `/` reports lesson id `hash_item_start` with
`key: "/"`, and `\` reports `directive_menu`, both `at an item start`. In the
editor, Undo restores the typed key. A second `/` or `\` at any speed leaves
one literal key, so `\\#fix` types `\#fix`. Space or Escape on the still-empty
menu restores the key that opened it.
Typing `,` wherever the Parent Task picker would open aliases `+`, including
as a whole item, after a space, or after `@route`; after a complete
`@route+id` target it inserts ` +` and opens the next parent picker. A `,`
glued to a complete `@route:id` / `@route^id` switches the separator instead.
For example, `@cash,` becomes `@cash+`, `Buy milk ,` becomes `Buy milk +`, and
`@cash+goog-exit,` becomes `@cash+goog-exit +`. Bob's completion grammar
decides eligibility, so commas in prose and other picker contexts stay
literal. The caret stays just past the inserted sigil or plus. On record note
text `,` never yields `parent_task`: after whitespace it becomes `+` with the
`record_ref` alias id (`on a record note`) where the record probe claims
`record_ref` at the swapped position. Glued commas (`hello,`, `+stem,`) stay
literal, `@album,` is unchanged, the `record_ref` list carries no `,`
continuation alias. Bob sends alias id `record_ref` with the phrase "on a
record note", and Bob Mac Capture shows that tip on the completion list.

Typing `-` or `.` inside an `x=` past token aliases `~` where the swapped text
opens the `pomodoro_past_segment` picker: `x=-` becomes `x=~`, `x=2-`
becomes `x=2~`, `x=fix-` becomes `x=fix~`, `x=build1.` becomes `x=build1~`,
and `x=~-` becomes `x=~~` (`x=2~-` becomes `x=2~~`, `x=~.` becomes `x=~~`).
It never fires for a `-` or `.` extending a plain `#name` (where `-` and `.` are
name content), after an index (`~2-`), after `!`, after the second `=`, in chain
tokens, or in prose. This is an editor assist:
`bob capture` and `bob capture-parse` keep the literal text. Feeding the
result back through the command is a no-op.

Typing a lowercase `x` or `s` that ends a close selection aliases `!`
(complete) or `*` (park). The three slots are a whole-item or lead-chain
close (`xx` → `x!`, `+2 xs` → `+2 x*`), the close part after a past
token's second `=` (`x=1=s` → `x=1=*`), and a link-close suffix
(`@r:id=xx` → `@r:id=x!`). Competing park-all and complete-all wildcards
are a viable prefix (`x!s` → `x!*`). Only lowercase letters fire, and
only with `--cursor`. The alias stays off after inline Work Log text
(`x log xs`), on child bullets (`x` then `- xs`), in past `E` names
(`x=1s`), after a dangling `,` or `@`, and in prose. This is an editor
assist only: `bob capture` and `bob capture-parse` keep the letters.

Typing `.` as the first token of a first-level Work Log bullet under a close
that takes Work Log bullets (`x` or `x=`) becomes `*` wherever bob's parser
reads a bare `*` there as a star head: `x\n- .` becomes `x\n- *`, and
`x=read2=!\n- .` becomes `x=read2=!\n- *`. It also fires right after the close on its own
line (`x .` → `x *`, `x= .` → `x= *`) where bob reads a bare `*` as a Work Log star;
`x wired .`, `x 2 .`, `x0 .`, `X .`, `Buy milk .` (still `@`), `x .gitignore`, `x=.`, and link-form closes stay literal.
Nested details, glued text,
checkbox bullets, and link-form closes stay literal. Use Undo or Mac Capture's
fast `..` escape to enter a literal leading dot. This is an editor assist
only: `bob capture` and `bob capture-parse` keep the literal text.

Typing `=` after a space or tab aliases `~` only where a bare `~` would open
the Links To relation picker. It stays literal at a line or bullet-body start,
glued to a word, inside an unclosed backtick span, or inside a wikilink. For
example, `Fix it =` becomes `Fix it ~`, while `Fix it -` stays literal. On
record note text `=` never aliases `~`.

Typing `=` after a bare `~` flips it to `~~` (Linked From), and `~~=` flips it
back to `~` only where the result opens an empty Links To target. The past-session
`-` and `.` aliases remain inside `x=` tokens: `x=2-` still becomes `x=2~` and
`x=build1.` becomes `x=build1~`, while `x=~~=` stays literal.

**Global destination collapse.** With `--cursor`, typing `#`, `/`, `^`, `.`, `+`, or `,` glued to a complete `@@route` collapses it to `@route#`, `@route^`, or `@route+` (`/` becomes `#`, `.` becomes `^`, `,` becomes `+`). The route must satisfy the route grammar, the trigger must sit at the cursor with a complete token boundary after it, and the collapsed form keeps the draft's other bytes. Bare `@@`, spaced triggers, invalid routes, already-suffixed globals, escaped or quoted prose and code, and triggers earlier than the caret stay literal. Its rule value is `collapse_global_destination`, it carries no alias object or tip, and it runs ahead of the sigil aliases above. `bob capture` and `bob capture-parse` keep the literal text.

**Relation direction toggle.** With `--cursor`, typing `~` or `=` immediately
after a complete `~note:id` or `~~note:id` flips the direction and consumes the
trigger. After a labelled relation, only `~` flips because `=` is valid label
text. The relation and trigger must be glued, and Bob's completion grammar must
recognize a complete target or label at the caret; spaced keys, protected or
escaped tokens, incomplete and invalid relations, or text glued after the caret
stay unchanged. The rewrite preserves the target and any label, including the
`||` one-off marker, and leaves the cursor just past the flipped token. Its rule
value is `toggle_relation_direction`. `bob capture` and `bob capture-parse`
keep typed relation text literal.

**Relation-label pipe attach.** Typing `|` after whitespace that follows a
relation token deletes that whitespace so the pipe glues to the token.
`--cursor` is required: only the `|` token ending at that caret is examined,
so the command never searches the draft for a pipe. The run before the pipe
must be spaces or tabs (never a newline) with a non-whitespace byte on the
same physical line before it, and the glued draft must be a place where
bob's completion grammar would open a `relation_label` field, so prose
pipes, mid-line relations, already-labelled tokens, partial targets,
escapes, and newlines are left unchanged.

```text
Fix trip ~work:foo |
```

becomes `Fix trip ~work:foo|`, with the cursor placed just past the glued
`|`. The same gesture works for `~~` targets, quoted notes such as
`~"My Note":target`, leading runs, and tokens before later body text. This
is an editor assist: `bob capture` and `bob capture-parse` keep the literal
` |` text. Feeding the result back through the command is a no-op,
because no whitespace is left before the `|`.

Typing a bare `@@` inside an item that already carries a local destination
marker moves that marker onto the `@@` and deletes it, so the item ends up
declaring its own existing destination instead of shadowing it:

```text
Buy milk @dev @@
```

becomes `Buy milk @@dev`, with the cursor placed just past the rewritten
token. The absorbed marker can be on any of the item's lines, not only the
one the `@@` was typed on:

```text
Buy milk @dev
- more detail @@
```

becomes `Buy milk\n- more detail @@dev`. When the item has no local marker
of its own but the draft already carries exactly one other `@@` declaration,
that declaration's payload moves onto the bare token instead:

```text
@@foo
Buy milk @@
```

becomes `Buy milk @@foo`, and the now-empty declaration-only line is
deleted, terminator included. Either way, every *other* `@@` declaration
token still left in the draft is also deleted, so a rewritten draft never
ends up with more than one declaration. Deleting a token also consumes one
adjacent whitespace run so no double space is left behind, and deleting a
line's only token deletes the whole physical line.

**Which bare `@@` claims the rewrite:** the one containing or ending at
`--cursor`, when a cursor is given; otherwise the last bare `@@` in source
order. A rewrite is idempotent: running it again on its own output is a
no-op, because the claiming token is no longer bare.

An item's single local marker that cannot be expressed as a declaration --
`@route#Section`, `@route+block-id` as an existing task destination,
`@route+block-id#section`, `@route^block-id`, `@route:block-id`,
`@route^block-id@` as a project note, `@route+block-id!` as a task toggle,
a solo `@route:block-id…` / `^route:block-id…`
Pomodoro link, a `x[<N>][!<M>]` Pomodoro close (`pomodoro_close` is non-absorbable and
close items are never rewritten), or a `%n`
-- is left untouched; the result reports `changed: false` plus a
`notices` entry naming the marker and why, e.g.
`@@ cannot take a section: leave @notes#Ideas on this item, or delete it and declare @@notes`.
For an existing task destination the notice is
`@@ cannot take an existing task destination: leave @cash+goog-exit on this item, or delete it and declare @@cash`,
for a project note it is
`@@ cannot take a project note: leave @cash^goog-exit@ on this item, or delete it`,
and for a Pomodoro link it is
`@@ cannot take a Pomodoro link: leave ^sase:deep-fix on this item, or delete it`.
`^` items are never rewritten. A `>` transfer line never absorbs either:
a bare `@@` on the line is left untouched with an
`@@ cannot take a capture transfer: leave @db on this item, or delete it`
notice naming the destination. An item with more than one local marker is also left untouched, with no
notice, because `bob capture-parse` already reports that duplicate as a
`duplicate_capture_marker` diagnostic. The one exception is a `@route+id`
target run: its members share one route slot, so the run gets the existing
non-absorbable-marker notice instead of staying silent.

Absorption is an editor typing assist, not a grammar rule: `bob capture`
still executes exactly the text it is given, so a bare `@@` there is still
an incomplete declaration and still fails. Run `bob capture-rewrite` first
and feed its `text` back through `bob capture` (or into the draft the user
is editing) to apply the assist.

JSON output is a single versioned object:

```json
{
  "ok": true,
  "schema_version": 1,
  "input": "Buy milk @dev @@",
  "text": "Buy milk @@dev",
  "changed": true,
  "cursor": 14,
  "rule": "absorb_local_marker",
  "edits": [
    { "range": { "start": 9, "end": 14 }, "replacement": "" },
    { "range": { "start": 14, "end": 16 }, "replacement": "@@dev" }
  ],
  "summary": "Moved @dev into @@dev",
  "notices": []
}
```

`rule` is `insert_task_tag_colon`, `switch_block_id_separator`,
`attach_relation_label`, `toggle_relation_direction`, `expand_req_marker`,
`expand_clip`, `expand_sigil_alias`, `collapse_global_destination`, `absorb_local_marker`, or
`absorb_declaration`,
omitted when nothing changed. `cursor` is present only when `--cursor` was
supplied and is mapped through every edit. The task-tag colon insertion lands
one byte past the typed `o` (UTF-8 byte offsets; `Review %o` at cursor 9 lands
at 10 with one zero-width `[9,9)` edit inserting `:`), opening TAGS with no
selection and no trailing space. Separator toggles land
just past the unchanged ID, sigil aliases keep the caret just past the sigil,
pipe attaches land just past the glued `|`, and
relation direction toggles land just past the flipped relation, requirement
marker expansion lands just after `[ ] `, and absorption lands just past the
rewritten `@@<payload>` token.
`edits` index `input`, are sorted by `start`, never overlap, and applying
them left-to-right yields `text`; `text` always equals `input` when
`changed` is `false`. `summary` is omitted when nothing changed; `notices`
is omitted when empty, and `notice_code` appears only when a `%c*` could not be
expanded. Human output prints a header naming the rule, the
before/after draft, the summary, and any notices; when nothing changed it
prints a dim `no rewrite` line plus the notices, then one dim
`tip  next time . → @ after a word` line when a typing tip is proved.

**Typing tips.** Two additive fields keep `schema_version` at `1`. `alias`
appears on every `rule: "expand_sigil_alias"` response and names the forward
alias that fired: `"alias": { "id": "route_after_text", "key": ".", "sigil": "@" }`.
`sigil_alias_tip` appears on every response that has `--cursor` and
`changed: false`: an object when bob proves that an unshifted key would have
typed the sigil that ends at the caret, and an explicit `null` otherwise. It is
absent without `--cursor` or when `changed` is `true`, so the `null` doubles as
the capability marker: an older bob omits the key entirely.

```bash
bob capture-rewrite --cursor 10 --format json -- 'Buy milk @'
```

```json
{
  "ok": true,
  "schema_version": 1,
  "input": "Buy milk @",
  "text": "Buy milk @",
  "changed": false,
  "cursor": 10,
  "edits": [],
  "sigil_alias_tip": {
    "id": "route_after_text",
    "sigil": "@",
    "keys": ["."],
    "range": { "start": 9, "end": 10 },
    "where": "after a word"
  }
}
```

bob proves a tip by running the forward rewrite, never by a table. For the
sigil `@ # % ^ : + ~ & *` at the caret, it swaps each candidate key (`.`
for `@`, `/` for `#`, `\` for `%`, `.` for `^`, `;` for `:`, `,`
for `+`, `=` for `~`, `.` for `&`, `;` for `*`) in for that byte and runs the
whole rewrite pipeline; a key is kept only when the result is an
`expand_sigil_alias` that yields exactly the original draft with the caret
unchanged and a tipped alias id. `range` is the UTF-8 byte range of the typed
sigil, `keys` lists the kept keys in bob's preference order for the first
proved id, and `where` is a short true phrase (`after a word`,
`right after a route`, `at an item start`, `on a move bullet`, `once routed`,
`right after %o`) that bob omits when none applies. Template drafts never tip.
The tipped ids are `route_after_text`, `route_item_start`, `hash_menu`,
`hash_item_start`, `directive_menu`, `block_id_after_route`,
`link_after_route`, `task_link_item`, `move_bullet_caret`,
`move_bullet_colon`, `task_tag_colon`, `parent_task`, `relation`,
`dependency`, and `blocked_task`. The other forward aliases still
carry an `alias` id (`relation_flip`, `move_choice`, `next_parent`,
`past_segment`, `close_complete`, `close_park`) but are never taught. `/`
types `#` where a `#` menu opens, `\` types `%` where the directive menu opens,
and `.` types `@` after body text; all three also work at an empty item start.

## Task picker scope

Eligible Bob task pickers open on **Open** tasks and switch to **Closed**
history only when the user toggles: `⌘X` in Mac Capture and Obsidian on
macOS, `Ctrl+X` in Obsidian elsewhere. The matching `bob capture-complete`
flags are `-O` / `--open-first` for Open and `-C` / `--closed-tasks` for
Closed. Typing, backspace, and a zero-match Open list never merge history.
The two flags are mutually exclusive. Without either flag,
`bob capture-complete` keeps today's mixed catalog and its JSON bytes.

**Eligible (Open default ⇄ Closed on toggle):** Obsidian Task Card Links to
(`l`) and Linked from (`⇧L`); Obsidian `((` Task Wikilink Modal; Obsidian
`((` prose LINK bands; Mac `Ctrl-F` Go To · Tasks and `⌘D` Duplicate, `((` Draft Task Wikilink,
`~` / `=` Links To, `~~` Linked From; Mac Pull-In reason `((` bands.

**Open-only (no toggle, no silent merge):** Mac `&` and Obsidian Depends on
(`b`); Mac `*`, `:`, `^`, `!`, `+`, `@route+`, Similar tasks; Obsidian
`⇧B` Blocks, Pomodoro `((`, `[[note^^`, and the successor card; Mac Go To ·
Notes keeps its own Show Archive / Show Notes toggle.

**By agent.** Every picker above except Go To · Notes also
[finds a task by its agent](agents.md#find-task), in the scope it shows.

**Partition.** Closed is `!open || in done/`. Open is the rest. The scopes
never overlap and together cover the catalog. An unchecked task inside
`done/` is Closed. Tasks in the current draft (`-D`) are open, so Closed
never lists them.

**Closed order** (`order_closed_for_picker`): fuzzy score descending (typed
query only), then `#hide` last, dated before undated, close date newest
first (`[completion::]` for Done, `[cancelled::]` for Cancelled), same-day
`closed_at` newest first with timed rows before untimed, then `note_path`
and `line`. `-C` rows carry additive `closed` (`YYYY-MM-DD`) and
`closed_at` (`YYYY-MM-DDTHH:MM`); flagless and `-O` omit both.
`relation_from` Closed lists only editable Done and Cancelled tasks in
living notes and omits `done/`, daily notes, and read-only files.

**Lifecycle.** Every fresh trigger starts Open. The toggle is the only
transition. Scope, filter text, and caret survive `~` / `=` flips, Relation
Label, Add Block ID, Esc clearing a non-empty filter, and a Mac reopen chip
on the same token. A new token starts Open. A toggle selects the first
candidate row, never a CURRENT row, and keeps Obsidian `⇥` marks. CURRENT
rows show in both scopes. With highlighted filter text the chord is native
Cut. Key repeat and text composition never toggle.

**Copy.** The scope words are Open and Closed on every surface. Closed rows
you can select stay at full contrast and are never struck through.

| Element | Open | Closed |
| --- | --- | --- |
| Obsidian pill | none | amber `✓ Closed` |
| Mac capsule | `Go To · Tasks` and the other picker names | amber archive box with `Go To · Closed`, `Link to Task · Closed`, `Links To · Closed`, or `Linked From · Closed` |
| Obsidian subtitle | `searching 668 open tasks` | `searching 6,063 closed tasks · newest first` |
| Footer hint | `⌘X show closed` (Obsidian), `⌘X Show Closed` (Mac) | `⌘X show open`, `⌘X Show Open` |
| Prose band header | `LINK · tasks` | `LINK · closed tasks` |
| Row badge | unchanged | `Done Dec 14`, `Cancelled Nov 30`, `Cancelled Oct 3, 2025` for an earlier year, bare `Done` / `Cancelled` when undated, and `Archived` on `done/` rows |

Obsidian shows `Ctrl+X` in place of `⌘X` off macOS. The pill, the capsule,
and each `⌘X` hint are also click targets that keep focus in the filter.

**Acceptance vectors CS1–CS10.** CS1: eligible pickers start Open with no
closed or `done/` candidate rows. CS2: a query whose best fuzzy match is
closed stays Open (or the zero-match state) until the toggle. CS3: a
CURRENT closed link stays in Open and a toggle never lands on CURRENT.
CS4: highlighted filter text Cuts; a collapsed caret toggles. CS5: Obsidian
Links to can mark one open row and one closed row in one batch. CS6: `~` /
`=` in Closed keeps Closed. CS7: Linked From Closed lists editable closed
living-note sources newest first, with no `done/` or daily sources; CLI
dry-run uses an identified id. CS8: `&` / Depends on stay open-only. CS9:
Pull-In and prose `((` bands start Open per token. CS10: empty Closed
filter is newest close first.

**Surface references.**

- Obsidian Links to and Linked from:
  [Linking from the Task Card](reference/plugins/task-relations.md#linking-from-the-task-card),
  the [Task Card keys](reference/plugins/bob-navigation-hotkeys.md#task-card),
  and the LG vectors in [Task relations](task-relations.md).
- Obsidian `((` modal:
  [Linking any task](reference/plugins/block-id-prompt.md#linking-any-task-with).
- Obsidian prose `((` bands:
  [Task links in prompts](reference/plugins/block-id-prompt.md#task-links-in-prompts).
- Mac `Ctrl-F`: [Go To Picker](reference/mac-capture/task-pickers.md#go-to-picker).
- Mac `((`: [Task wikilinks](reference/mac-capture/wikilink-completion.md#task-wikilinks).
- Mac `~` / `~~`: [Relation Picker](reference/mac-capture/relationship-pickers.md#relation-picker).
- Mac Pull-In `((`:
  [Pull-In reason LINK band](reference/mac-capture/wikilink-completion.md#pull-in-reason-link-band).
- CLI: [Going to a task](#going-to-a-task-with),
  [Linking tasks with '~' and '~~'](#linking-tasks), and
  [`bob capture-complete`](#bob-capture-complete).

## `bob capture-complete`

```bash
bob capture-complete --cursor BYTE [-a|--all-tasks] [-A|--archived-notes] [-b|--bob-dir DIR] [-C|--closed-tasks] [-D|--draft-candidates] [-f|--format human|json] [-g|--goto tasks|notes] [-L|--links-only] [-n|--next-missing-field] [-O|--open-first] [-F|--record-field KEY] [-S|--source-note PATH] [-T|--task-links] [--] [TEXT]...
```

In a `<` source slot, `< +` / `< +query` opens the
vault-wide `task_parent` picker in a new merge-in source role and
`< @route+` uses the note-scoped task context; `< @` completes routes.
Rows are mergeable only (open, not `^prj`, not recurring, no open
subtasks), excluding already-typed sources and aliases. ID-less mergeable
rows stay, with `requires_block_id: true` and their `route`, and accepted
rows return `continuation: " +"`; each row carries Bob-authored `detail`
such as `⤵ merge in · 2 notes` or `⤵ merge in · title only`. See
[Merging tasks into a new task with `<`](#merging-tasks-into-a-new-task-with).

Returns cursor-aware completion candidates for in-progress capture `TEXT`. It
shares the phase-grammar tokenizer and `@token` classification with
`bob capture-parse`, so a completion can never disagree with the marker
highlighting derived from that command; it never independently reparses marker
prefixes. Shell completion is another thin client of this service: `TEXT` on
`capture`, `capture-parse`, `capture-rewrite`, and `capture-split` completes
markers through the same extraction (see `docs/completion.md` Capture markers). `--cursor`/`-c` is required and must be a UTF-8 byte offset on a
character boundary within `TEXT`. It is not the same flag as `bob capture -c` /
`--clip`. A missing `TEXT` defaults to an empty draft rather than an error,
since cursor `0` against an empty draft is an ordinary interactive state, not a
mistake. With `-g`/`--goto`, `TEXT` is a plain query instead of a draft; see
[Search the Go To rows with `--goto`](#capture-complete-goto).

The terminal `%z<when>` token opens context `snooze` when the cursor is on
the value after `%z`. Its half-open UTF-8 `replacement` range covers the full
token, and `query` is the typed prefix before the cursor. Each candidate
has `{replacement, label}`: `replacement` is a full-token `%z<HHMM>` literal
with no trailing space, while `label` explains its source (for
example `15:30 · after Yogi interview` or `+1h · 16:00`). Bob reads today's
Events with the Events parser, uses the meeting end rather than its buffer,
then offers valid `+30m`, `+1h`, and `+2h` times, then future active times in
today's `## Snoozed` section. Event ends rank chronologically; duplicate
resolved minutes keep the earliest source label. Prefix filtering preserves
that order. Closed/cancelled Event Tasks, all-day rows, malformed times, and
non-future suggestions are omitted. Missing daily or Events data still leaves
valid relative suggestions. The menu opens a bare `%z` with
`initial_selection: "none"`; typed prefixes omit that field.

For a blank-line-separated batch draft, completion always scopes to the item
and physical line the cursor is on: only that item's first (parent) line
offers a leading marker, matching `bob capture-parse`'s leading-wins
precedence, and a later valid authored line at any depth
only completes its own trailing marker. A cursor sitting on a separator row,
a later line's source indentation, `-`/`*`/`+` bullet marker, or marker
separator is never completable. Orphaned nested lines do not provide
completion.

The service itself decides whether completion applies. An unrecognized
marker, a cursor sitting in plain body text, or a cursor on an `@token` that
is neither a member of the line's `@route+id` target run nor the `@`-fragment
extending that run at its inner edge (right after a leading run, or right
before a trailing run) all return a successful
empty result rather than an error. Every run member completes through its own
route and block ID: `@work+a @de|` completes routes, `@work+a @dev+|`
completes block IDs in `dev`, `@work+a @dev+b#re|` completes drawers of
`dev ^b`, `@work+a @dev:|` completes block IDs through the existing `:` path
(so `+` can rewrite it), `Called Morgan @wo| @dev+b` completes routes, and
`Discuss @de| later` stays empty. A lone leading `@route` fragment with no
body text yet is still completed on the parent line, even though
`bob capture` would leave that exact input literal.

Route completion covers a bare `@`, a still-typing `@fragment`, and the
missing route portion of `@^...`, `@+...`, `@:...`, and `@#...`, plus the route
component of a `@@` or `@@fragment` declaration anywhere in the draft.
Replacement ranges for that declaration exclude both `@` sigils. Parent-task
completion covers `@route+fragment`, including `--all-tasks` missing-ID
candidates. An inherited global route also
becomes the current note for same-note wikilink heading/block completion unless
that item overrides it. Route completion is backed by the same
scan as `bob capture-targets`. A configured `@<digit>` scope still uses that
scan: albums are its record rows, notebooks its notebook rows, prose the
root snapshot notes of type prose or article, and the leaf, root, project,
and area kinds its task-home rows (see [Route scopes](#route-scopes)). The
response stays in context `route` and adds `route_scope`. For a template draft, completion runs against
the masked template: the `%t` token, rows, and placeholders return empty
success, while route, section, Pomodoro-name, dependency, and wikilink pickers
in the template body remain available. Block-ID contexts and replacements that
overlap a placeholder return empty success. `@@` completes only destinations;
it never offers a template candidate. Section completion
covers `@route#prefix`, `@route#"partial`, and a list-header `@route#prefix`
even after bullets are typed below it, backed by the same scan as
`bob capture-sections`. Each row's `replacement` is a selector that resolves
back to that heading: the raw title when it is one unquoted token, else the
hyphen slug (`future-work` for `## Future Work`), else a quoted `"Title"`
with `"` and `\` escaped. Partial quoted queries decode to the inner text
and the replacement range covers the whole literal, opening quote included.
A local record collection's empty `@eat#` query prepends one
`kind: "record_create"` row (`🍽️ New restaurant · eat/`) and expands the
response replacement to the whole `@eat#` token so every row inserts a
complete token (`@eat/ ` or `@eat#Ideas`). Typed heading queries, `@@`
global destinations, transfer/merge lines, and non-record notes omit that
row. See [Guided fields](#guided-fields).

Notebook routes are first-class completion citizens (see [Notebooks](notebooks.md) for the contract). Route rows for notebooks carry a 📓 badge, the breadcrumb as the displayed label, and the summary as detail, with the route and file identity kept separate from presentation. A notebook `@nb#` field lists real H2 sections in document order (never the H1 title, H3s, or fenced headings), plus sections earlier valid items in this draft create. Duplicate headings stay listed as refused rows carrying the `notebook_section_ambiguous` copy. A nonempty query with no exact title or whole-slug match appends one additive `kind: "notebook_section_create"` row (`New section “Title”`); its `replacement` uses the typed query when it creates the advertised title, otherwise the title's slug when that creates the same title, and otherwise the quoted title. A near-miss create always uses the quoted selector, and the advertised title keeps typed capitals. The response replacement keeps exactly one `#` while preserving any `^id` suffix. Block-ID fields on `@nb^` and `@nb#section^` keep `intent: "new"` and add `destination_kind: "notebook"`. Note-scoped `@nb+` lists eligible note bullets (any depth, no checkboxes, headings, fences, or prose) with ID'd rows first, then ID-less rows in document order; each row carries additive `item_kind: "note"` plus the usual route, text, line, section, depth, child count, `ref`, `block_id`, `requires_block_id`, and `block_id_suggestions`. A complete caret-sealed `@parent^id@` item enables the `%n` directive as `New notebook` even with no Pomodoro available.

In a notebook body (a route-only `@nb` list, or a `@parent^id@ %n` item),
a first-level `- #` bullet opens context `notebook_section_bullet` instead
of the drawer menu: `- #`, `- #git`, `- #"API Design"`. Its `replacement`
covers only the selector text after `#` (the `#` stays in the draft), and
every row splices back through the resolver to the section it advertises,
so `capture-parse` and `capture --dry-run` of the spliced draft report the
same section and `section_action`. Rows share one notebook row model with
the glued `@nb#` menu: today's `{replacement, title, level}` plus `kind`
(`notebook_section`), `group` (`notebook`, `draft`, or `new` on the create
row), `line` (1-based disk line), `note_count`, `detail` (`8 notes`,
`1 note`, `empty`, `new` for draft rows, `did you mean Docker?` on a
near-miss create row), `consequence` (`Adds after “…” in ## Git`,
`First note in ## Git`, `Adds to ## Docker, new in this draft`,
`Creates ## Docker at the end of Developer tools`, or
`Seeds ## Keymaps in the new notebook` during `%n`), `creates`, and
`refused` on ambiguous duplicates. A bullet row's `replacement` is the
title-preferring selector (the bare title when it round-trips, else the
quoted exact title); when the shortcut ends its line with no nested bullet
following, each `replacement` gains the `\n  - ` continuation and every row
(including the create row) carries `cursor_after`. Rows order by group
(`notebook`, then `draft`, then the create row); under a typed query each
group ranks exact title-or-slug, then prefix, then substring, with document
order breaking ties. The create row appears only for a nonempty query with
no exact match, stays hidden while the query is a strict prefix of any
listed title or slug, and takes the quoted spelling on a near miss. An
empty query opens with `initial_selection: "none"`; a typed query selects
the first enabled non-create row, except a lone create row is preselected
unless it is a near miss. A bullet under a notebook note (`Text @nb`),
an `@nb+id` fan-out, an `@@nb` item, an `@nb#Section` header, or a nested
line opens no place menu. When the notebook cannot be read the menu returns
no rows and no create row with a bounded warning.

`drawer`, notebook `section`, and `notebook_section_bullet` responses carry
an additive `place_menu` object (`kind`, `title`, `caption`, `groups` with
the `new` group untitled, `new_row_prefix`, `empty_hint`, `results_label`,
`footer_hint`) so clients paint one menu from Bob's copy: `Drawer` /
`On this task` / `Recent` / `＋ New drawer` / `⏎ choose · ⎋ close` for
drawers, and `Section` / `In this notebook` / `Earlier in this draft` /
`Type a section name` for notebook sections, whose caption reads
`📓 <title> · <owner>` (`📓 New notebook · <title> · <owner>` during `%n`).
Older clients ignore it.

Drawer completion
covers `@route+id#prefix` and a bare `@route+id#` once the item has body text,
backed by the same scanner as `bob capture-drawers`; the candidate
`replacement` covers the `#` and the name, as `#slug` when the slug parses
back to that title (`#future-work` for `Future Work`) or a quoted `#"TITLE"`
when it does not (`#"FUTURE WORK"` for a legacy header), and the field's
`replacement` range starts at the `#`.
Rows form three groups: `task` (the target's drawers), `recent` (catalog
drawers the task lacks), and `new` (one row for a typed name nothing claims);
an empty query adds `initial_selection: "none"`. On the project note's own
`^prj` task the `task` group lists the note's eligible `##` sections instead,
with `entry_count` set to their top-level list items and a `consequence` that
names the section (`Adds to ## Requirements`).
Bullet drawer completion covers the `#` that starts a first-level bullet
(`- #`, `- #fut`, `- #"FUTURE W`) wherever its bullets land directly under a
task: a new task, a new project note, or a note-less `@route+id` (the
[multi-note form](#several-notes-at-once)), or a note-less `@route+id @route+id`
target run (which offers the first member's drawers). The field's
`replacement` covers the whole shortcut, `#` through its end, and every row's
`replacement` is a whole-bold header such as `**Future Work**`, never
`#slug`. The title keeps its selected catalog spelling or authored spelling.
A `new` row appears only when that bold header creates or selects the advertised
drawer or section; reserved selectors that would become ordinary bold notes
are omitted. An existing task offers `task`, `recent`, and `new` rows with the glued
menu's copy; a new task offers `recent` and `new` rows only, with the
consequence `Starts Future Work on the new task`; a new project note offers
the same two groups with `Creates ## Future Work`. When the shortcut ends its
line and the next physical line is not a nested bullet, each `replacement` is
`**Title**\n  - ` and `cursor_after` lands on the opened nested bullet. Shell
completion serves one-line drafts only, so it never reaches a bullet start. A
bullet-start `#`
that cannot name a drawer (a same-line note, a glued drawer, a Pomodoro note,
a close, an explicit toggle, or `\#`) returns a successful empty result with a
null context, and a nested `  - #` still completes task types.
Pomodoro-name completion covers `@route:id#prefix`, a bare `@route:id#`,
`@route:#prefix`, and `@route:id=name` (e.g. `@work:outline=bu|`); only the route
must already resolve because the Pomodoro list does not depend on the block
ID. `@route+id#` opens drawer completion; `@route^id#` is refused. A separate
`#type` token opens `task_type` completion. On a
`@<route>:<block-id>[#<name>]=<X>` marker the `=<X>` suffix is never
a completion field when it is timing/close: block and name replacement ranges end before the `=`, a
cursor inside a timing suffix returns an empty success, and accepting a candidate
preserves the typed suffix. A cursor inside a suffix name (`=name`) is the `pomodoro_name` field described above. The `=x[<N>][!<M>][~<K>]` close suffix behaves the same way: it
is never a completion field, replacements still stop before `#`/`=`, and a
cursor anywhere inside the suffix, including the task-number lists and a
dangling `,`/`!`/`~` separator, returns an empty success. A whole-item `+[N]`/`-[N]`
Pomodoro adjustment, `++[N]`/`--[N]` Pomodoro shift (a bare `+`, `-`, `++`,
or `--` is one unit), `x[<N>][!<M>][~<K>]` close, or `=`/`=<X>` start (a bare `=` starts
25 minutes) is an action and requests no route or
task completion candidates: a cursor on such an item returns an empty success. Work Log text completes like a bullet line whether it sits below the close or on it. A
whole-item `=name` named start instead completes the name as
`pomodoro_start_name`, per token inside chains: `=bu|`, `x =bu|`, and `x wired it =bu|` report `pomodoro_start_name` with query `bu` and replacement over the name only; a cursor inside the name part
completes it, while a cursor on `=<X>` or at the `#` byte itself returns an
empty success. The name is located through the lexer's recorded offset and marked bare-spelled (e.g. a `bare_name` bool); any candidate whose slug fails `can_spell_bare` gets the replacement `#<slug>`, so accepting it yields a valid `=#2fa` (substring matches matter). A cursor anywhere inside a drop part, including a dangling `~`/`,`, returns an empty success. Near misses complete the same way valid tokens do. The name `replacement` covers only the name part (it ends before `~`), so accepting
a candidate preserves the typed `=<X>#` and any typed `~<K>` list. Candidates
follow [PT7 menu composition](task-types.md#pt7-menu-composition):
matching Today rows first, Recent exact/prefix matches, a create row when no
Today or Recent name matches exactly, Recent substring matches, then utility
rows. Today rows keep their existing order: planned placeholders (with
`next_up` on the placeholder a bare `=` would start), then `again` rows for completed
sessions, most recent first. Utility rows are the unnamed “Name it” entries
(`requires_name: true`) followed by the running session. They are never
filtered out, so `=zzz` still offers creation before those utilities.
Recent rows exclude hidden types and components of any Today row before
query filtering. Empty queries show at most 5 Recent rows; other queries show
at most 12. Recent and again replacements preserve the displayed name:
a slug that loses spaces or selects another name is replaced with an exact
quoted literal, including `#` when the input uses a bare start. A named-start name field keeps context `pomodoro_start_name` and its
candidates when exactly one timed session runs. The object is reported as soon
as the name field exists, including an empty `=#` or `=3#`, so a picker can
describe the swap before a name is typed. The additive top-level
`override` object then previews that state: it is present only when no earlier
session operator in the draft changes the ledger, `keeps_ledger` is true when
the typed `<X>` suffix is empty and false for fresh timing, and `running`
carries the current session (`pomodoro_name`, omitted when unnamed, the
1-based day-file `line`, and its `time_range`, such as `0920-0945`). An
unnamed running session with Task Links also carries the derived R9 `homes`
object (forecast); a named one omits it. The whole `override` object is
omitted unless exactly one timed session runs. This context is state-based
and applies to ordinary `=name` as well as counted `=3name` fields; a
preceding close in `x =name` means there is no running session to preview. A cursor inside a link suffix name (`@work:outline=bu|`, `^work:outline=bu|`) yields `pomodoro_name` with the route and block ID, a query from the name start to the cursor, and a replacement over the name only; the same `#<slug>` fallback applies, so `@work:outline=#2fa` is valid. A partial literal (`=#"DEEP|`, `@r:id#"SASE V|`) is the same Pomodoro-name field with the query decoded (`DEEP`, `SASE V`) and the replacement covering the whole partial literal including its opening quote, so accepting a candidate keeps one shell-quotable token under the existing single-quote rule.
For example, with `CAPTURE` running at line 5:

```json
"context": "pomodoro_start_name",
"override": {"keeps_ledger": true,
             "running": {"pomodoro_name": "CAPTURE", "line": 5,
                         "time_range": "0920-0945"}}
```

The `pomodoro_name` context uses the same groups, with open named ledger
entries as Today rows and unnamed entries as utilities. Matching Today rows
keep their prefix-then-substring order. Entries with the same normalized name key collapse
to the first row with `match_count` reporting the number of matching entries.
Nameable rows use an empty `replacement`; clients prompt for a name rather
than inserting it. A type completed today is Recent in this link context
and an “again” row in the start context.

In `pomodoro_name` only, capture completion is task-aware: body-bearing
items use the destination note default, while a resolved
`@route:block-id#` or `^route:block-id#` uses that task's
suggestion. The response adds top-level `theme_suggestion` (null when there
is none), and one candidate at most adds `suggested: true` plus
`suggestion_label`. A known suggestion with no matching open entry adds a
suggested create row at the top for an empty query when creation is allowed;
its Recent duplicate is removed. Hidden types remain eligible for this
suggested row. With a nonempty query, PT7 ordering stays unchanged and a
matching row is marked in place. The top-level suggestion adds
`fallback: "unknown_theme" | "creation_blocked"` when no
row can be preselected. Zsh descriptions for a marked row read
`suggested · <label>`. `pomodoro_start_name` and other contexts do not gain
the task-aware `theme_suggestion` metadata.

Accepting a creation or Recent row edits the draft only; the later
`bob capture` transaction performs the write with its normal placement,
missing-section, and multiple-running checks. A new create row
requires a valid name and a ledger that can place it. Recent rows carry
`origin: "history"`, `last_used`, and `days_used`, with no `ref` or `line`.
An exact Recent match serves as the create row. A hidden exact name remains
typable and is marked `hidden: true` on the create row. A new create row can
also carry up to two `similar_to` names as a quiet near-duplicate heads-up;
this never changes order or Return. Completion and acceptance never write
type preferences. Shell descriptions include `recent · Oct 21 · 3 days`.

Pomodoro block-ID
completion covers `@route:prefix` and parent-task completion covers
`@route+prefix`; both are backed by the same open-task scan as
`bob capture-tasks`. By default both contexts only offer tasks that already
carry a block ID so older callers stay compatible. Pass `-a`/`--all-tasks` to
include open tasks that still need an ID, but only in the `task` / `@route+`
context. The `>` transfer and `<` merge-in source pickers automatically keep
eligible ID-less rows for their Add block ID flow. Pomodoro `@route:` completion stays identified-only even when
`--all-tasks` is set. Missing-ID discovery is therefore opt-in and
plus-context-only. For `link` intent, `@route:` candidates are further
restricted to statuses the link path accepts (Ready, Blocked, Next, In
Progress), carry an additive 1-based `line` and a nullable `pomodoro` object
with the exact `active_task` shape, and rank exactly as before (document order
on an empty query). For `new` and `project_note` intents, `candidates` is
`[]`: every existing ID would be a duplicate-ID error.
The right-hand side of `@route^block-id` completes as `task_block_id` once
the route resolves, with empty `candidates` and the additive `block_id`
object below. A project-note `@` directly after either block-ID part is the
sigil, never part of the replacement: `@sase^x@` at cursor 7 returns
`task_block_id` with replacement `{6, 7}`, and `@sase:x@` at cursor 7 returns
`pomodoro_block_id` with the same replacement and `intent: "project_note"`
(either separator followed by the seal means "this ID names a new project
note"; no new intent value exists, because older clients map unknown intents
to `link`); `@sase:x+` returns no context, a cursor after the sigil (and before `#`) returns an empty
success, and a `+` after `#name` stays part of the Pomodoro name. A solo
leading `^` token instead completes active tasks: while the
cursor is in the `route:block-id` part (including an empty part) the context
is `active_task`, offering In Progress and Next tasks with block IDs,
backed by the active-task discovery scan — queued tasks in ledger order,
then unqueued In Progress, then unqueued Next — with prefix matches before
substring matches over `route:block-id`, the block ID, the task text, the
section, and the Pomodoro name, so `^dee`, `^sase:dee`, and `^outline` all
find their tasks. `replacement` runs from just after `^` to the end of that
part and always stops before `#`/`=`, so typed suffixes survive an accept,
and `query` is the text from after `^` to the cursor. A `#name` after
`^route:block-id` completes Pomodoro names exactly as it does after
`@route:block-id`, and a cursor inside `=<X>` or `=x[<N>][!<M>][~<K>]` returns an empty success. A solo
leading `:` token completes `task_link`: while the cursor is anywhere in
`[token.start, token.end]` — including just before the sigil, so clients can
refetch the full list at `replacement.start` — the context offers every
linkable open task (Ready, Blocked, Next, In Progress) in the routable inbox,
area, and non-terminal project notes, in canonical picker order and ranked by
the query, with ID-less tasks always included (`--all-tasks` does not affect
this context). The `replacement` covers the whole `:` token, sigil included,
because accepting rewrites the query into the canonical `@route:block-id`
link, and `query` is the token text between the sigil and the cursor (empty
at or just after the sigil). For example `bob capture-complete -c 1 -- ':'`
lists the full routable task catalog, and `-c 4 -- ':dee'` narrows to matching
rows with `replacement` `{0, 4}`.
A whole-item `!` token completes `task_complete`: while the cursor is anywhere in
`[token.start, token.end]` — including just before the sigil, so clients can
refetch the full list at `replacement.start` — the context offers every open
task (Ready, Blocked, Next, In Progress) in the vault-wide completable catalog.
The `replacement` covers the whole `!` token, sigil included, because accepting
rewrites the query into the canonical `!note:block-id` completion, and `query`
is the sigil-decoded text between the sigil and the cursor (empty at or just
before the sigil). The response carries a vault-scoped `picker` descriptor
(`kind: task_complete`, `scope_token: "!"`, both ranges the token); a bare
whole-item `!` additionally returns the `!` and `[` `action_continuation_keys`
so an editor can hand `!!` and `![[` straight back to prose and embeds.
Candidates carry the `!loc:id` `replacement` (empty for ID-less and guarded
rows, which resolve through `capture-task-id`'s `complete_replacement`
instead), the exact `note_path`, the display `locator`, the `today` /
`in_progress` / `next` / `open` group, and — for today rows only — the `today`
placement: `role` (`running`, `worked`, `queued`, or `noted`), the entry
(`line`, `name`, `time_range`, `status`; omitted for `noted`), and the
distinct-session count. Any unstruck block link — plain or embedded, alias
allowed, `🍅` markers stripped — places its task when it sits outside fenced
code and Depends-On lines and resolves to an open task: links under the
running entry read `running`, under a completed entry `worked`, under any
other open entry `queued`, and outside `## Pomodoros` `noted`, keeping the
strongest role. The `recurring` flag is for display. Recurring rows are
selectable and rank with other tasks. A task named by another `!` item in
the draft stays visible with `already_selected`, a `disabled_reason`, and
an empty replacement. Empty queries list today rows
first (running in ledger order, then worked most-recent-first, then queued in
ledger order, then noted in document order), then In Progress and Next by note
path and line, then all other open tasks. Visible tasks precede hidden
ones within each Pomodoro entry, the noted group, and each remaining group.
A nonempty query keeps today matches on
top by score, then all other matches by score, using the shared tiered matcher
over the task text, locator, `locator:block-id`, block ID, note path, section,
and today Pomodoro name. For example `bob capture-complete -c 1 -- '!'`
lists the full completable catalog, and `-c 4 -- '!fix'` narrows to matching
rows with `replacement` `{0, 4}`.
A `*` modifier completes `blocked_task` with the same `query`, `owner`, and
replacement-range semantics as `task_dependency`: the replacement covers
exactly the active modifier (sigil and quoted note included), including
just before the sigil so clients can refetch at `replacement.start`.
`X *`, `X *jo`, and `X *job:` all open this context. The pool is open,
editable tasks only (daily notes, `done/`, `_templates`, `_generated`,
`_conflicts`, dot-directories, and fenced code are absent). Rows reuse
the `DependencyCandidate` shape plus `already_blocked` (omitted when
false), `plain_link` (`to` / `from` / `both` from vault LINKS only,
omitted when none), and `disabled_reason` (`the owner task itself`,
`would create a dependency cycle`, `a project cannot depend on its own
resident`, or the existing duplicate-block-ID reason). `&` rows carry
the same additive `plain_link`. With an empty query, ranking is
today's linked tasks (the running entry's first), then Pending `[/]`,
Next `[*]`, the owner's note, then everything else; a non-empty query
ranks by match score first, then that order. Replacements use `*`
(`replacement_for_sigil`). ID-less and guarded rows resolve through
`capture-task-id`'s `blocked_task_replacement`. Shell completion adds a
`blocked tasks` group. See
[Blocking existing tasks with '*'](#blocking-existing-tasks-with).
For `task_dependency`, `blocked_task`, `relation_to`, `relation_from`,
and `relation_label`, `owner` remains the lexical
`dependency_target`; when it resolves to an existing task, it also carries
the additive `text`, `note_path`, `status_symbol`, and `status_name` display
fields. A `new_task` owner carries its non-empty draft `text`. These additions
are omitted when absent, and responses for drafts without relationship
modifiers remain byte-identical.

`~` / `~~` add the `relation_to` and `relation_from` contexts and the
`relation_label` context. `relation_to` uses the whole `discover`
catalog; `relation_from` offers open editable tasks, with read-only
sources kept visible and disabled. Empty-query order for `relation_to`
is the owner's note, In Progress, Next, other open tasks, closed tasks
in active notes, then `done/`. For `relation_from`, today's linked tasks
(the running entry first) precede In Progress, Next, the owner's note,
and other editable tasks. A query ranks by match score first, then these
tiers. Pass `-C`/`--closed-tasks` for Closed history, newest close first,
with additive `closed` / `closed_at` on each row (omitted on flagless and
`-O`). `relation_from` Closed lists only editable Done and Cancelled
tasks in living notes; `done/`, daily notes, and read-only files are
omitted. Flagless and `-O` keep the order above. See
[Task picker scope](#task-picker-scope). Rows carry `already_linked`, `existing_label`, the tie badge
`dependency_tie` (`prerequisite` when the owner waits on the row,
`dependent` when the row waits on the owner, omitted when neither;
the deprecated alias `also_prerequisite` stays true exactly for
`prerequisite` rows and is retained for one release train), plus
`disabled_reason` (`the owner task
itself`, the duplicate-block-ID reason, `archived tasks can't get an
id`, and — for `relation_from` only — `read-only note` and `its LINKS
line is malformed`). `&` / `*` rows carry `plain_link` (`to` when the
owner's LINKS line holds a plain entry for the row, `from` for the
reverse, `both` when each holds one; omitted when none). Label suggestions scan every LINKS line, including
`done/` and lines beneath ID-less tasks, and return
`suggestions[] {label, count, replacement}`. A non-empty typed label adds
a first `{label, typed: true, replacement}` row with bob's canonical
`|label` / `|"multi word"` spelling; invalid labels carry a
`disabled_reason` naming the broken label rule. `relation_label` responses
also carry an additive `relation` object: `direction` is `to` for `~` and
`from` for `~~` (spelled like `capture-parse` `relations[].direction`), and
`range` runs from the sigil's first byte to the `|` separator, so
`range.end` always equals `replacement.start` -- the quoted-note form is
covered too. The lexical `owner` covers `relation_label` as well, with the
same resolved display fields as the relation target contexts. No other
context carries `relation`. `picker.relationship`
gains `relations[]` (direction, text) for the owner picker, and shell
completion gains `links to` / `linked from` groups. `capture-task-id`
returns `relation_to_replacement` and `relation_from_replacement` for
the Add block ID flow. See
[Linking tasks with '~' and '~~'](#linking-tasks).

A bare `%` opens the `directive` context. The Item group comes first:
Clip (`%c`), Pomodoro note (`%n`), Template (`%t`), then Listen (`%l`) only
on a bare-URL reference item. Typing `%c` adds As a file (`%c!`) and Expand now
(`%c*`) after Clip. An enabled Expand now row carries
`continuation: {cursor, next_missing_field: false, rewrite: true}`: insert the
row, then run [`capture-rewrite --expand-clip`](#bob-capture-rewrite) at
`continuation.cursor`, right after the star. `rewrite` is omitted everywhere
else. A Task group follows: Fresh (`%f`), Schedule
(`%s`), Snooze (`%z`), Priority (`%p`), Tag (`%o`, row kind `task_tag`), then
SASE recipe (`%sase:`) when the shared empty-recipe proof accepts the site.
The SASE row appears after Tag when present, including after `%o:agent` on a
plus target. Typing `%sa`, `%sas`, or `%sase` — on the first line or alone on a line beneath
the task — offers that same empty-recipe row instead of Schedule, once the caret
ends the word. `%s` and `%s3` stay Schedule. A completed `%sase!` never converts
to a set. From the first line the row writes a new indented recipe line
(`\n  %sase: `, or `\n  %sase:` with a choice of machines plus a `continuation`
that opens the [MACHINE menu](#machine-menu)); alone on a line beneath the task
it adds only missing indentation. Shell completion keeps the inline `%sase:`
token.
The other Task rows appear only when all three hold: the query is empty, the draft has no template
directive, and the item creates a task or targets an existing one. Rows
carry the additive `group` (`item` or `task`) and `kind`. A typed letter
filters the rows. `%f`, `%s`, and `%p` open their Stage-2 rows; `%z`
uses the `snooze` context and `%o` the `task_tag` context. Accepting Tag
inserts `%o:` with the caret after the colon and a `continuation` at that
caret, so the next request opens the TAGS menu; its detail previews the
first catalog tags. Each row carries Bob-authored `token`, `name`,
`summary`, optional `detail` and `disabled_reason`, plus its draft
replacement and absolute `cursor_after` offset. The details identify the
Pomodoro `%n` would receive and whether a listen command is configured; the
menu never reads the clipboard. Disabled rows explain composition rules
such as `%n` beside a route, `%t` on a later item, and `%c` in a template.

An edge `%o`, `%o:`, `%o:<partial>`, or `%o;<partial>` (the colon typo,
before the editor's `;` alias lands) opens the `task_tag` context: the
TAGS menu (see [Tags](#tags)). Its UTF-8 `replacement` covers the whole
token and `query` is the typed name before the cursor (empty for bare `%o`
and whenever the caret sits inside the prefix). Rows list the catalog's
listed tags only, with no vault reads. Each row carries `tag` (`#agent`),
`name` (`agent`), `summary` (`Tag this task #agent`), the catalog
`description`, `origin` (`builtin` or `config`), an optional `accelerator`
(the claimed letter or shortest typed name that expands to the row), an
optional `hue` (`violet` for the agent tags, `green` for `#on`; absent
means the muted tag ink), `replacement` (the whole `%o:<tag>` token, no
trailing space), and `cursor_after`. A typed name that identifies one tag
adds `auto_apply` (see [Tag expansion](#tag-expansion)). An empty query keeps catalog order;
a typed query keeps only matching tags, ranked claimed accelerator, exact
name, name prefix, `_`/`-`/`/` segment prefix, then substring, catalog
order within a rank. `initial_selection` is `"none"` for an empty query,
when the query already names a complete tag and the cursor is at the
token's end (so Return submits), and when no row is enabled. A row the
capture would refuse keeps its place with an empty `replacement` and a
`disabled_reason` from the same resolver capture uses, in its order: the
child-line or new-task-only refusal, a duplicate (`duplicate_capture_marker`
copy) or same-group conflict with another `%o:` on the line, a duplicate or
conflict with a tag the line's text carries, then `agents cannot request
agents` while the agent signature resolves. Malformed spellings
(`%oagent`, `%o:#agent`, `%off`) stay in the `directive` context, whose
disabled Tag row carries the teaching. Shell completion offers the enabled
rows as whole `%o:<tag>` tokens in a zsh `tags` group; the bare `%` menu's
`%o:` row is the `nospace` continuation into it.

Record field-name completion (`record_field`) covers a fresh first-level
`- ` bullet and a partial `- sta` key on a claimed record item: required
keys first, schema order within each group. Each field row carries the
field's optional one-sentence `description` (omitted when undescribed), and
the zsh field-key menu reads `Label · kind — description`. Parse advertises it via
`needs: ["record_field"]` on record items with a keyless first-level bullet. Record value completion
(`record_value`) covers the caret inside a `key:: value` (and the list
member under the caret) and `-n/--next-missing-field`, which asks for the
first missing required field in schema order of the record item containing
`--cursor`. `-F/--record-field KEY` targets that declared field even when
no bullet exists, returns the unfiltered value menu, and adds
`record.edit` (Bob-authored `replacement_range` / `replacement` /
`cursor_after`, ordinary value-completion continuation). Satisfied defaults
count as present; an explicit empty required field stays missing. Accepting
a field name lands in `key:: ` and requests ordinary value completion
(`continuation.next_missing_field: false`); accepting a route, create row,
or value requests the next missing field when any remain. Candidate
`continuation: {cursor, next_missing_field}` is that follow-up request,
computed from the resulting field state, and is separate from picker
`continuation`. The last required value omits it, and so does a record chosen
after a `>`. Responses add `record`
metadata (type, dir, label, optional field/title/`field_description`, `assist_version: 1`) only
in these contexts; `record.edit` is present only on named-field responses.
The [bullets that answer a question](questions.md#drafts) use the same two menus for
their field names and roots.
Parse record objects carry the same `assist_version: 1`. A near-spelling
warning uses code `record_value_near` with `authored` and `proposed` on
complete (parse reports the same message and code with no rewrite).
Album-backed record folders in the local route menu insert `eat/ ` (trailing
space), label `🍽️ New restaurant · 92`, and the same next-field
continuation, except [after a `>`](#capture-complete-transfers). On a Choices field with an outline, value rows follow outline
pre-order and a nested choice carries additive `detail` such as
`in 🧱 What is SASE?` (ancestors joined with ` › `); flat fields, held
outlines, and root choices omit it. Described choices also carry optional
`description`; nested choices below the root carry their outline `depth`, while
roots and flat fields omit it. The field's description, for every field
kind, is returned as `record.field_description`. `detail` remains the breadcrumb, separate from the
description. Matching stays on the choice's own key and label. The zsh
record-value menu shows `label — description` when a choice has a description.
See [Guided fields](#guided-fields).

Every successful `capture-parse` and `capture-complete` response includes
top-level `grammar: 44`; `schema_version` remains 1. An empty query opened by a
bare `#`, `%`, or `%z` adds `initial_selection: "none"`, so clients leave every
row unselected. The field is omitted for typed queries and other contexts.

A marker-position `#` token also opens `task_type` completion, whether the item
will create a task or target an existing task. A free-standing bare `#` at an
item edge is that marker with an empty query. The response replaces the whole
marker, including `#`, returns the decoded name as `query`, and identifies the
subject as `new` or `existing`. This context does not open for prose such as
`Ask about #fix today`; another completion field still owns its own token.

With a configured `types:` vocabulary, an empty query lists visible types in
config order. Without a vocabulary, the menu lists up to twelve Recent catalog
types. A nonempty query ranks exact, prefix, then substring matches. Hidden
types stay out of empty-query suggestions but appear on an exact match. An
unknown typed row carries `refused: "type_not_configured"` and up to two
nearby names. On a new task, a refused row whose name is a [tag](#tags)
also carries a `rewrite` object — `replacement` (`%o:hide`, which replaces
the whole marker), `cursor_after`, `label` (`use %o:hide`), and `message`,
the refusal's teaching copy. Accepting an accepted row uses `#<slug>` only when it preserves
the type key; otherwise Bob returns a quoted literal such as `#"DEEP WORK"`.
At the leading edge, the replacement includes a space when the next byte is
not whitespace, and `cursor_after` gives the resulting absolute caret offset.

A candidate can also carry an editor-only `lead` object with the exact text
Bob offers to type right after the accepted marker. `lead` has `text` (the
configured lead, shown as a `Fix…` preview in the `#` menu), `insert_at`
(the UTF-8 byte offset in the draft after `replacement` is applied),
`insertion` (the exact text to insert there: it always ends with one space
and starts with one only when no space or tab separates the marker from the
insert point, which Bob owns, so double spaces cannot occur), and
`cursor_after` (the UTF-8 byte offset after `insertion` is inserted). The
object is omitted whenever no lead applies, so lead-free responses stay
byte-identical. Leads apply only at the start of an empty new-task item —
an empty panel, a route-first item, any item of a bulk draft, or after an
edge clock tag — never on child or continuation lines, after existing title
text, on existing or refused subjects, on template, record, notebook, or
project-note items, in shell completion, or at write time.

Each candidate includes `themes` with Bob's `ThemeRef`, `origin`, optional
`last_used` / `days_used`, and task-aware `current`, `inherited`, and
`suggestion_label` annotations. `effect` is `set` when the choice writes a
task field, `clear` when it selects the inherited type, or `keep` when an
existing explicit field already has that type. The top-level
`theme_suggestion` gives the current or inherited type for the task's
destination or existing subject. The context is read-only and never updates
theme preferences.

For example, the candidate row for a configured `FIX` type is shaped like:

```json
{
  "replacement": "#fix",
  "cursor_after": 21,
  "name": "FIX",
  "key": "fix",
  "themes": [{"key": "fix", "name": "FIX", "hue": "red", "hue_source": "config", "configured": true}],
  "origin": "configured",
  "current": false,
  "inherited": false,
  "effect": "set"
}
```

Accepting `#f` in an empty panel reports `replacement: "#fix "`,
`cursor_after: 5`, and this lead:

```json
{
  "lead": {"text": "Fix", "insert_at": 5, "insertion": "Fix ", "cursor_after": 9}
}
```

Shell completion puts these rows in the `task types` group. `bob capture Fix it
#<TAB>` offers the configured type vocabulary.

Capture completion can also prove a configured-type prefix for `task_type`,
`pomodoro_start_name`, and `pomodoro_past_name`. Configured `@<digit>` route
scopes use a sibling word-boundary rule in the `route` context; see
[Route scope expansion](#route-scope-expansion), and the `task_tag` context
proves one tag over the whole catalog; see [Tag expansion](#tag-expansion).
For types and Pomodoro names, it adds `auto_apply` only
when the nonempty query before the caret is one unquoted, unescaped component,
uniquely prefixes exactly one configured type (hidden types count as
competitors but cannot be selected), and the visible candidate's existing
replacement changes the draft while preserving its parsed item mode and
adding no diagnostic. A configured `capture.type_accelerators` letter claims
that one-letter query for its active type, beating competing prefixes and,
for Pomodoro names, a different selectable Today name that begins with the
same letter. Hidden types never claim a letter. A claimed letter never
prefix-expands another type; ordinary multi-letter prefixes continue to work.
Without a claim, `task_type` prefixes that could begin a reserved clock tag
(`#off`, `#on`, and legacy off-clock tags) are blocked. Without a claim, a
different selectable Today name that begins with a Pomodoro-name prefix blocks
it; running-session utilities and rows that require a name are not blockers.
The target must be present in the current response, so truncated Recent rows
are never invented.

The additive `auto_apply` object contains `index` (the candidate row to accept),
`peel: {text, cursor_after}` (the original replacement text with the character
before the caret removed, plus its absolute UTF-8 caret offset), and
`overtype`. `overtype` is `null` for `task_type`; for a Pomodoro name it is the
remaining selector slug after the typed prefix, or `null` when the accelerator
is not a leading prefix. A candidate may carry `accelerator`, either its safe
configured one-letter key or the shortest slug prefix that passes the same
uniqueness, visibility, clock-tag, Today-name, replacement, and parser checks.
Both fields are omitted when no proposal applies; `schema_version` and capture
grammar stay unchanged. When the selected `task_type` row also carries `lead`,
Bob returns both on that row; Bob Mac Capture applies the marker and lead as
separate undoable edits. An expanded `%o:agent` can also carry
`auto_apply.lead`, which opens the [MACHINE menu](#machine-menu), and
`auto_apply.lead.fill`, which [writes `auto` in it](#machine-fill).

For example, when `FIX` and `FIXUP` are configured, `@dev #fix` remains a
menu because both types match, while `@dev #fixu` can return
`auto_apply: {"index": 0, "peel": {"text": "#fix", "cursor_after": 9},
"overtype": null}` for the visible `FIXUP` row. In `=name` or `x=name`,
the same proposal carries the remaining selector in `overtype` (for example,
`"p"` for `fixu` → `FIXUP`). A Today name such as `FIXTURES` blocks `=fix`,
but not `=fixu`.

The analogous parent-task picker accepts a terminal `+query` on an item's
parent line or an eligible authored child line. It uses context `task_parent`,
strips `+` from the top-level `query`, and replaces the full selector token.
It lists linkable open tasks in that same routable catalog, including ID-less
tasks whose empty `replacement` must not be inserted; those rows include block-ID
suggestions for the Add block ID action. A lone `+` keeps its Pomodoro
adjustment meaning in parsing but completion returns this picker with
`action_continuation_keys` (`0`–`9` and `+`). Scoped `@route+id` completion
continues to use context `task` and replace only the ID. When the current item
has a comma that Bob would rewrite as the next `+` selector, the picker
descriptor also carries `continuation: " +"`. The lone `+` descriptor adds
`action_continuation_aliases: {",": "+"}` alongside its continuation keys.
Other Parent Task contexts omit the alias map. This lets a client accept a
selected row with comma only when the simulated result can open the next
picker; prose and other comma positions keep their normal meaning.
has complete `&` or `*` modifiers, the parent picker descriptor adds
`relationship.dependencies[]` and `relationship.blocked_tasks[]`, each with
the typed `raw` token, `note_path`, `block_id`, and resolved `text` when
available. This metadata appears for both the vault-wide `+` picker and the
scoped `@route+` picker. Candidate `disabled_reason` values identify the
prerequisite itself, blocked task itself, a dependency cycle, or a project
depending on its own resident; guarded rows have no insertable replacement
and shell completion skips them.
`@route:` (`pomodoro_block_id`) completion now carries the `block_id` object
and link-only filtering above; an empty-query marker-only `@route:` still
lists that note's linkable tasks in document order. An empty block-ID component (`@route+#`) returns a successful empty
drawer list. An unresolvable parent task returns a successful empty list
plus one bounded `warnings` entry; the warning names the route and block ID
without logging draft text or the task description.
Route, section, and wikilink candidates rank exact prefix matches before
substring matches, case-insensitively, while keeping each discovery source's
stable order. Drawer candidates rank key- or slug-prefix matches first, then
substring matches, in document order inside each tier of each group. Task candidates in `@route+` search block ID (when present),
task text, section, and status name or symbol the same way, but identified
tasks always stay ahead of unidentified tasks and prefix matches precede
substring matches inside each of those two groups. A non-matching candidate
is dropped, and an empty query keeps every eligible candidate.

On a `>` transfer line the same contexts serve each component: a source
marker completes routes and that note's open tasks, narrowed to
movable-or-mergeable rows. Eligible ID-less rows stay with
`requires_block_id: true` and use the Add block ID flow before they can be
inserted as `+id` sources; `> @` completes routes, and `> @album/` that
album's records; a complete bare destination keeps the route list and adds a
warning that says what to type next; `@c+` completes the destination note's
open tasks minus the typed sources, or a notebook's notes; `@c+id#` completes
that task's drawers through the usual drawer menu; and `@c#` or
`@album/record#` completes the sections a merge can name. The arrow, the gaps
around it, and trailing text past the destination complete nothing.

Each row there also [says what choosing it does](#capture-complete-transfers).

For example, `bob capture-complete -c 7 -- '@inbox+ > @db'` lists inbox's
movable-or-mergeable tasks, and
`bob capture-complete -c 21 -f json -- '@inbox+bench > @db+up'` lists db's
tasks minus `bench`, each with its merge consequence. At `> +`, the vault-wide
`task_parent` picker drops typed sources and ID-less rows and adds a merge
consequence to every remaining row. For example,
`bob capture-complete -c 16 -f json -- '@inbox+bench > +'` lists merge targets.

When the cursor is inside a valid Obsidian wikilink component, link completion
takes precedence over marker completion so `@` and `%` inside link text remain
ordinary link text. `wikilink_note` searches Markdown note paths, stems, and
frontmatter aliases. `wikilink_heading` searches ATX headings in a resolved
target, in the current capture destination for `[[#...]]`, or across the vault
for `[[##...]]`. `wikilink_block` searches named block IDs in the analogous
target, current-destination, or `[[^^...]]` vault-wide scope, except on a
Work Log bullet line under a whole-item `x`, where block candidates are
suppressed (entries reject block links) while note and heading completion
keeps working. For an unclosed link, the replacement ends at the cursor, so
text after the caret survives; bob appends `]]` unless the next character is
`#` or `|`, which continues the authored link. In a closed link, completing
the target replaces only that target and preserves an authored `#heading`,
`#^block`, and `|alias`. Alias-match rows leave an authored alias alone and
do not insert a display alias ahead of an authored subpath.
Vault-wide suggestions list living notes first; archived and hidden notes
follow. Within a tier, candidates rank by match quality, then shallower note
paths, then the number of distinct notes linking to the candidate (higher
first), then normalized path. Vault-wide heading and block rows use the same
note ordering, with document order breaking ties within a note. Inbound counts
resolve exact vault-relative targets and unique note stems, and do not count
self-links. This covers `[[note`, `[[##…`, `[[^^…`, and record
link-value suggestions. Tiers follow the same path rules as
[Go To Notes](#going-to-a-note-with). Pass `-L/--links-only`
to complete wikilinks in plain prose instead of a capture draft: only note,
heading, and block fields complete (`[[note`, `[[#...]]`, `[[##...]]`,
`[[^^...]]`), every other caret position returns an empty success, and capture
grammar — routes, markers, records, and Work Log phrases — never applies,
including the Work Log block-link suppression. Pair it with `-S/--source-note
PATH` so same-note `[[#...]]` and `[[#^...]]` resolve against that
vault-relative note; without it those fields return an empty success. For
example, `bob capture-complete -L -S sase.md -c 9 -f json -- 'See [[#De'`
lists that note's matching headings. `((` stays literal under `-L` unless
`-T/--task-links` (which requires `-L`) also completes it. A `((query` token
then returns the same `wikilink_task` response a capture draft gets: rows,
guards, `picker`, `replacement`, and `cursor_after`. The prose rules are the
draft token rules below minus every capture-grammar check, so `x ((foo`,
`- 1 ((foo`, and `@inbox ((foo` open here. `[[` fields win, and rows group
against `-S/--source-note`; without it there is no this-note group.
`tests/fixtures/task_wikilinks/prose_trigger_vectors.json` pins these prose
trigger rules for every port. For example,
`bob capture-complete -L -T -S projects/api.md -c 22 -f json -- 'Superseded by ((api do'`
returns `wikilink_task` with replacement `{14,22}`. Target-scoped
completion (`[[note#`, `[[note#^`, `[[#`, `[[#^`) and link resolution are
unchanged, so an archived note stays linkable. A `((query` token in free
text — at line start or after a space or tab, outside code and existing
`[[…]]`, outside Work Log text, and not on a whole-item action — opens
`wikilink_task`. It searches every task in the vault (open and completed
history, including ID-less rows, hidden tasks, ref notes, daily notes, and
`done/` archive). `--all-tasks` has no
effect. Empty-query order is this-note, In Progress, Next, other open notes,
then completed history, with `#hide` last inside each group. A query ranks
by the same fields as the dependency picker, with open matches ahead of
completed ones at equal score. Identified rows insert a backend-formatted
`[[target#^id]]` (shortest unique basename, or the vault-relative path
without `.md` when the name collides; `done/` archive always keeps the
path). ID-less and guarded rows have an empty replacement: duplicate block
IDs are always guarded, and ID-less rows in `done/`, the previous daily
snapshot, or a read-only note are guarded with Bob's `disabled_reason`.
Each row also carries `link_target` (the text before `#^`, display only)
and `cursor_after` when `replacement` is non-empty (draft-global UTF-8
bytes after the splice). `query` is the bytes after `((` up to the cursor.
`-O`/`--open-first` returns only open tasks outside `done/` and adds the
top-level `omitted_closed_tasks` count. `-C`/`--closed-tasks` returns the
rest, done and canceled tasks plus everything in `done/`, so the two lists
together cover the whole catalog; the flags are mutually exclusive. Closed rows
list the newest close date first, with undated rows after dated ones, `#hide`
rows last; same-day closes order by `closed_at`, newest minute first, then rows
without a minute; remaining ties go by `note_path` then `line`. A non-empty
query ranks by score before that order. Each of these rows carries the task's
close date as an optional `closed` (`YYYY-MM-DD`, omitted when the task line
has none) and its close minute as an optional `closed_at`
(`YYYY-MM-DDTHH:MM`, omitted unless the line carries a valid one; see
[Task minutes](task-instants.md#json)). Flagless and `-O` `((` responses
omit `closed` and `closed_at`. `~` / `~~` `-C` rows carry the same fields.
The replacement covers the `((query` token, including a closed
`((query))`. The vault-scoped `picker` descriptor uses `kind:
wikilink_task`, `scope_token: "(("`, `marker_range` equal to the
replacement range, and `trigger_removal_range` from the second `(` to the
range end. Shell completion returns nothing for this field. `((` is a
draft-only trigger: captured bytes are always a plain Obsidian block link.
That link sits in the captured task's own text, so under the
[text mention](task-relations.md#19-text-mentions) rules capture also
stages an inert `(💬 mentions)` entry on the target's LINKED FROM line.

#### Link to a task in the same capture {#draft-task-links}

With `-D`/`--draft-candidates`, the `((` picker lists the tasks this draft will
create ahead of the vault's. A pick inserts an ordinary block link such as
`[[home#^call-bank]]`, spelled for the note the task will be saved in. Nothing
about the link is special to the draft, so a later edit to that task's route or
ID does not update it.

```bash
bob capture-complete -D -c 23 -f json -- $'Call bank @home\n\nAsk (( about fees'
```

- **What is listed.** New tasks, Pomodoro tasks, a new project's own `^prj`
  task, and that project's task bullets. The task you are typing in is left
  out. So are lines that edit an existing task, close items, records, notebook
  notes, and `%n` notes. The previous task comes first, then earlier ones from
  the nearest up, then later ones.
- **Tasks without an ID.** The row carries two `draft_edits`: one names the
  task and one inserts the link. This includes the previous task, because a
  link has no `-` form. The suggested ID avoids the destination note's IDs and
  every ID the draft already names, so it never completes a link that was
  pointing at nothing. Obsidian ignores case in these links and also opens
  quoted lines, so `^BUY` and `> Existing ^buy` both count as `^buy`.
- **Notes the draft creates.** A new root note takes over the bare name of a
  nested one. While the draft creates `home_trip.md`, a vault task in
  `old/home_trip.md` is linked as `[[old/home_trip#^prj]]`. A vault task there
  that has no ID is disabled until you give it one.
- **Moves in the draft.** If a later item moves the task
  (`@home+call > @work`), the link points at the note it ends up in.
- **Disabled rows.** Bob checks each pick against the edited draft. A row stays
  visible with a reason when its link could not hold, for example
  `^ship is already used in bob`. The same goes for a caret inside a comment or
  math, where Obsidian follows no link, and for a note whose unclosed code block
  may hide the ID. Tasks in an unexpanded `%t` template are disabled, because a
  template makes one copy per row.

`((^query` narrows the list to this draft's tasks. `-O` leaves out project
bullets typed as finished (`- [x]`). With `-C`, or without `-D`, the picker
lists the vault alone and `((^` is an ordinary query. `--links-only
--task-links` never lists draft tasks.

`capture-parse` marks each recognized token with `wikilink_task_delimiter`
spans for `((` and, when closed, `))`, plus a `wikilink_task_query` span for
the query run when non-empty. Clients request completion when the caret is
inside one of these spans. Task-wikilink spans fill only bytes no other span
covers, so capture syntax and ordinary wikilinks keep their own spans. An
unclosed query ends at the first `(`, `)`, `[`, `]`, backtick, or physical
line end; punctuation and text after that boundary stay outside the
replacement.
The note index is
read-only, skips hidden directories plus `.git`, `.obsidian`, `_generated`, and
`_templates`, never follows directory symlinks, and returns bounded warnings for
individual unreadable notes or malformed alias frontmatter while keeping path
completion available.

### What rows after `>` will do {#capture-complete-transfers}

After a `>`, each row's optional `consequence` says what choosing it does:

| Row | `consequence` |
| --- | --- |
| Area, project, or inbox | `↪ move`, or `already here` when it holds one of the tasks |
| Notebook, record, or section | `⤵ becomes a note` |
| A notebook's note, after `@notebook+` | `⤵ becomes a note beneath [[lab#^cloning]]` |
| Task, after `@c+` or `> +` | `⤵ merge into [[db#^upgrade]] — …` |
| Album | `pick a record ›` |

When every source is a [reading task](task-merge.md#readings), `🔗 link`
replaces `⤵ becomes a note`. An album row is labelled with the album
(`❓ Questions`) and inserts `question/`; its `continuation` asks for the
record menu, never for a field. A record row finishes the address, so it has no
`continuation`, and there is no row for a new record.

Section rows come from the resolver that the merge uses. A record, area, or
project lists its `##` sections, and a prose note lists every section but its
H1 title. An unmatched name adds a row with `creates: true` and
`⤵ becomes a note · creates ## Brand New`. A name that almost matches adds a
warning with the merge's own refusal instead, such as
``did you mean `## Future Work`?``. A note that takes no merge lists nothing.

### Search the Go To rows with `--goto` {#capture-complete-goto}

`-g/--goto tasks` and `-g/--goto notes` list the Go To rows for an explicit
search, so a client can open Go To over any draft without editing it. No draft
text reaches these two contexts. `TEXT` is
a plain search query, not a draft. No capture grammar, template, or record rule
reads it: slashes, spaces, `#`, and `@` are ordinary query characters. The query
is `TEXT` up to `--cursor`, and `TEXT` may be empty. Whitespace separates terms,
and every term must match.

```bash
bob capture-complete -g tasks -c 8 -f json -- 'fix deep'
bob capture-complete -g notes -c 0 -f json -- ''
```

| | `--goto tasks` | `--goto notes` |
| --- | --- | --- |
| `context` | `task_goto` | `note_goto`, with the top-level `note_goto` object |
| Rows and order | [Go To Tasks](#going-to-a-task-with) | [Go To Notes](#going-to-a-note-with) |
| `picker.kind` | `task_goto` | `note_goto` |
| `picker.scope_token` | `tasks` | `notes` |
| History flag | `-C`/`--closed-tasks` | `-A`/`--archived-notes` |

`replacement`, `picker.marker_range`, and `picker.trigger_removal_range` all
cover the whole `TEXT`. `picker.action_continuation_keys` and `query` are
omitted. Row `replacement` stays `""`, because clients open a row and never
insert it.

The other scope's history flag is a usage error. `-a`/`--all-tasks` is accepted
and has no effect. `--goto` conflicts with `--draft-candidates`, `--links-only`,
`--next-missing-field`, `--open-first`, `--record-field`, `--source-note`, and
`--task-links`. A `bob` without the flag rejects it with exit code 2 and
`unexpected argument '--goto' found`.

### Completion JSON {#capture-complete-json}

JSON output is a single versioned object. Task candidates, and the task rows of
`block_id.goto.rows`, also carry [`agent_ids`](agents.md#agent-ids-json), the names that
find the task by its agent, best first. A task without any has no such field.

```json
{
  "ok": true,
  "schema_version": 1,
  "cursor": 3,
  "replacement": { "start": 1, "end": 3 },
  "context": "route",
  "candidates": [
    { "replacement": "cash", "route": "cash", "label": "cash.md", "kind": "area", "status": null }
  ]
}
```

`replacement` is the half-open UTF-8 byte range a chosen candidate replaces in
full, regardless of where the cursor sits inside it; it is always present, even
in an empty result, where it collapses to a zero-length range at the cursor.
`context` is `route`, `section`, `pomodoro_block_id`, `task_block_id`, `project_task_block_id`, `project_task_move`, `pomodoro_name`, `pomodoro_start_name`, `pomodoro_past_name`, `task`,
`drawer`, `active_task`, `task_type`, `directive`, `task_link`, `task_goto`, `note_goto`, `task_parent`, `task_dependency`, `blocked_task`, `task_complete`, `wikilink_note`, `wikilink_heading`, `wikilink_block`, `wikilink_task`, or `null` when no completion field is
active. `task_parent` covers a terminal `+query`, strips the sigil from its
additive top-level `query`, and replaces the whole selector. `task` covers
scoped `@route+id` with only the ID span replaced and the typed ID query.
`task_type` covers a complete or incomplete marker-position `#` token and
returns the whole marker span plus its decoded type-name query. Its top-level
`subject` is `new` or `existing`; candidates describe the current and inherited
type and the `set`, `clear`, or `keep` effect. `query` is present only for
`directive`, `task_parent`, `task`, `task_dependency`, `blocked_task`, `task_complete`, `task_type`, `project_task_move`, `wikilink_task`, `relation_to`, `relation_from`, and `relation_label`; it
contains the selector text after its sigil (and a decoded locator for a
dependency, blocked-task, or relation query). `blocked_task` is the `*` twin of
`task_dependency`: same owner and replacement-range rules, `*` replacements,
and the open-editable pool documented under
[Blocking existing tasks with '*'](#blocking-existing-tasks-with). Both parent-task contexts include an
additive `picker` descriptor: `kind` is `parent_task`; `scope` is `vault`
with `scope_token: "+"` for the bare selector, or `note` with the canonical
`@route+` scope token for scoped selection. `note_target` is
present only for note scope. `marker_range` covers the selector (or the
scoped marker through its ID), and `trigger_removal_range` covers the full
bare selector or only the `+` through the scoped ID. All offsets are
half-open UTF-8 byte ranges. Only the exact lone `+` includes
`action_continuation_keys` (`0` through `9`, then `+`) and
`action_continuation_aliases: {",": "+"}`. When accepting a candidate and
typing comma would let Bob's rewrite lane open another Parent Task picker,
the descriptor includes `continuation: " +"`; otherwise it omits that field.
The `task_complete`
context carries its own vault-scoped `picker` descriptor (`kind:
task_complete`, `scope_token: "!"`) instead. The `wikilink_task` context
carries a vault-scoped `picker` descriptor (`kind: wikilink_task`,
`scope_token: "(("`) whose `marker_range` is the `((query` token and whose
`trigger_removal_range` runs from the second `(` to the range end. The
`task_goto` and `note_goto` contexts carry a vault-scoped descriptor whose
`kind` repeats the context, whose `scope_token` is `tasks` or `notes`, and
whose two ranges cover the whole `TEXT`; `note_goto` adds its top-level
[`note_goto` object](#going-to-a-note-with). The
descriptor is omitted from all other contexts. For `Follow up ((s` at
cursor 13:

```json
{
  "ok": true,
  "schema_version": 1,
  "cursor": 13,
  "replacement": {"start": 10, "end": 13},
  "context": "wikilink_task",
  "query": "s",
  "picker": {
    "kind": "wikilink_task",
    "scope": "vault",
    "scope_token": "((",
    "marker_range": {"start": 10, "end": 13},
    "trigger_removal_range": {"start": 11, "end": 13}
  },
  "candidates": [
    {
      "replacement": "[[sase_cleanup#^no-idle]]",
      "ref": "12:abcd1234",
      "note_path": "sase_cleanup.md",
      "locator": "sase_cleanup",
      "group": "open",
      "hidden": false,
      "block_id": "no-idle",
      "requires_block_id": false,
      "link_target": "sase_cleanup",
      "cursor_after": 25,
      "text": "Stop idling when no agents run"
    }
  ]
}
```

`project_task_move` covers a lone or partial move token on a first-level bullet
in a sealed project-note item. Its `query` is the typed ID prefix and its
replacement covers only the ID, empty immediately after a lone `^` or `:`.
The picker identifies the parent, destination, sigil, marker and trigger
ranges, and Bob-authored continuation; the response header reports the
parent route, open-root count, and optional Pomodoro name. Rows include
ID-less and hidden open roots, task section and status, consequences,
disabled reasons, and stale-safe refs. Empty queries follow document order;
typed queries use the `@route+` ranking.

<a id="picker-marks"></a>

**Agent marks on task picker rows.** Open task rows in `task_link`,
`pomodoro_block_id` (`link` intent), `active_task`, `task_complete`,
`task_dependency`, `blocked_task`, `relation_to`, `relation_from`,
`wikilink_task`, `task_parent`, `task`, `project_task_move`, `task_goto`, and
scoped `@route^` `block_id.goto.rows` add `marks` with the row's
[agent mark](task-link-marks.md#capture-panel) when the task has an active
agent or an armed `#agent` request. `marks` is omitted when empty and never
appears on closed, archived, or non-task rows. Display `text` strips
line-borne agent links while [`agent_ids`](agents.md#agent-ids-json), search,
ranking, row identity, and replacements keep using the underlying task line.

`task_block_id` covers `@route^prefix` once the route resolves;
`candidates` is always `[]`. `project_task_block_id`
covers a cursor inside a trailing ` :` / ` ^` token on a task-list bullet or a
project-note task bullet, a ` :` on one of their nested lines, or a ` ^` that
[names a nested line](#naming-a-requirement-or-note) of any task. Project-note
prompts require
a resolved route and block ID. The replacement is the ID span, empty at the
cursor for a lone sigil. These prompts also return `block_id.owner_line` and
`block_id.splice`. For a task's own ID, the splice puts the accepted ID on the
owning task line, replacing an existing owner ID when present, while
preserving other draft text and placing the caret after the ID. For a nested
line's own ` ^`, `owner_line` is that line and the splice inserts in place,
with an empty `before` and `after`. All three block-ID contexts carry an additive
top-level `block_id` object with `route`, `relative_target` (for example
`sase.md`), `note_exists` (false for a missing note, which is not an error),
`marker` (`:` or `^`), `marker_range` (the whole marker token's draft-global
UTF-8 byte range, for highlighting), `intent` (`link`, `new`, or
`project_note`), `body` (the item's normalized parent-line body, or `""`),
`allowed_character` (a one-character regex: `[A-Za-z0-9-]` for both `:` and
`^`), `allowed_description` (the human wording from the
matching validator), `suggestions` (at most 3, deterministic, for `new` and
`project_note` intents with a non-empty body), and `used` (every ID the
duplicate check sees, so none from frontmatter, code fences, or `%%` comments,
deduplicated by first occurrence in document order with
1-based `line`; task lines carry `task: true` plus `status_symbol`,
`status_name`, and the description as `text`, while other lines carry
`task: false`, null status fields, and the line with its list marker and
trailing `^id` removed, trimmed to 160 characters; `[]` when the note is
missing and for `project_note` intent). Intent is `project_note` when the `@`
seal follows the ID part of either the `^` or the `:` form; `^` is otherwise always `new`; `:` is `link` exactly when
the whole-item parse would classify the item as `pomodoro_link` once a valid
ID fills the part (marker-only items), else `new` (items with text, `%s`/`%p<N>`
/`%` markers, child-line and batch positions behave the same way). The
`project_task_block_id` always carries intent `new` with empty `candidates`.
For a project-note task, `route` is the project-note stem (for example
`cash_goog_exit` with `relative_target` `cash_goog_exit.md`), `marker` is the
typed sigil (`:` or `^`), `marker_range` is the sigil plus the ID, `body` is
the owner task body without its ID or a leading checkbox, and `used` holds
`prj` (with the project body as `text`) plus every other task ID already
typed in the item. For a task list, `route` is the header route and `used`
merges IDs in the destination note with IDs on sibling list bullets. For a
nested line's own ` ^`, `route` is the note the line lands in, `body` is the
line's words without its checkbox, and `used` holds every ID in that note
followed by every other ID the draft writes there. In every
form `owner_line` is the 1-based physical line of the row that takes the ID;
`splice.range` is the UTF-8 byte range to replace, and `splice.before` /
`splice.after` are the draft text to put around the accepted ID. A `used`
entry carries its 1-based physical `line`, task and status fields, and `text`.
The project-note form reads no routed note except to set `note_exists`; a task
list reads its destination note to build the duplicate-ID list, and a nested
line's prompt takes the note's IDs from warm facts.
Suggestions put the owner's existing ID first when it is free, then derive
from the task text: the first 3 content words when they
fit in 24 bytes, else the first 2; then the other word-form when distinct; then
the first phrase with a word (code spans, quoted phrases with mixed `"`/`“`
quotes, parentheticals, Markdown `[label](destination)` labels that contain a
word — never the destination; a `(` that directly follows `]` is a link
destination, not a parenthetical — and `[[wikilink]]` alias-or-target, in
text order) as its first 4 words. Words are ASCII alphanumeric runs,
lowercased, minus stopwords, filler words (`add`, `support`, `make`, `new`,
and the rest of that closed list), and filler lead-ins (`add support for`,
`add ability to`, `make sure (that)`, `make it possible to`, `figure out (how
to)`); content verbs that authored IDs keep (`fix`, `apply`, `research`,
`read`) stay. Other leading verbs (`try`, `review`, `enable`, …) drop when
four or more content words remain. Weak trailing words (`test`, `notes`,
`tonight`, …) drop from the end. Prose reduces wikilinks to their display text, then drops bare
URLs (`scheme://…` runs and `www.` runs) and link destinations before
splitting; joined with `-`, truncated at a word boundary to at most 32 bytes,
validated, deduplicated, and suffixed with the first free `-2`…`-9` when
taken (dropped when none is free). For example `Fix flaky gkeep test`
suggests `fix-flaky-gkeep` and `fix-flaky`, `Add support for hermes LLM
provider` suggests `hermes-llm-provider` then `hermes-llm`, and
`Try Opus with Blender. [💡](https://keep.google.com/u/0/#NOTE/x)` suggests
`try-opus-blender` and `try-opus`. Older clients without the
`block_id` object treat `pomodoro_block_id` as a link list and see no picker
for `task_block_id`; the app never falls back to the inline list for these
three contexts. Older clients route the unknown `project_task_block_id`
context to their inline list, which has no candidates, so they degrade
silently. Each candidate's `replacement` is the exact text to insert; wikilink
candidates also include `cursor_after`, the post-accept UTF-8 byte offset after
deduplicating or synthesizing the closing `]]`. A route candidate has `route`,
`label`, `kind` (`inbox`, `area`, or `project`), and nullable `status`. A
section candidate has `title` and `level`. A drawer candidate has
`title` (the exact title spelling), `key`, `slug`, `route`, nullable `block_id`,
`text` (the parent task description), `line`, `entry_count`, `group`
(`task`, `recent`, or `new`), `detail`, `creates`, and optional
`note_count` and `last_seen` (recent rows), `refused`, `consequence`, and
`cursor_after`. `detail` and `consequence` are Bob-authored with correct
singular and plural (`1 note`, `used in 12 notes · 3 days ago`, `Adds after
"2 GB RAM" in NOTES`, `Creates Future Work under ^bar`); `creates` is
true on `recent` and `new` rows; `refused` is the commit resolver's reason for
a reserved, near-duplicate, or ambiguous choice. `replacement` is `#slug`,
or a quoted `#"TITLE"` when the slug does not parse back to the row's
title; it covers the `#` and the name, and `cursor_after` is the draft offset
just past it. The response adds `target: {route, block_id, text}`, and a
`query` holding the decoded drawer query. On a `^prj` parent the `task` rows
are the note's eligible `##` sections instead of task-child drawers. At a
bullet start the rows use the same fields, `replacement` is a whole-bold
title (with `\n  - ` appended when it opens the nested bullet), and `target`
describes where the bullets land: `block_id` is `null` for a new task
(`route` is its destination note, `text` its body) and `"prj"` for a new
project note (`route` is the note that will be created). A Pomodoro-name candidate has nullable `ref`, nullable `name`,
`requires_name`, optional `creates_pomodoro` (absent or false on existing
rows), nullable `line`, `state`, `status_symbol`, nullable `time_range`,
`placeholder`, `is_current`, `child_count`, and `match_count`; selectable named
rows use a slug or lossless quoted literal as `replacement`, while nameable rows use an empty
replacement that clients must not insert. A create row omits `ref` and `line`,
sets `creates_pomodoro: true`, and uses the canonical selector as
`replacement`. Every named row adds `themes` (the component ThemeRefs).
Recent rows also add `origin: "history"`, `last_used`, and `days_used`.
`hidden: true` and `similar_to` are optional create-row metadata. These
additions keep `schema_version: 1`; older clients can treat Recent rows as
ordinary create replacements. A task candidate
(`pomodoro_block_id` or `task` context) has `ref`, nullable `block_id`,
`route`, `requires_block_id`, `status_symbol`, `status_name`, `status_type`,
`text`, nullable `section`, `depth`, `child_count`, additive 1-based `line`,
and nullable `pomodoro` (`line`, nullable `name`, nullable `time_range`,
`is_current`; `null` when the task is not queued or outside the link
context). Identified tasks keep
their normal block-ID `replacement`. An active-task candidate (`active_task`
context) has `replacement` (`route:block-id`), `ref`, `route`, `block_id`,
`status_symbol`, `status_name`, `status_type`, `text`, nullable `section`, and
nullable `pomodoro` (`line`, nullable `name`, nullable `time_range`,
`is_current`; `null` when the task is not queued). Human rows read
`sase:deep-fix  [*] Fix deep bug  · BUGS`. A task-link candidate (`task_link`
context) has `replacement` (`@route:block-id`, or `""` for ID-less tasks,
which clients must never insert), `ref`, `route`, `note_kind` (`inbox`,
`area`, or `project`), nullable `block_id`, `requires_block_id`,
`block_id_suggestions` (up to 3, `[]` for identified tasks),
`status_symbol`, `status_name`, `status_type`, `text`, nullable `section`,
`depth`, 1-based `line`, `group` (`queued`, `in_progress`, `next`, or
`note`), nullable `scheduled`, and nullable `pomodoro` with the exact
`active_task` shape (`null` unless the task is queued), plus
`pulls_forward: true` when set (omitted when false). Both kinds add
`disabled_reason`, with an empty `replacement`, when an
[idea note](idea-notes.md#in-the-pickers) uses the same ID. Human rows read
`@sase:deep-fix  [*] Fix deep bug  · BUGS`, with the tail naming the queued
Pomodoro (`Planned` when unnamed), `In Progress`, `Next`, or the note
label, plus `· needs ID (^suggestion)` on ID-less rows and
`· scheduled YYYY-MM-DD` whenever the task carries a scheduled date. Missing-ID tasks, which appear with `--all-tasks` in the `task` context or in a `>`/`<` source slot, have `block_id: null`,
`requires_block_id: true`, `block_id_suggestions` (up to 3 deterministic IDs),
and an empty placeholder `replacement` that the updated client must never
insert. A `task_parent` candidate has the same task metadata plus `note_kind`,
`group`, and nullable `pomodoro`, but no `scheduled` or `pulls_forward` fields;
identified rows use `@route+block-id` replacements, while ID-less rows have
an empty replacement, `requires_block_id: true`, and suggested IDs. Merge-in
source rows add `detail: "⤵ merge in · N notes"` or
`detail: "⤵ merge in · title only"`. Task candidates in merge-in source slots
carry the same optional `detail`. Human rows begin with `@route+block-id` or
`@route+…` and describe missing IDs.
Every task-bearing candidate (`task`, `active_task`, `task_link`,
`task_goto`, `task_parent`, `task_dependency`, `blocked_task`, `task_complete`) also carries an additive
`task_kind` (`"ref"` when the row is a `#task #ref` reference reading task,
omitted otherwise, so existing JSON stays byte-identical). `bob query`
`text` also drops that `#ref` token, so `#task #ref X` reads as `X`. A
wikilink note candidate has `path`, `name`, optional `alias`,
and `match_kind`; heading and block candidates add `heading`/`level` or
`block_id`/optional `preview` metadata. Link-index warnings, when present, are
reported in a bounded top-level `warnings` array without logging draft text. A
missing note behind a resolved route or link target is not an error; it returns
an empty candidate list. Discovery failures never fall back to a default route
or an empty result silently; they return the same actionable error in human and
JSON forms as the underlying scan would.

## `bob capture-draft`

Turn a task into editable text for a **new task**. In Obsidian, press
`Cmd+Y` then `D`, paste into Capture and add the route or schedule you want.
From the terminal, name the task in one of two ways. Closed and archived tasks
work too. No ID is required.

```bash
bob capture-draft -l 12 -n projects/work.md < projects/work.md
bob capture-draft -n projects/work.md -t 12:1a2b3c4d -b ~/bob -f json
```

- `-l` / `--line` reads the complete Markdown note from stdin. It is the
  one-based line of the task checkbox.
- `-t` / `--task-ref` reads the saved note that `-n` names, and ignores stdin.
  It takes the `<line>:<digest>` ref that the task pickers send. A task that
  only moved is still found, and its children come as they are saved now. If the
  ref matches no task, or two alike, Bob refuses.

`-n` / `--note` gives the vault-relative source path. With it, `[[#^fix]]`
becomes `[[projects/work#^fix]]`. Heading links, aliases and embeds keep their
targets too. With `-l` you can omit the path to leave same-note links as
written. Bob reads task settings under `-b` / `--bob-dir` and never writes notes
or touches the clipboard.

The draft keeps words, links, images, inline code, personal tags outside
Bob's catalog, notes and named drawers. Wrapped lines join their bullet.
Requirements marked `[ ]`, `[x]` or `[X]` start open. Checklists inside notes
or drawers become plain bullets. Capture files loose notes under **Notes**
when a task has requirements. Bullets keep their depth, up to 64 levels, and
requirements can nest 16 deep.

Bob removes task metadata, IDs, agent links and canonical note timestamps
including their signers. Dates in prose stay. Managed links, mail wires,
answers, warnings, logs and SASE blocks stay behind with their children.
Bob reports skipped subtasks, dropped or carried requirements, other code
blocks, empty drawers and bullets moved up to fit the depth limit.

The editor and execution parsers must agree on one plain task. Bob may quote
punctuation with a backslash, as in `Call Bob \@work`. If the text would
still change, combine drawers or trigger another action, Bob refuses the
copy. Human output sends only the draft to stdout and details to stderr.

### Place the copy in a draft {#capture-draft-place}

To add the copy to capture text that someone is typing, pass the caret's
one-based line with `-a` / `--at` and the draft after `--`. An empty draft works.

```bash
bob capture-draft -n projects/work.md -t 12:1a2b3c4d -a 1 -- 'Buy milk @home'
```

- On an empty line between items, the copy goes there. On a line with only
  spaces, it goes below and the spaces stay.
- Inside an item, it goes below that item. A list under one `@route` line counts
  as one item, and so does a recipe with a blank line in its fence.
- Bob adds only the line breaks needed for one blank line on each side.

The result is always the typed draft with one insertion. Bob reads the draft
before and after, as the editor and `bob capture` would. The copy must be the
only new task, and every other item must keep its text, home, links and errors.
The copy may take the draft's `@@` home. If the first place would change
something, as when `&-` would start to name the copy, Bob tries the end of the
draft. If that fails too, it refuses with `draft_would_change` and says why:

- the draft is a `%t` template;
- its `@@` home holds no tasks, such as a notebook, an album or a prose note, or
  is still unfinished;
- a line would mean something else, such as a lone `@route^id`.

Human output prints the whole resulting draft.

### Draft JSON {#capture-draft-json}

In [JSON output](reference/json-capture.md#capture-draft), copy only `text`.
`line` is the one-based line the task is on now. `raised` counts bullets moved
up. `left_out` counts omitted roots by kind (`subtask`, `dropped_req`,
`carried_req`, `code_block`, `empty_drawer`). `notices` says both in short lines
that are ready to show, and is empty when all of the task was copied.

With `-a`, `insert` says how to edit the draft. Put `insert.text` at the end of
line `after_line`, before its line break. The title of the copy is then on line
`caret_line`. Lines start at 1. LF, CRLF and a lone CR each end one line, and the
empty line after a final break counts.

On failure, read `message` and `code`:

| Code | Why |
| --- | --- |
| `not_a_task` | `-l` is not the line of a task |
| `task_has_no_text` | Only metadata is left |
| `draft_not_exact` | Capture would read the copy as something else |
| `task_changed` | `-t` matches no single task now, or the note is gone |
| `draft_would_change` | The copy would change the draft it goes in |
| `read_failed` | The note cannot be read, or its path leaves the vault |

These exit with status 1. A bad option exits with status 2, as does an `--at` line
that the draft does not have.

## `bob capture-split`

Take one capture off a bulk draft and keep the rest. Bob returns two drafts
that each work on their own. It never writes notes or reads the clipboard.

```bash
bob capture-split -c BYTE [-b|--bob-dir DIR] [-f|--format human|json] [TEXT]...
printf 'Buy milk\n\nCall the bank @cash\n' | bob capture-split -c 12
```

`-c` / `--cursor` is a zero-based UTF-8 byte offset in TEXT or stdin. It
selects the capture at that position.

- On a blank line, that is the capture above, or the first one when nothing is
  above.
- Between session operators or template values on one line, the caret selects
  the one to its left. At the next token's start, it selects that token.
- A `@@route` line, a list's `@file` line and a `%t` template are shared, so a
  cursor there picks nothing. A lone `@file` line is a capture.

Each draft gets the shared lines it needs.

| Capture | It leaves with | The rest |
| --- | --- | --- |
| Set apart by blank lines | Its own lines | Closes up by one run of blank lines |
| Under a `@@route` line elsewhere | A leading `@@route` line | Keeps its `@@route` line |
| With `@@route` on its own lines | Its own lines | Gets a leading `@@route` line |
| A bullet under `@file` or `@file#section` | The `@file` line | Drops the `@file` line when no bullet is left |
| One link of a list, or one operator of `+2 x` | The link or operator | Keeps the others |
| A row of a `%t` template | The template | Keeps the template and the other rows |

Bob changes no other byte. SASE blocks, and tasks sent to several routes, stay
whole. A draft with one capture comes back as typed with no rest.

### When a capture can't leave alone

Bob reads both drafts again before it answers. If the split could change what a
capture means, Bob exits with status 1 and explains why.

| Code | Why |
| --- | --- |
| `split_no_item` | The cursor is on a shared line, or the draft has no capture yet |
| `split_linked` | One capture names the other, as with `&-`, `*-`, `~-`, `&^id`, or a task or note that the draft itself creates |
| `split_order` | Sending this item first could [change what happens to today](#capture-split-order), reorder a task edit and a use of that task, or pull tasks before another item files them. A run of `x=` sessions stays together |
| `split_not_exact` | A draft would change meaning on its own, or the capture wraps around another one, as in `x =` with Work Log bullets |

Bob checks what each draft means at parse time. Sending captures separately can
change their order in a note. If a later capture finishes a task, a backlink
and ID can remain that a single submission would have omitted.

#### Captures that reach today's note {#capture-split-order}

Captures that only add to today can leave in any order. Here either task can go
first, and each puts its own link in today's note:

```text
foo @sase:foo

bar @sase:bar
```

New tasks, tasks tagged `#agent`, `%n` notes, new project notes and `%z` snoozes
of a new task all just add. Bob refuses with `split_order` when the capture you
send, or one above it that reaches today, may do more than that:

- It runs a session, as `x`, `=`, `+2` and `x=5` do.
- It links, toggles, completes, moves or blocks a task that exists already.
  Even a plain `@sase:fix` can drop that task's prerequisites or move its link.
- It names its Pomodoro, as in `Build @sase:build#fix`.
- It adds a note to a task and also retypes it (`#fix`) or gives it a
  prerequisite (`&`). A plain note is fine.

A capture below can matter too. Add `x!1` to the draft above and `bar` can no
longer go before `foo`: the close completes link 1, and that would be `bar`
instead of `foo`. The same goes for anything below that starts, closes, records,
splits or merges a session, or names a Pomodoro. Taking `foo` still works.

Unfinished captures split too. One with words of its own, like
`Fix the bike @+`, counts as an addition and doesn't hold up the others. A bare
`@`, an unfinished operator like `x *` and a malformed close like `x9q` may
still change today, so Bob keeps their order.

Bob picks the place of each capture when you send it. Sending in another order
can change:

- The order of links under a Pomodoro, and of new Pomodoros.
- Where a `%n` note or a task without a type lands. With no session running, a
  `%n` note goes to the last completed Pomodoro, or to the first open one when
  none is completed. An untyped task goes to the first open one. Another capture
  may have just added a new first one.
- An open Pomodoro's automatic name, which follows the tasks linked under it.

### Split JSON {#capture-split-json}

In [JSON output](reference/json-capture.md#capture-split), `item.text` and
`rest.text` are the two drafts.

- `count` and `index` count captures as typed, from one. A template counts its
  rows, and a line sent to several routes counts once.
- `range` is where the capture lies in the input. Offsets are zero-based UTF-8
  bytes, and ranges exclude their end.
- For a bulk draft, `item.text` is `context` bytes of shared lines, then exactly
  the bytes of `range`.
- Each `cursor` is relative to its own `text`. `item.cursor` keeps the caret
  where it was in the capture. `rest.cursor` is the end of the next capture, or
  of the one above when the last one left.
- With one capture, even on a header, `item.text` and `item.cursor` pass through
  unchanged, `context` is zero and `rest` is `null`. The range still covers just
  the item.

A refusal exits with status 1. It has a `code` from the table above and a
`message` short enough to show as is. Its `item` has only `index` and `range`,
or is `null` when the cursor picks no capture. A cursor inside a character or
past the end exits with status 2 and returns only `ok` and `error`.

## Discovery commands

```bash
bob capture-pomodoros [-a|--all] [-b|--bob-dir DIR] [-f|--format human|json] [-t|--tasks]
bob capture-sections --route NAME [-b|--bob-dir DIR] [-f|--format human|json]
bob capture-targets [-b|--bob-dir DIR] [-f|--format human|json] [-v|--verbose]
bob capture-drawers --route NAME (--block-id ID | --task-ref REF) [-b|--bob-dir DIR] [-f|--format human|json]
bob capture-tasks --route NAME [-b|--bob-dir DIR] [-f|--format human|json]
```

These read-only discovery commands support interactive capture pickers. A
*route* is the canonical lowercase name for a `<route>.md` note at the vault
root; for example, route `cash` selects `cash.md`. The command-line route
options accept ASCII uppercase too and normalize it to lowercase.
`capture-drawers` reads whole-bold task drawer headers; see the [task drawer contract](task-drawers.md) for recognition, marker fields, and the capture writer form. A picker normally uses
the commands in this order. Pomodoro notes (`text %n`) skip this list and call
`bob capture` directly:

1. Run `capture-targets` and let the user choose a route.
2. For a bullet capture (`@route#`), run `capture-sections` for that route and
   let the user choose a heading. Task, sub-bullet, and Pomodoro-note captures
   skip this step.
3. For a sub-bullet capture (`@route+`), run `capture-tasks` for the route and
   let the user choose an open task. Other capture modes skip this step.
4. Optionally run `capture-drawers` for that parent (`--block-id` or
   `--task-ref`) and let the user choose a drawer title, then pass
   `--drawer TITLE` to nest under that child drawer.
5. Run `bob capture --route NAME --section TITLE -- <text>` for a bullet, omit
   `--section` for a task, or run
   `bob capture --route NAME --task-ref REF [--drawer TITLE] -- <text>`
   for a sub-bullet.

On a successful scan, `capture-targets` returns `mac_inbox` first even when
`mac_inbox.md` does not exist, followed by top-level area notes,
non-terminal project notes, notebook notes (route `stem`, `kind: "notebook"`),
then album record folders (route `dir/`,
`kind: "record"`). Each group is sorted by route. Notebooks are included
automatically by this command and route completion; the internal
`scan_capture_targets` omits them. Every row reports `is_inbox`. It is true
for the default `mac_inbox` row, `inbox.md`, and area notes whose
`parent` resolves directly to `inbox.md`. Project children and area grandchildren
report `false`. On a reference item, a bare `@` hides inboxes, with or without
`%l` and in shell completion too. Typing `@mac` still finds `mac_inbox`.

Eligible note filenames must already be lowercase and may contain only ASCII
letters, digits, `_`, and `-`. Area and project classification comes from YAML
frontmatter `type: "[[area]]"` or `type: "[[project]]"`; the equivalent bare
values are also accepted. Notebook rows come from vault-root files with
`type: "[[notebook]]"` and add `title`, `breadcrumb`, and optional `summary` and `owner`.
Nested notes, projects whose status is `done`,
`canceled`, or `cancelled` (case-insensitively), and other note types are
omitted. Record rows add `type`, optional `emoji`, and indexed note `count`;
album rows add `title`, optional `summary` and `owner`, and `breadcrumb`.
Leftover `records:` config is ignored. Invalid albums hide their own routes;
incomplete discovery hides all record routes and exits 1. Human output groups
notebook and record rows under “Notebooks” and “Record folders”. JSON has `ok`, `bob_dir`,
`count`, and an ordered `targets` array; each target has `route`, `name`,
`label`, `kind`, `is_default`, `is_inbox`, `status`, `relative_path`,
`project_name_aliases` (the note's external names, `[]` when it has none;
human output shows them as `aka bob-cli`), optional `parent` (the
target note's own frontmatter parent route, omitted when absent), and optional
`sase_project` (the target note's own frontmatter value, never one from a parent,
omitted when absent). `--verbose`
reports top-level Markdown files omitted because their filename is not a valid
route, plus `project_name_aliases` problems (malformed entries, duplicate
claims, and shadowed aliases); other omissions remain silent. See
[`docs/projects.md`](projects.md) §"External names (`project_name_aliases`)".

`capture-sections` lists each parsed ATX heading (H1-H6) except a heading
titled exactly `Tasks` and the generated status-group headings below a `Tasks` heading
(`Review`, `In Progress`, `Next`, `Next & In Progress`, `Blocked`, and
`Done & Canceled`), in document order. It ignores headings in YAML
frontmatter and fenced code blocks. Route input is normalized to lowercase,
and a missing note successfully returns an empty list. JSON output has `ok`,
the normalized `route`, `count`, and an ordered `sections` array whose entries
each have `title` and `level`.

`capture-tasks` lists open Obsidian Tasks entries in document order, including
indented sub-tasks. Done and canceled tasks are omitted; Todo, In Progress, and
On Hold statuses are included, and an unknown status symbol is treated as an
open Todo. Route input is normalized to lowercase, and a missing note
successfully returns an empty list. Human output groups tasks beneath their
nearest ATX heading and shows status, block ID, and status name without emitting
color escapes when piped. JSON output has `ok`, `route`, `relative_target`,
`count`, and an ordered `tasks` array. Each task has `ref` (`<line>:<digest>`),
`line`, nullable `block_id`, `status_symbol`, `status_name`, `status_type`,
`text`, nullable `section`, indentation `depth`, and `child_count`. When the
note has an [idea note](idea-notes.md#in-the-pickers), its tasks follow with an
`ideas` section and a `note_path`, which their `ref` and `line` count in. The ref is
the picker-safe value accepted by `bob capture --task-ref` and
`bob capture-task-id --task-ref` and can recover when unrelated edits shift
the task's line.

`capture-pomodoros` lists Pomodoro ledger entries from today's daily note. The
daily note is selected exactly as `bob capture` selects it: `BOB_DAY_FILE` when
set and nonempty, otherwise `<bob-dir>/YYYY/YYYYMMDD.md` from `BOB_NOW` or the
local date. Open entries are listed by default; `--all` includes completed
entries. A missing daily note or a missing `## Pomodoros` section returns a
successful empty list with one warning naming the file, so picker callers can
degrade to "nothing to choose" without showing an error dialog. When the day
has more than one open timed Pomodoro, no entry is marked current and the
result includes a warning.

Human output shows one row per entry with the name, selector slug, time range
or `planned`, and `current`, `completed`, child-link-count, or `empty` badges,
without emitting color escapes when piped. JSON success is a single versioned
object with `ok`, `schema_version` `1`, `day_file`, `relative_day_file`,
`count`, `warnings`, and an ordered `pomodoros` array. Each Pomodoro has `ref`
(`<line>:<digest>`), `line`, `state` (`open` or `completed`), `status_symbol`,
nullable `name`, `slug`, `selectable`, nullable `time_range`, `placeholder`,
`is_current`, `child_count`, and `task_link_count`. `task_link_count` is the size of the numbered Task Link lineup that a plain `x` close indexes, the same count as `pomodoro_close.task_links`, present as an integer only on the `is_current` entry and `null` elsewhere. Editors use it to know whether close task numbers can be multi-digit. The ref is stale-safe: a later write command
can resolve exact line plus digest first, then a unique shifted digest match.
The top-level `max_task_link_count` is the largest numbered Task Link lineup among
today's open entries (the running session and every placeholder), or `0` when none is
open. It is always an integer, including without `--tasks`. An `x=` record closes one of
those rows or a fresh row with no links, so editors use this bound to decide whether an
`x=` close task number can be multi-digit.
Named Pomodoros use the same slug rules as task drawers — ASCII-lowercase,
whitespace collapsed to `-`, whole-slug matching before the first slug-prefix
match — with `+` also allowed in the selector. Entries whose names produce
untypeable slugs stay in the list with `selectable: false`.

With `-t/--tasks`, `capture-pomodoros` resolves each listed entry's Task Links
into agenda views. The top level adds `date` (`YYYY-MM-DD`, from the day file's
name or today), `intentions` (an array of display strings, empty when the note
is missing or has no intentions), `headline` (the first intention's display
text, or `null` when the list is empty; omitted along with `intentions` without
`--tasks`), `day_span` (the shared live Gap Time block, with `as_of` in RFC 3339
when the note is today), and `completed_summary` (`count` of completed ledger entries and
their summed `minutes`: each worked entry's recorded `[t:: Nm]` or stopwatch
duration; off-clock sessions contribute to neither Worked count nor minutes).
Its deprecated `untracked_count` remains, and new `off_clock: {count, minutes}`
reports completed off-clock sessions with their recorded durations. Each
off-clock timed entry adds `off_clock: true` while retaining deprecated
`tracked: false`; both flags are omitted for worked entries and placeholders.
Each entry adds a derived `homes` object (the shared R9 shape from
[Pomodoro homes](pomodoro-homes.md): `state`,
`kind`, `label`, nullable `chip` and `hue`, and `parts`). Open entries are a
forecast; completed entries are an attribution with `minutes` on each part.
Human output prints the compatible headline as one bold line under the header
when present, and appends a dim chip with its forecast `○` or attributed `●`
dot after the entry name when `chip` is set. It also paints one day ribbon from
`day_span`: worked sessions, off-clock sessions, gaps, and today's live edge;
when the day has no span, the line gives the engine's no-span summary. It uses
color on a TTY and plain text when piped. The schema stays version `1`.
Calls without `--tasks` omit `homes`. When the day note has an `## Events` section,
`--tasks` also adds a top-level `events` object; without that section the key is
omitted. Human output places a compact Calendar block before the Pomodoro rows.
The Calendar block appends each buffer label after its meeting time and keeps an
event visible through the end of its buffer. Event Task row phases and focus
continue to use the meeting span.
Each entry also adds `role` (`current`, `next`,
`later`, `open`, or `completed`), naive `starts_at`/`ends_at` datetimes
(`"YYYY-MM-DDTHH:MM"` for timed entries, `null` otherwise; both keys are always
present with `--tasks`, and an end before the start rolls to the next day),
`retired_link_count`
(struck single-link lines), `notes` (session notes: sub-bullet lines that are
neither items nor retired links nor descendants of an item), and `items` (every
line the `x` recognizer accepts: any depth, plain, deferred `[[T]]#`, or
embedded, unstruck, outside fences). Each item carries its operator `index`, the
1-based `ledger_line` and entry-relative `ledger_depth`, the `marker`
(`plain`, `deferred`, or `embedded`), the verbatim `block_link`, the
`resolution` (`resolved`, `missing_note`, `ambiguous_note`, `missing_block`,
`duplicate_block`, `not_a_task`, or `unreadable`), the vault-relative
`relative_target`, the 1-based task `line`, the `block_id`, the clean title
`text`, `status_symbol`, `status_name`, `status_type` (the same uppercase labels
`capture-tasks` uses), the first 150 task block `lines` (`lines_truncated`
counts the rest), the link line's `ledger_notes`, and a human
`warning` for any non-`resolved` resolution. A display line has `text` (task
lines use the clean description, bullets the body after the list marker, other
lines the line without indentation), relative `depth`, `kind` (`bullet`,
`task`, `text`, `code`, or `log_marker`), `status_symbol` on task lines, and a
`work`/`schedule`/`rotten`/`reopen`/`agent` `log` tag on managed log markers and their subtrees.
Requirement rows add the same optional `req: {depth, state}` object as
capture preview block lines (`depth` is the recognizer depth; `state` is
`pending` / `met` / `moot` / `dropped` / `carried` / `excluded`), plus
`req.created_at` when the req has a valid
[birth minute](task-instants.md#requirement-readers). `kind` stays
unchanged for older clients, and `text` keeps the `[c] ` lead before the
[semantic req text](task-instants.md#semantic-req-text), so a req's
`created_at` field, trailing `^anchor`, and converted note lead never
reach it. The idle agenda draws the
diamond from this annotation and never infers a requirement from `[ ]`.

A display line with an unfinished [TODO](task-todos.md) adds `todo_marks`, one
entry per marker in order. An item carries the same key for its `text`, and a
Snoozed row for its `title`:

```json
{
  "text": "*2026-12-23 17:12* — TODO: athena + apollo configured",
  "todo_marks": [{ "header_range": [23, 28], "body_ranges": [[29, 55]] }]
}
```

`header_range` covers the marker, and `body_ranges` the parts of the text after it
that a client warms. Both are half-open UTF-8 byte ranges into that text. A mark in
a closed task adds `"faded": true`. Items and Snoozed rows with at least one TODO
also add `todo: {count, armed}` for the pill. `count` covers the whole task,
including lines past the 150-line cut, and `armed` is true on an open task tagged
`#agent`. All of these keys are omitted when there is nothing to show.

Bob follows the TODO contract exactly, so a client needs no detector. A session or
ledger note belongs to no `#task` and never has a mark, and neither does an embedded
checkbox that is not a `#task`. Bob also leaves the marks out when it cannot place
them on a cleaned title with certainty.

<a id="agenda-marks"></a>

A row about a task also carries `marks`, what Obsidian draws beside a link to that task:

```json
{
  "text": "Fix the parser",
  "todo": { "count": 2, "armed": false },
  "marks": [
    {
      "kind": "agent", "place": "after", "order": 40,
      "glyph": "robot", "badge": "check", "tone": "good",
      "text": "@apollo", "hue": "orange",
      "label": "agent-example · Ready for review · apollo · 1 evidence item"
    },
    {
      "kind": "todo", "place": "after", "order": 50,
      "text": "TODO 2", "style": "todo", "label": "2 TODOs"
    }
  ]
}
```

Resolved items and Snoozed rows can have an agent mark, a TODO pill and an off-clock
mark. The task lines in `lines` can have the first two. The
[field table](task-link-marks.md#mark-fields) defines each key, and
[Which marks go where](task-link-marks.md#mark-surfaces) says which marks a client makes
from other fields. The TODO pill repeats `todo`, which stays for older clients. `marks`
is omitted when it is empty.

Titles leave out the task's agent links, because the agent mark stands for them.
`todo_marks` ranges count from the title as sent.

With `--tasks`, the top level also includes `snoozed`, with `rows` and
`next_wake_at`. The block is present even when the daily note has no Snoozed
section; then `rows` is empty and `next_wake_at` is null. Each row is an
Asleep, Due, or Blocked item from today's `## Snoozed`, sorted by target and
source order, with `title`, resolved vault-relative `route`, `block_id`,
four-digit `target`, RFC 3339 `wake_at`, `state`, and authored child `notes`
rendered as agenda display lines. `wake_at` uses Bob's timezone and the
snooze fold/gap policy; it is null for a hand-authored target in a DST gap.
`next_wake_at` is the earliest live target and excludes Blocked rows. The
block stays separate from Pomodoro items and does not add tasks to Today.

When a well-formed struck history row from today's Snoozed section resolves
to an open task linked by an open Pomodoro, the matching `items[]` entry adds
`woke_at` (`HH:MM`) and `snoozed_target` (`HHMM`). Matching uses resolved
vault-relative route plus block ID, so link aliases and alternate spellings
work. Malformed, unresolved, duplicate-ID, and non-open task history is
ignored. If multiple hand-authored history rows match, the latest wake time
wins and a later source row wins an equal-time tie. These optional facts do
not expire in the CLI payload and are omitted without a match.

An item linked to an Event Task in today's daily note also carries `event` with
its `time_range`, naive `starts_at`/`ends_at`, `off_clock` and deprecated
`untracked` flags, and clean `title`; buffered Event Tasks add `buffer` with
`before_minutes`, `after_minutes`, the buffered `time_range`, and buffered
naive `starts_at` and `ends_at`; other items omit this field.

The top-level `events` object has `synced_at` (the Events stamp time or `null`),
`all_day` context rows (`line`, `title`, and nullable `qualifier`), and timed
`rows`. Event Task rows carry their `line`, nullable `block_id`, `kind`, nullable
`qualifier`, `title`, `time_range`, naive `starts_at`/`ends_at`,
`duration_minutes`, `phase` (`ended`, `running`, or `upcoming`), nullable task
`status_symbol`/`status_type`, `off_clock` and deprecated `untracked`, nullable `root`/`home`, nullable
`join_url`, `calendar_url`, and `location`, and nullable `pomodoro` attribution
(`line`, `role`, and lineup `index`). Every started, non-cancelled Event Task
row with a `^id` also carries `event_ref` (the exact EVENT token, for example
`20261123#^standup`) and `meeting_notes` (`{"state": "missing"}`, or
`{"state": "filed", "note", "task"}` with the vault-relative reference note
and the reading task as `<note>#^<id>`). Unstarted rows, rows without a `^id`,
cancelled rows, and context rows omit both fields. Timed context rows use
`kind: "timed_context"` and have no task status or Pomodoro attribution.
Buffered Event Tasks add `buffer` with `before_minutes`, `after_minutes`, the
buffered `time_range`, and buffered naive `starts_at`/`ends_at`; rows without a
nonzero buffer omit it. The row's own time fields, duration, phase, and focus
remain on the meeting span.
`focus` is the row index of the earliest running open Event Task, or the next
upcoming open Event Task. `gap` reports free minutes to that event's buffered
start, from the running Pomodoro's end or the next five-minute slot when no
Pomodoro is running; it advances past any open Event Task buffer already in
progress. `fits` is the largest plain five-minute `=N` start and is present
only while idle. `conflict` identifies a running non-MEET Pomodoro that newly
overlaps the focus event's occupied span, and reports its overlap minutes plus
`buffer_part` (`before` or `after`) when the overlap lies wholly inside one
buffer. `start_hint` is `=meet` when the focus event's buffer starts within 25
minutes and `x =meet` once that buffered start has passed, when the focus event
is linked under a non-running MEET. `refresh_at` is the next meeting or buffer
boundary. Empty optional values are `null`, and the schema remains version `1`.

The `events` block is derived read-only from the daily note. It adds no calendar
fetch and does not write the vault.

Numbering follows the session operators exactly: on the current entry `index`
is the `x` number, and on every other open entry it is the `=` lineup number
matched by ledger line (`null` where that rule numbers nothing, such as deferred
or nested links on a non-current entry). Later entries are numbered too, because
`=NAME~K` drops by those same lineup numbers. `--all --tasks`
is allowed; completed entries report `role: "completed"` with empty `notes`
and `items`. Resolution never fails the command: each distinct note is read and
scanned once per filter mode (embedded links resolve with the global filter
cleared), empty link targets resolve to the daily note, and one bad link
becomes that item's `resolution` and `warning` while a missing daily note or
missing `## Pomodoros` section keeps the successful empty list with a warning.
When the daily note has a `## Pomodoros` section, the top level also adds
`plan_budget` with `status` and `links`. The `links` meter contains the saved
open-ledger on-clock `count`, `off_clock`, configured `cap`, and `over` flag (`count > cap`). It uses
the same `plan.max_links` limit loaded by capture (10 by default),
and the counting rules in [Plan budgets](plan.md); it does not include capture
growth, destination, or warning details. Empty and completed-only ledgers include
real zero counts. A missing daily note or section omits the budget. If the plan
configuration is invalid or unreadable, the agenda remains available, omits
`plan_budget`, and adds one bounded `plan budget unavailable: ...` warning. A
missing config file uses the loader's defaults. Calls without `--tasks` neither
load plan configuration nor include the budget. When that `links` meter is over
its cap and the ledger is today's, the top level also adds `today_walk`: the
exact `t` object `bob walks -f json` reports for the same saved note, for example
`{"family": "t", "name": "today", "available": true, "attention": true, "tier":
"over", "label": "Today: 12/10 links · 2 over limit", "counts": {"links": 12,
"cap": 10, "excess": 2}}`. It is projected from the budget already computed here,
with no walks scan. The key is omitted when the meter is calm or missing, when a
`BOB_DAY_FILE` override is dated for another day, and without `--tasks`; see
[Walk attention](walks.md#t-today). The budget depends on both the
daily-note contents and plan configuration; the rest of the agenda is derived
from its existing note inputs.

`capture-drawers` lists the direct-child task drawer bullets of one parent
task in document order, recognizing whole-bold headers. Each JSON row reports its `marker`. When the parent is the project note's own
`^prj` task it lists the note's eligible `##` sections instead. Exactly one of `--block-id`/`-i` or
`--task-ref`/`-t` is required; the parent lookup and error messages match
`bob capture` (missing ID with a close-match suggestion, duplicate ID, non-task
block ID, stale or ambiguous ref). A resolved task with no drawers returns a
successful empty list so a picker can skip the chooser. Human output uses cyan
titles and dim slugs plus child counts, with a `No drawers found.` empty
state. JSON success is a single versioned object with `ok`, `schema_version`
`1`, `route`, nullable `block_id` (null when the parent was resolved by
`--task-ref` and still has no ID), `ref`, `count`, an ordered `drawers`
array, and a `recent` array of catalog drawers absent from the task. Each
drawer has `title`, `key`, `slug`, `marker`, `line`, and `entry_count`; each recent row
has `title`, `key`, `marker`, `note_count`, and `last_seen`. JSON failure is
`{"ok": false, "error": "..."}`.

## `bob capture-templates`

```text
bob capture-templates [list] [-f|--format human|json]
bob capture-templates show TEMPLATE [-f|--format human|json]
bob capture-templates save [-f|--format human|json] [TEXT]...
bob capture-templates delete TEMPLATE... [-f|--format human|json]
bob capture-templates clear [-f|--format human|json]
```

The group is a capture-protocol sibling of `bob capture`; its verbs must stay
under `capture-templates` because free-text `bob capture` accepts arbitrary
text. `list` is the default and is read-only. An older bob reports an
unrecognized subcommand for `bob capture-templates` and exits 2. `show`
writes an unstyled draft to stdout. `save` reads TEXT joined with spaces, or
stdin when TEXT is absent. `delete` resolves numeric selectors against the
locked list at write time. All commands support `-f|--format human|json`.
JSON errors use `{"ok":false,"error":"...","code":"..."}`.

`list -f json` is the app protocol: each entry includes the insertable `draft`,
the UTF-8 byte `cursor`, `field_count`, `line_count`, the first row's `route`,
and `spans` computed by the same parser as `capture-parse`. Clients render and
insert these values directly instead of parsing template syntax. Saving is
controlled by `capture.max_saved_templates`; a newer schema blocks writes but
still permits reads, and `clear` remains available as the explicit reset.

```json
{
  "ok": true,
  "schema_version": 1,
  "capacity": 36,
  "saving": true,
  "file": "/Users/bryan/.local/state/bob-cli/capture/templates.json",
  "templates": [
    {
      "index": 1,
      "id": "9c1f0e2a7b3d",
      "text": "Apply to {0}! @job^apply-{1}\n- **URL**: {2}",
      "draft": "Apply to {0}! @job^apply-{1} %t\n- **URL**: {2}\n\n",
      "cursor": 48,
      "field_count": 3,
      "line_count": 2,
      "route": "job",
      "spans": [{ "start": 9, "end": 12, "kind": "template_placeholder", "field": 0 }],
      "first_saved_at": "2026-10-16T09:12:44-04:00",
      "last_used_at": "2026-10-16T09:40:02-04:00",
      "use_count": 3
    }
  ],
  "warnings": []
}
```

`show -f json` returns `{"ok":true,"template":...}`. `save -f json`
returns `saved: {id,status}` and the new entry; `status` is `new`, `updated`,
or `replaced`. A new explicit save starts with `use_count: 0`. Delete returns
the deleted ids and any unresolved selector strings in `missing`; clear
returns the number of entries removed. Error JSON includes `ok: false`,
`error`, and `code`: `saved_template_not_found` exits 1; `saved_template_not_template`,
`saved_templates_disabled`, existing `template_*` definition errors, and an
unknown alphabetic option such as `--flag` or `-z` where the draft would begin
(`saved_templates_unknown_flag`) exit 2; `saved_templates_newer_schema`,
`saved_templates_busy`, and
`saved_templates_io` exit 1.

## `bob capture-task-id`

```bash
bob capture-task-id (--route NAME | --note-path PATH) --task-ref REF --block-id ID [-b|--bob-dir DIR] [-f|--format human|json] [-d|--dry-run] [-a|--allow-closed]
```

Assigns a user-authored Obsidian block ID to one open task or notebook note in a Bob note.
This is the only write needed to turn a missing-ID `capture-complete --all-tasks`,
`task_link`, `task_parent`, `task_dependency`, `blocked_task`, `task_complete`, or `wikilink_task` candidate into an identified task, or a missing-ID note-scoped `@nb+` candidate into an identified note. The command validates
`--route` (or `--note-path`) and `--block-id` with Bob's shared grammar (`A-Z`, `a-z`, `0-9`, and `-` for the
ID; routes also allow `_`), resolves `--task-ref` with the same stale-safe
`<line>:<digest>` recovery as `bob capture --task-ref`, and then confirms the
task is still open and still lacks an ID, or the note is an eligible note bullet and still lacks an ID. An ID already used anywhere in the
target note — including a non-task `^anchor`, headings, and plain bullets — is rejected, and so is one used by the other note of an
[idea-note pair](idea-notes.md#block-ids). Success appends
` ^<id>` to the resolved physical task or note line, preserves that line's ending and
every unrelated byte, and replaces the note with one same-directory temporary
file rename. The write is observable only after that rename completes.
`--dry-run` returns the same success shape without writing.

`--route` names a routable vault-root file. `--note-path` names the exact
vault-relative path of any task- or note-bearing note, so nested, case-sensitive, and
quoted paths round-trip exactly without the lowercasing route parser; the two
flags are mutually exclusive. `--allow-closed` additionally permits
Done/Cancelled tasks, such as Closed rows in the `((`, `~`, and `~~` pickers,
without reopening them, and never applies to non-task lines or notebook notes. The previous daily
snapshot stays read-only and fails with a guarded refusal, as do traversal,
absolute, ambiguous, and symlink-escaping paths.

JSON success is a single versioned object with `ok`, `schema_version` `1`,
`dry_run`, `route` (in `--route` mode) or `note_path` (in `--note-path`
mode), `relative_target`, the backend-formatted `dependency_replacement`
(`&note:id`, quoted when the locator needs it), the backend-formatted
`blocked_task_replacement` (`*note:id`, quoted when the locator needs it),
the backend-formatted
`complete_replacement` (`!note:id`, quoted when the locator needs it, in
both modes) for splicing the new ID into the Complete picker, the
backend-formatted `relation_to_replacement` (`~note:id`) and
`relation_from_replacement` (`~~note:id`), quoted when the locator needs
it, for splicing the new ID into the relation pickers, the
backend-formatted `wikilink_replacement` (`[[note#^id]]`, the shortest
unambiguous Obsidian block link, in both modes) for splicing the new ID
into the Task Wikilink Picker, the canonical
`block_id`,
the updated one-based `line`, the updated `ref`, and a `task` object with
the same picker metadata as `capture-tasks` after the assignment. In `--route`
mode it also returns `parent_replacement` (`@route+block-id`, or `@nb+ID` for notebook notes) for resuming a
parent-task or note picker; this field is omitted in `--note-path` mode. Notebook assignments additionally carry `item_kind: "note"`. JSON
failure is `{"ok": false, "error": "..."}` and is write-free, as are stale,
ambiguous, terminal, already-identified, duplicate, missing, unreadable-note,
and read-only-snapshot errors.

## `bob capture-pomodoro-name`

```bash
bob capture-pomodoro-name --pomodoro-ref REF --name NAME [-b|--bob-dir DIR] [-f|--format human|json] [-d|--dry-run]
```

Assigns a canonical ALL-CAPS name to one open, unnamed Pomodoro in today's
daily note. This is the only write needed to turn a nameable Pomodoro picker
candidate into a selectable named Pomodoro. The command canonicalizes `--name`
by trimming, collapsing internal whitespace to a single space, and
ASCII-uppercasing, then requires the Pomodoro-name grammar
(`A-Z`, `0-9`, spaces, tab, and `& ' ( ) + , . / -`, starting with a letter or
digit, with at least one letter). `+` is allowed in the rest of a Pomodoro
name, not as the first character. It never takes the drawer sentence
punctuation (`?`, `!`, `;`, `:`).
Uppercasing is deliberate: the vault's named-Pomodoro convention is ALL-CAPS,
and case cannot affect the selector slug.

The daily note is selected exactly as `bob capture` selects it: `BOB_DAY_FILE`
when set and nonempty, otherwise `<bob-dir>/YYYY/YYYYMMDD.md` from `BOB_NOW` or
the local date. `--pomodoro-ref` uses the same stale-safe `<line>:<digest>`
recovery as `bob capture-pomodoros`. The selected entry must still be open. An
entry that already has a selectable name is refused so callers type `#<slug>`
instead of renaming. A named-but-untypeable entry is the exception: naming it
is the repair, and the command replaces the existing em-dash tail rather than
appending a second one.

Success appends ` — NAME` to the resolved physical line after trimming that
line's trailing spaces, preserves that line's ending and every unrelated byte,
and replaces the note with one same-directory temporary file rename. The write
is observable only after that rename completes. The command re-scans the
written contents and refuses to report success unless the entry now parses with
the expected name and slug. `--dry-run` returns the same success shape without
writing.

Naming an entry that holds Task Links applies the shared retype rule (D6
Enter) to each linked task whose type the new name does not include: a
container or label result retypes nothing, otherwise the task gains
`[type:: X]` or clears to its inherited type, catalog-spelled. A label or
container result keeps the task's type. A linked
[question](questions.md#the-type-is-protected) keeps its type and adds it to
the name, so naming an entry `BUILD` can produce `BUILD + QUESTION`; a MEET
name never grows, so the question stays under it with a
`question_keeps_type` warning. If the entry is already timed, its
clock key is recomputed from the counted links after these retypes; dry-run
returns the same post-image. Other effective-type changes keep a running
entry's key until close re-stamps it. Ctrl+X merges only add types, so they
never retype.

JSON success is a single versioned object with `ok`, `schema_version` `1`,
`dry_run`, `day_file`, `relative_day_file`, the canonical `name` as written
(including types that questions added), the `slug` to
type, the updated one-based `line`, the updated `ref`, a `pomodoro` object
with the same picker metadata as `capture-pomodoros` after the assignment,
`warnings` when a `types:` vocabulary is configured and the name is
outside it (`theme_not_configured`, omitted when empty), `retyped[]`
(omitted when empty) with each retyped task as
`{route, block_id, action, theme}` where `action` is `set` or `cleared` and
`theme` the new effective type, and `merged` (omitted when no question grew
the name) as `{before, after, added[]}`. Human output prints `N tasks become TYPE`
plus per-task rows after the success lines, then any warnings.
`--dry-run` returns the same success shape without writing.
JSON failure is `{"ok": false, "error": "..."}` and is write-free, as are
stale, ambiguous, completed, already-named, missing-note, missing-section, and
unreadable-note errors.

A `%p<N>` capture writes `[?]` when it rolls a scheduled date; unscheduled task
captures remain `[ ]`, and unscheduled Pomodoro-linked tasks remain `[*]`.
Project notes and their `^prj` lifecycle tasks are covered in
[projects.md](projects.md). The command index lives in the
[CLI reference](reference/cli/index.md) and environment variables in
[configuration](reference/configuration.md).
