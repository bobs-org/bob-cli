//! CLI construction and request parsing for bob capture.
use super::*;

pub(super) fn print_clap_error(error: clap::Error) -> i32 {
    let exit_code = error.exit_code();
    if let Err(print_error) = error.print() {
        // A closed pipe renders nothing: stay quiet instead of
        // reporting the failed render, but keep clap's own exit
        // code so a usage error never reports success.
        if print_error.kind() != std::io::ErrorKind::BrokenPipe {
            eprintln!(
                "{COMMAND_NAME}: failed to print command-line error: {print_error}"
            );
        }
    }
    exit_code
}

pub(crate) fn build_cli() -> ClapCommand {
    ClapCommand::new(COMMAND_NAME)
        .about("Capture a task, bullet, record note, or notebook note into the Bob vault")
        .long_about(
            "Capture one or more tasks, bullets, record notes, or notebook notes into the Bob Obsidian vault.\n\n\
A route for an album `@dir/` or `@dir/^stem` creates a Record Note in that folder \
instead of a task. First-level `key:: value` bullets set schema fields; other \
first-level bullets become notes. `@dir/stem` updates an existing record: parent \
text is the first note, only supplied fields change, and the write keeps \
unrelated bytes. Dry-run and commit share the planned Markdown. A local record \
route wins over a draft-wide `@@route`. Incomplete or invalid records refuse \
the whole draft before any writes. Record types come from album schemas; they \
are not Task Types (`#fix`). See docs/records.md and \
docs/capture.md (Record notes).\n\n\
A notebook destination writes a note instead of a task (`@nb`, `@nb#section`, \
`@nb^id`, `@nb+id`); `@@nb` is draft-wide. A complete `@parent^id@` caret seal \
plus `%n` creates a notebook. See docs/notebooks.md.\n\n\
TEXT is split into ordered capture items by one or more blank or whitespace-only \
physical lines; leading, trailing, and repeated separators are ignored. A \
whitespace-separated line of only Pomodoro session operators is also split \
into one item per operator, so `+2 x` means `+2`, blank line, `x`. A \
'@@<route>' declaration token anywhere in the draft \
is metadata, not a capture item: every otherwise-unrouted item inherits that \
destination, while an item-local @route, @route+id, @route#..., @route^..., \
or @route:... marker still wins for that item. A `%n` item ignores the \
declaration and files a Pomodoro note, except a complete `@parent^id@` caret \
seal plus `%n`, which creates a notebook. A declaration-only draft \
fails. Do not combine a textual @@ declaration with --route, --section, --task, \
or --drawer. Each item's first nonblank line is normalized and \
becomes that item's parent, formatted as a #task with a [created::] stamp unless a \
bullet or sub-bullet route is selected, and written to mac_inbox.md unless an \
@route token, @@ declaration, or --route target is provided. Existing target files \
prefer a Tasks section, then fall back to the last top-level task block. Missing \
target files are created when needed.\n\n\
Within each item, every later physical line must be a Markdown bullet: at \
column zero, or indented two ASCII spaces per level. A bullet may sit at most \
one level below the bullet above it, and notes nest as deep as they are \
indented (up to 64 levels). Records, Work Logs, question answers, '- #Section' \
groups, and notebook creation keep their own depth. At every level, '-', '*', \
or '+' must be followed by a space or tab; the source marker and separator are \
stripped and the item is rendered with the canonical '- <body>' marker, one \
target-selected indentation unit beneath its parent. A marker-only \
placeholder is skipped and is never a parent. A skipped level, odd \
indentation, prose continuation, or an orphaned nested \
item fails with a usage error naming the physical line, and so does an item \
left with no text once its own capture markers are removed. A checkbox \
bullet (`- [ ] …`) directly under a task or another requirement is a \
requirement, at any depth. A requirement under a drawer, under a note, pre-checked, or deeper \
than 16 is refused `req_in_drawer`, `req_parent`, `req_state`, or \
`req_depth`; an empty `- [ ] ` with nothing nested is skipped. Admitted \
requirements on a new task, list task, Pomodoro-created task, or \
project-note row land in the reqs zone with their subtrees, and that \
owner's loose notes file into NOTES (created only when a note lands). \
Every recognized \
terminal '%f', '%s', '%p', '%z', '%o:<tag>', '%...', and '@route' marker configures only its own \
capture item and is stripped from the rendered line it was typed on; a second \
line in the same item resolving the same marker is ambiguous and fails before \
anything is written. Only an item's first line keeps the established leading \
'@route text' form. New task blocks are written in zone order; line-owned \
clips stay with their anchors, and a parent clip follows authored notes \
before drawers.\n\n\
Gmail URLs stay tasks. Saved threads link offline; other resolvable URLs are linked by a detached worker after capture. Capture never calls Gmail.\n\n\
All items are planned against in-memory note snapshots before commit. Later \
items see earlier planned edits to the same target, and any parse, clipboard, \
validation, staging, or replace failure leaves notes, ledgers, and newly \
created clipboard files at their original state. Single-item JSON keeps its \
legacy shape; multi-item JSON keeps the first result at the top level and adds \
an ordered 'captures' array.\n\n\
A maximal adjacent run of two or more @route+id targets at one end of a parent \
line applies that line to every named task in marker order, in the same atomic \
capture. Duplicate task identities are refused before staging. A target run \
shares each clipboard read and each rolled priority date; errors name the \
failing target. Human output shows a 'targets  @route+id · @route+id' header, \
and JSON adds per-member fanout context.\n\n\
Move or merge whole tasks with `@a+x @b+y > @dest`, quoting the draft so the \
shell keeps the `>` (for example `bob capture '@inbox+bench > @db+upgrade'`). \
One or more `@route+id` sources precede a standalone `>` and one destination \
follows it: a bare `@route` moves the tasks into that note keeping their IDs, \
`@route+id` merges them into that task, `@route+id#drawer` merges into its \
drawer (an H2 section on `^prj`), and `@route#section` merges into that note \
section, where a reading task is linked instead and stays open. A record, \
notebook, or prose note holds no tasks, so the task becomes a note there, \
written as plain capture writes one: `@album/record` files it under `## Notes`, \
`@album/record#section` in that section, `@notebook` at the top level, \
`@notebook#section` in that section, `@notebook+note` beneath that note, and \
`@prose#section` in that section. Its copied checkboxes become plain bullets. \
The line carries nothing else: no body text, child bullets, schedule, \
priority, type, clipboard, dependency, relation, or completion markers. A glued \
arrow, extra text, children, or any other destination shape fails with a \
teaching error before anything is written. Later items see the staged move or \
merge, dry-run plans identically, and any failure rolls the whole batch back. \
Human output prints `↪ Moved N tasks into <note> › Tasks` for moves and \
`⤵ merged N tasks into “<target>”` for merges (`linked N readings in` for \
readings), naming a record, notebook, or prose note by its title, as in \
`⤵ Merged 1 task into 📓 Lab › Ideas`; JSON adds `moves[]` or \
`merges[]` plus `repaired_files[]`. When stdout is a regular file whose name \
starts with `@`, capture refuses with `shell_ate_transfer_arrow`: the shell \
ate an unquoted `>`. When draft arguments are present and stdin is a regular \
file whose name starts with `@`, capture refuses with \
`shell_ate_merge_in_arrow`: the shell ate an unquoted `<`.\n\n\
A draft whose first item carries the `%t` directive expands one capture per \
later row. Write one capture item with `{0}`, `{1}`, and so on, put `%t` at \
either edge of any of its lines, then a blank line and one row \
of values per capture; each row must supply exactly one value per placeholder \
index; quote fields containing spaces. A template that uses only `{0}` takes \
one capture per value, so `bar baz bam` on one line is three captures. \
Capturing a template is exactly capturing its expansion, and \
the whole run still plans and writes atomically. Use `{{` and `}}` for literal \
braces, or the `--expand` option to print the expanded text without capturing. \
Templates refuse `%c` and Pomodoro session operators because \
those actions cannot safely repeat across rows.\n\n\
Append a `%s` or `%s<N>` directive at either edge of any physical line to \
schedule the capture N days from today (`%s` alone is tomorrow). The token is \
removed from the task text and rendered as [scheduled::YYYY-MM-DD] after \
[created::YYYY-MM-DD]. Trailing `s:<N>` is retired and teaches `%s<N>`. \
Checkbox-bearing captures with a resolved scheduled property start Blocked as \
'[?]', including %s0; ordinary bullet and sub-bullet forms stay checkbox-free.\n\n\
Append a `%p` or `%p<N>` directive at either edge of any physical line, where \
N selects the Nth priority level configured in ~/.config/bob/config.yml \
(1-4 today: P1-P4), to write [priority::<value>] and roll a random \
[scheduled::YYYY-MM-DD] inside that level's day window. A bare `%p` means \
`%p1`. A task with no priority field is implicitly P0, so there is no %p0. An \
explicit %s<N> wins the scheduled date and %p<N> still writes the priority. \
Trailing `$<N>` is retired and teaches `%p<N>`.\n\n\
Append a `%z<when>` directive at either edge of the parent line to snooze \
until a same-day time (`%z1530`, `%z19`, or `%z+1h`). Trailing `z:<when>` is \
retired and teaches `%z<when>`.\n\n\
Append a `%f` or `%f0` directive at either edge of any physical line to \
capture a fresh task that skips today's walk. `%f` creates fresh Next \
(`[*]` plus `[fresh::YYYY-MM-DD]`), `%f0` creates fresh Ready with no \
priority level (`[ ]` plus `[fresh::YYYY-MM-DD]`). The gesture adds no Task \
Link, ID, priority, refresh interval, keep streak, or Rotten Log. `%f1` \
through `%f9` teach the fresh/priority split, and any other `%f` suffix \
refuses; `%F` is unknown. `%f` and `%f0` refuse with `%s`, `%p`, or `%z` \
on the same line. A new-task `@route:id` or list ` :id` is written as \
`@route^id` with no Task Link; `#<pomodoro>`, `=<X>`, and `=x` on that \
link refuse.\n\n\
Append a `%o:<tag>` directive at either edge of any physical line to tag \
the new task it creates with a tag from the task-tag catalog, byte-identical \
to typing that tag at the end of the task text. `@route+id %o:<tag>` instead \
adds the tag to that open existing task without changing its status, dates, \
prerequisites, or ledger. Only `#agent` does more: it links the task into \
today's note and makes a Ready task Next, unless the task is Blocked. Notes \
for that task can share the item: Bob writes \
the tag, then the notes, or nothing. The built-in catalog is \
`#agent`, `#off`, `#on`, and `#hide`; the \
name matches ignoring case and Bob writes the catalog spelling (`%o:AGENT` \
writes `#agent`). Tags land after the task text (trailing whitespace \
trimmed), in the order typed, and before `[created::]`, priority, \
`[scheduled::]`, the fresh stamp, and the block ID. Several distinct tags \
compose (`%o:off %o:agent` writes `#off #agent`). Existing-task tagging \
requires an explicit `@route+id` target; bare `@route+id` still means Ensure \
Next. Without notes, only a SASE edit fits beside the tag. Closed, missing, \
ambiguous, or project-owned targets refuse. Other forms that edit an existing \
task, write no task, or create a project refuse (set `offclock: true` in the \
new project note to default its tasks off-clock). A different existing clock \
tag refuses with `tag_conflict`; use Task Card Tags to swap it. It refuses a \
tag repeated on its line and a second clock tag (`#off` or `#on`, including \
a typed `#on`, `#offclock`, `#off-clock`, or `#untracked`) with \
`tag_conflict`. \
A name outside the catalog refuses `tag_not_configured` with near names; \
tags Bob writes itself (`#task`, `#prj`, `#ref`, `#chapter`, \
`#awaiting_reply`, `#unacked`, …) refuse `tag_bob_owned`, and the \
deprecated clock spellings rewrite to `%o:off`. Bare `%o` and `%o:` are \
incomplete (`incomplete_task_tag`; `%o:off` keeps a task off the clock). \
`%a` is retired (`retired_agent_marker`): write `%o:agent`. Malformed \
spellings (`%oagent`, `%o:#agent`, `%o;agent`, `%off`, `%hide`) refuse and \
teach the `%o:<tag>` they meant. The retired request tags `#agent_plan` and \
`#agent_research` are reserved from type and personal-tag reuse. Capture \
refuses either spelling and teaches `%o:agent %sase: #plan` or \
`%o:agent %sase: #research_swarm`; it never rewrites the draft. While \
`agent.name_env` names an agent, any capture that would add `#agent` refuses: \
agents cannot request agents. A task you tag `#agent` needs a block ID and \
a home outside the inboxes, as in `@work^fix-sync`. A dry run lists what is \
missing in `agent_handoff.needs`; a real run writes nothing and refuses \
with `agent_home_required`.\n\n\
Grammar 52 adds opaque SASE recipes: `%sase: <recipe>` consumes the remainder \
of its physical line, and a standalone child `sase` fence carries a \
multiline payload without interpreting its markers. Grammar 66 admits a \
standalone indented `%sase:` or `%sase!` recipe line beneath a task's first \
line — equal in parse, preview, and written bytes to the inline form. New \
tasks may store one; an explicit open `@route+id` may set, replace, or clear \
it with `%sase!` without changing the task's other fields, alone or beside \
notes for that task. Dry-run JSON shows the existing \
block and exact before/after task rows. `capture-parse` publishes byte-accurate \
`sase_block_payload` spans; completion and rewrites leave their contents inert.\n\n\
Grammar 54 recognizes `%sase:<machine>` when `agents.machines` is configured. \
The glued name must exactly match a configured machine, followed by a space \
before the opaque recipe payload; `#`, `%`, `+`, and `{` directly after the \
colon begin payload. A machine-only marker gives a new task the default recipe, \
and a machine-only marker on `@route+id` re-addresses it while keeping its \
recipe. `%sase!` clears recipe and machine together, but refuses if a `#agent` \
task would fall back from a non-default machine. Unknown names refuse with \
`unknown_sase_machine`. Grammar 69 accepts `%sase:auto` or a draft `sase @auto` fence with \
`agents.capacity_pacing: true`. Bob picks a machine even without recipe \
text. A dry run uses cached capacity. Saving checks again if needed, \
warns on fallback, and writes the real name. With \
`agents.capacity_pacing_waits: true`, a `#agent` task that is Blocked or waits \
for an unfinished task keeps `sase @auto`, and its machine is picked when it \
can start. JSON reports `machine` and `machine_pick`. Write `%sase: auto` for literal recipe text. \
Grammar 53 admits draft-local targets on `&`, `*`, `~`, and `~~`: `-` names \
the previous task item in the same capture and `^id` names a draft task \
carrying that `^id` (`:id` on a list bullet), reported as `draft_ref` with \
the resolved item, text, and span. A trailing `^id` on a standalone task \
item without an inline `@route` names the new task. A new project's \
first-level task bullets take and answer these references too; there `-` \
names the task bullet above. `capture-parse` reports \
every `local_ref_*` refusal inline; `bob capture` wires draft refs in both \
directions like the matching explicit locators.\n\n\
Append a lowercase '#<type>' token at either edge of any line to type the \
new task (#fix, #\"DEEP WORK\") or retype the existing task an item targets \
(whole-item links, Ensure Next, explicit toggle, relationship owners). A \
first-level bullet start (`- #notes`) names a drawer instead; nest \
notes beneath it. A free-standing bare '#' at an item edge is incomplete: \
add a type (`#fix`) or write '\\#' to keep a literal '#'. '#' plus a digit, \
'##…', '#-…', mid-line '#', and glued hashes stay ordinary prose. One marker per \
item; unknown names are refused with a suggestion. With a named Pomodoro, the \
marker must agree with its type or capture refuses. Retyping stages the \
field before the gesture and relocates the live Task Link to agree.\n\n\
Append a `%` directive at either edge of any physical line, with only \
other markers between it and that edge. `%c` files the clipboard beneath the \
line it is typed on (the new task, or that note, requirement, or drawer bullet), \
and a bullet holding only `%c` is a slot whose place the clipboard lines take; \
`%c<N>` (N ≥ 2) captures that many values, starting \
with the live clipboard and then recent history newest first. '%c1' is \
equivalent to '%c'; N is a count, not a history index. A final `!` saves each \
value as a file: `%c!` and `%c<N>!` (count first, then one `!`) keep the text, \
paths and lists included, in a code fence in file/clip-*.md and leave a link. \
`%c:<name>` files a saved clip instead of the live clipboard, and `%c:<name>!` \
files one saved as a file; a saved clip that is missing or changed refuses and \
is never replaced by the live clipboard. A final `*` (`%c*`, `%c<N>!*`) asks \
an editor to read the clipboard while you type, through `bob capture-rewrite \
--expand-clip`; capture refuses a star that is still there and reads nothing. \
Counted history is \
used only when its newest entry matches the live clipboard within a 1.5-second \
wait, and otherwise the capture refuses. `%n` files the item as a Pomodoro note (see below) and \
composes with `%c`. `%l` on a parent-named URL item queues the reference with companion audio \
(see below); a bare URL without a parent refuses, and anywhere else it refuses. `%n`, `%t`, and `%l` appear at most once \
per item; `%c` at most once per physical line. `%c` composes with %f, %s, %p, %o:<tag>, #<type>, and every route kind. \
On a note-less `@route+id` (or `@route+id#drawer`), `%c` files the clipboard lines as notes directly \
under that task (or drawer). Each clipboard value is classified separately: \
small text stays inline; 2-10 flat text lines and 1-10 flat unordered Markdown \
list items become child bullets, with source list markers removed; copied file \
paths are saved under img/, vid/, or file/; and long or other Markdown-structured text \
is preserved in a timestamped file/clip-*.md snippet. `%c!` skips these rules \
and always writes the file. Clipboard children use \
the target note's dominant tab-or-two-space indentation and fall back to a tab. \
History captures fail without writing \
unless the exact requested count succeeds. A bare '%' is incomplete. \
Mid-line tokens such as '50%' stay prose. Use --clip to force a \
clipboard read as if a parent-line '%c' were written, adding nothing when any line \
of the item already has '%c', a saved clip included. Use --no-clip to never read the \
clipboard, even when '%c' is written: a dry run reports clip.status \
not_read, and a real capture refuses. Saved clips still file under --no-clip. Clipboard failures abort before the note \
or attachment files are changed.\n\n\
Use '@<route>:<block-id>' in the same leading or trailing position to create \
a next-status task and link it from today's Pomodoro ledger. The routed task \
renders as '- [*] #task <body> [fresh:: YYYY-MM-DD] [created::YYYY-MM-DD] \
^<block-id>' when unscheduled, or '[?]' with any scheduled property before the \
final block ID. The 'fresh' stamp confirms the task for the day, so the review \
walk leaves it alone until tomorrow. \
An optional '#<pomodoro>' slug, as in '@<route>:<block-id>#<pomodoro>', \
first targets a named open Pomodoro instead of the implicit current-or-future \
choice; whole-slug matches beat earlier prefix matches, and a typed '#' with \
an empty name is incomplete. If no open name matches, capture creates a \
canonical named future entry as '- [ ] () — NAME' and puts the task link \
beneath it. The daily note comes from \
BOB_DAY_FILE or <bob-dir>/YYYY/YYYYMMDD.md. A bare capture places the link by \
the new task's type (running exact entry, else first open exact entry, else \
first open entry containing the type, else a created `— T` placeholder); with \
no effective type it prefers the single open \
timed entry in its Pomodoros section and otherwise uses the first open entry. \
Named creation inserts after the current Pomodoro's complete block, else after \
the last completed Pomodoro's complete block, else before the first Pomodoro. \
Existing named matches skip the multiple-open-timed guard; named creation uses \
that guard because it needs an unambiguous current anchor. \
Both notes are fully validated before either is replaced; duplicate block IDs, \
duplicate Pomodoro links, missing ledger structure, no eligible unnamed target, \
invalid Pomodoro names, and multiple open timed entries for implicit or named \
creation fail \
without a partial capture. Append '=<X>[#<pomodoro>]' to start the session atomically, as in \
'@<route>:<block-id>=3' or '@<route>:<block-id>=-2#deep-work': '<X>' mirrors the \
'se<X>' snippet (empty, digits, '-', '-digits', or 'digits-' with optional digits; \
empty duration defaults to 25 minutes and fits before the next event when needed; \
a typed length keeps it; bare '-' means 5-minute offset, no '-' means zero \
offset). The start replaces the selected untimed '()' placeholder with \
'(**HHMM-HHMM** [t:: Nm])' computed from BOB_NOW at 5-minute rounding, then links \
the new task beneath it; any open timed entry fails with 'finish the current \
Pomodoro first'. The started entry moves ahead of every open Pomodoro, right after \
the last completed one. For '=', the first open placeholder wins, else an unnamed entry \
is created; for '#name=', an open name match wins, else a canonical named entry is \
created. '=<X>' cannot combine with '%s', '%p', or '%f'.\n\n\
Capture a whole item '@<route>:<block-id>[=<X>[#<pomodoro>]]' to link an \
existing task into today's Pomodoro ledger instead of creating one, as in \
`bob capture '@sase:deep-fix'` or `bob capture '@sase:deep-fix=bugs3'`. \
The marker must be the entire item: no body text, authored children, '%c', \
'%f', '%s', '%p', '%o:<tag>', or forced destination flags. Ready and Blocked tasks \
become Next (a valid future schedule is retired with a pull-forward log \
entry); Next and In Progress tasks keep their status. Either way the task is \
confirmed for the day with '[fresh:: YYYY-MM-DD]'. With '#<pomodoro>' \
the link moves to that named entry (creating it when needed); without a \
name an already-queued task stays in its Pomodoro and '=<X>' starts that \
entry and moves it to the front of the queue, otherwise the task's type places the started entry (the first untimed open entry it picks, or a created started `— T` entry). The \
'^' spelling ('bob capture '^sase:deep-fix='') executes identically and \
exists so typing '^' completes In Progress and Next tasks. JSON \
reports a distinct 'pomodoro_link' kind with the status transition, the \
ledger action (linked, moved, or already_current), and the resolved \
destination.\n\n\
Capture a whole item `@<route>` with no section, task text, bullets, or other \
markers to inspect eligible Pending, Next, and Ready tasks in the root \
`<route>.md` note. The preview reads today's Pomodoros and shows each row's \
destination; it never selects or writes a row automatically. Choose offers \
with `-p 1,3`, `-p all`, or `-p none`: `bob capture @sase` previews the \
offers, and `bob capture -p 1,3 -- @sase` links offers 1 and 3.\n\n\
A single-token, single-line item starting with ':' (for example ':' or \
':dee') is a task-picker query, never a capture: it fails with a teaching \
error so an unfinished query cannot create a junk inbox task. Accepting the \
picked task in a picker inserts its '@<route>:<block-id>' link, which \
captures exactly like a typed link.\n\n\
Capture a whole item `!note:block-id` (for example `!sase:fix-flaky`) to \
complete that existing open task without closing a Pomodoro, the way `x!N` \
completes a linked task: the task line closes exactly as `x!N` writes it \
(including embedded subtasks), its Task Links retire the way `bob task \
reconcile` retires them, and Blocked dependents recover the way Ctrl+Enter \
recovers them. A fully unblocked dependent is offered; a successor Task Link \
is created only for a `--pull-in` pick (docs/task-dependencies.md §12; \
`plan.link_unblocked: false` turns linking off). The token must be the entire item: no body text, children, \
`%`, `s:`, `$`, `#name`, `=`, `@@`, or forced destination flags. One \
exception: a question task takes its answer as bullets below the token, \
`- answer:: TEXT`, `- root:: NOTE`, `- title:: TEXT`, and plain `- TEXT` \
details (docs/questions.md). The note \
locator works vault-wide exactly like `&note:block-id` \
(`!projects/foo:bar`, `!\"Shopping List\":milk`). A bare `!` or partial \
token fails with a teaching error so an unfinished query cannot create a \
junk inbox task; accepting the picked task inserts its `!<note>:<block-id>` \
token. JSON reports kind `task_complete` with an additive `task_complete` \
object. Pass `-T/--took` with one answer (`0`, or a duration from the `x=` \
grammar such as `1`, `3!`, `2~1245`, or `fix2`) to record that close's past \
Pomodoro (a bare `0` records none; `fix0` records one that takes no time) for the one `!note:id` item; without `-T` the close is unchanged. \
Single-quote the argument: zsh history-expands `!`.\n\n\
Append `&note:block-id` to make the captured task depend on an existing \
task (`&foo:bar`; quote notes with spaces: `&\"Shopping List\":milk`). \
Task text creates a new owner. An existing-task marker with no text \
(`@note+id`, bare `@note:id`, or bare `^note:id`) \
names that task as the owner and writes only the relationship. A `+` or \
`+query` token beside `&`/`*` opens the vault picker to choose the owner; \
submit refuses until a task is selected. Combine with `*note:block-id` in \
either order: `&` prerequisites of the owner land first.\n\n\
Append `*note:block-id` to make the captured task a prerequisite of an existing \
open task (`*job:cleanup`; quote notes with spaces: `*\"Shopping List\":milk`). \
The named task gains a managed `DEPENDS ON` link to the captured task, flips to \
Blocked, and loses today's live Task Links; a new captured task is capped at \
Next. An existing owner selected with `@note+id`, bare \
`^note:id`, or `--task`/`--route` may rise as far as In Progress. A Done or \
Canceled owner cannot block; reopen it first. Combine with `&note:block-id` in \
either order: `&` prerequisites of the captured task land first.\n\n\
Capture a whole item `+N` or `-N` (for example `+5` or `-2`) to adjust \
today's current timed Pomodoro by N five-minute units: `+5` extends by 25 \
minutes, `-2` shortens by 10 minutes. The count is optional and defaults \
to 1, so `+`, `-`, `++`, and `--` all work. The item must contain only the \
signed count (leading/trailing whitespace is fine); any extra text, \
marker, or child line fails instead of creating a task, and `Plan +5` \
stays ordinary prose. `+0`/`-0` fail, and oversized magnitudes fail checked \
arithmetic before any write. The adjustment selects the single open timed \
entry in today's `## Pomodoros` section, keeps the start fixed, recomputes \
`new_end = (start + new_duration) modulo 24 hours` with `new_duration = \
max(0, old + signed_units*5)`, and rewrites only that ledger line with its \
clock key: worked rows use `[t:: Nm]`, off-clock rows use `[off:: Nm]`, bare \
historical rows gain `[off:: Nm]`, and a conflict keeps `[t:: Nm]`, preserving \
other metadata, child bullets, and newline style. A `@@` declaration still routes ordinary items \
in the same draft but never turns an adjustment into a task. Forced \
destination, task, section, and clipboard options (`--route`, `--section`, \
`--task`, `--drawer`, `--clip`, `%`, `%s`, `%p`) are rejected \
on adjustment items. Later items observe earlier staged edits to the same \
daily file, dry-run reports without writing, and any failure rolls the \
whole batch back. JSON reports a distinct `pomodoro_adjust` kind with an \
additive `pomodoro_adjust` object (direction, requested units/minutes, \
actual delta, before/after timing, line/name, rendered range); human output \
names what changed and where, and dry-run says what would change.\n\n\
Capture a whole item `++N` or `--N` (for example `++3` or `--2`) to shift \
today's running timed Pomodoro N five-minute units later or earlier, \
keeping its duration: both endpoints translate modulo 24 hours like \
Obsidian's `N\\o` / `N\\O`. The count defaults to 1 (`++` / `--` move one \
unit); `++0` / `--0` and oversized magnitudes fail before any write, and \
the item must contain only the operator. JSON reports a distinct \
`pomodoro_shift` kind with an additive `pomodoro_shift` object; human \
output names what shifted and where, and dry-run says what would shift. \
The shell sees a leading `-` as a flag, so spell an earlier shift as \
`bob capture -- --2` (or `bob capture --1` for one unit); a bare `--` \
stays the end-of-options marker and carries no text.\n\n\
Pomodoro sessions form a lifecycle: `=`/`=<X>` starts the next session, \
`=name` starts that named session, `+[N]`/`-[N]` resizes the \
running session, `++[N]`/`--[N]` shifts it, and `x` stops the running one. \
Mnemonic: `=` starts now, `x` stops now, `Nx` stops at N blocks, and `x=` records what already \
happened. Before `x`: 5-minute blocks · after `x`: task numbers. A whole-item `x=` token records past work (`x=3`, `x=build`, \
`x=build2 x=fix3`) ending at the next five-minute boundary; stack members \
fill earlier windows backward. A count of 0 (`x=question0`) records a session \
that takes no time, such as `2215-2215`, so its links stay in the daily note. \
It never changes a running session, and `!` \
only permits trimming one edge of a closed row. Session operators may share one line when whitespace \
separates them: `+2 x` means `+2`, blank line, `x`, and `x =` closes \
then starts the next session. Quote `=` items in zsh, which expands a \
leading `=word` to a command path.\n\n\
Batches that change today's `## Pomodoros` section also report the plan \
budget: a top-level `plan_budget` object with the before/after link meter, \
an `added_themes` list of new type names, and a link-cap warning that fires \
only while the batch grows the meter past its cap. Human output prints one \
`plan L/Lc links` meter line after the result plus one `bob capture: \
warning: …` stderr line per fired warning, and names where each new Task \
Link landed (`→ into running GOALS (0945-1015)`, `→ under GOALS (next \
up)`, `→ under GOALS (named)`, or `→ new Pomodoro BOB`; JSON reports the \
same destination with a `role` of `current`, `next_up`, `named`, or \
`created`, plus a `type` object when Bob placed the link by the task's \
type). New types never warn and never refuse. An invalid plan \
config skips the budget with one plain warning. \
See `docs/capture.md` (`Plan budget`) and `docs/plan.md`.\n\n\
Capture a whole item `=`/`=<X>` (for example `=`, `=3`, `=-2`, `=2-1`) to \
start today's next future Pomodoro now with the same timing as the `se<X>` \
snippet: empty defaults to 25 minutes and fits before the next event when \
needed; type a length to keep it; `3` is 15 minutes, `-` is 25 minutes with a \
5-minute offset, `2-1` is 10 minutes with a 5-minute offset. While an open \
MEET's event run occupies the start block, an unnamed start takes that MEET \
instead (an empty suffix writes the run's span). A named start uses a bare \
name directly after `=`: `=bugs`, `=3bugs`, `=bugs3`, `=fix3~2`. Bare names \
start with a letter, contain no `-`, do not end in a digit, and cannot read \
like a close. Use `#` only for a name that needs it, such as `=3#deep-work`, \
`=#2fa`, or `=#x2`; quoted names keep their quotes. \
`#` is needed when a bare spelling cannot express the name; Bob teaches the \
escaped selector when a bare name contains a dash. A timing can precede or \
follow a bare name (`=3bugs` or `=bugs3`); the old `@` separator and a \
second timing are retired and get a glued rewrite. `=bugs3~2` starts BUGS \
without queued Task \
Link 2. An open match (whole slug, else prefix) starts in place, a completed \
match starts a new session with that name (an again start), and otherwise \
a new named session is created and started. A trailing `~<K>` drop list (for \
example `=~2`, `=3~2,4`, `=bugs~2`, `=3bugs~1,3`) starts without those \
queued Task Links: `~` drops, so `=~2` drops task 2 from the session you \
start the way `x~2` drops task 2 from the session you stop, using the numbers \
the start lineup shows. The drop list comes last, after a name or timing. \
The item must contain only the start token (leading/trailing whitespace \
is fine) and have exactly one physical line; a claimed token (counted or \
drop-carrying) with extra text, markers, or child lines (`=3 more`, `=3x`, \
`=~2 more`) and an exact token with child lines fail instead of creating \
a task, while a bare token with prose (`= foo`, `= ~2`) and mid-body \
tokens (`Plan =3`, `Plan =bugs`) stay ordinary prose. A dangling `~`/`,` (`=~`, `=~2,`) \
is incomplete and fails. A bare `=`/`=<X>` start needs a future \
`- [ ] ()` placeholder; a named start creates its session when no open \
entry matches. With one timed entry running, `=` restarts it and `=<X>` \
restarts it with that timing. `=name` swaps a different named Pomodoro in \
and keeps the running clock; `=3name` swaps it in with fresh timing. \
Naming the running session with no timing refuses and teaches `=` or \
`=<X>` to restart it. The started entry moves to \
the current slot and reports its queued Task Links, numbered 1..N in \
ledger order with a numbered human index column. A `@@` declaration \
never applies to start items, and forced \
destination/task/section/clipboard options are rejected on them. Later items \
see earlier staged edits, dry-run reports without writing, and any failure \
rolls the whole batch back, so `x`, blank line, `=` switches sessions \
atomically.\n\n\
The retired `==` start family fails with one teaching error that names its \
single-`=` rewrite: for example, `==3#deep-work` says to write `=3#deep-work`. The \
`==x` family is not a close and teaches the bare `x` rewrite. A bare `==` \
followed by prose stays ordinary text, preserving Obsidian highlights. \
JSON stays `pomodoro_start`; `pomodoro_start.override` is present only for \
a restart or swap and its action is `restart` or `swap`. See \
`docs/capture.md` (`Overriding the running Pomodoro`).\n\n\
Capture a whole item `[N]x[<N>][*<P>][!<M>][~<K>][@<N>]` (lowercase `x` only, with \
`*`, `!`, `~`, and `@` in any order; `<N>` may instead be typed last as `@<N>` (for example `x!1@2` means `x2!1`)) to close today's running timed Pomodoro the \
way Obsidian's Ctrl+Enter completion does, plus an auto-decrement that \
shortens an early-stopped session to the earliest five-minute step at or \
after now (plain `x` never extends a session; an overrun is reported — write `Nx` to close at a stated size). A bare `x` keeps \
today's behavior; `x<N>` keeps only the numbered Task Links in `<N>` in \
progress and defers the rest, `x*<P>` parks the links in `<P>` (normal In \
Progress work without carrying them forward), `x!<M>` completes the links in `<M>`, \
`x~<K>` drops the links in `<K>` (removed from the closed session, not \
carried and not started; a dropped task keeps its lane), and combined \
forms do each part at \
once. Any numbered list, including `!<M>` or `~<K>` alone, makes the close \
explicit: unlisted plain Task Links defer without being started and carry \
to the continuation. Unlisted Event Tasks keep their clock outcomes; authored \
markers and wildcards keep their meanings. Thus `x!2` completes 2 and defers \
other plain links, while `x~2` drops 2 and defers them. `x0!2`, `x0~2`, and \
`x0*2` behave like `x!2`, `x~2`, and `x*2`. Completing planned tasks also links what they unblocked into the \
closed session's continuation (docs/task-dependencies.md §12; \
`plan.link_unblocked: false` turns linking off). `<N>`, `<P>`, `<M>`, and `<K>` are comma-separated task numbers in ledger \
order starting at 1 (the numbers `bob capture` shows, in human output, in \
`--dry-run`, and as JSON `task_links`); a lone `0` means no \
task stays in progress, as in `x0`. Plain `x0` on a note-free session resets it to the first future placeholder (clearing the parenthesized ledger to `()` and keeping all children); the same `x0` on a session with a stand-alone note closes, deferring every numbered link. Explicit modifiers (`x0*2`, `x0!2`, `x0~2`, wildcards) always close. A present `*` or `!` group with no digits selects every numbered link left after explicit assignments (`x*` parks all, `x!` completes all, `x1*` keeps 1 in progress and parks the rest, `x*!2` parks the rest and completes 2). Explicit forms such as `x*1`/`x!1` select only task 1; an absent group stays absent and `~` never defaults. Two empty wildcard groups compete, so `x*!` and `x!*` need numbers on at least one group. Glue one or two digits \
before the `x` (`2x`, `2x!2`, `2x0`) to close at exactly that many \
five-minute blocks from the session start: `2x!2` records 10 minutes then \
completes task 2, and may lengthen the session to do it. The number before \
`x` is the number of blocks Bob records, or Bob tells you why not: a size \
that has not elapsed yet, a session that has not started, or a time range \
that does not parse refuses with a named fix \
(`pomodoro_close_size_not_elapsed`, `pomodoro_close_size_not_started`, \
`pomodoro_close_size_unparseable`) and writes nothing. `2x0` closes and \
defers every plain link, never a reset. A sized close comes first on its \
line, after any `+`/`-`/`++`/`--` moves: `x 2x faster` logs `2x faster`, \
while `--1 2x!2` and `2x =` still chain. `0x` needs at least 1 block, three \
or more digits (`100x`) stay reserved, `=2x` is not a start, `2x=3` mixes a \
size with a past record, and a capital `X` (`2X4 lumber`) stays prose. Human \
output reads `0900-0925 → 0900-0910 (10m · 2x, −15m)` with no overrun line, \
and JSON carries an additive `size` object; after a `+`/`-` adjust plus an \
unsized close at a whole-block size, human output adds a dim \
`tip: 2x!2 closes at 10m in one step` line. Log one entry on the close line: \
`x wired the lexer` logs to the first task the close works (task 1 for a \
plain `x`, the first eligible worked link with wildcard intent), and \
`x1,3 3 fixed the flaky test` logs to task 3. A leading \
number names the task, so only the entry's first token is an index (`x 1 \
3 bugs fixed` logs `3 bugs fixed` to task 1). Write the entry right after \
the close, then any session operators (`bob capture 'x wired the lexer'`, \
`bob capture 'x1,3 3 fixed the flaky test'`, `bob capture 'x wired the \
lexer ='`). For several entries or details, use child bullets below the \
close instead: `- [<n>] <text>` logs `<text>` in typed order, `- * <text>` \
logs the same entry to every worked task no other entry in this close logs \
to, and a two-space `  - <detail>` nests an undated detail under its entry \
in the task's Work Log. Bullets are numbered all or none except star \
bullets, which never fix the list's kind: either every non-star first-level \
bullet starts with its task number (`- 3 foo bar`), or none does and each \
unnumbered bullet logs in order to the close's worked tasks — one worked \
task takes them all, otherwise bullet `i` logs to worked task `i`, so \
`x3,4` plus `- foo bar` plus `- baz bam` writes exactly what `- 3 foo bar` \
plus `- 4 baz bam` writes, and `x` plus `- wired the lexer` plus \
`- * code review` logs the first to task 1 and the star to every other \
worked task. A leading number is always a task number, so to log \
text that starts with a number, number every bullet (`- 3 2 bugs fixed`); \
to log text that starts with `*`, write `- * * foo` or `- 1 * foo`. \
For explicitly numbered selections without wildcards, positions resolve lexically \
and `capture-parse` agrees with `bob capture`. With wildcard intent, numbered \
entries can target resolved worked links except explicit drops; unnumbered \
bullets wait for the staged top-level worked lineup, and an unnumbered inline \
entry logs once to its first eligible link. With a numbered list and no wildcard, only the \
explicit numbers in `<N>`, `*<P>`, or `!<M>` take entries; otherwise every \
number starting at 1 is lexically eligible except `~<K>`, with actual outcomes \
checked at execution. `x!2 note` logs to task 2; `x~2 note` fails because \
the selection works no task. Only the first token is an \
index, so `- 1 fixed 3 bugs` logs `fixed 3 bugs` and every backslash \
stays literal. The outcome is exactly the sub-bullets the user would type \
by hand under that Task Link, followed by the unchanged close. A close's child lines are Work \
Log bullets (a leading `*` there is a star logging to every worked task); a token ending in `,` or `~` (`x1,`, `x*1,`, `x*~`) is incomplete and \
fails, a dangling bullet (`- 1` or `- *`) or dangling inline entry (`x 1` or `x *`) is incomplete and \
fails, whitespace is \
never allowed inside the lists, and `xx`/`xa`/`Plan x`/a capitalized `X…` stay ordinary \
prose. A trailing `*`/`!` with no numbers is a valid wildcard group instead of a dangling state, so `x*` and `x!` are valid. Entry text is literal (`@route`, `@@route`, `%s`, `%p`, `%`, \
`#`, and `:query` stay text; plain wikilinks are allowed), while block \
links, embeds, and code fences are rejected. An inline `*` entry (`x * <text>`) logs to every worked task. An inline entry plus child \
bullets fails with the bullet to write. A chain line's bullets attach to \
its `x`, and an inline entry chains too (`x wired the lexer =` closes \
with the entry then starts, `-2 x wired the lexer` shortens then closes). \
`@route:block-id=x…` (and the `^` forms; the `=` separates the suffix from the block ID, \
and the retired `=*…`/`=!…` aliases fail with a teaching error) \
first put that existing task into the running session then close it, and \
`<text> @route:block-id=x…` creates the new task in the running session \
then closes it; explicit numbers and wildcard expansion refer to the post-link lineup, and `#name` with a \
close fails because only the running session can close. Later items see \
earlier staged edits, dry-run reports without writing, and any failure \
rolls the whole batch back, so \
`printf -- '-2\\n\\nx\\n' | bob capture` adjusts then closes atomically. \
JSON reports a distinct `pomodoro_close` kind (link and task forms keep \
their kind with an additive `pomodoro_close` object) carrying the typed \
`raw`, the `in_progress`/`park`/`complete`/`drop` lists, the `log` entries \
(`index`, `text`, `details`, and an `all` flag on expanded star copies) in typed order, the numbered `task_links` \
lineup (with `parked` and `dropped` outcomes), each task row's `index` and `role` \
(with a `dropped` role; parked rows stay `worked` with `carried: false`) plus its `typed_work_log` subset and the aligned \
`typed_work_log_details`; \
human output names the session, the range change, the file, and the line, \
prefixing numbered rows with their index, printing typed entries first \
uncapped and not dimmed, listing dropped rows (with a \
`stays <status>` lane caption), marking parked rows `Parked · not carried`, and summarizing `Parked <P>` and `Dropped <K>`. \
Single-quote the argument: zsh expands a leading `=word` and `!` \
history expansion applies.\n\n\
Use '@<route>^<block-id>' in the same leading or trailing position to create \
an ordinary open task with the requested trailing Obsidian block ID, without \
creating or modifying a Pomodoro ledger link. It renders as '- [ ] #task \
<body> [created::YYYY-MM-DD] ^<block-id>' when unscheduled, or '[?]' with \
priority and scheduled properties before the final block ID. Duplicate block IDs in the destination \
note fail before the note is replaced; a missing destination note may still be \
created like any ordinary routed task. This form never reads or requires the \
daily note. The retired '@<route>::<block-id>' spelling is no longer accepted; \
use '@<route>^<block-id>' instead.\n\n\
Append '@' immediately after the block ID, as in '@<route>^<block-id>@' \
with an optional '#<pomodoro>' name ('@<route>^<block-id>@#<pomodoro>'), to \
create a brand-new sub-project note \
'<route>_<block-id with every '-' replaced by '_'>.md' at the vault root \
instead of a task. The note carries a 'parent: \"[[<route>]]\"' link, a \
'[[project]]' type with 'wip' status, and a '- [ ] #task #prj <body> #hide \
^prj' lifecycle task, mirroring the Obsidian 'Create project note from task' \
command. The '^prj' task is never linked and never starts as '[*]'. The route \
is lower-cased and the block ID keeps its authored case. \
The parent '<route>.md' must already exist as an area or non-terminal project \
note; the new note must not exist yet. Moving a task removes its complete block \
from the parent and repairs links; the parent is replaced last, and this \
capture lists the new note in the parent's Projects catalog (or refuses if \
that catalog is damaged). Authored child bullets become \
'## Tasks' entries or '##' sections from whole-bold container titles in the new \
note. In that item's first-level bullets, '- ^<id>' moves an open top-level \
task from the parent into that slot; '- :<id>' also makes it Next and links \
it into the chosen Pomodoro. Moved blocks keep their children and identity. \
Write '- ^^' alone on its first-level line to choose several parent tasks \
after Return: answer with '-m/--move-in' (none, all, or row numbers/keys, a \
leading ':' also links, repeatable); picks land at the '^^' slot in parent \
order exactly as authored '- ^id' / '- :id' bullets, with ID-less picks \
gaining IDs in the batch. A dry run without '-m' previews rows as none; a \
real run without '-m' refuses. When there are no move bullets but the \
parent has movable tasks, the preview shows a '- ^' move hint. \
'%s<N>' writes inline '[scheduled:: YYYY-MM-DD]' on \
the '^prj' line and '%p<N>' writes an inline priority there, while '%...' and \
--clip are rejected. \
The '#<pomodoro>' name picks the Pomodoro that ' :<id>' Task Links go under; \
with no such task the name is rejected as unused. The retired '@<route>^<block-id>+' and '@<route>:<block-id>+' spellings are no longer accepted; \
write '@<route>^<block-id>@' instead, or '@<route>:<block-id>@' to also choose \
which of the new note's tasks to link. End a first-level task bullet with \
' :<block-id>' to name it, make it Next ('[*]', or '[?]' when the project is \
scheduled), and link '[[<stem>#^<block-id>]]' into the current/next Pomodoro \
or the named one; end it with ' ^<block-id>' to name it only. Named tasks \
render the ID last, after '[created::...]'. The project note and the daily \
note are written together, so a duplicate link or a missing daily note \
writes nothing. Seal with ':' instead of '^', as in '@<route>:<block-id>@' \
with an optional '#<pomodoro>' name, to create the same project note and then \
offer its open tasks (never '^prj', never the placeholder) as successor offers: \
each pick links exactly like an authored ' :<id>' bullet. Nothing is linked by \
default or with '-p none'; '-p <N>', '-p <key>', and '-p all' select offers, and \
the choice-required flow refuses the batch while offers exist and no pick was \
made. With no open task to offer or link, the '#<pomodoro>' name is rejected.\n\n\
Use '@<route>+<block-id>' in the same leading or trailing position to capture \
an ordinary child bullet beneath an existing task without a [created::] stamp. It \
renders as '- <body>' and writes only the optional scheduled property. On a \
zero-req task, an implicit note uses the authored slot after a leading \
Cancel Log, managed links, requirements, and authored children, before the \
first drawer or trailing \
Schedule, Work, Rotten, or Reopen Log. A direct Gmail wire stays pinned in \
its existing slot, and insertion stops at the first drawer. A req-owning task \
files notes in Notes; an explicit '#notes' selects a drawer. Capturing on an \
existing task inserts the new child without reordering other existing lines. \
The note and task must already exist. Existing child indentation and \
line endings are preserved; run 'bob capture-tasks -r <route>' to list eligible \
task block IDs. A trailing '#<drawer>' component, as in \
'@<route>+<block-id>#<drawer>', names an existing child drawer by key; a \
missing task drawer is created as '- **Title**'. An unquoted slug uses the \
catalog's explicit bold or section spelling, or the notebook create-title \
rule (`#api-keys` → `API Keys`, `#git` → `Git`); a quoted `#\"TITLE\"` \
preserves the authored capitalization. \
The selector is a slug or quoted literal; matching is exact by key, with \
reserved and near-duplicate refusals, and a missing drawer is created. The \
captured block is appended at the end of that drawer, before a managed log \
nested under it, using the drawer's child indentation. On the project note's \
own '^prj' task the selector instead names one of the note's eligible '##' \
sections, appending the block after that section's last nonblank line and \
creating a missing section with that same title rule. \
'@<route>+<block-id>#' \
with an empty selector is incomplete and needs a drawer; run \
'bob capture-drawers -r <route> -i <block-id>' to list them. A marker-only \
'@<route>+<block-id>' item with no body text ensures that task is Next and \
relocates its existing open-Pomodoro Task Link to the Pomodoro the task's type places \
without creating a missing link or toggling Next back to Ready. A separate \
'#<type>' after the marker, as in '@<route>+<block-id> #<type>', also retypes the \
existing task before ensuring Next and choosing the destination from its new \
type. With body text, '@<route>+<block-id>#<drawer>' keeps its drawer meaning, \
and a separate '#<type>' retypes the target in the same transaction. \
Neither unsuffixed form synthesizes a missing Task Link. A terminal '!' on the unsuffixed marker-only form, \
'@<route>+<block-id>!', is the only spelling that toggles the Pomodoro Task \
Link itself: when no matching link sits under an open Pomodoro the task links \
(Ready/Blocked rise to Next while Next/In Progress keep their lane), and when \
a matching link is already there every such link is removed with the lane \
unchanged. To retype during an explicit toggle, put '#<type>' after the bang, \
as in '@<route>+<block-id>! #<type>'; \
'@<route>+<block-id>#<type>!' is refused. A note-less '@<route>+<block-id>' \
(or '@<route>+<block-id>#<drawer>') item files each first-level bullet as its \
own note: plain bullets become notes under the task, drawer bullets (a leading \
'#slug' or a whole-bold header with nested notes) file into that task's drawers, \
and '@<route>+<block-id>#<drawer>' with no note text files every bullet inside \
that drawer. Item-wide '%s', '%p', '%c', and --clip are refused on this \
form, while a separate '#<type>' retypes the target and '&', '*', '~' keep it \
as owner.\n\n\
Append `%n` at either edge of any physical line to capture the item as a \
plain-text sub-bullet on a Pomodoro instead of a task, or to create a \
notebook on a complete `@parent^id@` caret seal. A Pomodoro note renders as \
'- <body>' with no [created::] stamp, no '#task' marker, and no block ID. \
The daily note comes from BOB_DAY_FILE or <bob-dir>/YYYY/YYYYMMDD.md. \
Capture prefers the single open timed entry in its Pomodoros section, \
otherwise the last completed entry, and otherwise the first open entry, \
appending the new bullet at the end of that entry's child block. The marker \
composes with '%c' and --clip but is rejected alongside '%s', '%p', \
'#<type>', and --route; a complete '@parent^id@' caret seal plus '%n' \
creates a notebook, and every other '@route' form is rejected. A draft-wide \
'@@route' does not apply to a `%n` item. Append `%l` at either edge of a \
parent-named URL item to queue the reference with companion audio; a bare URL \
without a parent refuses, and anywhere else `%l` refuses.\n\n\
Append '#<section-prefix>' or a bare '#' to an @route token (such as \
'@notes#Ideas' or '@notes#') to capture an ordinary bullet instead. It renders \
as '- <body> [created::YYYY-MM-DD]' and is placed in a non-Tasks section whose \
heading title starts with the prefix (compared case insensitively), or any \
non-Tasks section for a bare '#'. The Review, In Progress, Next, \
Next & In Progress, Blocked, and Done & Canceled status-group headings bob \
task reconcile generates under a Tasks heading belong to that Tasks section and are never bullet targets. A \
matching non-H1 section is preferred; a \
matching H1 heading is used only when no non-H1 heading matches. When no \
heading matches the prefix, capture adds '## Title' at the end of the note and \
puts the bullet there ('#future-work' adds '## Future Work'; '#\"Title\"' keeps \
your spelling). It refuses, writing nothing, if Bob manages that heading, if the \
prefix is one edit from an existing heading, or if the new heading would not \
read back. A bare '#' never adds a heading. The marker may \
lead ('@notes#Ideas jot idea') or trail ('jot idea @notes#Ideas') the body. \
A standalone terminal '#<section-prefix>' marker (not appended to an @route \
token) is still not accepted and fails with a usage error.\n\n\
Use --route with --section to force bullet mode while keeping @tokens literal. \
The section title is matched exactly, case insensitively, against non-Tasks \
headings (generated status-group headings under Tasks are skipped). If no \
heading matches, capture adds '## TITLE' at the end of the note, spelled as \
given, and refuses titles Bob manages.\n\n\
Use --route with --task and --drawer TITLE to nest a sub-bullet under \
an existing child drawer of that task, including a whole-bold drawer. A \
missing drawer is created as `- **TITLE**`, preserving the authored capitalization. The title is matched exactly, \
case insensitively; unlike a typed #<drawer> selector, it is not slug- or \
prefix-matched, so --drawer future-work does not match FUTURE WORK. On a \
'^prj' parent it matches the project note's eligible '##' sections instead, \
creating a missing section with the same authored title.\n\n\
Use expansion mode to print a template draft's expanded capture text and exit before vault access or planning. \
In expansion mode all other capture options are accepted and ignored.",
        )
        .after_help(
            "Examples:\n  bob capture buy milk @groceries\n  bob capture buy milk %s\n  bob capture buy milk %s2 @groceries\n  bob capture buy milk @groceries %s2\n  bob capture buy milk %p2\n  bob capture research rust %p4 @dev\n  bob capture buy milk %c\n  bob capture research links %c3\n  bob capture 'keep this log %c!'\n  bob capture investigate %c @dev:blockid\n  bob capture --clip -- save dashboard\n  bob capture '@dev^foobar' 'Some ordinary task.'\n  bob capture '@dev:foobar' 'Some foobar task.'\n  bob capture '@dev:foobar#bugs' 'Some foobar task.'\n  bob capture '@cash^goog-exit@' 'Finish the Google exit packet!'\n  bob capture @sase\n  bob capture -p 1,3 -- @sase\n  printf 'Finish the Google exit packet! @cash^goog-exit@\\n- Draft the resignation memo\\n' | bob capture
  printf 'Finish the Google exit packet! @cash^goog-exit+#admin\\n- Draft the resignation memo :draft-memo\\n  - keep it short\\n- Collect the equity paperwork ^equity-docs\\n' | bob capture
  printf 'Finish the Google exit packet! @cash:goog-exit@\\n- Draft the resignation memo\\n- Collect paperwork\\n' | bob capture\n  bob capture -p all -- '@cash:goog-exit@' 'Finish the Google exit packet!'\n  printf 'Finish the Google exit packet! @cash^goog-exit@\\n- ^^\\n' | bob capture -m 1,:2\n  bob capture '@cash+goog-exit' 'Called Morgan Stanley today.'\n  bob capture '@cash+goog-exit!'\n  bob capture +5\n  bob capture -- -2\n  bob capture +\n  bob capture ++3\n  bob capture -- --2\n  bob capture --1\n  bob capture -- --anything\n  printf '+5\\n\\nCall bank @Cash+\\n' | bob capture\n  printf -- '--2\\n\\n+\\n' | bob capture\n  bob capture 'x'\n  bob capture 'x2'\n  bob capture 'x1!2'\n  bob capture 'x!1@2'\n  bob capture 'x1~2'\n  bob capture 'x0'\n  printf 'x2,3\\n- 2 wired the lexer\\n' | bob capture\n  printf 'x =\\n- 1 wired the lexer\\n' | bob capture\n  bob capture '='\n  bob capture '=3'\n  bob capture '=~2'\n  bob capture '=3bugs~1'\n  bob capture '=bugs'\n  bob capture '=3bugs'\n  bob capture '=bugs3'\n  bob capture 'x =bugs'\n  bob capture '@sase:deep-fix=bugs'\n  bob capture 'x =~2'\n  printf 'x\\n\\n=\\n' | bob capture\n  bob capture '+2 x'\n  bob capture 'x ='\n  bob capture '^bob:capture-stop=x'\n  bob capture '^bob:capture-stop=x!1'\n  bob capture -p 1 -- '!sase:fix'\n  bob capture -T 1 -- '!sase:fix'\n  bob capture -p all -- '!sase:fix'\n  bob capture -i 1=health -- '@mac_inbox:route-task'\n  printf -- '-2\\n\\nx\\n' | bob capture\n  bob capture 'Postgres 17 minimum @foo+bar#notes'\n  bob capture --route foo --task bar --drawer NOTES -- 'Postgres 17 minimum'\n  bob capture remembered to bump the timeout %n\n  bob capture paste the failing output %c %n\n  bob capture jot idea @notes#Ideas\n  bob capture --route notes --section Ideas -- jot idea\n  bob capture @notes#Ideas jot idea\n  printf '@@foo\\nFirst task\\n\\nSecond task @bar\\n' | bob capture\n  printf 'Apply to {0}! @job^apply-{1} %%t\\n\\nFoobar foo\\n\"Two Sigma\" two-sigma\\n' | bob capture\n  echo 'buy milk @groceries' | bob capture\n  bob capture -f json -- @work send status\n  printf 'Prepare launch\\n- Confirm owner\\n\\nSend status @work\\n' | bob capture\n  printf 'Prepare launch\\n- Confirm owner\\n- Attach checklist\\n' | bob capture\n  bob capture https://example.com/essay @sase\n  printf 'Ramen Nagi @eat/\\n- status:: liked\\n- category:: Ramen\\n' | bob capture\n  bob capture 'Ask Kelly *job:cleanup'\n  bob capture '*job:cleanup @body+work'\n  bob capture '&foo:bar @body+excercise'\n  bob capture '^body:excercise &foo:bar'\n  bob capture '@inbox+bench @work+pgdump > @db'\n  bob capture '@inbox+bench @work+pgdump > @db+upgrade'\n  bob capture '@inbox+bench > @db+upgrade#future-work'\n  bob capture '@mac_inbox+ws-proto > @dev#future-work'\n\nEnvironment:\n  BOB_CAPTURE_TEMPLATES_FILE  exact saved-template shelf path; defaults to $XDG_STATE_HOME/bob-cli/capture/templates.json\n  BOB_CLIPBOARD_CMD          whitespace-split command that prints the live clipboard; overrides platform tools\n  BOB_CLIPBOARD_HISTORY_CMD  whitespace-split history command; receives count and prints a newest-first JSON array of strings\n  BOB_CONFIG_FILE            exact bullet-property config file; defaults to $XDG_CONFIG_HOME/bob/config.yml or ~/.config/bob/config.yml\n  BOB_DAY_FILE               exact daily note used by Pomodoro-linked capture\n  BOB_DIR                    Bob vault root when --bob-dir is omitted\n  BOB_GMAIL_KICK             off, 0, or false disables background Gmail linking\n  BOB_NOW                    current date/time override\n  BOB_PRIORITY_ROLL_SEED     fixed seed for %p<N> rolls; unset means random\n  XDG_CONFIG_HOME            base config directory for BOB_CONFIG_FILE's default; defaults to ~/.config\n  XDG_STATE_HOME             base state directory for the saved-template shelf; defaults to ~/.local/state\n\nClipboard source order:\n  Live: BOB_CLIPBOARD_CMD; macOS pbpaste; Linux wl-paste or xclip/xsel; tmux show-buffer\n  History: BOB_CLIPBOARD_HISTORY_CMD; otherwise capture.clipboard_history (default auto: read-only Alfred, then Clipy, on macOS); no automatic provider elsewhere",        )
        .disable_help_flag(true)
        .arg(crate::native::task_todos::confirm::digest_arg())
        .arg(bob_dir_arg())
        .arg(cancel_offer_arg())
        .arg(carry_arg())
        .arg(clip_arg())
        .arg(complete_offer_arg())
        .arg(copy_text_arg())
        .arg(drawer_arg())
        .arg(dry_run_arg())
        .arg(expand_arg())
        .arg(expect_past_windows_arg())
        .arg(expect_took_zero_arg())
        .arg(expect_clip_sha256_arg())
        .arg(format_arg())
        .arg(gap_note_arg())
        .arg(help_arg())
        .arg(inbox_route_arg())
        .arg(jump_offer_arg())
        .arg(mail_close_arg())
        .arg(move_in_arg())
        .arg(no_clip_arg())
        .arg(no_ref_arg())
        .arg(pull_in_arg())
        .arg(refuse_override_arg())
        .arg(req_choice_arg())
        .arg(require_inbox_route_choice_arg())
        .arg(require_pull_in_choice_arg())
        .arg(route_arg())
        .arg(section_arg())
        .arg(task_arg())
        .arg(task_ref_arg())
        .arg(template_origin_arg())
        .arg(took_arg())
        .arg(text_arg())
}

pub(super) fn cancel_offer_arg() -> Arg {
    Arg::new("cancel-offer")
        .long("cancel-offer")
        .short('X')
        .value_name("N|KEY[=REASON]")
        .action(ArgAction::Append)
        .help(
            "Cancel one offer or drop a requirement; REASON goes to its Cancel Log. Repeatable, one pick per flag",
        )
}

pub(super) fn carry_arg() -> Arg {
    Arg::new("carry")
        .long("carry")
        .short('k')
        .value_name("PICKS")
        .action(ArgAction::Append)
        .help("Carry requirement(s) as own tasks; PICKS is a comma list. Repeatable")
}

pub(super) fn clip_arg() -> Arg {
    Arg::new("clip")
        .long("clip")
        .short('c')
        .action(ArgAction::SetTrue)
        .conflicts_with("no-clip")
        .help("Force a parent-line %c read (no-op when any line has %c or %c!)")
}

pub(super) fn complete_offer_arg() -> Arg {
    Arg::new("complete-offer")
        .long("complete-offer")
        .short('x')
        .value_name("PICKS")
        .action(ArgAction::Append)
        .help(
            "Mark offer(s) Done or acknowledge requirement(s) as Met; PICKS is a comma list. Repeatable",
        )
}

pub(super) fn copy_text_arg() -> Arg {
    Arg::new("copy-text")
        .long("copy-text")
        .short('y')
        .action(ArgAction::SetTrue)
        .help(
            "Render each new task through capture.copy_template and return the strings in copy_text; refuse before writing when the draft creates no task, the template is unset or invalid, or a needed block ID is missing. Bob never writes the clipboard",
        )
}

pub(super) fn bob_dir_arg() -> Arg {
    Arg::new("bob-dir")
        .long("bob-dir")
        .short('b')
        .value_name("DIR")
        .value_parser(OsStringValueParser::new())
        .help("Bob vault root; defaults to BOB_DIR or ~/bob")
}

pub(super) fn dry_run_arg() -> Arg {
    Arg::new("dry-run")
        .long("dry-run")
        .short('d')
        .action(ArgAction::SetTrue)
        .help("Plan and report without writing notes or clipboard files")
}

pub(super) fn expand_arg() -> Arg {
    Arg::new("expand")
        .long("expand")
        .short('E')
        .action(ArgAction::SetTrue)
        .help("Print the draft with its `%t` template expanded, then exit without capturing")
}

pub(super) fn format_arg() -> Arg {
    Arg::new("format")
        .long("format")
        .short('f')
        .value_name("FORMAT")
        .value_parser(["human", "json"])
        .default_value("human")
        .help("Output format: human or json")
}

pub(super) fn gap_note_arg() -> Arg {
    Arg::new("gap-note")
        .long("gap-note")
        .short('g')
        .value_name("TEXT")
        .help("Write a Gap Note for this capture's offer; refuses when there is none")
}

pub(super) fn help_arg() -> Arg {
    Arg::new("help")
        .long("help")
        .short('h')
        .action(ArgAction::Help)
        .help("Show help")
}

pub(super) fn inbox_route_arg() -> Arg {
    Arg::new("inbox-route")
        .long("inbox-route")
        .short('i')
        .value_name("ANSWER")
        .action(ArgAction::Append)
        .help(
            "Route an inbox task this capture changes: <N|KEY>=<NOTE> moves it, <N|KEY>= keeps it in its inbox, keep keeps every otherwise unanswered candidate; a task this capture tags #agent has to move; repeatable",
        )
}

pub(super) fn jump_offer_arg() -> Arg {
    Arg::new("jump-offer")
        .long("jump-offer")
        .short('j')
        .value_name("N|KEY")
        .help("Focus this offer or requirement after the capture (any verdict); one pick")
}

pub(super) fn mail_close_arg() -> Arg {
    Arg::new("mail-close")
        .long("mail-close")
        .short('C')
        .value_name("DIGEST")
        .help(
            "Confirm closing Gmail Tasks; DIGEST is the 12-hex value from a dry-run's mail_close.digest",
        )
}

pub(super) fn move_in_arg() -> Arg {
    Arg::new("move-in")
        .long("move-in")
        .short('m')
        .value_name("PICKS")
        .action(ArgAction::Append)
        .help(
            "Answer a - ^^ move choice: none, all, or a comma list of row numbers and keys; a leading : also links; repeatable",
        )
}

pub(super) fn no_clip_arg() -> Arg {
    Arg::new("no-clip")
        .long("no-clip")
        .short('n')
        .action(ArgAction::SetTrue)
        .conflicts_with("clip")
        .help("Never read the clipboard, even when %c is written; saved clips still file")
}

pub(super) fn no_ref_arg() -> Arg {
    Arg::new("no-ref")
        .long("no-ref")
        .short('R')
        .action(ArgAction::SetTrue)
        .help("Keep bare links as inbox tasks instead of refusing them for a missing parent")
}

pub(super) fn pull_in_arg() -> Arg {
    Arg::new("pull-in")
        .long("pull-in")
        .short('p')
        .value_name("PICKS")
        .help(
            "Pull in successor offers or carry a requirement into today's session: all, none, or a comma list of numbers and keys (%p<N> in TEXT is still priority); all never selects requirements",
        )
}

pub(super) fn expect_past_windows_arg() -> Arg {
    Arg::new("expect-past-windows")
        .long("expect-past-windows")
        .value_name("LIST")
        .hide(true)
        .help("Internal stale-preview guard: expected past windows")
}

pub(super) fn expect_took_zero_arg() -> Arg {
    Arg::new("expect-took-zero")
        .long("expect-took-zero")
        .value_name("GUARD")
        .hide(true)
        .help("Internal stale-preview guard: expected effect of --took 0")
}

pub(super) fn expect_clip_sha256_arg() -> Arg {
    Arg::new("expect-clip-sha256")
        .long("expect-clip-sha256")
        .value_name("HEX")
        .hide(true)
        .help(
            "Internal stale-preview guard: expected selected clipboard values",
        )
}

pub(super) fn refuse_override_arg() -> Arg {
    Arg::new("refuse-override")
        .long("refuse-override")
        .action(ArgAction::SetTrue)
        .hide(true)
}

pub(super) fn req_choice_arg() -> Arg {
    Arg::new("req-choice")
        .long("req-choice")
        .action(ArgAction::SetTrue)
        .hide(true)
        .help("Internal handshake: number requirements first on the successor card")
}

pub(super) fn require_inbox_route_choice_arg() -> Arg {
    Arg::new("require-inbox-route-choice")
        .long("require-inbox-route-choice")
        .action(ArgAction::SetTrue)
        .hide(true)
}

pub(super) fn require_pull_in_choice_arg() -> Arg {
    Arg::new("require-pull-in-choice")
        .long("require-pull-in-choice")
        .action(ArgAction::SetTrue)
        .hide(true)
}

pub(super) fn route_arg() -> Arg {
    Arg::new("route")
        .long("route")
        .short('r')
        .value_name("NAME")
        .help("Force the route to NAME.md and keep @tokens in text literal")
}

pub(super) fn section_arg() -> Arg {
    Arg::new("section")
        .long("section")
        .short('s')
        .value_name("TITLE")
        .conflicts_with_all(["task", "task-ref", "drawer"])
        .help(
            "Force a bullet into the exact section TITLE, created if missing; requires --route",
        )
}

pub(super) fn task_arg() -> Arg {
    Arg::new("task")
        .long("task")
        .short('t')
        .value_name("BLOCK-ID")
        .conflicts_with_all(["section", "task-ref"])
        .help("Append beneath task BLOCK-ID; requires --route")
}

pub(super) fn task_ref_arg() -> Arg {
    Arg::new("task-ref")
        .long("task-ref")
        .value_name("REF")
        .conflicts_with_all(["section", "task"])
        .hide(true)
}

pub(super) fn took_arg() -> Arg {
    Arg::new("took")
        .long("took")
        .short('T')
        .value_name("N[~SLOT][!]|0")
        .help(
            "Record a past Pomodoro for one whole-item !note:id close; 0 means done with no session",
        )
}

pub(super) fn drawer_arg() -> Arg {
    Arg::new("drawer")
        .long("drawer")
        .short('D')
        .value_name("TITLE")
        .conflicts_with("section")
        .help("Nest under the exact drawer TITLE; requires --route and --task")
}

pub(crate) fn template_origin_arg() -> Arg {
    Arg::new("template-origin")
        .long("template-origin")
        .value_name("ID")
        .hide(true)
        .help("Internal saved-template checkout id")
}

pub(super) fn text_arg() -> Arg {
    Arg::new("text")
        .value_name("TEXT")
        .num_args(0..)
        .trailing_var_arg(true)
        .allow_hyphen_values(true)
        .value_parser(OsStringValueParser::new())
        .help(
            "Task text; multiple args are joined with spaces; an unknown alphabetic \
             option such as `--flag` or `-z` where TEXT would begin is rejected, \
             later tokens stay literal",
        )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OutputFormat {
    Human,
    Json,
}

impl OutputFormat {
    pub(super) fn from_matches(matches: &ArgMatches) -> Self {
        match matches
            .get_one::<String>("format")
            .map(String::as_str)
            .unwrap_or("human")
        {
            "json" => Self::Json,
            _ => Self::Human,
        }
    }
}

/// Parsed `-p/--pull-in` value. Absence of the flag is `None` on
/// [`CaptureRequest::pull_in`], distinct from `--pull-in none`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PullInPicks {
    All,
    None,
    Tokens {
        numbers: Vec<usize>,
        keys: Vec<String>,
    },
}

/// One parsed `-i/--inbox-route` answer. The selector names a route
/// candidate by its 1-based number or opaque key; `destination` is the
/// requested note, or `None` to keep the candidate in its inbox.
/// [`InboxRoutePick::KeepAll`] keeps every otherwise unanswered
/// candidate. The apply stage matches selectors against the planned
/// candidates, so a bare number means the current plan's numbering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum InboxRoutePick {
    KeepAll,
    Answer {
        selector: String,
        destination: Option<String>,
    },
}

