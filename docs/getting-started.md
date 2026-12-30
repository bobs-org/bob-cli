# Getting started

Bob is a CLI for an Obsidian vault that uses `#task` checkboxes and a daily
Pomodoro ledger. Basic capture and native queries run without desktop Obsidian.
Dashboard badges, review keymaps, and the Task Card are provided by the custom
Bob plugins; installing the CLI alone does not install that interface.
Ready (`[ ]`), Next (`[*]`) and In Progress (`[/]`) are task statuses.
For planning, Bob counts visible In Progress tasks in two groups. Tasks
whose linked agent needs input, failed or returned work go to
[Review](plan.md#the-review-lane). The rest go to Pending.

## Install and select a vault

From a checkout, run `just install`. Run `just install-all` to also deploy the
Bob plugins (and, on macOS, Bob Mac Capture) from sibling checkouts (offering
to clone any that are missing), restarting a running Obsidian when the plugins
change (on macOS that restart posts a notification first). With Cargo alone, run:

```bash
cargo install --path . --locked
bob completion install
```

See the [installation guide](start/install.md) for remote installation
and [completion](completion.md) for Bash/Zsh setup. Completion installation
does not edit shell rc files.

Select an existing vault directory and inspect it:

```bash
export BOB_DIR=/path/to/your/bob-vault
bob --help
bob capture-targets
bob projects list
```

The default vault is `~/bob`. Commands that accept `--bob-dir` let you override
it for one invocation. `bob` does not bootstrap a vault, its daily notes,
Obsidian settings, or Git remote.

## Vault requirements

Bob writes Dataview-style task metadata such as `[created::2026-10-04]` and
`[scheduled::2026-10-05]`. Configure Obsidian Tasks to use the **Dataview** task
format and the `#task` global filter. Its status registry should include:

| Checkbox | Bob meaning | Tasks type |
| --- | --- | --- |
| `[ ]` | Ready | `TODO` |
| `[*]` | Next | `ON_HOLD` |
| `[/]` | In Progress (WIP) | `IN_PROGRESS` |
| `[?]` | Blocked | `ON_HOLD` |
| `[x]` | Done | `DONE` |
| `[-]` | Canceled | `CANCELLED` |

The CLI reads settings from
`.obsidian/plugins/obsidian-tasks-plugin/data.json`. Without that file, native
Tasks queries use the default emoji format; `bob freshness` and `bob ready`
refuse a non-Dataview format. Blocked transitions also require the compatible
`?` definition described in [task status hooks](task-status-hooks.md#derived-blocked-status)
(`bob task reconcile`; formerly `bob task-status-hooks`, still accepted).

Bob's keys and capture grammar put inline code that starts with `=` in notes,
such as `` `==` `` and `` `=x` ``. Dataview's Live Preview claims any inline
code span that starts with one of its inline query prefixes, even when inline
queries are turned off. Move `inlineQueryPrefix` and `inlineJsQueryPrefix` in
`.obsidian/plugins/dataview/data.json` off the default `=` and `$=`, for
example to `dv=` and `dvjs=`, and keep inline JavaScript queries off unless you
use them. Restart Dataview after changing the file outside Obsidian.

Capture routes select root-level notes: `@work` writes `work.md`. Route names
are lowercased and accept ASCII letters, digits, `_`, and `-`; picker-discovered
filenames must already have lowercase stems. A missing target note
is created when needed, and an existing `## Tasks` section is the preferred
insertion point. Ordinary capture does not create that heading or give the
note an area/project type. The `:` task-link and `+` parent-task pickers
discover the inbox, area notes, and non-terminal project notes.
Give area/project notes the appropriate frontmatter `type`
(`"[[area]]"` or `"[[project]]"`) to include them in those catalogs and in
per-note Ready reports. Nested prerequisites use a separate path-aware `&`
syntax; see [dependency capture](capture.md#adding-prerequisites-with).

For the desktop interface, use the [plugin deployment guide](plugins.md):
select a local `bob-plugins` source checkout, deploy with `bob plugins sync`,
then enable the installed plugins in Obsidian's Community plugins settings.
Review requires Bob Ledger Tools and Bob Navigation Hotkeys. Sync copies
plugin assets; it does not enable plugins or create dashboard notes.

## Capture a first task

Preview the exact task, then write it:

```bash
bob capture --dry-run 'Write an outline @mac_inbox^outline'
bob capture 'Write an outline @mac_inbox^outline'
bob query --tasks '' --format markdown
```

The task lands in `mac_inbox.md` with a created date and `^outline` block ID.
An unlinked new task has no freshness stamp: it awaits your confirmation. Use a unique
ID for each task in a note. Reusing this creation command does not edit the
existing task; a duplicate requested ID is an error.

For an ordinary task without an ID, `bob capture 'Buy milk'` uses the same inbox.
Give an eligible URL a parent to queue a reference job.
Use `bob capture --no-ref 'https://example.com/article'` for an inbox task.
For several tasks, separate items with blank lines; later bullet lines within
an item become children. The batch is planned before it writes, so a failed
item aborts the capture. See [Capture](capture.md) for routing, clipboard,
scheduling, prerequisites, and JSON interfaces.

## Plan and run a session

Use today's daily note at `YYYY/YYYYMMDD.md` inside the vault (for example,
`2026/20261004.md` on October 4), or set `BOB_DAY_FILE` to its full path.
Create the note if needed. Add a Pomodoros section with an unindented open
entry like the one below; linking needs an open entry, and the bare `=3`
start needs an untimed `()` placeholder with no other timed session open.

```markdown
---
parent: "[[day]]"
---
# Daily note

## Pomodoros

- [ ] () — WORK
```

Link the task created above to that session, then start it for 15 minutes:

```bash
bob capture '@mac_inbox:outline'
bob plan
bob capture '=3'
bob pomodoro
```

The marker-only `@mac_inbox:outline` links the existing task and raises Ready
to Next. A Task Link is the dedicated `[[mac_inbox#^outline]]` child bullet
in the daily note; the task itself stays in `mac_inbox.md`. `=3` starts the
queued session's timer and leaves the task Next; the close records its work
outcome. Units are five minutes; a bare `=` defaults to 25 minutes and fits
before the next event when needed. Type `=5` to keep the full 25 minutes.
Quote session tokens in Zsh. Linking and starting can also
be one transaction: `bob capture '@mac_inbox:outline=3'`.

When finished, preview `bob capture --dry-run 'x'` to see the session's
numbered Task Links and proposed outcomes, then submit one close command:

| Command | Outcome |
| --- | --- |
| `bob capture 'x'` | Close the session. Ordinary plain links count as worked, eligible tasks become In Progress and their links carry to the next session |
| `bob capture 'x*'` | Close the session and park all numbered links. Eligible tasks become In Progress. None of those links carry to the next session |
| `bob capture 'x!'` | Close and complete every numbered Task Link |
| `bob capture 'x1!2'` | Keep task 1 in progress, complete task 2, and defer the remaining links |

For this one-task example, use `x!` if the outline is done, or `x*` if it
still needs work but should leave today's queue. The numbered `x1!2`
example requires at least two links. "Deferred" means carry the link to the
next session without changing the task's lane or scheduled date. Plain `x`
also respects existing link markers: a trailing `#` defers a link, while an
embed (`![[note#^id]]`) requests completion. Unresolved or ineligible targets
can be skipped with warnings; check the capture report. See
[close outcomes](capture.md#closing-the-running-pomodoro) for the full rules.

To record work that already happened, use a whole-item past token such as
`bob capture 'x=build2'`. Without a segment suffix it records backward from the next five-minute
boundary; with `~`, `~n`, `~n+`, or `~~` it records against today's timeline; see [Recording a past Pomodoro](capture.md#recording-a-past-pomodoro).

When the close completes a planned task, Bob recovers newly unblocked
dependents immediately and offers them as successor offers
(`plan.link_unblocked: true` by default). Nothing is auto-linked; pick
which tasks to pull in through the Obsidian picker, the Bob Mac Capture
choice step, or `bob capture -p/--pull-in`. There is no five-successor
cap. If the project has no remaining work under the project surfacing
rules and no open sub-projects, its completion tracker (`^prj`) is
offered the same way after `#hide` is removed, raising Ready or newly
unblocked trackers to Next only when picked, and preserving In Progress.
You still decide whether the project is complete. Future dates and
remaining prerequisites or inherited project blocking prevent that
offer. See [completion follow-ups](task-dependencies.md#12-successor-offers)
and [project pull-in](task-dependencies.md#1210-project-pull-in) for eligibility.

Inspect `bob task reconcile --dry-run`, then run `bob task reconcile` to
reconcile statuses and clean up links. Unlinking a Next or In Progress
task preserves its status. The explicit release gesture in Obsidian is Alt+N.
Blocked (`[?]`) is derived from open prerequisites, a future scheduled date,
or project blocking. A project's prerequisites and date live on its `^prj`
completion tracker. While those inputs block the project, its other open
tasks become Blocked and carry `#prj_is_blocked`. Blocking also passes
through sub-projects linked by their `parent` frontmatter, including their
`^prj` lines and open tasks. See
[task dependencies §13](task-dependencies.md#13-project-dependencies).

With the cursor on a Pomodoro Task Link, Alt+[ / Alt+] toggles the linked
task between Next and In Progress (asking once for an optional Work Log
summary when moving back to Next); In Progress targets show a rendered ◐
mark in today's daily note.

## Review the backlog

```bash
bob plan
bob freshness list --limit 10
bob ready
```

`bob plan` reports today's types and Task Links plus Review/Pending/Next pressure.
`bob freshness` shows the due review queue in PRE → GMAIL → NEW → PROJECTS →
REVIEW → REF → PENDING → NEXT → RECURRING → TICKLER → ROTTEN → POST order. These are
review groups. GMAIL gathers due email tasks from NEW, TICKLER and ROTTEN. Due Next and
In Progress email tasks join GMAIL only with a newer reply. The other due In Progress
tasks walk in REVIEW when an agent is waiting on you, and in PENDING when none is. Due
reading tasks that GMAIL and REVIEW leave walk in REF. A visible
recurring occurrence joins RECURRING when the earliest of its
`scheduled`, `due`, and `start` dates arrives; close it with `!` so Bob writes
the next occurrence. Recurring tasks never receive a freshness confirmation
date (`[fresh:: YYYY-MM-DD]`, a "stamp"). An ordinary Ready task with a stamp
is a TICKLER when a later scheduled date arrives, or its recorded
`[unblocked::]` date is on or after the stamp and no later than today. Without
a stamp, it stays NEW. Due project completion trackers (`^prj`) use PROJECTS
instead.

`bob ready` counts each area's or project's visible, non-recurring Ready
tasks, including NEW and ROTTEN, and excludes its `^prj` tracker. The
dashboard READY backlog filters out those review buckets and Today-linked
work. Today means linked under an open Pomodoro in the selected daily
note; it is not a task status. Today-linked tasks and
tasks in canonical daily notes (`YYYY/YYYYMMDD.md`) are excluded from
ordinary review. Checklist rows tagged `#gtd #pre` or `#gtd #post` still
walk in PRE or POST in those places, even when recurring; resolve them by
completion. Hidden, blocked, and future-scheduled tasks stay out.

`bob stats` is a separate read-only glance at derived daily metrics.
`bob types` lists remembered Pomodoro names and their stable hues.

`bob ready NOTE` lists the Ready tasks counted for that note, in file order.
Its “also here” line counts Review and Pending separately.
`bob ready --check` exits 3 if any note exceeds its cap.

With the review plugins enabled in Obsidian, `]s` from outside the
queue starts at PRE when PRE is due. `[S` / `]S` cycle occupied review
groups and always land on the destination group's first due task. Every gesture that answers the landed row advances the
walk once to the next remaining item in the same keystroke: Ctrl+Enter
completes (the last PRE chore moves into the next group; it never steps
from a lane row onto POST),
Ctrl+Alt+F keeps an ordinary non-recurring task, Alt+N releases,
Ctrl+Shift+Enter picks a Pomodoro (↵ takes the current/next one), and a
resolving Task Card commit moves on. On an inbox task, every non-closing Task Card answer asks
where the task goes as the last step before writing, then answers and moves there.
Ctrl+Shift+Enter asks first, so its Pomodoro picker suggests the destination's type.
Ctrl+Shift+M never advances: it [moves the task or files it as a
note](guides/move-or-file-a-task.md), the cursor follows it there, and the next `]s`
resumes the walk.
Alt+F is the one answer that stays, `]s` skips,
and `<C-o>` returns to the row just answered. Away from the
current review task, `]s` / `[s` first bring you back to it. Review the
commitment groups from PRE through TICKLER until the footer says
**Commitments done**. Use Ctrl+Alt+F to keep an ordinary task or complete
a PRE/POST checklist row. On RECURRING it writes nothing and stays;
complete the occurrence with Ctrl+Enter, reschedule it into the future,
link it to Today, or cancel it. `]s` skips a row without resolving it.
ROTTEN follows for backlog upkeep. From ROTTEN, `]S` jumps to POST's first
row; complete the
Morning review checklist last with Ctrl+Enter or Alt+F (on a checklist,
Alt+F completes the row).
Ctrl+Alt+J/K also walks due tasks. Alt+F confirms an eligible non-recurring,
non-checklist task under the cursor. `]s` / `[s` are the equivalent configured
Vim bindings, not shortcuts installed by the CLI. On those ordinary tasks,
Ctrl+Alt+F confirms and advances (Control+Option+F on a Mac).
Hand edits alone do not stamp freshness.
`bob freshness list` only reports the queue; it does not confirm tasks.
`bob freshness seed` is a one-time migration for an
existing backlog; it is not the command to confirm today's new captures.
See [Freshness](freshness.md) for review gestures and tracker cadence.

Optional config lives at `~/.config/bob/config.yml`, selected by
`BOB_CONFIG_FILE` or `XDG_CONFIG_HOME`. [Plan](plan.md#config) documents caps;
[Freshness](freshness.md#2-fields-overrides-and-config) documents review
intervals. [BLOCKS lines](task-dependencies.md#1410-kill-switch) documents
`dependencies.blocks_lines`, and [Task
relations](task-relations.md#12-kill-switch-outputs-and-warnings)
documents `relations.linked_from_lines`. `%p1`–`%p4` capture and `bob task reroll` also
require the [priority configuration](projects.md#priority-property-and-scheduled-rolls).

## Save and read references

Check [import dependencies](highlights-create.md#prerequisites) with
`bob ref doctor`. Filing needs a [Git vault](vault-git-sync.md#vault-git-root).
Replace the example URL with an article. Choose an area or project for
the reading task, or use `@mac_inbox` to decide later.

```bash
bob capture --dry-run 'https://example.com/article @mac_inbox'
bob capture 'https://example.com/article @mac_inbox'
bob ref jobs
bob ref find 'https://example.com/article' --include-intake
```

The preview checks local state. `queued … → mac_inbox` confirms Bob saved
the job. The worker fetches the article. `find --include-intake` can find
a PDF waiting in `xlib/`. Once filed, plain `bob ref find` finds the note.

For companion audio, add `%l` to the routed URL (`URL %l @route`).
Extra prose, child bullets, or other capture markers keep it a task.
Hosts without a dot, such as `http://go/x` and `localhost`, IP
literals, and the default excluded hosts (`google.com`, `googleplex.com`,
`github.com`, `x.com`, `twitter.com`, and their subdomains) stay tasks. Use `--no-ref` for a task, or configure the
[URL routing policy](ref.md#url-routing).

Check the job status.

- **filed** (`ingested` in JSON) means the note is ready. Run `bob ref list`.
- **clipped** in `lib/` means filing stopped after the move.
  Preview with `bob ref scan --dry-run`, then run `bob ref scan`.
- **clipped** in `xlib/` means the PDF awaits filing. Preview and
  file all waiting imports, then check the reading queue.

```bash
bob ref scan --intake-only --dry-run
bob ref scan --intake-only
bob ref list
```

For a failed clip, look for a URL task with a retry command in the
chosen parent. See [ref jobs](ref-jobs.md) for recovery.

For immediate import, run `bob ref create <TARGET> -P <area-or-project>`.
It normally files the reference. Scan only if filing is pending. Local PDFs are
stamped as-is; Markdown needs pandoc, XeLaTeX, DejaVu fonts, and LaTeX
packages; web articles need `uv` and a browser. `bob ref create --dry-run`
skips installing the final PDF, and a web article, PDF URL, or arXiv target
still contacts the network. Use `bob capture --dry-run` for an offline link
preview. See the [target guide](highlights-create.md). Lookup commands
require the configured `ref/` directory to exist.

To read a note's annotations and your own comments, use its path or an exact
identifier returned by `find` or `list`:

```bash
bob ref show ref/blogs/article.md
bob ref show ref/blogs/article.md --comments-only --format markdown
```

The path above is illustrative; use the actual note path Bob reports.

## What commands change

| Commands | Effects |
| --- | --- |
| `query`, `plan`, `ready`, `freshness list`, `stats`, capture discovery, `capture-complete`, `projects list` | Read local vault state |
| `capture-parse` | Classify the draft read-only, consulting local notebook, record, Gmail, and type metadata as needed. `--no-ref` disables URL routing only; a successful parse does not guarantee a successful write |
| `capture-rewrite` | Suggest edits without submitting the draft. Some rules read config or note metadata. With `-C` and a cursor just after `%c*`, Bob reads the clipboard and may [save a clip](capture.md#saved-clips) outside the vault |
| `capture-split` | Return one capture of a bulk draft and the rest as two drafts, read-only. It consults the same local metadata as `capture-parse` |
| `ref find`, `ref list`, `ref show`, `ref today --dry-run`, `ref jobs [list]`, `ref migrate-tasks`, `ref migrate-zorg` without `--write` | Inspect local references, jobs, or a migration plan without vault writes |
| `capture`, `capture-task-id`, `capture-pomodoro-name`, `projects sync`, `task reconcile`, `freshness seed`, `ref today` | Write vault notes. `URL @route` queues a reference job. `capture --dry-run` previews offline. |
| `questions answer`, `questions file` | `answer` adds or replaces an answer on an open question. `file` saves it as a record. Both leave the checkbox alone. [Closing with `!note:id`](questions.md#closing) can file and finish in one write |
| `vault-sync`, `nightly` | Reconcile the vault with Git, including commits, merges, and pushes. The enrolled machine applies [queued changes](vault-git-sync.md#note-queue) during sync |
| `conflicts`, `conflicts resolve`, `conflicts undo` | `conflicts` lists changes set aside by sync. [Resolve and undo](conflicts.md) can change notes and the conflict journal. `resolve -d` previews an answer. `undo` takes back this machine's last answer if still available |
| `task archive` | Archive task blocks and repair links; in a Git vault, commit touched files and push |
| `task move` | Move open tasks and repair vault references; `--dry-run` previews without state changes; live Git runs sync before/after and commit touched notes; `--offline` commits locally |
| `task reroll` | Re-roll schedules; in a Git worktree, sync before/after and commit rewritten notes; `--offline` skips sync but still commits locally |
| `plugins list`, `plugins sync` | Pull the plugin source repo by default, including for `sync --dry-run` (`--no-pull` skips); `sync` deploys plugin assets with backups and a `.bob-deploy.json` stamp, retires stamped leftovers listed in `retired-plugins.json`, and refuses another checkout's uncommitted or non-ancestor deploy unless `--force`. `-f json` prints one object instead of the table |
| `gcal login`, `gcal logout` | Connect or remove Bob's isolated read-only Calendar grant through gog; login reuses a readable client, checks `~/Downloads`, and guides setup when needed. It chooses browser or SSH paste sign-in automatically; `-c` and `-m` override those choices; logout prints the Google revoke URL |
| `gcal`, `gcal list`, `gcal doctor`, `gcal calendars` | Contact Google Calendar through gog to list a day's events, diagnose setup, or list calendars; none writes the vault |
| `gcal sync` | Contact Google Calendar, then write one day's `## Events` rows and today's MEET Task Links into the daily note and append `.bob/gcal/<host>.jsonl`; commits are left to vault-sync; `-d` prints the diff without writing |
| `gkeep list`, `gkeep pull` | Inspect Keep or import tasks and URL clips. [Tags](gkeep.md#tags) can change the destination. Pull commits task imports in Git unless `--no-commit`, then archives verified notes unless `--no-archive`. `pull -d` contacts Keep without importing |
| `gkeep sync` | On the configured writer, [sync](gkeep.md#sync) creates a task tagged `#agent` for each eligible `#+name` and `##` request and may mark the Keep title. Enable `gkeep.sync` or select a note with `-i REF`. `sync -d` previews. After launch, refusal or withdrawal, a later pull can archive the unchanged Keep note |
| `gkeep migrate-markers`, `gkeep migrate-tasks` | Rewrite Keep task Markdown and local import evidence offline, with no Keep credentials or network. `--dry-run` previews. In a Git vault, a live run commits changed notes and import evidence unless `--no-commit` |
| `ref create`, `ref scan`, `ref sync` | Write PDFs and reference notes. `create` can [keep a version](snapshots.md#keeping-from-bob-ref-create) before printing or request narration with `--listen`. Its dry run can fetch URLs. Full scans can run a pre-scan hook. `scan -f json` prints one report. |
| `ref jobs run` | Fetch queued links for their stored vaults, file references or queue PDFs, and write fallback tasks in the chosen parent if clipping fails |
| `ref migrate-tasks --write`, `ref migrate-zorg --write` | Copy legacy reading records into `ref/zorg/` or move open ref tasks into parent notes and commit them; sync before and after unless `--offline` |
| `completion install`, `completion uninstall` | Change shell adapter files and the completion manifest |

Basic capture and queries need no Git setup. For sync and inline intake,
make the [vault its own Git repository](vault-git-sync.md#vault-git-root).
`vault-sync` uses `origin/master`.

## If a command refuses

| Symptom | What to check |
| --- | --- |
| Task absent from a picker | Root-level route, inbox/area/project type, project status, task status, and Tasks global filter; `&` has a broader catalog than `:`/`+` |
| Freshness or Ready reports reject the task format | Tasks must use `taskFormat: "dataview"`; missing settings fall back to emoji |
| Ready rejects invalid freshness config | `bob ready` shares the freshness scan; fix `freshness:` as well as `plan:` config |
| Linking fails | Daily note, Pomodoros heading, open entry, and a unique task block ID |
| Start says to finish the current Pomodoro | Close the running timed entry first; `bob capture 'x =3'` closes and starts atomically |
| Hooks refuse a Blocked transition | The Tasks registry's `?` status must match the required definition |
| A native query using plugin-dependent dashboard filters omits tasks | Native queries do not load desktop Bob plugins; use `bob freshness` for the headless review queue |
| A captured link is absent from `ref list` | Inspect `bob ref jobs`; a clipped intake PDF needs `bob ref scan` before it has a note |
| A link stays a task | Extra prose, unsupported markers, children, a parent-task destination, `--no-ref`, a host without a dot, an IP address, an excluded host, or routing disabled in config. A simple `@route` parent and a `%l` listen directive immediately after the URL are supported |
| Markdown PDF creation fails | Check the `pandoc`, `xelatex`, and `latex_packages` rows in `bob ref doctor`. Missing packages produce one `tlmgr install` line in the warnings section. Doctor does not check fonts; install DejaVu Serif, DejaVu Sans, and DejaVu Sans Mono when XeLaTeX cannot find them |

Use `bob <command> --help` for accepted options and the [contract index](develop/contracts.md)
for detailed behavior, output formats, and recovery steps.
