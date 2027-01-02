---
title: Capture syntax
description: Index of bob capture tokens with syntax, examples, and links into the capture contract.
---

# Capture syntax

`@` routes; `#` names sections, drawers, or types; `%` selects directives.

Examples use `BOB_NOW=2026-10-20 12:00:00` and `TZ=UTC`. Options come first;
unknown alphabetic options fail. `--` makes `-o` and `--flag` text.

## Token index

| Token | Meaning |
| --- | --- |
| [Bare public URL](#bare-public-url) | Requires a named parent to queue |
| [`URL @route` / `@route URL`](#url-at-route) | Route the reference |
| [`URL %l` / `URL %l @route`](#url-listen) | Request narration for a reference |
| [`-r route`](#cli-route) | Force URL or task route |
| [`@@route`](#global-route) | Default destination for unrouted items |
| [`%t`](#template) | Expand one capture per template row |
| [`%`](#percent-picker) | **Picker:** choose a capture directive |
| [`#`](#hash-picker) | **Picker:** choose a task type |
| [`@route`](#at-route) | Task to `<route>.md` |
| [`@<digit><query>`](../capture.md#route-scopes) | **Picker:** configured route scope; select a destination before capture |
| [`@dir/` / `@dir/^stem` / `@dir/stem`](#record-notes) | Record create, explicit stem, or update |
| [`@route#Section` / `@route#section^id`](#at-route-section) | Bullet under a matching/new heading |
| [Notebook `@route`, `@route#section`, `@route^id`, `@route+id`](../notebooks.md#capture) | Notebook note, section, ID, or child |
| [`@route#`](#at-route-any-section) | Bullet under the first eligible heading |
| [`@route^block-id`](#at-route-caret) | New task with explicit block ID |
| [whole-draft `@route^block-id`](#at-route-caret-goto) | **Go To:** open the block in Obsidian |
| [`@route:block-id`](#at-route-colon) | New Next task and Pomodoro Task Link |
| [`@route:block-id#pomodoro`](#at-route-colon-named) | Same under a named Pomodoro |
| [`@route:block-id=<X>` / `@route:block-id=name`](#at-route-colon-start) | Same, then start the session |
| [`@route:block-id` with no other text](#link-existing) | Link an existing task into today's ledger |
| [`^route:block-id`](#caret-active-task) | Active-task link spelling |
| [`:<query>`](#colon-picker) | **Picker:** choose an open task to link |
| [`+query`](#plus-parent-picker) | **Picker:** choose a parent task |
| [lone `+`](#lone-plus) | Editor parent picker; Escape leaves `+5m` unchanged |
| [`&note:block-id`](#ampersand-prereq) | Add a prerequisite to the captured task |
| [`&` / `&query`](#ampersand-picker) | **Picker:** choose a prerequisite |
| [`^route:block-id &note:id`](#add-prereq-existing) | Add prerequisite to an existing task |
| [`*note:block-id`](#star-blocks) | Captured task blocks the named task |
| [`*query`](#star-picker) | **Picker:** choose a blocked task |
| [`^route:block-id *note:id`](#star-existing) | Existing owner blocks an existing task |
| [`~note:block-id`](#tilde-link) | This task links to that task, with an optional label |
| [~note:block-id\|\|label](#tilde-link) | Hide the label from suggestions after capture |
| [`~~note:block-id`](#tilde-tilde-link) | That task links to this task, with an optional label |
| [`^route:block-id ~note:id`](#tilde-existing) | Relate an existing owner |
| [`!` / `!query`](#bang-picker) | **Picker:** choose a task to complete |
| [`!note:block-id`](#bang-complete) | Complete a task, optionally recording past work with `-T` |
| [`- answer::`](#bang-answer) | Answer and close a question |
| [`+[N]`](#plus-adjust) | Extend today's timed Pomodoro |
| [`-[N]`](#minus-adjust) | Shorten today's timed Pomodoro |
| [`++[N]`](#plus-plus-shift) | Shift the session later |
| [`--[N]`](#minus-minus-shift) | Shift the session earlier |
| [`=` / `=<X>`](#equals-start) | Start next Pomodoro or restart |
| [`=name`](#equals-named) | Start a named Pomodoro |
| [`=/[base][#type…]`](#equals-split) | Split types into separate planned Pomodoros |
| [`=*[source][#destination…]`](#equals-merge) | Merge the next planned Pomodoro or named destinations into one open session |
| [`~<K>`](#tilde-drop) | Drop queued Task Links from the start |
| [`x`](#x-close) | Close today's timed Pomodoro |
| [`[N]x`](#nx-close) | Close at N blocks |
| [`x=E[s][!][=X]`](#recording-past-pomodoros) | Record past work; optionally attach existing tasks |
| [`x!<M>`](#x-complete-links) | Close and complete Task Links |
| [`x*<P>`](#x-park-links) | Close and park Task Links |
| [`x~<K>`](#x-drop-links) | Close and drop Task Links |
| [Work Log](#x-work-log) | Log work while closing a session |
| [`+2 x` / `x =`](#operator-chain) | Chain session operators on one line |
| [`@route:block-id=x`](#link-then-close) | Link task, then close |
| [`@route^block-id@`](#project-note-seal) | Project note; notebook with `%n` |
| [`@route:block-id@`](#project-note-offer) | Create project note and offer open tasks |
| [`:id`](#project-colon-child) | Project-note child: name, Next, link |
| [`^id`](#project-caret-child) | Project-note child: name only |
| [`@route+block-id`](#plus-child) | Child bullet under a task |
| [`@route+id %o:<tag>`](#plus-tag-existing) | Tag an existing task |
| [`@route+id @route+id`](#plus-child-target-run) | Apply capture to a target run |
| [`@a+x @b+y > @c` / `@a+x @b+y > @c+id` / `@a+x > @c+id#drawer` / `@a+x > @c#section` / `@a+x > @album/record`](#transfer) | Move, merge or link |
| [`T < @a+x @b+y`](#merge-in) | Merge into the new task |
| [`@route+block-id#drawer`](#plus-child-section) | Child inside a task drawer |
| [`- #drawer` / `- #Section`](#drawer-bullets) | Drawer, or notebook section under `@nb`/`%n` |
| [`- [ ] text`](../capture.md#requirement-bullets) | Requirement |
| [`@route+block-id` with no other text](#plus-ensure-next) | Ensure Next; move its Task Link |
| [`@route+block-id!`](#plus-toggle) | Toggle the task's Pomodoro Task Link |
| [`%n`](#trailing-hash) | Pomodoro note, or notebook with `@parent^id@` |
| [`%f` / `%f0`](#percent-fresh) | Fresh Next, or fresh Ready P0 that skips today's walk |
| [`%s` / `%s<N>`](#percent-schedule) | Schedule N days ahead; checkbox tasks start Blocked |
| [`%sase:` / `%sase!`](#sase-block) | Set or clear a recipe |
| [`%z<when>`](#percent-snooze) | Snooze until later today |
| [`%p` / `%p<N>`](#percent-priority) | Set priority and roll scheduled date |
| [`%o:<tag>`](#percent-tag) | Add a catalog tag |
| [`%c` / `%c<N>`](#percent-clipboard) | Clipboard, history or saved clips |
| [`#<type>`](#hash-type) | Type a task or retype its target |

Draft-local targets (`&-` / `&^id`, `*-` / `*^id`, `~-` / `~^id`, `~~-` / `~~^id`) name same-capture tasks; see [draft-local references](json-capture.md#draft-local-refs).

## Overloaded markers

| Marker | Context | Meaning |
| --- | --- | --- |
| `+` | `+[N]`, `++[N]`, `+query` | Resize, shift, or open the parent-task picker |
| `,` | Parent picker; glued `@route:id` / `@route^id` | Alias `+`; continue target runs with ` +`; change `:`/`^` to `+` |
| `.` | Mac Capture picker positions | `@` before route, `^` after route, `&` spaced after route; Work Log head `*`; spaced `;` gives `*` |
| `+` | `@route+id`; typed-last owner; after `#name` | Child/Ensure Next, typed-last alias, or name suffix |
| `%n` | Item edge; `@parent^id@` | Pomodoro note; create a notebook |
| `#` | `@route#Section`, edge `#type`, existing-task `#type` | Heading, task type, or retype |
| `#` | `@route+id#drawer`; `- #drawer`; `x=#"NAME"` | Drawer, drawer shortcut, or exact past-session name |
| `@` | `@route`, `@@route`, `URL @route`; after project owner ID | Note, draft, or reference route; project seal (`:id@` offers tasks) |
| `@` | `x@N` | Close keep-list; `@` is retired as start or past timing |
| `%l` | URL | Request companion audio |
| `*` | `*note:id`, `x*`, `=*source` | Block task, park links, or merge sessions |
| `/` | `=/base#type` | Split a merged session |
| `*` | Line-initial bare `*` | Markdown bullet, not a blocked-task marker |
| `~` | [`~note:id`](#tilde-link), `x~`, `=~` | Link tasks or drop links on close/start |
| `~` | `~/path`, `~5m`, mid-line `~x:y` | Not relation syntax |
| `~~` | `~~note:id`; `~~old~~` | Reverse relation; strikethrough |
| `!` | `!note:id`, `x!`, `x=E!` | Complete task/links or permit closed-edge repair |
| `%` | Bare `%`; any `%<letter>` directive | Directive picker: item and task directives |

Contract: [Grammar at a glance](../capture.md#grammar-at-a-glance).

## Incomplete input versus executable syntax

`capture-parse` reports unfinished pickers in `needs`. Capture requires a
selection. `x~`, `=~`, `x@` and `=#` are incomplete. `=bugs` is complete.

Signed counts with extra prose (`+2 more`, `=3 more`) error; signs or `=` before
prose (`Plan +5`, `= foo`) stay text. Uppercase `X` never closes.

## Retired and rejected forms

| Typed | What happens |
| --- | --- |
| `==`, `==<X>`, `==#name` | Retired restart/swap; write one `=` (`=`, `=3`, `=bugs`) |
| `=NAME@N`, `=<N>#BARE` | Retired named-start spellings; glue timing to a bare name (`=bugs3`, `=3bugs`) |
| `==x` | Error: close with `x` |
| `@route^id+` / `@route:id+` (with or without `#pomodoro`) | Retired project-note forms; write `@route:id@` to choose which tasks to link or `@route^id@` to link none |
| `@route^id#pomodoro@` / `@route:id#pomodoro@` | Error: the seal goes right after the ID (`@route:id@#pomodoro`) |
| `@route::id` | Retired ordinary block-ID form; write `@route^id` |
| `s:<N>` | Retired; write `%s<N>` |
| `z:<when>`, bare `z:` | Retired; write `%z<when>` |
| `$<N>`, bare `$` | Retired; write `%p<N>` |
| `p:<N>` | Retired; write `%p<N>` |
| `#now` / a free `#tag` at an item edge | Refused with `type_not_configured` unless the name is configured; a bare `@route` adds the heading hint |
| `t:fix` | Ordinary prose; `t:` is retired as a type marker |
| `x#bugs` | Error: `x` always closes the running session; write `x =bugs` to close then start |
| `x=3-1`, `x=-2`, `x=3-` | No past offsets; write `x=3~1` or drop the dash (`x=3`) |
| `x=NAME@N`, `x=<N>#BARE` | Retired past spellings; write `x=fix3` or `x=3fix` |
| `x=*3`, `x=1!2` | Put close modifiers after a second `=` (`x==*3`, `x==1!2`) |
| `x=question0!` | `0` trims nothing; drop the `!` |
| `x=/build`, `x=*build` | `x=` cannot split or merge a session |
| `x=fix!2` | Use `x=fix=!2`; to repair too, use `x=fix!=!2` |
| `x=3x` | Close-shaped name: write `x=3#x` |

Contract: [Retired close spellings](../capture.md#retired-close-spellings).

## Recording past Pomodoros

### `x=E[s][!][=X]` {#recording-past-pomodoros}

`x=E[s][!][=X]` records past work: `E` names the Pomodoro and/or counts
five-minute blocks; `s` places it on today's timeline; `X` selects task outcomes.
Counts flank bare names (`x=3fix`, `x=fix3`); names with `-`, trailing digits
or `+`, or resembling close commands need `#` (`x=#c++`). Without `s`, records stack backward
from the next five-minute boundary, defaulting to 25 minutes.
`x=question0` [takes no time](../capture.md#sessions-that-take-no-time). `!` permits
trimming older closed edges, never erasing or splitting rows.

| Form | Placement |
| --- | --- |
| `x=~` / `x=~n` | Start at the last closed end / segment `n`'s start; default at most 25 minutes |
| `x=~n+` / `x=~~` | End at segment `n`'s end / the first session's start |
| `x=~HHMM` / `x=~HHMM+` | Fill uncovered time from / to a 24-hour clock time; explicit counts set duration |

Numbered segments include closed sessions and gaps.
Clock pins preserve exact minutes and planned placeholders, creating fresh rows.
The pin must lie in or border uncovered time before now; today needs timed rows.
Explicit durations use the `!` trimming rule. Completion offers whole-gap clock rows.

To annotate a gap, use `bob gaps note -- lunch`.
An eligible start or late close offers a note; `bob capture -g 'lunch' '=focus'`
writes it with the capture. Without an offer, `-g` refuses. See
[Gap Notes](../gap-notes.md#capture).

A recording can end with existing-task links (`@route:id` or `^route:id`).
With links, Work Logs use child bullets; `:query` opens the task picker.
`x=lunch~1130=* @love:lunch` fills uncovered time from 11:30; `=*` parks
all linked tasks. Off-clock requires at least one retained link, all resolving
off-clock. See the
[past Pomodoro contract](../capture.md#placing-it-on-todays-timeline) and
[Filling gaps](../capture.md#filling-gaps).

## Routes and destinations

### `@route` {#at-route}

Write a `#task` into `<route>.md` at the vault root, or a note for a
[notebook](../notebooks.md#capture). Routes use `A–Z a–z 0–9 _ -`, lower-cased
(default `mac_inbox`). The [vault root](vault-format.md#vault-root)
([`vault.root_file`](configuration.md#vault), default `@root`) refuses tasks
(`root_holds_no_tasks` → `@mac_inbox`). Prose routes require `@route#Section`.
[Idea notes](../idea-notes.md#capture-routes) take no captures.

[Route scopes](../capture.md#route-scopes) filter by kind;
`root` means [root notes](glossary.md#root-note), not the vault root. `@10` stays ordinary;
`--route` reaches literal digit-leading names. With `capture.route_scope_expand: unique`,
any scope can expand a unique filename-stem or `_`/`-` segment prefix.
Unresolved scopes refuse capture.

```bash
bob capture 'Review the queue input'
```

```text { .no-copy title="Output" }
✓ captured  mac_inbox.md
  - [ ] #task Review the queue input [created_at:: 2026-10-20T12:00] [created::2026-10-20]
```

```bob-task
- [ ] #task Review the queue input [created::2026-10-20]
```

Contract: [Routing and insertion](../capture.md#routing-and-insertion).

## Record notes

### `@dir/` / `@dir/^stem` / `@dir/stem` {#record-notes}

Requires an album [record kind](../records.md#schema).

```text
Ramen Nagi @eat/
- status:: liked
- category:: Ramen
- location:: Clark
```

```bash
bob capture --dry-run -- "$(printf '%s\n' 'Ramen Nagi @eat/' '- status:: liked' '- category:: Ramen' '- location:: Clark')"
```

`@dir/` creates a record; `@dir/^stem` fixes its filename. `@dir/stem`
updates an existing record: supplied fields change and prose appends to Notes.
`- #Section` with nested notes selects or creates a level-two heading. In note text,
`+stem` links a sibling record; `+album/stem` refuses. Authored wikilinks are preserved.
See [Capture](../capture.md#record-notes).

### `@@route` {#global-route}

A draft-wide destination for otherwise-unrouted items. It may sit anywhere.
A plain `@@route` also routes default (routeless) refs as source `global`.
Notebook `@@route` routes notes; `@@nb#sec`, `@@nb^id`, `@@nb+id` are invalid.

```bash
bob capture 'Buy milk @@work'
```

Contract: [Global destination declaration](../capture.md#global-destination-declaration).

### `@route#Section` / `@route#section^id` {#at-route-section}

Matches a title prefix or slug. Quotes match the whole title regardless
of case and preserve spelling on creation. Bob appends new H2s.
Before any subheading, Bob inserts after the last top-level bullet and
its continuation, or directly below the heading if there are no bullets.
A trailing `^id` names the bullet
(`#"Title^lit"` keeps the caret).

```bash
bob capture 'Remember the timeout @notes#Ideas'
bob capture 'Try mergiraf @dev#ideas^mergiraf'
```

Contract: [Section bullets](../capture.md#section-bullets).

### `@route#` {#at-route-any-section}

Uses the first eligible H2–H6, falling back to H1. Otherwise Bob files
above the first heading, after frontmatter. Both forms skip `Tasks`, its
[status groups](../task-status-hooks.md#status-grouping) and generated catalogs.

```bash
bob capture 'Remember the timeout @notes#'
```

```text { .no-copy title="Output" }
✓ captured  notes.md
  - Remember the timeout [created::2026-10-20]
```

Contract: [Section bullets](../capture.md#section-bullets).

### `-r` / `-r route` {#cli-route}

`--route NAME` forces `NAME.md` and keeps typed `@tokens` literal. On a bare
URL it queues the reference under that route with source `explicit`.
Notebook `--route` forces a note.

```bash
bob capture -r work -- 'https://example.com/article'
```

Contract: [Command-line options](../capture.md#command-line-options) and
[Saving links](../capture.md#saving-links-to-your-reading-queue).

#### Inbox task destinations

Preview a status change for `inbox_route` candidates. Linking Ready
task `^triage` makes it Next.

```bash
bob capture --dry-run -f json -- '@mac_inbox:triage'
bob capture --dry-run -i 'mac_inbox.md#^triage=work' -- '@mac_inbox:triage'
```

`-i N=note` or `--inbox-route KEY=note` moves the top-level block outside
the inboxes. Omit `--dry-run` to commit. Unanswered tasks stay put.
`-i N=` keeps one, `-i keep` all unanswered. Stale keys or refused
moves abort the batch.

Contract: [Routing inbox tasks out](../capture.md#routing-inbox-tasks-out).

## URL routing and audio

### Bare public URL {#bare-public-url}

A new reference without a parent aborts the batch (`ref_parent_required`).
Use `URL @route`, `@@route` on another line, `-r route`, or `@mac_inbox`.
`-R` captures a task.

```bash
bob capture --dry-run 'https://example.com/article'
```

```text { .no-copy title="Output" }
bob capture: example.com/article would become a reference, which needs a home — add `@<area-or-project>`, type `@mac_inbox` to file it later, or use `-R` to keep it a plain task
```

```bash
bob capture --dry-run --no-ref 'https://example.com/article'
```

```text { .no-copy title="Output" }
[dry-run] ok would capture  mac_inbox.md
  - [ ] #task https://example.com/article [created_at:: 2026-10-20T12:00] [created::2026-10-20]
```

Contract: [Saving links to your reading queue](../capture.md#saving-links-to-your-reading-queue).

### `URL @route` {#url-at-route}

Queue the reference under that route (aliases resolve; source `explicit`).
`@route URL` is the same.

```bash
bob capture --dry-run 'https://example.com/article @work'
```

```text { .no-copy title="Output" }
[dry-run] ok would queue  example.com/article → work
  new to your library · reading task lands in work.md
```

Contract: [Saving links to your reading queue](../capture.md#saving-links-to-your-reading-queue).

### `URL %l` {#url-listen}

`%l` requests narration. New jobs require `@route`, `-r` or `@@route`.
[Supported Spotify, Audible and YouTube links](../ref.md#url-routing) ignore
`%l`. Duplicates get no new job.

```bash
bob capture --dry-run 'https://example.com/article %l @work'
```

```text { .no-copy title="Output" }
[dry-run] ok would queue  example.com/article → work · Listen
  new to your library · reading task lands in work.md · companion audio requested
```

Contract: [Saving links to your reading queue](../capture.md#saving-links-to-your-reading-queue).

## Templates

### `%t` {#template}

`%t` at a line edge in the first item makes it a template. `{N}` placeholders
expand once per nonblank row after the first blank line (`{0}`-only templates
also accept several values per line). `-E, --expand` prints without vault access.

```bash
printf '%s\n' 'Call {0} @work %t' '' 'Alex' 'Sam' | bob capture -E
```

```text { .no-copy title="Output" }
Call Alex @work

Call Sam @work
```

Successful capture shelves the template in `bob capture-templates`.
`%t` outside the first item refuses (`template_directive_misplaced`).

Contract: [Bulk templates](../capture.md#bulk-templates).

## Block IDs and linked tasks

Editor `capture-rewrite` aliases include `@route.` / `@route;` → `^` / `:`,
whole-item `;` → `:`, item-start `.` → `@`, `/` → `#`, `\` → `%`, and spaced
`.` / `;` → route or dependency pickers.
A trailing `.` toggles complete `@route:id` ↔ `@route^id`, including sealed
project markers and task-list IDs; the `.` side resolves to `^`, whose
whole-draft form opens the scoped Go To browse. Direct CLI capture never
applies these [typing assists](../capture.md#bob-capture-rewrite).

### `@route^block-id` {#at-route-caret}

Create an ordinary open task with that block ID. A whole draft that is
exactly this token, with no body, is [Go To](#at-route-caret-goto) instead.

```bash
bob capture 'Write an outline @work^outline'
```

```text { .no-copy title="Output" }
✓ captured  work.md
  - [ ] #task Write an outline [created_at:: 2026-10-20T12:00] [created::2026-10-20] ^outline
```

```bob-task
- [ ] #task Write an outline [created::2026-10-20] ^outline
```

Contract: [Task with a requested block ID](../capture.md#task-with-a-requested-block-id).

### whole-draft `@route^block-id` {#at-route-caret-goto}

Read-only Go To (`task_goto`). `bob capture` refuses with T5; `capture-parse`
adds `goto` (`found`, `missing_note`, `missing_block_id`, `duplicate_block_id`).
An empty or partial ID stays `task_block_id` completion with additive
`block_id.goto` Go rows.

```bash
bob capture '@bob^intention-rollovers'
```

Contract: [Going to a task with '@route^id'](../capture.md#going-to-a-task-with-at-route-caret).

### `@route:block-id` {#at-route-colon}

Create a Next (`[*]`) task and a Pomodoro Task Link. Future schedules,
open prerequisites, or a blocked project produce Blocked (`[?]`) and unlinked.

```bash
bob capture 'Write an outline @work:outline'
```

Contract: [Pomodoro-linked tasks](../capture.md#pomodoro-linked-tasks).

### `@route:block-id#pomodoro` {#at-route-colon-named}

Same, linked under a matching named open Pomodoro, or a new named future
Pomodoro.

```bash
bob capture 'Write an outline @work:outline#focus'
```

```text { .no-copy title="Output (excerpt, FOCUS already open)" }
✓ captured  work.md
  - [*] #task Write an outline [created_at:: 2026-10-20T12:00] [created::2026-10-20] ^outline
  → under FOCUS (named)
```

Contract: [Pomodoro-linked tasks](../capture.md#pomodoro-linked-tasks).

### `@route:block-id=<X>` / `@route:block-id=name` {#at-route-colon-start}

Start it: `=3` is 15m; `=+2` starts 10m later; `=` is 25m.
`=bugs` equals `#bugs=`.

Operator-only link-start bodies fail `invalid_pomodoro_link` on their range.
One `++[N]` teaches glued `+`; prose stays text.

```bash
bob capture '@work:outline=3'
```

```bash
bob capture '@work:outline=bugs'
```

| Suffix on `@work:outline` or `^work:outline` | Session and timing |
| --- | --- |
| `=focus3`, `=3focus` | FOCUS, 15m |
| `=focus-2` | 10 minutes earlier |
| `=+2`, `=+focus` | 10 minutes later |
| `=#2fa`, `=3#deep-work` | `#` escapes names that cannot be spelled bare |
| `=focus@3`, `=3#focus` | Retired; write `=focus3` or `=3focus` |

Link-and-start fills a `()` placeholder and refuses when today's note has an
open timed Pomodoro. Whole-item [`=name` starts](#equals-named) restart or swap.

Contract: [Starting the session atomically](../capture.md#starting-the-session-atomically).

### `@route:block-id` with no other text on its line {#link-existing}

Link an existing task into today's ledger; `=<X>` also starts the session.
Bob removes eligible [prerequisite links](../task-dependencies.md#1351-capture-drops-its-own-prerequisites-before-linking) before linking.
Child bullets follow the [`@route+id` note and drawer rules](#drawer-bullets).

```bash
bob capture '@work:outline'
```

```text { .no-copy title="Output" }
✓ link  work.md
  [ ] → [*]  Write an outline  ^outline
  Linked under WORK
```

```bob-task
- [*] #task Write an outline [fresh:: 2026-10-20] [created::2026-10-20] ^outline
```

The ledger receives a Task Link:

```markdown
- [ ] () — WORK
	- [[work#^outline]]
```

Contract: [Linking and starting existing tasks](../capture.md#linking-and-starting-existing-tasks).

### `^route:block-id` {#caret-active-task}

Identical execution to the `@` link forms. `^` is the active-task spelling
and completes In Progress and Next tasks when that is the gesture.

```bash
bob capture '^work:outline'
```

```text { .no-copy title="Output" }
✓ link  work.md
  [ ] → [*]  Write an outline  ^outline
  Linked under WORK
```

Contract: [Linking and starting existing tasks](../capture.md#linking-and-starting-existing-tasks).

## Task pickers

[Parked tasks](../idea-notes.md#in-the-pickers) list under their owner.

### `:<query>` {#colon-picker}

Incomplete task-link picker (`task_link`). Accepting inserts
`@route:block-id`; the query stays uncaptured.

```bash
bob capture ':queue'
```

```text { .no-copy title="Output" }
bob capture: capture item 1 starting on line 1: `:queue` opens the task picker; pick a task to insert its `@<route>:<block-id>` link, or write the link yourself (for example `@sase:deep-fix`)
```

Contract: [Picking any open task with ':'](../capture.md#picking-any-open-task-with).

### Go To Tasks {#slash-picker}

Mac Capture opens search with `Ctrl-F` (empty draft) or `Ctrl-Shift-F`
(any draft). `/fix` is ordinary text. CLI `task_goto` searches open
tasks, or closed tasks with `-C`.

```bash
bob capture-complete -g tasks -c 3 -f json -- 'fix'
```

Contract: [Go To Tasks](../capture.md#going-to-a-task-with).

### Go To Notes {#double-slash-picker}

`Ctrl-F` in task search switches to notes (`note_goto`). `//cash` is
ordinary text. CLI `-A` selects archived notes. Both commands take
a UTF-8 byte offset for `-c`.

```bash
bob capture-complete -g notes -c 4 -f json -- 'cash'
```

Contract: [Go To Notes](../capture.md#going-to-a-note-with).

### `+query` {#plus-parent-picker}

Incomplete: choose a parent task. `capture-parse` needs `task_parent`.
Accepting inserts `@route+block-id`. Terminal prose `+` is the same picker.

```bash
bob capture-parse -f json -- '+prep'
```

```text { .no-copy title="Output (excerpt)" }
{"ok":true,"schema_version":1,"mode":"incomplete","needs":["task_parent"],"body":""}
```

Contract: [Sub-bullets under existing tasks](../capture.md#sub-bullets-under-existing-tasks).

### lone `+` {#lone-plus}

Opens the same parent picker in an editor. Escape leaves the valid `+5m`
Pomodoro adjustment unchanged. A submitted lone `+` is the five-minute
adjustment, not this picker.

```bash
bob capture --dry-run '+'
```

```text { .no-copy title="Output" }
[dry-run] ok would adjust  2026/20261020.md
  WORK 1200-1215 (15m) to 1200-1220 (20m), +5m at line 8
```

Contract: [Grammar at a glance](../capture.md#grammar-at-a-glance).

## Prerequisites and blocked-task links

### `&note:block-id` {#ampersand-prereq}

The captured or selected task depends on `^block-id` in `note.md`.
Paths include `&projects/foo:bar` and `&"Shopping List":bar`.

```bash
bob capture 'Review the intake queue @work^queue &work:prep'
```

```text { .no-copy title="Output" }
✓ captured  work.md
  - [?] #task Review the intake queue [created_at:: 2026-10-20T12:00] [created::2026-10-20] [id:: work__queue] [dependsOn:: work__prep] ^queue
        - ⛓️ **DEPENDS ON:** [[#^prep]]
  ⛓ depends on "Prep the intake"  work.md ^prep  [ ] Ready
```

```bob-task
- [?] #task Review the intake queue [created::2026-10-20] [id:: work__queue] [dependsOn:: work__prep] ^queue
```

Bob derives `dependsOn` from the Depends-On bullet.

```markdown
- [?] #task Review the intake queue [created_at:: 2026-10-20T12:00] [created::2026-10-20] [id:: work__queue] [dependsOn:: work__prep] ^queue
	- ⛓️ **DEPENDS ON:** [[#^prep]]
```

A selected `&note:block-id` with no owner is incomplete
(`dependency_target`).

Contract: [Adding prerequisites with '&'](../capture.md#adding-prerequisites-with).

### `&` / `&query` {#ampersand-picker}

Incomplete: the prerequisite picker is still open (`task_dependency`).
`&query` and `&note:` are the same incomplete family.

```bash
bob capture-parse -f json -- '&prep'
```

```text { .no-copy title="Output (excerpt)" }
{"ok":true,"schema_version":1,"mode":"incomplete","needs":["task_dependency"]}
```

Contract: [Adding prerequisites with '&'](../capture.md#adding-prerequisites-with).

### `^route:block-id &note:id` {#add-prereq-existing}

Add a prerequisite to an existing open owner. `^route:id` is a bare owner
alias here and does not create a Pomodoro link. `&note:id ^route:block-id`
is the same.

```bash
bob capture '^work:queue &work:prep'
```

```text { .no-copy title="Output" }
✓ related  work.md
  [ ] → [?]  Review the intake queue  ^queue
  ⛓ depends on "Prep the intake"  work.md ^prep  [ ] Ready
```

```bob-task
- [?] #task Review the intake queue [created::2026-10-20] [id:: work__queue] [dependsOn:: work__prep] ^queue
```

Contract: [Relating existing tasks](../capture.md#relating-existing-tasks).

### `*note:block-id` {#star-blocks}

The named open task depends on the captured (or explicitly selected) task.
Quote `*` on the shell. Nested notes and quoted names match `&`.

```bash
bob capture 'Ask for the dump @work^dump *work:queue'
```

```text { .no-copy title="Output" }
✓ captured  work.md
  - [ ] #task Ask for the dump [created_at:: 2026-10-20T12:00] [created::2026-10-20] ^dump
  🧱 blocks "Review the intake queue"  work.md ^queue  [?] Blocked
```

A line-initial bare `*` is never this marker. A selected star with no owner
is incomplete (`dependency_target`).

Contract: [Blocking existing tasks with '*'](../capture.md#blocking-existing-tasks-with).

### `*query` {#star-picker}

Incomplete: the blocked-task picker is still open (`blocked_task`).
`X *` and `X *note:` are the same family after other text on the line.

```bash
bob capture-parse -f json -- 'Ask for the dump *queue'
```

```text { .no-copy title="Output (excerpt)" }
{"ok":true,"schema_version":1,"mode":"incomplete","needs":["blocked_task"]}
```

Contract: [Blocking existing tasks with '*'](../capture.md#blocking-existing-tasks-with).

### `^route:block-id *note:id` {#star-existing}

Make the named open task depend on the existing owner. `^route:id` is a bare
owner alias and does not create a Pomodoro link.

```bash
bob capture '^work:dump *work:queue'
```

```text { .no-copy title="Output" }
✓ related  work.md
  🧱 blocks "Review the intake queue"  work.md ^queue  [?] Blocked
```

Contract: [Relating existing tasks](../capture.md#relating-existing-tasks).

## Relation links

### `~note:block-id[|"label"]` {#tilde-link}

The captured or selected task links to an open or closed task. Bob skips
the reverse entry in `done/` and the most recent daily note before today.
Quote shell drafts. Paths allow folders (`~projects/foo:bar`) and spaces
(`~"Shopping List":bar`).

- `~note:id` makes a plain link.
- `~note:id|see` or `~note:id|"follow-up of"` adds a label.
  New labels require [descriptions](../task-relations.md#rv11-describing-a-label)
  even in previews. Undescribed visible labels already used or configured only warn.
- `~note:id||label` exempts that label throughout the draft and hides it
  from suggestions after capture.

Three pipes fail. Even hidden labels can [cancel, complete or merge](configuration.md#relations)
the source. Successor offers require an existing link when Bob parks or completes the target.

Pipes must touch the target. [`capture-rewrite --cursor`](../capture.md#bob-capture-rewrite)
removes intervening spaces or tabs and rewrites `Task =`/`~=`/`~~=` to
`Task ~`/`~~`/`~` in editors. An attached `~` reverses direction, preserving
the label. An attached `=` reverses only unlabelled links.

```bash
bob capture --dry-run 'Buy seeds ~seedlings:prj||"for project"'
```

```text { .no-copy title="Output" }
[dry-run] ok would capture  mac_inbox.md
  - [ ] #task Buy seeds [created_at:: 2026-10-20T12:00] [created::2026-10-20] ^buy-seeds
  🪢 would link to "#prj Raise healthy seedlings for the garden" · for project   Projects/seedlings.md ^prj
  🪢 hides "for project" from suggestions (0 links)
```

In `capture-parse`, unfinished targets need `relation_target`, trailing pipes
need `relation_label` and a target alone needs `dependency_target` (the other task).

Contract: [Linking tasks with '~' and '~~'](../capture.md#linking-tasks).

### `~~note:block-id[|"label"]` {#tilde-tilde-link}

The named task links to the captured or selected task, which gets a block ID.
The source must be editable. Daily notes, `done/`, `_templates`, `_generated`,
`_conflicts`, dot-directories and fenced code are excluded.

```bash
bob capture --dry-run 'Buy seeds ~~seedlings:prj'
```

Contract: [Linking tasks with '~' and '~~'](../capture.md#linking-tasks).

### `^route:block-id ~note:id` {#tilde-existing}

Links two existing tasks without a Pomodoro link. Either order works.
`~~` reverses direction.

```bash
bob capture '^bob:fix-retries ~sase:retry-design'
```

Contract: [Linking tasks with '~' and '~~'](../capture.md#linking-tasks).

## Completion

### `!` / `!query` {#bang-picker}

In the editor, select a task to insert `!<note>:<block-id>`. The CLI
rejects unfinished queries.

```bash
bob capture '!'
```

```text { .no-copy title="Output" }
bob capture: capture item 1 starting on line 1: `!` opens the task picker; pick a task to insert its `!<note>:<block-id>` token, or write one yourself (for example `!sase:fix-flaky`)
```

Contract: [Completing tasks with '!'](../capture.md#completing-tasks-with).

### `!note:block-id` {#bang-complete}

`!note:block-id` occupies its own line. Only [questions](#bang-answer)
accept child bullets. Completion unblocks eligible dependents, retires
today's open Pomodoro links and advances [recurrence](../recurring-tasks.md#done-planning).

[`-T` / `--took`](../capture.md#recording-a-past-pomodoro-with-took) needs one
nonrecurring `!` item, one live link under a planned Pomodoro today and no
running session. `3` records 15 minutes. `0` removes the link without recording time.

```bash
bob capture --dry-run -T 3 -- '!work:prep'
```

Remove `--dry-run` to record. Without recording:

```bash
bob capture '!work:prep'
```

```text { .no-copy title="Output" }
✓ completed [ ] → [x] Prep the intake  work.md ^prep
```

```bob-task
- [x] #task Prep the intake [closed_at:: 2026-10-20T12:00] [created::2026-10-20]  [completion:: 2026-10-20] ^prep
```

### `- answer::` {#bang-answer}

`!note:id` [files the answer and closes the question](../questions.md#drafts)
when the form is complete. `answer::` supplies or replaces the answer.
`root::` sets the filing destination when needed.

```text
!sase_bob:pair
- answer:: Run the pair command.
- root:: dev
```

## Adjustments, shifts, and session start

### `+[N]` {#plus-adjust}

Extend today's current timed Pomodoro by N five-minute units (default 1).
`+5` is +25 minutes. The item must contain only the signed count.

```bash
bob capture '+2'
```

```text { .no-copy title="Output" }
✓ adjusted  2026/20261020.md
  WORK 1200-1215 (15m) to 1200-1225 (25m), +10m at line 8
```

Contract: [Adjusting the current Pomodoro](../capture.md#adjusting-the-current-pomodoro).

### `-[N]` {#minus-adjust}

Shorten by N units. Bare `-` is one unit (−5 minutes). Extra text after a
bare sign stays prose (`- foo`).

```bash
bob capture --dry-run '-2'
```

```text { .no-copy title="Output" }
[dry-run] ok would adjust  2026/20261020.md
  WORK 1200-1225 (25m) to 1200-1215 (15m), −10m at line 8
```

Contract: [Adjusting the current Pomodoro](../capture.md#adjusting-the-current-pomodoro).

### `++[N]` {#plus-plus-shift}

Shift a running timed Pomodoro later, keeping its duration (`++3` is +15
minutes). Use the operator alone; `+++` is prose.

```bash
bob capture --dry-run '++3'
```

```text { .no-copy title="Output" }
[dry-run] ok would shift  2026/20261020.md
  WORK 1200-1225 (25m) to 1215-1240 (25m), +15m at line 8
```

Link-start body rules: [linking and starting existing tasks](../capture.md#linking-and-starting-existing-tasks).

### `--[N]` {#minus-minus-shift}

Shift earlier by N units (default 1); pass bare `--` after the option delimiter.

```bash
bob capture --dry-run -- '--'
```

```text { .no-copy title="Output" }
[dry-run] ok would shift  2026/20261020.md
  WORK 1200-1225 (25m) to 1155-1220 (25m), −5m at line 8
```

Contract: [Shifting the current Pomodoro](../capture.md#shifting-the-current-pomodoro).

### `=` / `=<X>` {#equals-start}

`=` starts or restarts today's next future Pomodoro, defaulting to 25 minutes.
A later `=` refuses. An uncounted non-MEET start shortens to five-minute
blocks before an event when at least five minutes fit. `=5` keeps 25 minutes;
`=3` gives 15. `=-2`/`=+2` shift the start 10 minutes earlier/later. Restarts
warn; use the token alone. An empty-suffix `MEET` start uses its
[Event Tasks' span](../capture.md#meet-starts-follow-the-calendar).
The [counted-links rule](../capture.md#which-clock-a-session-is-on) selects
`[t::]` or `[off::]`.

```bash
bob capture '=3'
```

```text { .no-copy title="Output" }
✓ started  2026/20261020.md
  WORK 1200-1215 (15m) at line 8
  - [ ] (**1200-1215** [t:: 15m]) — WORK
  1 [*] Write an outline work.md ^outline
```

Contract: [Starting the next Pomodoro](../capture.md#starting-the-next-pomodoro).

### `=name` / `=<X>name` {#equals-named}

Start with `=focus`, `=3focus`, or `=focus3`; timing can precede or follow a
bare name, starting with a letter, containing no `-`, ending in no digit
or `+`, and not close-shaped. Use `#` (`=3#deep-work`, `=#2fa`, `=#c++`) or
exact literals for other names; timing goes before `#`. An open match starts
in place (whole slug before prefix); a completed match starts a new session
("again"); otherwise Bob creates and starts it. With a session running, a
different name swaps in: no `<X>` keeps its clock, `<X>` supplies fresh
timing.

With `types:` configured, creating or recreating a named session requires
every `+` component to be configured (`pomodoro_name_not_configured`).
This includes quoted names, link destinations, and `x=` records. Existing
open matches remain usable.

```bash
bob capture '=focus'
```

```text { .no-copy title="Output" }
✓ started  2026/20261020.md
  FOCUS 1200-1225 (25m) at line 8
  - [ ] (**1200-1225** [t:: 25m]) — FOCUS
```

#### Exact Pomodoro names

`#"NAME"` matches the full normalized name, including spaces and punctuation:
`DEEP WORK` differs from `DEEP-WORK`. It also works in link suffixes.
Whitespace collapses; ASCII letters uppercase. Straight or curly double
quotes work; an unclosed quote is incomplete.

```bash
bob capture --dry-run '=#"DEEP WORK"'
bob capture --dry-run '@work:outline#"DEEP WORK"'
```

Outer single quotes preserve Bob's double quotes. The `#` is required:
`'="DEEP WORK"'` captures prose. Completion uses literals when slugs would
lose spelling or select another name.

Contract: [Starting a named Pomodoro](../capture.md#starting-a-named-pomodoro)
and [Lossless acceptance](../task-types.md#pt8-lossless-acceptance).

### `=/[base][#type…]` {#equals-split}

`=/` splits the current Pomodoro: the open timed entry, else the next
planned entry. Its base (first type component) stays; every other type gets
an untimed planned entry below it, in source-name order, with that type's
Task Links and notes. The source keeps its timing and other notes.
`=/build` selects an open merged entry based at BUILD, with no fallback to
the current entry. With three or more types, `=/build#fix[#read]` selects
only those; with two, omit `#type`. MEET and single-type entries cannot
split; selectors accept quoted literals.

```bash
bob capture --dry-run '=/build'
```

Contract: [Splitting a merged Pomodoro](../capture.md#splitting-a-merged-pomodoro).

### `=*[source][#destination…]` {#equals-merge}

`=*build#fix` keeps BUILD and absorbs FIX. The name before `#` selects the
surviving source; names after `#` select entries to remove (`=*build#fix#read`
absorbs FIX, then READ). `=*#fix` uses the open timed entry as source, else
the next planned entry. Without a `#`, `=*` or `=*build` absorbs the first
open, untimed, named Pomodoro below its source, passing completed, timed,
running, unnamed, and MEET entries without wrapping above it; one entry per
token. The source may be timed or planned; it keeps its timing and ledger
order and gains the absorbed names and children; an absorbed Task Link
duplicating a source line is
removed with its subtree. Named absorbed entries must be untimed and open;
MEET cannot merge, and a trailing `#` still needs a destination name.

```bash
bob capture --dry-run '=*'
```

Contract: [Merging Pomodoros](../capture.md#merging-pomodoros).

### `~<K>` {#tilde-drop}

On a start token, drop the queued Task Links in `<K>` (`=~2`, `=3~2,4`,
`=bugs~2`). `~` always comes last. `=~` and `=~2,` are incomplete
(`pomodoro_start_task`). A start cannot complete links; `!` belongs on `x`.

```bash
bob capture --dry-run '=~2'
```

```text { .no-copy title="Output" }
[dry-run] ok would start  2026/20261020.md
  WORK 1200-1225 (25m) at line 10
  dropped link 2
```

```bash
bob capture-parse -f json -- '=~'
```

```text { .no-copy title="Output (excerpt)" }
{"ok":true,"schema_version":1,"mode":"incomplete","needs":["pomodoro_start_task"]}
```

Contract: [Starting the next Pomodoro](../capture.md#starting-the-next-pomodoro).

## Closing, outcomes, and work logs

### `x` {#x-close}

`x` closes today's timed Pomodoro. Continuation only when links carry. Event Tasks keep
[clock outcomes](../capture.md#event-task-links-close-by-the-clock).
Authored markers stay. Order is free; `0` selects none; `@<N>` keep-list last.

```bash
bob capture --dry-run 'x'
```

```text { .no-copy title="Output" }
[dry-run] ok would close WORK 1200-1225 → 1200-1200 (0m, −25m) · 2026/20261020.md line 8
  1 [*] → [/] Write an outline work.md ^outline
  next: WORK (created) at line 10 · carries 1 link
```

Mid-body `x` is prose. Grammar/paste/`capture-parse`/`bob capture` never close
`xx`, `x-ray`, or capital `X`; Mac typing maps eligible `xx`/`xs` to `x!`/`x*`
([sigil alias](../capture.md#bob-capture-rewrite)).

Contract: [Closing the running Pomodoro](../capture.md#closing-the-running-pomodoro).

### `[N]x` {#nx-close}

`[N]x` sizes the `x` close: `2x` closes at exactly 2 five-minute blocks (10
minutes) from the session start, with the same selection as `x`. One or two
digits, never a task selection. An unelapsed size, an unstarted session, or
an unparseable range refuses with a fix and writes nothing.

```bash
bob capture-parse -- '2x!2'
```

```text { .no-copy title="Output (excerpt)" }
  body      2x!2
  close     2x!2 (10m · complete 2 · defer the rest)
```

A capital `X` never sizes (`2X4 lumber` stays a task), and `2x-ray`, `2.5x`,
and `2 x!2` stay prose. Three or more digits (`100x`) stay reserved.

Contract: [Closing at a size](../capture.md#closing-at-a-size).

### `x!<M>` {#x-complete-links}

`x!1` completes task 1, deferring other ordinary plain links. Empty `!`
completes remaining links except not-started Event Tasks.

```bash
bob capture --dry-run 'x!'
```

```text { .no-copy title="Output" }
[dry-run] ok would close WORK 1200-1225 → 1200-1200 (0m, −25m) · 2026/20261020.md line 8
  1 [*] → [x] Write an outline work.md ^outline
```

```bob-task
- [x] #task Write an outline [closed_at:: 2026-10-20T12:00] [created::2026-10-20]  [completion:: 2026-10-20] ^outline
```

Contract: [Choosing each Task Link's outcome](../capture.md#choosing-each-task-links-outcome).

### `x*<P>` {#x-park-links}

Park those links: worked tasks become or remain Pending (`[/]`) without
carrying their links into the next session. Empty `*` (`x*`) parks the
remaining numbered links, except Event Tasks whose meeting has not started.

```bash
bob capture --dry-run 'x*'
```

Tasks whose `starts after` relation points to a parked task with no
remaining link can be offered as successors, linking only when selected with
`--pull-in`.

Contract: [Choosing each Task Link's outcome](../capture.md#choosing-each-task-links-outcome).

### `x~<K>` {#x-drop-links}

Drop listed links: removed, not carried or started; other ordinary plain links
defer. `x~` is incomplete (`pomodoro_close_task`).

```bash
bob capture --dry-run 'x~1'
```

```text { .no-copy title="Output" }
[dry-run] ok would close WORK 1200-1225 → 1200-1200 (0m, −25m) · 2026/20261020.md line 8
  1 [*] dropped  Write an outline work.md ^outline
```

```bash
bob capture-parse -f json -- 'x~'
```

```text { .no-copy title="Output (excerpt)" }
{"ok":true,"schema_version":1,"mode":"incomplete","needs":["pomodoro_close_task"]}
```

Contract: [Choosing each Task Link's outcome](../capture.md#choosing-each-task-links-outcome).

### Work Log {#x-work-log}

Use one inline entry or child bullets, never both. A leading number
selects the Task Link; unnumbered entries follow worked-task order, and one
task takes all. `x!2 note` logs to task 2; `x~2 note` fails.
Number non-star bullets all or none. `x * summary` logs to every worked task;
`- * summary` logs to those without another entry. Two-space bullets and `%c`
nest undated details; a slot (`x %c`) logs each clipboard line as a stamped
entry. Entries gain `*YYYY-MM-DD HH:MM* —` stamps. Bare `x *` needs
`pomodoro_close_log_text`. Mac Capture rewrites entry-start `.` to `*`;
`bob capture` keeps it literal.

```bash
bob capture --dry-run 'x wired the lexer'
```

```text { .no-copy title="Output" }
[dry-run] ok would close WORK 1200-1225 → 1200-1200 (0m, −25m) · 2026/20261020.md line 8
  1 [*] → [/] Write an outline work.md ^outline
  logged: wired the lexer
```

Contract: [Logging work while closing](../capture.md#logging-work-while-closing).

### `+2 x` / `x =` {#operator-chain}

Whitespace-separated session tokens on one line run like blank-line items
(`+2 x`, `x =`, `x =bugs`, `=/ =`). An inline Work Log sits after `x`,
operators trailing (`x wired the lexer =`). Child bullets attach to that
line's `x`. Last-entry `x =` starts a childless continuation.

```bash
bob capture --dry-run '+2 x'
```

```text { .no-copy title="Output" }
[dry-run] ok would adjust then close  2026/20261020.md
  WORK 1200-1215 (15m) to 1200-1225 (25m), then close
```

Contract: [Chaining session operators on one line](../capture.md#chaining-session-operators-on-one-line).

### `@route:block-id=x` {#link-then-close}

Put that existing task into the running session, then close it. Own-prerequisite
Blocked targets drop those links first. The `=` is the suffix separator;
numbers refer to the post-link lineup. `^route:block-id=x` is the
active-task spelling. With extra text, create the new linked task and then
close.

```bash
bob capture --dry-run '@work:outline=x'
```

```text { .no-copy title="Output" }
[dry-run] ok would link then close  work.md ^outline
  [ ] → [*] Write an outline, then close WORK
```

Contract: [Closing the running Pomodoro](../capture.md#closing-the-running-pomodoro).

## Project captures

### `@route^block-id@` {#project-note-seal}

Create `<route>_<block_id>.md` (hyphens in the ID become underscores). `^prj`
is never linked. `#pomodoro` sends ` :id` links under that named Pomodoro.
With `%n`, this caret seal creates a notebook.

```bash
bob capture '@work^intake-flow@' 'Ship the intake flow'
```

```text { .no-copy title="Output" }
✓ captured  work_intake_flow.md
  parent  [[work]]
  - [ ] #task #prj Ship the intake flow #hide ^prj
  1 task · sections —
  wrote  work.md  Projects catalog
  hint: this capture lists the new note in the parent's Projects catalog; 'bob task reconcile' reconciles Blocked state
```

```bob-task
- [ ] #task #prj Ship the intake flow #hide ^prj
```

Contract: [Project notes](../capture.md#project-notes).

The `@` seal marks a new project note. Editors running
[`capture-rewrite`](../capture.md#bob-capture-rewrite) switch sealed forms
with `:`/`^` right after the seal, `+` after `@route^id` gives `@route+id`,
and `- .`/`- ;`/`- ^.` rewrite the same way on Move bullets.

### `@route:block-id@` {#project-note-offer}

Offer the new project's visible, unlinked Ready, Next, and Pending tasks
for today's Pomodoros. Only `:id` children link by default (`-p none`).
`-p 1,3`, `-p <key>`, or `-p all` links picks without stamping them fresh.
`--require-pull-in-choice` requires an answer for offers. A trailing
`#pomodoro` names the destination, created only for a link.

```bash
printf 'Ship the intake flow @work:intake-flow@\n- Name the stages\n- Draft the memo\n' \
  | bob capture --dry-run
```

```text { .no-copy title="Output" }
[dry-run] ok would capture  work_intake_flow.md
  parent  [[work]]
  - [ ] #task #prj Ship the intake flow #hide ^prj
  2 tasks · sections —
  New project work_intake_flow.md
  offer 1  unblocked [ ] → [ ] Name the stages  work_intake_flow.md
  offer 2  unblocked [ ] → [ ] Draft the memo  work_intake_flow.md
  would write  work.md  Projects catalog
  hint: this capture lists the new note in the parent's Projects catalog; 'bob task reconcile' reconciles Blocked state
  -p 1,2 · -p all
```

Contract: [Offer a new project's tasks](../capture.md#offer-a-new-projects-tasks).

### `:id` child {#project-colon-child}

On a project-note capture, `- <task> :<task-id>` names the task, makes it
Next (`[*]`, or `[?]` when scheduled), and links `[[<stem>#^<task-id>]]`
into the current/next Pomodoro, or the `#pomodoro` one.

```bash
bob capture "$(printf '%s\n' '@work^intake-flow@ Ship the intake flow' '- Name the stages :stages')"
```

```bob-task
- [*] #task Name the stages [created:: 2026-10-20] ^stages
```

The child is Next and linked from today's ledger as
`[[work_intake_flow#^stages]]`.

Contract: [Project notes](../capture.md#project-notes).

### `^id` child {#project-caret-child}

On a project-note capture, `- <task> ^<task-id>` names the task only:

```bob-task
- [ ] #task Named child [created:: 2026-10-20] ^named-child
```

Contract: [Project notes](../capture.md#project-notes),
[relationships](../capture.md#project-task-relationships).

## Task children and link toggles

### `@route+block-id` {#plus-child}

Child bullet under an existing task. The Mac panel and editors running
[`capture-rewrite`](../capture.md#bob-capture-rewrite) turn `+` typed right after
`@route:block-id` into `@route+block-id`.

```bash
bob capture 'Check the parser @work+prep'
```

```text { .no-copy title="Output" }
✓ captured  work.md
  under [ ] Prep the intake  ^prep
  - Check the parser
```

Task addresses find [parked tasks](../idea-notes.md#finding-a-task).

A note-less `@route+id` with only `%c` files the clipboard as notes
under it: `bob capture '@work+prep %c'`.

Contract: [Sub-bullets under existing tasks](../capture.md#sub-bullets-under-existing-tasks).

### Tag an existing task {#plus-tag-existing}

`@route+id %o:<tag>` tags one open task without changing its lane or today's note.
`%o:agent` also [links it into today](../capture.md#agent-links) and makes it Next.
Its notes can share the item. `%o:agent` also permits a [recipe edit](#sase-block).
Another clock or agent tag gives `tag_conflict`.
`@route+id` alone means Ensure Next.

```bash
bob capture --dry-run '@work+prep %o:off'
bob capture $'@work+prep %o:agent\n- Bring slides'
```

Contract: [Tags](../capture.md#tags).

### Target run {#plus-child-target-run}

A `@route+id @route+id` run applies one capture to several tasks, in marker order.

```bash
bob capture '@work+one @work+two Ship it'
```

```text { .no-copy title="Output" }
targets  @work+one · @work+two
```

### `>` transfer {#transfer}

Quote `>` drafts to prevent shell redirection. Moves preserve tasks.
Merges copy content and cancel sources. Sections, records and notebooks
receive links for [reading tasks](../task-merge.md#readings), leaving them intact.
`>` requires source IDs. [`bob task merge`](../task-merge.md#no-id) accepts keys for note destinations.

```bash
bob capture --dry-run '@inbox+bench @work+pgdump > @db'
bob capture --dry-run '@inbox+bench @work+pgdump > @db+upgrade'
bob capture --dry-run '@inbox+bench > @db+upgrade#future-work'
bob capture --dry-run '@inbox+bench > @dev#"PostgreSQL ideas"'
```

```text { .no-copy title="Shapes" }
@a+x @b+y > @c        move to an area (including an inbox area) or an open project (wip or waiting)
@a+x @b+y > @c+id     merge into a task
@a+x > @c+id#drawer   merge into a drawer
@a+x > @c#section     merge into an area, project, or prose section
@a+x > @album/record  add a note to an existing record (optional #section)
@a+x > @notebook      add a notebook entry (optional #section or +note)
```

Contract: [Moving and merging tasks with `>`](../capture.md#moving-and-merging-tasks-with).

### `<` merge-in {#merge-in}

`T < @a+x @b+y` creates T, then merges each source into it.

```bash
bob capture 'Some great new task! @foo^great < @foo+f @bar+b'
```

```text { .no-copy title="Shapes" }
T < @a+x @b+y   merge sources into the new task T
T <             pick tasks to merge in (needs `merge_in_source`)
```

Contract: [Merging tasks into a new task with `<`](../capture.md#merging-tasks-into-a-new-task-with).

### `@route+block-id#drawer` {#plus-child-section}

Child bullet inside a task. `@route+block-id#drawer` selects by normalized
key and accepts whole-bold stored headers; `#future-work` matches
`FUTURE WORK`. It requires note text, children, or `%c`. Missing names create
with the catalog's explicit spelling or the notebook create-title rule
unless a prefix or near-duplicate exists; quote `#"Title"` to preserve
authored capitalization. On `^prj`, selectors address eligible `##` sections; managed
logs and structural headings stay reserved.

```bash
bob capture 'Need a parser @work+prep#notes'
```

```text { .no-copy title="Output" }
✓ captured  work.md
  under [ ] Prep the intake  ^prep  NOTES
  - *2026-10-20 12:00* — Need a parser
```

Contract: [Sub-bullets under existing tasks](../capture.md#sub-bullets-under-existing-tasks).

### Drawer bullets and several notes {#drawer-bullets}

At task depth, `- #name` with nested notes selects a drawer; completion inserts
`- **Title**` and opens a note when needed. A bold header with nested notes
creates or selects it. Existing targets keep title and marker; creation
prefers explicit catalog spelling, then notebook title rules. See [task drawer
rules](../task-drawers.md) for matching.

Plain uppercase bullets remain ordinary content; `capture-parse` can warn when a nested plain bullet matches a known drawer key. New empty shortcuts/headers refuse with
`empty_drawer_bullet`; stored empty headers can be filled. In route-only
notebook lists, `- #Section` with nested notes selects `##`; bold notes stay
notes. Note-less `@route+id` files drawer groups; `@route+id#drawer` files all bullets there.
Same-line notes keep children. See [several-note capture](../capture.md#several-notes-at-once).

### `@route+block-id` with no other text {#plus-ensure-next}

With no note text or child bullets, `@route+block-id` ensures Next or preserves
In Progress and moves an existing Task Link within today's open Pomodoros.
Placement uses the task's effective type (explicit or inherited); with none,
it uses today's current/next Pomodoro. A separate `#type` retypes first:
`@work+outline #fix`. Without an existing link it refuses; `@work+outline!`
adds one when eligible. Use `^route:block-id#NAME` to move an existing link
to a named destination. Tasks blocked only by their own prerequisites drop
those dependencies first.

```bash
bob capture '@work+outline'
```

```bob-task
- [*] #task Write an outline [created::2026-10-20] ^outline
```

Contract: [Task Link toggle](../capture.md#task-link-toggle).

### `@route+block-id!` {#plus-toggle}

Linking promotes Ready to Next. A Blocked task can link as Next if Bob
can drop its own prerequisites. Unlinking preserves status. Removing
the last Today link from `[/]` can offer configured successors.

```bash
bob capture '@work+outline!'
```

```text { .no-copy title="Output" }
✓ toggle  work.md
  [ ] → [*]  Write an outline  ^outline
  linked under WORK
```

Contract: [Task Link toggle](../capture.md#task-link-toggle).

## Pomodoro notes

### `%n` {#trailing-hash}

`%n` at an item edge is a Pomodoro note, not a routed task. On `@parent^id@`
it creates a notebook.

```bash
bob capture 'remembered the timeout %n'
```

```text { .no-copy title="Output" }
✓ captured  2026/20261020.md
  under (**1200-1230** [t:: 30m]) — WORK
  - remembered the timeout
```

Contract: [Pomodoro notes](../capture.md#pomodoro-notes).

## Task directives, scheduling, and clipboard

### `%f` / `%f0` {#percent-fresh}

`%f`: Next; `%f0`: Ready P0; conflicts with `%s`/`%p`/`%z`.
New-task `@route:id` becomes unlinked `@route^id`; `#<pomodoro>`, `=<X>`, `=x` refuse.

```bash
bob capture '@cash:call-bank Call %f'
```

[Fresh tasks](../capture.md#fresh-tasks).

### `%s` / `%s<N>` {#percent-schedule}

`[scheduled::]` N days out at either edge (`%s` is tomorrow).

```bash
bob capture 'File taxes @work %s1'
```

```text { .no-copy title="Output" }
✓ captured  work.md
  - [?] #task File taxes [created_at:: 2026-10-20T12:00] [created::2026-10-20] [scheduled::2026-10-21]
```

```bob-task
- [?] #task File taxes [created::2026-10-20] [scheduled::2026-10-21]
```

Contract: [Scheduling and priority](../capture.md#scheduling-and-priority).

### `%z<when>` {#percent-snooze}

`%z<when>` snoozes until later today; bare `%z` opens the picker.

```bash
bob capture --dry-run '@work:outline %z1530'
bob capture --dry-run 'Review the draft @work %z+45m'
bob capture --dry-run '@work:outline!'
```

### `%p` / `%p<N>` {#percent-priority}

Priority level N with a rolled date at either edge (`%p` is `%p1`).

```bash
bob capture-parse -f json -- 'File taxes @work %p1'
```

```text { .no-copy title="Output (excerpt)" }
{"ok":true,"schema_version":1,"mode":"task","route":"work","body":"File taxes"}
```

```bob-task
- [?] #task File taxes [created::2026-10-20] [priority:: high] [scheduled::2026-10-21]
```

Contract: [Scheduling and priority](../capture.md#scheduling-and-priority).

<a id="percent-offclock"></a><a id="percent-agent"></a>

### `%o:<tag>` {#percent-tag}

[`bob tags`](cli/tags.md) lists the catalog. `%o:<tag>` tags a new task
or [one existing task](#plus-tag-existing). Editors [expand](../capture.md#tag-expansion)
shortcuts; `bob capture` needs full names (`%o`/`%o:` are incomplete).
`%o:off` marks off-clock work; `%o:agent` (`%a`)
[links into today](../capture.md#agent-links) and needs
[a home and name](../capture.md#agent-homes).

```bash
bob capture 'Walk the dog %o:off'
bob capture '%o:off Lunch @love^lunch %s2'
bob capture 'Triage the inbox rules @work^triage-rules %o:agent'
```

Contract: [Tags (`%o:`)](../capture.md#tags).

### `%sase:` / `%sase!` {#sase-block}

Store a recipe inline, on an indented `%sase:` line or in a child fence.
Name a [machine](../capture.md#machine-menu) after `:` or let Bob choose
with `%sase:auto` or `sase @auto`. [Waiting agents](../agents.md#pacing-waits) can
get theirs later. A space starts recipe text.
`%o:agent` requests dispatch. `%sase!` clears unless it redirects a live request.

```text
@work+prep %o:agent
  %sase:apollo #plan
```

```bash
bob capture '@work+prep %o:agent %sase:apollo #plan'
```

Contract: [Recipes](../capture.md#sase-recipes),
[JSON capture](json-capture.md#sase-block-recipes).

### Bare `%` {#percent-picker}

The `%` menu lists item and task directives. `%c` names its destination.
Disabled rows explain why. Mac Capture rewrites `\` to `%` here and at item start.

Contract: [Directives (`%`)](../capture.md#directives).

### `%c` / `%c<N>` {#percent-clipboard}

One marker per line. `%c` inserts clipboard content below its line or replaces
a lone `- %c`. `%c3` adds two history entries.
[`%c!`](../capture.md#clipboard-as-a-file) saves text as a linked file.
Editors [expand `%c*`](../capture.md#expand-a-clip-while-you-type) into bullets or
a [saved clip](../capture.md#saved-clips) (`%c:<name>`) before submission.
Submitting an unexpanded `%c*` fails with `clip_not_expanded`.
`--clip` adds a parent marker only to items without clips.
`--no-clip` skips live reads in previews
and refuses live clips on submission. Saved clips work.
Paths import to `img/`, `vid/`, or `file/`. `50%` stays prose.

```bash
bob capture 'Keep 50% @work'
```

```text { .no-copy title="Output" }
✓ captured  work.md
  - [ ] #task Keep 50% [created_at:: 2026-10-20T12:00] [created::2026-10-20]
```

Contract: [Directives (`%`)](../capture.md#directives) · [Clipboard](../capture.md#clipboard).

### Bare `#` {#hash-picker}

A bare `#` at an item edge needs a type; completion lists configured types,
then recent ones. `\#` escapes a literal hash, both inside a draft (`Ask
about \#fix`) and as a whole draft (`\#fix` captures `#fix`; editor: `\\#fix`
or Undo the item-start `%`).

`/` types `#` wherever a `#` menu opens, including the task-type menu at an
empty item start. Type `//` for a literal slash there; `.` types `@`.

Contract: [Typing tasks with `#<type>`](../capture.md#typing-tasks-with-type).

### `#<type>` {#hash-type}

[Clock tags](vault-format.md#task-clock-tags-and-note-defaults) and `#agent`
remain literal tags, never types. Capture rejects retired `#agent_plan` and
`#agent_research` with recipe hints.

An edge `#type` types or retypes its target. Slugs start with an ASCII letter
and use letters, digits, or hyphens; quote other names (`#"DEEP WORK"`).
`# Heading` is incomplete; `##…`, `#-…`, mid-line/glued hashes, `t:`, and
escaped `\#fix` stay prose.

Names come from `types:` or Pomodoro history (excluding inventory labels).
Unknown names refuse with `type_not_configured`, including dry runs.
`@route+id #type` still ensures Next; `#drawer` and named Pomodoro selectors
retain their meanings.

`capture.type_accelerators` claim letters in `#`, `=`, and `x=` menus;
`capture.type_leads` adds editable title text at a new-task item start.
Pomodoro type additions and retypes update `[type::]`; closed targets refuse.

```bash
bob capture --no-clip 'Fix the parser #fix @sase'
```

```text { .no-copy title="Output" }
✓ captured  sase.md
  - [ ] #task Fix the parser [type:: FIX] [created_at:: 2026-10-20T12:00] [created::2026-10-20]
  type  → FIX · sase suggests WRITE
```

Contract: [Typing tasks with `#<type>`](../capture.md#typing-tasks-with-type).

## Related

- [Your first Bob day](../start/first-bob-day.md)
- [Capture contract](../capture.md)
- [Vault format](vault-format.md)
- [bob capture CLI](cli/capture.md)
- [Capture](glossary.md#capture) and [Bulk Capture](glossary.md#bulk-capture)
- [Task dependency links](../task-dependencies.md)
- [Plan budget, Today, and lanes](../plan.md)