/// Its default is `bob capture` without options.
#[derive(Debug, Clone, Default)]
pub(super) struct CaptureRequest {
    pub(super) bob_dir: PathBuf,
    pub(super) dry_run: bool,
    /// `-y/--copy-text`: render each new task after planning, before write.
    pub(super) copy_text: bool,
    pub(super) forced_clip: Option<ClipRequest>,
    pub(super) forced_destination_flags: Vec<&'static str>,
    pub(super) forced_route: Option<String>,
    pub(super) forced_section: Option<String>,
    pub(super) forced_sub_bullet_target: Option<SubBulletTarget>,
    pub(super) forced_drawer: Option<String>,
    pub(super) inbox_routes: Vec<InboxRoutePick>,
    pub(super) move_in: Option<super::move_choice::MoveInPicks>,
    /// `--mail-close DIGEST` from the caller. `None` when the flag was
    /// omitted; a digest with nothing to guard is ignored.
    pub(super) mail_close: Option<String>,
    /// `--agent-todos DIGEST` from the caller. `None` when the flag was
    /// omitted; a digest with nothing to confirm is ignored.
    pub(super) agent_todos: Option<String>,
    /// Digest of the clipboard values a preview showed. A capture that
    /// reads anything else refuses with `clip_changed`.
    pub(super) expect_clip_sha256: Option<String>,
    pub(super) no_clip: bool,
    pub(super) no_ref: bool,
    pub(super) pull_in: Option<PullInPicks>,
    /// Raw selector, resolved to a stable offer key by `plan_with_pull_in`.
    pub(super) jump_offer: Option<String>,
    pub(super) complete_offers: Vec<String>,
    pub(super) cancel_offers: Vec<String>,
    /// Raw `-k/--carry` selectors, resolved against the probe card by
    /// `plan_with_pull_in`. Empty when no `--carry` flag was given.
    pub(super) carry: Vec<String>,
    /// Staged card verdicts resolved against the probe offer list by
    /// `plan_with_pull_in`. Empty when no `-x`/`-X` flag was given.
    pub(super) offer_verdicts: Vec<super::offer_verdicts::OfferVerdictRequest>,
    pub(super) refuse_override: bool,
    pub(super) require_inbox_route_choice: bool,
    pub(super) require_pull_in_choice: bool,
    /// Hidden handshake: a req-aware client re-previews with this flag
    /// so numbers address requirements first. Old clients pass
    /// `--require-pull-in-choice` alone and keep offer-only numbering.
    pub(super) req_choice: bool,
    /// Frozen requirement verdicts from the probe, applied once by the
    /// final batch post-pass. `None` on the probe so writes do not run.
    pub(super) req_selection:
        Option<crate::native::task_complete::req_verdicts::ReqVerdictSelection>,
    pub(super) expect_past_windows: Option<String>,
    /// The offer's `zero.guard`, checked only when `-T` is `0`.
    pub(super) expect_took_zero: Option<String>,
    /// Parsed `-T/--took` answer. `None` when the flag was omitted.
    pub(super) took: Option<super::took::TookAnswer>,
    /// Flag value exactly as typed, for receipts and the stale-window guard.
    pub(super) took_raw: Option<String>,
    pub(super) argv: bool,
    pub(super) template_origin: Option<String>,
    pub(super) raw_text: String,
    /// Optional `-g/--gap-note` text. Staged into the same batch when
    /// this capture has an offer; refuses `gap_note_unasked` otherwise.
    pub(super) gap_note: Option<String>,
    /// Resolved successor selection for this plan. Defaults to `None`
    /// (unpicked offers). `plan_with_pull_in` overwrites it before each
    /// `plan_capture_batch` call.
    pub(super) selection: crate::native::task_complete::SuccessorSelection,
}

impl CaptureRequest {
    pub(super) fn from_matches(
        matches: &ArgMatches,
    ) -> Result<Self, CaptureError> {
        let forced_clip =
            matches.get_flag("clip").then_some(ClipRequest::current());
        let forced_route = matches.get_one::<String>("route").cloned();
        let forced_section = forced_section_from_matches(matches)?;
        if forced_section.is_some() && forced_route.is_none() {
            return Err(CaptureError::usage("--section requires --route"));
        }
        let forced_sub_bullet_target =
            forced_sub_bullet_target_from_matches(matches)?;
        if forced_sub_bullet_target.is_some() && forced_route.is_none() {
            let option = if matches.contains_id("task") {
                "--task"
            } else {
                "--task-ref"
            };
            return Err(CaptureError::usage(format!(
                "{option} requires --route"
            )));
        }
        let forced_drawer = forced_drawer_from_matches(matches)?;
        if forced_drawer.is_some() && forced_route.is_none() {
            return Err(CaptureError::usage("--drawer requires --route"));
        }
        if forced_drawer.is_some() && forced_sub_bullet_target.is_none() {
            return Err(CaptureError::usage(
                "--drawer requires --task or --task-ref",
            ));
        }
        let template_origin = validated_template_origin(matches)?;

        Ok(Self {
            bob_dir: bob_dir_from_matches(matches),
            dry_run: matches.get_flag("dry-run"),
            copy_text: matches.get_flag("copy-text"),
            forced_clip,
            forced_destination_flags: forced_destination_flags(matches),
            forced_route,
            forced_section,
            forced_sub_bullet_target,
            forced_drawer,
            inbox_routes: matches
                .get_many::<String>("inbox-route")
                .map(|values| {
                    values.map(|raw| parse_inbox_route_pick(raw)).collect()
                })
                .transpose()?
                .unwrap_or_default(),
            move_in: {
                let values: Vec<super::move_choice::MoveInPicks> = matches
                    .get_many::<String>("move-in")
                    .map(|vals| {
                        vals.map(|raw| {
                            super::move_choice::parse_move_in_picks(raw)
                        })
                        .collect::<Result<Vec<_>, _>>()
                    })
                    .transpose()?
                    .unwrap_or_default();
                super::move_choice::merge_move_in_picks(values)
            },
            mail_close: matches.get_one::<String>("mail-close").cloned(),
            agent_todos: matches.get_one::<String>("agent-todos").cloned(),
            expect_clip_sha256: matches
                .get_one::<String>("expect-clip-sha256")
                .cloned(),
            no_clip: matches.get_flag("no-clip"),
            no_ref: matches.get_flag("no-ref"),
            pull_in: matches
                .get_one::<String>("pull-in")
                .map(|raw| parse_pull_in_picks(raw))
                .transpose()?,
            jump_offer: matches.get_one::<String>("jump-offer").cloned(),
            complete_offers: matches
                .get_many::<String>("complete-offer")
                .map(|values| values.cloned().collect())
                .unwrap_or_default(),
            cancel_offers: matches
                .get_many::<String>("cancel-offer")
                .map(|values| values.cloned().collect())
                .unwrap_or_default(),
            carry: matches
                .get_many::<String>("carry")
                .map(|values| values.cloned().collect())
                .unwrap_or_default(),
            offer_verdicts: Vec::new(),
            refuse_override: matches.get_flag("refuse-override"),
            require_inbox_route_choice: matches
                .get_flag("require-inbox-route-choice"),
            require_pull_in_choice: matches.get_flag("require-pull-in-choice"),
            req_choice: matches.get_flag("req-choice"),
            req_selection: None,
            expect_past_windows: matches
                .get_one::<String>("expect-past-windows")
                .cloned(),
            expect_took_zero: matches
                .get_one::<String>("expect-took-zero")
                .cloned(),
            took: {
                matches
                    .get_one::<String>("took")
                    .map(|raw| parse_took_answer(raw))
                    .transpose()?
            },
            took_raw: matches.get_one::<String>("took").cloned(),
            argv: matches.contains_id("text"),
            template_origin,
            raw_text: raw_text_from_matches(matches)?,
            gap_note: matches.get_one::<String>("gap-note").cloned(),
            selection: crate::native::task_complete::SuccessorSelection::None,
        })
    }
}

pub(crate) fn validated_template_origin(
    matches: &ArgMatches,
) -> Result<Option<String>, CaptureError> {
    let template_origin = matches.get_one::<String>("template-origin").cloned();
    if let Some(origin) = template_origin.as_deref()
        && !crate::native::capture_templates::store::is_valid_origin(origin)
    {
        return Err(CaptureError::usage(
            "--template-origin must be 1-64 ASCII alphanumeric characters",
        ));
    }
    Ok(template_origin)
}

const TOOK_USAGE: &str = "--took expects 0 or a duration from the x= grammar (for example 1, 3!, 2~1245, or fix2)";

pub(super) fn parse_took_answer(
    raw: &str,
) -> Result<super::took::TookAnswer, CaptureError> {
    let answer = raw.trim();
    if answer.is_empty() {
        return Err(CaptureError::usage(TOOK_USAGE));
    }
    if answer == "0" {
        return Ok(super::took::TookAnswer::Zero);
    }
    let options = CaptureParseOptions {
        url_routing: None,
        record_policy: None,
        question_policy: None,
        notebook_policy: None,
        explicit_destination: false,
        has_global_destination: false,
        recognize_lists: true,
        global_route: None,
        forced_task: None,
        forced_drawer: None,
        priority_level_count: None,
        route_scopes: None,
        task_tags: None,
        agents: None,
        sase_blocks: false,
        allow_empty_sase_preload: false,
    };
    let draft = capture_language::parse_capture_draft_with_options_coded(
        &format!("x={answer}"),
        None,
        None,
        &options,
    )
    .map_err(|_| CaptureError::usage(TOOK_USAGE))?;
    if draft.items.len() != 1 {
        return Err(CaptureError::usage(TOOK_USAGE));
    }
    let parsed = &draft.items[0].parsed;
    let capture_language::CaptureKind::PomodoroPast { spec } =
        parsed.kind.clone()
    else {
        return Err(CaptureError::usage(TOOK_USAGE));
    };
    if spec.stack.size != 1
        || spec.stack.index != 1
        || !spec.links.is_empty()
        || parsed.body.trim() != spec.raw
        || !parsed.sub_bullets.is_empty()
        || !spec.close.raw.is_empty()
        || spec.close.size.is_some()
        || spec.close.in_progress.is_some()
        || !spec.close.park.is_empty()
        || spec.close.park_all
        || !spec.close.complete.is_empty()
        || spec.close.complete_all
        || !spec.close.drop.is_empty()
        || !spec.close.log.is_empty()
        || parsed.clip.is_some()
        || parsed.route.is_some()
        || parsed.scheduled_offset.is_some()
        || parsed.priority_level.is_some()
        || parsed.fresh.is_some()
        || !parsed.task_tags.is_empty()
        || parsed.snooze.is_some()
        || !parsed.dependencies.is_empty()
        || !parsed.blocked_tasks.is_empty()
        || !parsed.relations.is_empty()
        || parsed.type_marker.is_some()
        || parsed.merge_in.is_some()
    {
        return Err(CaptureError::usage(TOOK_USAGE));
    }
    Ok(super::took::TookAnswer::Past(spec))
}

pub(super) fn parse_pull_in_picks(
    raw: &str,
) -> Result<PullInPicks, CaptureError> {
    if raw == "all" {
        return Ok(PullInPicks::All);
    }
    if raw == "none" {
        return Ok(PullInPicks::None);
    }
    let mut numbers = Vec::new();
    let mut keys = Vec::new();
    for token in raw.split(',') {
        let token = token.trim();
        if token.is_empty() {
            return Err(CaptureError::usage(
                "--pull-in has an empty token; use all, none, or a comma list of offer numbers and keys",
            ));
        }
        if token.bytes().all(|byte| byte.is_ascii_digit()) {
            let number: usize = token.parse().map_err(|_| {
                CaptureError::usage(format!(
                    "--pull-in offer number `{token}` is not a valid number"
                ))
            })?;
            numbers.push(number);
        } else {
            keys.push(token.to_string());
        }
    }
    Ok(PullInPicks::Tokens { numbers, keys })
}

/// Parse one `-i/--inbox-route ANSWER`: `<N|KEY>=<NOTE>` moves the
/// candidate, `<N|KEY>=` keeps it, and bare `keep` keeps every
/// otherwise unanswered candidate. The split is on the first `=`, so a
/// destination may itself contain `=`.
pub(super) fn parse_inbox_route_pick(
    raw: &str,
) -> Result<InboxRoutePick, CaptureError> {
    if raw == "keep" {
        return Ok(InboxRoutePick::KeepAll);
    }
    let Some((selector, destination)) = raw.split_once('=') else {
        return Err(CaptureError::usage(
            "--inbox-route must be <N|KEY>=<NOTE>, <N|KEY>=, or keep",
        ));
    };
    let selector = selector.trim().to_string();
    if selector.is_empty() {
        return Err(CaptureError::usage(
            "--inbox-route answer names no candidate; use <N|KEY>=<NOTE>, <N|KEY>=, or keep",
        ));
    }
    if selector == "keep" {
        return Err(CaptureError::usage(
            "--inbox-route keep takes no destination; use keep alone to keep every unanswered candidate",
        ));
    }
    let destination = destination.trim();
    Ok(InboxRoutePick::Answer {
        selector,
        destination: (!destination.is_empty()).then(|| destination.to_string()),
    })
}

pub(super) fn forced_sub_bullet_target_from_matches(
    matches: &ArgMatches,
) -> Result<Option<SubBulletTarget>, CaptureError> {
    if let Some(block_id) = matches.get_one::<String>("task") {
        if !is_block_id(block_id) {
            return Err(CaptureError::usage(
                "sub-bullet capture block ID must be non-empty and contain only A-Z, a-z, 0-9 or '-'",
            ));
        }
        return Ok(Some(SubBulletTarget::BlockId(block_id.clone())));
    }
    matches
        .get_one::<String>("task-ref")
        .map(|task_ref| parse_task_ref(task_ref).map(Some))
        .transpose()
        .map(Option::flatten)
}

pub(super) fn parse_task_ref(
    value: &str,
) -> Result<SubBulletTarget, CaptureError> {
    note_tasks::TaskRef::parse(value)
        .map(|task_ref| SubBulletTarget::Ref {
            line: task_ref.line,
            digest: task_ref.digest,
        })
        .ok_or_else(|| {
            CaptureError::usage("--task-ref must use <line>:<digest>")
        })
}

pub(super) fn forced_section_from_matches(
    matches: &ArgMatches,
) -> Result<Option<String>, CaptureError> {
    let Some(section) = matches.get_one::<String>("section") else {
        return Ok(None);
    };
    if section.trim().is_empty() {
        return Err(CaptureError::usage("--section must not be empty"));
    }
    Ok(Some(section.clone()))
}

pub(super) fn forced_destination_flags(
    matches: &ArgMatches,
) -> Vec<&'static str> {
    let mut flags = Vec::new();
    if matches.contains_id("route") {
        flags.push("--route");
    }
    if matches.contains_id("section") {
        flags.push("--section");
    }
    if matches.contains_id("task") {
        flags.push("--task");
    }
    if matches.contains_id("task-ref") {
        flags.push("--task-ref");
    }
    if matches.contains_id("drawer") {
        flags.push("--drawer");
    }
    flags
}

pub(super) fn competing_destination_error(flags: &[&str]) -> String {
    let listed = match flags {
        [] => "--route".to_string(),
        [one] => (*one).to_string(),
        [first, second] => format!("{first} or {second}"),
        _ => {
            let (last, rest) = flags.split_last().expect("nonempty flags");
            format!("{} or {last}", rest.join(", "))
        }
    };
    format!(
        "a @@ global destination declaration cannot be combined with {listed}; they are competing document-wide destination controls"
    )
}

pub(super) fn forced_drawer_from_matches(
    matches: &ArgMatches,
) -> Result<Option<String>, CaptureError> {
    let Some(section) = matches.get_one::<String>("drawer") else {
        return Ok(None);
    };
    if section.trim().is_empty() {
        return Err(CaptureError::usage("--drawer must not be empty"));
    }
    Ok(Some(section.clone()))
}

pub(super) fn bob_dir_from_matches(matches: &ArgMatches) -> PathBuf {
    let bob_dir = matches
        .get_one::<OsString>("bob-dir")
        .map(PathBuf::from)
        .map(|path| bob_env::expand_tilde(&path))
        .unwrap_or_else(bob_env::bob_dir);
    absolute_bob_dir(bob_dir)
}

/// Normalize once so the close vault and the batch planner key every
/// file the same way. A relative `-b` would otherwise double-join the
/// vault dir: `resolve_target` joins it onto the vault-relative path and
/// `read_latest` would join it again.
pub(super) fn absolute_bob_dir(bob_dir: PathBuf) -> PathBuf {
    if bob_dir.is_absolute() {
        bob_dir
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&bob_dir))
            .unwrap_or(bob_dir)
    }
}

pub(super) fn raw_text_from_matches(
    matches: &ArgMatches,
) -> Result<String, CaptureError> {
    if let Some(values) = matches.get_many::<OsString>("text") {
        return Ok(values
            .map(|value| value.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" "));
    }

    if io::stdin().is_terminal() {
        return Ok(String::new());
    }

    let mut text = String::new();
    io::stdin()
        .lock()
        .read_to_string(&mut text)
        .map_err(|error| CaptureError::io(format!("read stdin: {error}")))?;
    Ok(text)
}
