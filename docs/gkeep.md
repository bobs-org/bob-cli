# Bob Gkeep

`bob gkeep` drains the Google Keep inbox into Obsidian tasks or inline
reference clips. Ordinary notes become tasks in `gkeep_inbox.md`, or in the area
or project note that a [`#+name` tag](#tags) names. An eligible
URL-only note is clipped during `pull` through the same ingest as
`bob ref create`: when intake can run, the PDF, ref note, and reading task
are filed immediately; otherwise the PDF stays in `xlib/` for
`bob ref scan` to drain. Pictures and drawings are copied into `img/` and
embedded in their task. Each note is archived in Keep
only after its current content is verified in the vault. Typical order:
`bob gkeep` (or `bob gkeep list`) to see Keep and the vault side by side,
`bob gkeep pull -d` to preview the exact Markdown, `bob gkeep pull -n` to
write without archiving, then `bob gkeep pull` to write and archive.
`bob gkeep login` is the one-time setup; `bob gkeep doctor` diagnoses the
setup. `bob gkeep status` prints the cached count of notes a pull would take
plus the open `gkeep_inbox.md` task count, for status bars and scripts.
`bob gkeep sync` hands notes tagged `##` to agents and shows on each note's
title how far it has got (see [Sync](#sync)); a pull then clears those notes out of
Keep without importing them. Tests
never touch live Keep: set `BOB_GKEEP_ADAPTER` to a fake adapter.
For running Keep pulls as part of scheduled background work, see the
[`bob tick` contract](tick.md).

## Contents

- [Commands](#commands)
- [How it works](#how-it-works)
- [Setup and rollout](#setup-and-rollout)
- [Configuration](#configuration)
- [List](#list)
- [Tags](#tags)
- [Pull](#pull)
- [Pictures](#pictures)
- [Sync](#sync)
- [Status](#status)
- [Rendering and escaping](#rendering-and-escaping)
- [Import history, ledger, and journal](#import-history-ledger-and-journal)
- [Migration](#migration)
- [Exit status](#exit-status)
- [JSON output](#json-output)
- [Security](#security)
- [Known limits](#known-limits)
- [Environment](#environment)

## Commands

```bash
bob gkeep [-a|--all] [-b|--bob-dir DIR] [-f|--format table|json] [-s|--source both|keep|vault]
bob gkeep list [-a|--all] [-b|--bob-dir DIR] [-f|--format table|json] [-s|--source both|keep|vault]
bob gkeep pull [-b|--bob-dir DIR] [-d|--dry-run] [-f|--format human|json] [-i|--id REF]... [-p|--include-pinned] [-S|--include-shared] [-l|--limit N] [-n|--no-archive] [-C|--no-commit] [-I|--no-images] [-R|--no-ref] [-P|--parent ROUTE] [-q|--quiet]
bob gkeep migrate-markers [-b|--bob-dir DIR] [-d|--dry-run] [-f|--format human|json] [-C|--no-commit] [-q|--quiet]
bob gkeep migrate-tasks [-b|--bob-dir DIR] [-d|--dry-run] [-f|--format human|json] [-C|--no-commit] [-q|--quiet]
bob gkeep login [-e|--email EMAIL]
bob gkeep doctor [-b|--bob-dir DIR] [-f|--format human|json]
bob gkeep status [-b|--bob-dir DIR] [-f|--format human|json] [-m|--max-age DURATION] [-r|--refresh]
bob gkeep sync [-b|--bob-dir DIR] [-d|--dry-run] [-f|--format human|json] [-i|--id REF]... [-q|--quiet]
```

Upgrade every host that runs pulls before relying on marker-free imports:
old binaries cannot read `.bob/gkeep/imports/` history.

Running `bob gkeep` with no subcommand runs `bob gkeep list` with the same
options, so `bob gkeep -s vault` works.

## How it works

Keep has no official read/write API for personal notes, and Takeout exports
are manual snapshots, so `bob gkeep` talks to Keep through the unofficial
`gkeepapi` Python library. The pinned adapter (`scripts/gkeep_adapter.py`)
speaks a small JSON protocol over stdin/stdout (see [Pull](#pull) for the
ops); the Rust side spawns it with `uv run --script`, which fetches a pinned
Python and pinned dependencies on first run. `BOB_GKEEP_ADAPTER` replaces that
spawn with any executable speaking the same protocol, which is the test hook.

The pipeline is: snapshot Keep, scan combined import history (vault
`.bob/gkeep/imports/` receipts plus legacy `%%gkeep:…%%` markers plus the
append-only journal), classify each note (new / pending / revised /
skipped, or how far its [agent](#sync) has got), and render new and revised notes as marker-free Markdown blocks.
The blocks are grouped by the note they go to. Each group is one batch with
its own import record: persist the prepared record before installing the
note's new bytes, append the blocks with a durable atomic write, re-read and
parse-verify complete blocks at task boundaries with
baseline-plus-inserted multiplicity, and persist compact verified receipts.
A batch that fails leaves its own notes in Keep and does not stop the others.
Then commit every written note plus the import records at once when the vault
is a Git worktree, and only then archive each note in Keep with a content guard: the adapter
re-reads the note and archives it only when its current content still equals
what Rust saw. Notes edited in Keep during a pull stay in Keep; the next
pull writes the revision. Nothing is ever deleted from Keep. Import history
lives in the vault so Git sync carries it between machines; back up and sync
the vault. Recovery re-reads history under the vault lock: a prepared write
that never landed retries, an installed-but-unreceipted write finalizes
without appending again, a verified-but-uncommitted batch commits before any
archive, and a write that cannot be proven because its note was edited or
moved stops with its evidence retained. That holds back the Keep notes in the
batch and any new task for the same vault note, and nothing else. A pull or a
sync settles every batch either of them left, whichever note it was for. A batch
that `migrate-tasks` left waits for that command, unless the run is about to
write the same note. A task for an agent is easier to prove: its block ID and its
💡 link on one line, in any note, settle the batch.

The adapter runs in its own process group so a timeout can kill the whole
tree. `BOB_GKEEP_PARENT_PID` carries the Rust parent pid to the adapter;
a watchdog thread exits the adapter when the parent disappears, so Ctrl-C
cannot orphan it. `internal` adapter errors include the adapter's stderr
tail (last 20 lines).

## Setup and rollout

Roll out against the live account in this order. Bryan runs these steps; no
agent ever runs them.

1. Add the `gkeep:` config (see [Configuration](#configuration)).
2. `bob gkeep login`: reads a Google sign-in cookie from a hidden TTY prompt
   (or from stdin when stdin is not a TTY), exchanges it through the adapter
   for a master token, stores the token via `token_store_command`, then reads
   the token back and checks Keep reachability.
3. `bob gkeep doctor`: walks the checklist (config, account, token, adapter,
   Keep, target note, plus git) and reports what is wrong.
4. `bob gkeep`: shows both inboxes and what `pull` would do.
5. `bob gkeep pull -d`: previews the exact Markdown a pull would write.
6. `bob gkeep pull -n`, then inspect the vault.
7. `bob gkeep pull`: writes, verifies, commits, then archives in Keep.

Note: if `pass` already holds a `gkeep_oauth_token` entry, it is probably a
sign-in cookie, not a master token. `doctor` says which shape the stored
value has; `token_command: pass show gkeep_oauth_token` works as the token
command only when that entry already holds an `aas_et/…` token.

### One login for several machines

A master token works on every machine, so one `bob gkeep login` is enough for all
machines that sync the same password store. Bob has no part in that sync: its default
`token_store_command` only puts the token in the store of the machine you are on. Set
`token_store_command` to something that also pushes the store, or push it yourself,
and let the other machines pull it.

A machine that Google has refused notices the other token by itself. Its next
`bob gkeep sync` or `bob gkeep status -r` compares the stored token with the refused
one and tries a new one once. See [failed sign-ins](#failed-sign-ins).

## Configuration

`bob gkeep` reads `~/.config/bob/config.yml` (override with
`BOB_CONFIG_FILE`), resolved by `config::config_path()`:

```yaml
gkeep:
  email: you@example.com # required; use the account that owns your Keep notes
  token_command: pass show gkeep/master_token # default; prints the aas_et/… master token
  token_store_command: pass insert -m -f gkeep/master_token # default; `login` pipes the token on stdin
  device_id: 3f9c0a1b2c3d4e5f # optional hex; default derived from email
  target: gkeep_inbox.md # optional; vault-relative; gets the notes without a #+name; default gkeep_inbox.md
  timeout_secs: 300 # optional adapter timeout
  check_interval: 30m # optional; `status -r` re-checks Keep when the cache is older (5m–24h, or off)
  sync: off # optional; `on` lets `bob gkeep sync` hand ## notes to agents; default off
  marks: on # optional; `off` keeps `bob gkeep sync` from changing titles in Keep; default on
```

Parsing follows the `highlights` pattern exactly: a missing file gives the
defaults, unknown keys are ignored, and invalid YAML is an error. Resolving
validates: `email` must contain `@`; `device_id` must be 1–16 hex digits;
`target` must be vault-relative and end in `.md` (a `..` component is
rejected); `timeout_secs` must be greater than 0; `check_interval` must be
`Nm` or `Nh` between `5m` and `24h`, or `off` (YAML `false` also means off).
`check_interval` only governs `bob gkeep status -r`; see [Status](#status).
`sync` and `marks` are `off` or `on` and nothing else. `bob gkeep sync` also needs
`agents.writer`; see [Sync](#sync). `marks: off` stops [title marks](#title-marks)
and changes nothing else.

The default device id is `hex(sha256("bob-gkeep-device:" +
lowercase(email)))[..16]`, so every host presents one stable Android device
id with zero config; `gkeep.device_id` overrides it.

`token_command` and `token_store_command` run with `sh -c` (same as
`highlights.pre_scan_hook`) with stdin/stderr inherited, so `pass` can use
pinentry. The token is the first non-empty stdout line, trimmed. Token shape:
`aas_et/…` is a master token; `oauth2_4/…` is a sign-in cookie and errors
with the hint to run `bob gkeep login`; anything else warns and is tried
anyway. Tokens never appear in argv, logs, errors, or JSON.

## List

`bob gkeep list` shows Keep inbox notes and `gkeep_inbox.md` tasks side by
side in two sections: a Keep table, then the vault tasks. `-s keep` shows
only Keep (still needs the network); `-s vault` shows only vault tasks with
no network. `-a, --all` also lists archived Keep notes and done/canceled
vault tasks.

Human tables shorten the text column so each row fits the terminal width:
`COLUMNS` when it is a positive integer, otherwise 100 columns. The Keep
table has `REF`, `AGE`, `KIND`, `STATE`, and `NOTE` columns. `REF` is the
first 7 hex digits of `sha256(id)`; it is shown in `list` and accepted by
`pull -i` and `sync -i`. States, oldest first:

| State | Meaning |
| --- | --- |
| `new` | Not in the vault; a pull writes it, then archives it |
| `pending` | Already in the vault with the same content; a pull archives only |
| `revised` | In the vault with older content; a pull writes the revision, then archives |
| `waiting` | [Tagged](#tags) for an agent, and no `bob gkeep sync` has taken it yet; a pull leaves it |
| `queued` | Handed over, and no agent has started; a pull leaves it |
| `launched` | An agent started on it; a pull archives only |
| `refused` | Handed over, and no agent took it; a pull archives only |
| `withdrawn` | Handed over, and its task was closed, removed, or lost its `#agent` before an agent started; a pull archives only |
| `problem` | Tagged for an agent with [tags that cannot be used](#tag-problems); a pull leaves it |
| `held` | Its title has a [mark](#title-marks) that no import record explains: it is a copy, or this vault is behind; a pull leaves it |
| `empty` | No title, text, items, or attachments; skipped |
| `pinned` | Pinned; skipped unless `--include-pinned` or selected with `-i` |
| `shared` | Shared with collaborators, or [not known to be private](#shared-notes); skipped unless `--include-shared` or selected with `-i` |
| `archived` | Already archived (only with `--all`) |

`waiting` and `problem` need `gkeep.sync: on`. While it is off on this machine,
those notes are `new`, because [a pull files them](#what-a-pull-does-with-tags).
A handed-over note is never `new` again, on any machine, and one that is also pinned
or shared shows as that. [Notes for agents](#notes-for-agents) says what a pull does.

Keep `NOTE` hints: `+N lines` for extra text lines (`+1 line`
singular), `☐ n ☑ m` for list items, `🖼 n` for pictures and drawings a pull
will copy into the vault, and `📎 n` for attachments that stay in Keep
(audio, `other` files, pictures Keep gave no id, and every attachment of a
note a pull won't write).

A [tagged](#tags) note also shows what its tags say, right after the title:

| Cell | Meaning |
| --- | --- |
| `→ dev.md` | `#+name` found this area or project note |
| `→ dev.md  🤖` | The task is for an agent on the default machine |
| `→ dev.md  🤖 @apollo` | The task is for an agent on `apollo` |
| `→ dev.md @apollo` | The task gets a recipe for `apollo`, and no agent was asked for |
| `⚠️ No project "bbo"` | The tags cannot be used; see [Tag problems](#tag-problems) |
| `## needs #+project` | A dim hint: this tag does nothing by itself |

A note that was handed over shows its agent and its task there instead:

| Cell | Meaning |
| --- | --- |
| `⏳ queued 20:31 · no agent yet · dev#^speed-up-bank` | When its task was filed. Another day has its date |
| `🤖 fleet-3p @apollo · Dec 23 21:02 · fleet#^rotate-relay-key` | The agent, where it runs unless that is here, and when it started |
| `⚠️ Not launched: daily cap of 12 reached · dev#^rename-backups` | Why no agent took it |
| `task closed before an agent started · dev#^try-font` | Why none will |

The dim hint `edited since` follows when the note has text its task does not have,
and `not picked up yet` when it is `waiting`.

When a row is too wide, the title gets shorter before the destination does, but an
agent's task is left out first.
Pinned and shared notes show their tags too, but `STATE` still decides whether
they leave Keep. Notes that are already in the vault (`pending`, `archived`)
show no destination.

A yellow line under the table says when notes have
[waited too long](#notes-that-are-stuck) for a sync.

The vault table has `AGE`, `STATUS`, and `TASK` columns, oldest first by
`[created::…]` date then line; rows without a date go last, in file order.
`STATUS` is the task checkbox (`[ ]`, `[x]`, etc.). `TASK` hints mirror Keep:
`☐ n ☑ m` for descendants, plus `↺ still in Keep` for any vault task whose
marker id is a non-archived note in the snapshot (pinned, shared, and empty
notes count too). `↺ still in Keep` never appears with `-s vault`.

Empty states: a missing target file shows a dim
`gkeep_inbox.md not found · create it or set gkeep.target` line; otherwise an
empty vault shows `No open tasks`, or `No tasks` with `--all`. An empty Keep
shows `Keep inbox is empty ✓`.

Explicit selection with `-i` overrides pinned/shared skips. An exact Keep id
always wins; otherwise the value is a prefix match on REF, and zero or
multiple matches (including an empty `-i ""`) exit 2 listing the candidates.
The footer names non-zero state counts (`N new · M pending · K revised`,
skipped states only when non-zero) and the next command to run
(`→ bob gkeep pull`), or the all-clear `✓ Keep inbox is clear` with
`· N pinned stays in Keep` / `· N shared stays in Keep` suffixes as needed. When
only notes for agents are left, it reads `✓ nothing to pull · 1 waiting`.

### Shared notes

A note counts as private only when Keep's own answer says nobody else has it:
no collaborator and no invitation, pending ones included. The adapter keeps
that answer in its state cache, because later syncs send only what changed.
When the answer is missing or unreadable, the note counts as `shared` and
stays in Keep; the next change to that note in Keep settles it. A cache from
an older Bob may have lost the answers, so the first sync after an update
drops it and downloads every note once. That happens on every machine, and a big
account can hit [Google's rate limit](#google-rate-limit) on the way. Bob never
prints or logs who a note is shared with.

## Tags

Three tags in a note say where its task belongs and whether an agent should do
it. `bob gkeep list` shows what they mean before anything uses them. `bob gkeep
pull` files the task there, and [`bob gkeep sync`](#sync) starts the agent.

| Tag | Meaning |
| --- | --- |
| `#+name` | The area or project note that gets the task: its file name or one of its `project_name_aliases` |
| `##` | The task is for an agent. Needs `#+name` |
| `#@machine` | The agent runs on this machine from `agents.machines`, by its name or an [old name](agents.md#machine-hosts). Needs `##`, or a macro right after the `#+name` |

```text
Rotate the relay key
Last done in June.
#+fleet #@apollo #plan Check the runbook first. ##
```

**What a tag looks like.** It is a whole word, in any case, with whitespace or the
note's edge on both sides. Names use letters, digits, `_`, and `-`. So `` `##` ``,
`##.`, `###`, and `#+bob.` are ordinary text. Nothing inside a closed code fence is a
tag.

**When a typed tag counts.** Bob reads the title, the body, and the checklist items as
one text, in that order. The first `#+name` always counts. A `##`, a `#@machine`, or
another `#+name` counts when it is the last word on its line, or when the word before
or after it on that line is a `#word`: another tag, or a macro such as `#plan`. `#123`
is not one.

| Typed | What it is |
| --- | --- |
| `Check the runbook. ##` | A tag: it ends its line |
| `## #+bob` | A tag: it stands beside a `#word` |
| `## Goals` | A heading: it opens a line that has no `#+name` |
| `Use ## for agents` | Unclear. If the note has a `#+name` and nothing else asks for an agent, that is a [tag problem](#tag-problems) and nothing starts |

**The task and the recipe.** A note with `##` has a recipe, and so has one with a macro
right after its `#+name`. In both, the first typed `#+name` splits the note.

- Text before it is the task: the first line names it and the rest become notes.
- Text after it is the recipe. Checklist items there become `- [ ] text` and
  `- [x] text` lines.
- Tags that count are cut out on both sides. Everything else is copied exactly.
- When nothing comes before it, the recipe's first line of prose names the task.
  Leading `#macro`, `%directive`, and `+project` words are skipped for the name, and
  the recipe keeps them.

**Keep labels** count as the same tags, and a label never has to sit beside anything.
Keep names a label after its hashtag without the first `#`, so `##` is the label `#`,
and `#+bob` is the label `+bob`. Bob also takes the labels `##` and `#+bob`. When the
`#+name` is only a label, all the text is the task, without the tags and the macros
beside them.

**Macros** reach the recipe from two more places. Bob puts these at its front:

- A `#word` in an unbroken row with a tag, in front of the `#+name`: `#plan #+bob ##`
  has the recipe `#plan`.
- A label shaped like a macro name, such as `plan` or `research_swarm`: lowercase
  letters, digits, and `_`, with `/` between parts. It becomes `#plan`, unless the
  recipe has that macro already. Other labels, such as `Work` or `to do`, stay on the
  task's `🏷` line.

Bob does not know which macros SASE has, so a label `errands` on a note with a recipe
becomes `#errands` too. Write macros with one `#`: `##plan` in a recipe is a
[tag problem](#tag-problems).

**Without `##`** no agent starts. A macro right after the first typed `#+name` still
starts a recipe, so you can file one now and start its agent later. "Right after" means
in the unbroken row of `#words` that follows it on its line:

| Typed | Recipe |
| --- | --- |
| `#+fleet #plan Check first.` | `#plan Check first.` |
| `#+fleet #@apollo #plan` | `#plan`, for `apollo` |
| `Buy screws #+dev #errands` | `#errands`: Bob knows what a macro looks like, not which ones there are |
| `#+dev M4 #plan` | None: a word stands between them |
| `#plan #+dev` | None: nothing follows the `#+name` |
| `#+dev #123` or `#+dev ##plan` | None: neither is a macro |

Labels alone never start a recipe here, but they join one as above. Because nothing can
start by accident, a `#@machine` that does not count is ordinary text and not a problem.
With no recipe, everything around `#+name` is the task, and a `#@machine` stays in the
text.

`#sase`, the tag before `##`, is an ordinary `#word` now. A Bob from before `##` files a
note for an agent as an ordinary task and archives it, so upgrade every host that runs
pulls first.

**The machine in the block.** A block names the `#@machine` of its note. Without one, it
names the row of `agents.machines` that `agents.writer` names, so the task keeps that
machine if the writer changes later. When the writer is unset or not in the list, the
block names none.

**The `+project` in the recipe.** A file name adds nothing: for `#+fleet`, SASE finds
the project from `fleet.md`. An alias can name a different project, and SASE would
still run the agent in that note's own one. So for `#+tailnet`, an alias of
`fleet.md`, Bob puts `+tailnet` at the start of the recipe, in front of any macros he
moved there. It adds nothing when the recipe already starts with `+`, or when the
note's `sase_project:` is that name.

### What a pull does with tags

With `gkeep.sync: on`, a pull leaves notes with `##` and a `#+name` in Keep, and
so does it with notes that have a tag problem and ask for an agent, or may do so:
they are for [`bob gkeep sync`](#sync). [Notes for agents](#notes-for-agents) has the
rules.
For every other note, for a note named with `-i`, and while `gkeep.sync` is off:

| Note | What the pull files |
| --- | --- |
| No tags | A task in `gkeep.target` |
| `#+name` | A task in that note, without the tag. Pictures, `· revised`, and the 💡 link work as in the inbox |
| `#+name` with a macro right after it | The same, with the [recipe](#tags) as the task's `sase` block. It has no `#agent`, so no agent starts until you add it. A sync ignores the note |
| `##` and `#+name` | The same block, and no `#agent` either; [`bob gkeep sync`](#sync) is the command that starts an agent. An empty recipe without a `#@machine` needs no block |
| A tag that does nothing alone (`##`, `#@machine`) | A task in `gkeep.target` with the tag left in the text |
| Tags with a [problem](#tag-problems) | A task in `gkeep.target` with the tags left in the text and a `⚠️ **KEEP ROUTE:**` row that says what is wrong |

````markdown
- [ ] #task Rotate the relay key [created_at:: 2026-10-10T08:42] [created::2026-10-10]
  ```sase @apollo
  #plan Check the runbook first.
  ```
  - Last done in June.
````

A pull adds an agent request only for you: when `agent.name_env` says an agent is
running it, a note that would add a `sase` block is refused and stays in Keep.

A `#+name` on a [URL-only note](#url-only-notes-go-to-the-reading-queue) names the
reading task's parent. With `##`, or with a macro right after the `#+name`, the note is
always a task, never a clip.

### Tag problems

Each problem has a stable `kind`, a short title, and a hint that says how to fix
it. The hint is in the JSON. When a pull imports such a note, the task lands in
`gkeep.target`, and its first child is the title and hint:

```markdown
- [ ] #task Fix the gate #+bbo
  - ⚠️ **KEEP ROUTE:** No project "bbo" — did you mean bob (project · bob.md)?
```

Bob writes that row once, with the task. Delete it when you have moved the task.

| Kind | Title | When |
| --- | --- | --- |
| `unknown_project` | `No project "bbo"` | No area or project note answers to the name |
| `closed_project` | `"bob" is closed` | The note is a finished project |
| `not_a_project` | `"x" is not an area or project` | The name is any other note |
| `ambiguous` | `"x" names two notes` | Two notes claim the alias |
| `two_projects` | `Two projects` | The note has different `#+` names |
| `two_machines` | `Two machines` | A note with `##` has different `#@` names. In a recipe without `##`, only names that [count](#tags) |
| `apart` | `Put ## and #+bob together` | It is [unclear](#tags) whether a typed `##`, or the `#@machine` of a note with `##`, is a tag. End a line with it, or use a Keep label |
| `double_hash` | `Write #plan, not ##plan` | A note with a recipe has a macro with `##` in that recipe or beside its tags, or a Keep label named `#plan`. Take one `#` off |
| `unknown_machine` | `No machine "apolo"` | The name is not in `agents.machines` |
| `no_task` | `No task text` | The note has only tags, and no picture |
| `already_task` | `Already a task` | [Sync](#sync) only: the note was imported before it asked for an agent |

## Pull

A note is archived only after its current content is verifiably in the vault:
written atomically, fsynced, re-read and parsed, and committed when the vault
is a Git worktree. Notes edited in Keep during a pull stay in Keep; the next
pull writes the revision. Nothing is ever deleted from Keep.

The pipeline: snapshot, ledger/journal scan, plan, URL clip pre-pass,
picture download, vault lock, picture save, compare-and-swap durable write, parse-verify, scoped Git commit,
content-guarded archive, journal append.
`-d, --dry-run` prints the exact Markdown a pull would write and changes
nothing. `-n, --no-archive` writes and verifies but leaves notes in Keep.
`-C, --no-commit` skips the vault Git commit. `-I, --no-images` leaves
pictures in Keep instead of copying them (see [Pictures](#pictures)).
`-R, --no-ref` keeps URL-only
notes as inbox tasks instead of clipping them to intake PDFs.
`-P, --parent ROUTE` is the parent for a URL-only note that has no valid
`#+name` or `@route` of its own. Those win over `-P` and over the
prompt. Parent selection applies only to reference clips; ordinary tasks
go where their [tags](#what-a-pull-does-with-tags) say. When the pull includes reference
candidates, an invalid `-P` fails before any clip, even if those notes have
valid routes of their own. Without a reference candidate (including with
`--no-ref`), `-P` is unused. See the parent-selection rules below for prompts.
`-q, --quiet` prints only errors. `-l, --limit N` takes the first N
notes that the pull would write or archive, oldest first.
A per-host pull lock serializes concurrent pulls (exit 1 when held); dry runs
do not take it.

The report has one group for each thing that can become of a note, and leaves out
empty groups. An imported row names the note that got the task:

```text
Google Keep → 2 to import · 2 already with an agent · 1 not launched · 1 waiting

Imported
  ✓ Call the dentist             gkeep_inbox.md · archived
  ✓ Buy wood screws              dev.md · archived

Archived, not imported · an agent already has these
  🤖 Pager jumps when I resize   bob-cli-15k · Dec 23 20:14 · bob#^pager-jumps-when
  🤖 Rotate the relay key        fleet-3p @apollo · Dec 23 21:02 · fleet#^rotate-relay-key

Archived, not imported · no agent started
  ⚠️ Rename the backups          Not launched: daily cap of 12 reached · dev#^rename-backups

Left in Keep
  ⏳ Speed up bank import        queued 20:31 · no agent yet
  · Wi-Fi password               pinned

✓ 2 imported · 5 archived · 2 left in Keep · vault commit 3f9c2e1
```

| Group | Notes |
| --- | --- |
| `Imported` | The task, or the clip of a URL-only note, is in the vault. `revised` marks text from an edit |
| `Archived, not imported · already in the vault` | An earlier run imported it |
| `Archived, not imported · an agent already has these` | An agent started on it |
| `Archived, not imported · no agent started` | It was refused or withdrawn. The row says why |
| `Left in Keep` | Everything else, and every note that something went wrong with |

`-d` prints the same groups with `Would`, and `-n` says `Not imported` instead of
`Archived, not imported`. A pull that finds nothing but pinned, shared, and empty notes
prints one line: `ok nothing to pull · Keep inbox is clear`.

When one note can't be written, its row under `Left in Keep` reads
`NOT written to dev.md (vault) · left in Keep for the next pull`, the error is
printed once on stderr, and the rest of the pull goes ahead.

### Notes for agents

A pull never imports a note that was handed to an agent, on any machine. The import
record in the vault says that it was handed over, and
[its task](#how-far-a-note-has-got) says the rest:

| State | What a pull does |
| --- | --- |
| `waiting`, `problem`, `held` | Leaves it in Keep |
| `queued` | Leaves it in Keep, even with `-i`. It can still change |
| `launched` | Archives it |
| `refused` | Archives it and says why no agent took it. The task has the same reason |
| `withdrawn` | Archives it: nothing will start |

**Text you add later is not lost.** When a note changed after it was handed over, a
pull files it as a `· revised` task once the agent has started, or once none will,
and then archives the note. That task goes beside the first one, or where the first
one was before it went to `done/`. It has its recipe and no `#agent`, so nothing
starts until you add one.

**The way out.** `bob gkeep pull -i REF` imports a `waiting`, `problem`, or `held`
note as an ordinary task without `#agent`, and archives it. No agent starts on it
after that.

#### Notes that are stuck

A sync should reach a tagged note within minutes. When one has been `waiting` for 30
minutes since its last edit, or has a problem and still no mark, `pull` and `list` say
so in yellow and name the host to look at:

```text
  1 note has waited over 30 minutes for a sync · run `bob gkeep doctor` on athena
  `bob gkeep pull -i 3f9c2e1` imports it as an ordinary task
```

`bob gkeep doctor` has a `sync` check. It warns when no good run has started on the
`agents.writer` host in the last 30 minutes, and on every host when tagged notes have
waited that long. A run with `-i` does not count as a good run. The check fails when
`gkeep.sync` is on and `agents.writer` names no host.

### URL-only notes go to the reading queue

A note that holds exactly one bare public link (plus an optional
[`#+name`](#tags), an optional single
trailing `@route`, and an optional `%l` listen directive) and nothing
else — an empty title with a link body, an empty body with a link title, a
title equal to the link, or a page title equal to the shared-link preview
title — is clipped inline to an intake PDF instead of becoming a task. The
trailing route and `%l` never become part of the clip target.
`URL %l` requests companion audio like
`bob ref create <URL> -P <parent> -L`; `URL %l @route` adds an explicit
parent. `%l` must immediately follow the URL.
Pull messages name the selected parent (`would clip →
sase`, `filed → <pdf> → <note> → sase`, `queued → <pdf> (<reason>) → sase`,
`incomplete → <pdf> (stopped after moving into lib/; bob ref scan finishes it: …) → sase`);
that means the link was accepted for import. A marked clip shows `· Listen`
with `· companion audio requested`,
and an already-known marked link shows
`no new listen job was queued · to attach audio run: bob ref create <URL> -P <parent> -L`.
`%l` on a Spotify episode files the dossier without narration and reports
`Spotify episodes are already audio · %l ignored · to bind your own audio run: bob ref create <url> --audio FILE`.
`%l` on an Audible book reports `Audible books are already audio · %l ignored · listen in the Audible app`,
and `%l` on a YouTube video reports `YouTube videos play on YouTube · %l ignored`.
A filed clip already has a ref note; a queued clip joins `bob ref list`
after `bob ref scan`. Lists, notes
with attachments, shared notes (even with `-S`), multi-link (beyond one
trailing route) or link-plus-prose notes, corporate short links, IP
literals, `highlights.url_routing.exclude_hosts` entries, Spotify links
that are not one episode (shows, music, audiobooks), and non-video YouTube
links (channels, playlists, clips, `music.youtube.com`) stay tasks.

Plain-text, unshared Keep notes with no attachments or checklist items
whose body holds a single admitted YouTube video link (`URL`, `URL %l`,
`URL @route`, or `URL %l @route`) and whose single-line non-URL title
has no matching `WebLink` preview classify offline as **titled video
candidates** (zero network calls in `bob gkeep list` and `bob gkeep pull
-d`, rendered as `Check video title → <parent> · otherwise task`). During
`bob gkeep pull`, Bob runs one bounded `oEmbed` check even when the video
ID is already in `ref/`: on title match, the `oEmbed` payload feeds
ingest (or repeat-timestamp handling below) without double-fetching; on
title mismatch (`title_mismatch`), Bob writes the normal Keep task with
the user's title, URL, and `💡` backlink (never a `⚠️ Clip failed`
fallback) and archives once verified; transient `oEmbed` errors hold the
note in Keep (`failed_retryable`), while definitive errors (`401`/`403`/
`404`) write the task with a `⚠️ Clip failed` retry child (`failed_permanent`).
When a repeat Keep share of an already-filed YouTube video carries a
positive `?t=` / `&start=` offset on a new fingerprint (`repeat_timestamp`),
Bob leaves the filed reference note untouched and writes an ordinary Keep
task linking `[[ref/videos/<stem>]]` and the timestamped URL (preserving
the `💡` backlink).
duplicate markers, attached `path@`, and leading routes stay
ordinary notes. Non-reference percent markers retain clipboard semantics in
capture; URL `%1` explicitly requests that path.
Pinned notes included with `-p` follow the rule like any other note. A
marked import needs a configured `highlights.listen_command`; narration
failures are retryable and leave the note in Keep, never archiving audio
without its PDF.

Parents are chosen per new URL before any clipping: a valid `#+name` first,
then a valid note `@route`, then explicit `-P/--parent`, then one TTY prompt per URL
(`File example.com/essay under [gkeep_inbox]: `, Enter accepts the default,
each answer becomes the next default, unknown names print hints and
re-prompt, EOF uses the default), else `gkeep_inbox`. All explicit values use
the strict resolver and canonical route; an unusable tag or note route warns
with hints and falls through, and an `@route` that disagrees with the `#+name`
is ignored with a warning, while an invalid `-P` fails before any clip or
mutation. The prompt runs only when stdin and stderr are terminals without
`--quiet` or JSON output; listing never prompts. Selection applies only to
references. A link that ends up as a task after all goes where its tags say.

After planning and parent selection but before the vault lock, each URL-only
note clips sequentially through the same ingest as `bob ref create` with its
selected parent, announced as `Clipping <display> (i/N)`. The outcomes:

| Outcome | Meaning | Journal | Archive |
| --- | --- | --- | --- |
| `created` | A fresh PDF was clipped; intake either filed it (`intake: ingested` with `note`) or left it queued (`intake: queued` with `queue_reason`) | `ref_created` at once with the final PDF path | Archived |
| `already_in_library` | A PDF-backed ref note already records the link | `ref_created` at once | Archived |
| `already_queued` | An intake PDF is already queued | `ref_created` at once | Archived |
| `failed_retryable` | Network, timeout, browser, dependency, listen config/execution/missing-audio/interruption failure, or HTTP 408, 429, or 5xx | None | Left in Keep; exit 1 |
| `failed_permanent` | Blocked, thin, render, unsupported content, collision, invalid URL, internal failure, or any other HTTP status | None | Written as a task with a ⚠️ child, then archived |

A retryable failure leaves the note in Keep for the next pull and counts
toward `summary.failed`. A permanent failure renders
`⚠️ Clip failed (<kind>): <message> · retry: bob ref create <url> -P
<parent>` as the final visible child, after any labels. `gkeep_inbox.md` has to
exist only when a task is going there. A pull whose notes all
clip takes no vault lock and skips the Git
commit. `pull -d` still contacts Keep to snapshot notes, then stops: it does
not clip, write the vault, or archive. It shows `would clip → <parent>` rows
(with the offline library verdict for library hits) followed by
`N links would be clipped into the reading queue`, and the Markdown section
excludes URL-only notes. `list` marks notes a pull would clip with
`🔗 ref → <parent>` (or `🔗 ref → asks · gkeep_inbox` when a future
interactive pull will choose) plus `🎧 listen` when audio was requested;
JSON `clip` carries the planned `parent` and `"listen": true` when marked.
Pull JSON `clip` also carries the selected `parent`, `"listen": true`, and
`"listen_hint"` for already-known marked links (or the Spotify, Audible,
or YouTube `%l`-ignored line). A created clip adds `"route"` (`article`,
`pdf`, `arxiv`, `podcast`, `audiobook`, or `video`). Titled video
candidates add `"titled_video_candidate": true`, mismatch outcomes use
`"title_mismatch"`, and repeat timestamp tasks use `"repeat_timestamp"`
with `"existing"`, `"timestamped_url"`, and `"shared_at_seconds"`.

The Archive column assumes archiving is enabled; `-n, --no-archive` keeps
every note in Keep, including successful reference imports. Successful
imports are journaled so the next pull can archive without clipping again.
`-R, --no-ref` keeps URL-only notes as tasks for this pull;
`highlights.url_routing.gkeep: false` disables routing persistently. A URL
recorded only by a note without a Highlights PDF still imports a fresh PDF,
with a warning. Unlike bare-link `bob capture`, Keep imports finish inline
and do not queue background ref jobs.

Failure matrix:

| Failure | Outcome |
| --- | --- |
| Lock held by another pull or a sync | Exit 1 with the "already running" message |
| Unknown or ambiguous `--id` | Exit 2 listing the candidates |
| `gkeep.target` is missing and a task is going there | Exit 2; tasks for other notes are still written and archived |
| One destination note can't be written | Its notes stay in Keep; the others are written, committed, and archived; exit 1 |
| No stored token, `uv` missing, bad config | Exit 2 |
| Verify failure | Exit 1; only failing notes stay unarchived; verified notes still archive |
| Commit failure | Exit 1; nothing is archived |
| Missing `git` with no `.git` ancestor | Writes and verifies, `commit: null`, archives |
| A note changed in Keep during the pull | Left in Keep (`changed`); exit 1 |
| A picture download fails in a way a later pull could get past | Nothing written for that note; left in Keep; exit 1 |
| A picture can never be copied | Written with a ⚠️ line in the picture's place, then archived |
| A note gone, trashed, or deleted | Reported (`missing`); exit 1 |
| Vault not a Git worktree | Writes and verifies, `commit: null`, archives |

## Pictures

A pull copies every picture and drawing of each note it writes into the
vault and embeds it in the task, one bullet per picture in Keep's order,
exactly as `%c` writes a clipboard image:

```markdown
- [ ] #task Use for "Slop that alters joke"!
      [💡](https://keep.google.com/u/0/#NOTE/example "Open in Google Keep")
      [created_at:: 2026-12-14T16:30] [created::2026-12-14]
  - https://www.google.com/search?q=example
  - ![[img/20261214_163012_keep.jpg|400]]
```

The file is `img/YYYYMMDD_HHMMSS_keep.<ext>`, stamped with when the picture
was added to Keep (else when the note was created) in Bob's day zone, so it
sorts beside screenshots. The extension comes from the bytes (`jpg`, `png`,
`gif`, or `webp`), not from Keep's label. The same planner as `%c` saves it:
identical bytes already in the vault are reused, and a different file with
that name gets a hash suffix. A copied picture gets no OCR children; OCR
text still nests under any picture that stays in Keep. Audio and other files
stay in Keep behind the `📎` line, which then counts only what stayed. Each
copy records an origin with `via: "gkeep"` and the note's Keep link, so the
image viewer names the Keep note (see [Attachments](attachments.md)).

All downloads happen in one adapter call before the vault lock, into a
private temporary directory that is always removed, under a
`Copying N images from Google Keep` spinner. Bob checks each file's size and
SHA-256, reads its type and size from the bytes, and warns when Keep served
a smaller copy than the original. Under the vault lock the pictures are
saved before the receipt and the note, so a link never points at a missing
file; if the pull stops before the note is in place, the files it created are
removed again (after a hard crash the next pull reuses them). Each picture is
hashed again before its receipt is marked verified, and it is committed with
the note and receipt.

When a picture can't be copied:

| Case | Outcome |
| --- | --- |
| Network, timeout, a failed sign-in, HTTP 401, 408, 429 or 5xx, short download, not finished uploading, adapter crash | Nothing is written for that note. It stays in Keep for the next pull; exit 1 |
| HTTP 403, 404, 410, not a picture bob can decode, at the 95 MiB sync limit, ignored by the vault `.gitignore` | The task is written with `⚠️ 1 image stays in Google Keep (<kind>): <message>` in the picture's place, then archived |
| `-I`, `--no-images` | The `📎` line plus OCR, as before pictures were copied; no download |

Notes without pictures are never held up by a picture failure. A held note
reads, and the run ends with a hint naming `-I`:

```text
Google Keep → 2 to import

Imported
  ✓ Use for "Slop that alters joke"!   gkeep_inbox.md · 1 image · archived

Left in Keep
  ! Receipt                            image download failed (network) · left in Keep for the next pull

warning 1 imported · 1 image · 1 archived · 1 left in Keep
warning 1 note stays in Keep until the images download; `bob gkeep pull -I` writes it without them
```

`-I` is the way out if Google's media endpoint breaks. `pull -d` downloads
the pictures too, previews the exact embeds, then discards the files; it
writes nothing to the vault, so it doubles as a safe check that downloads
work, and it exits 1 when a note would be held.

## Sync

`bob gkeep sync` hands notes to agents. A note tagged `##` and `#+name` becomes
one task in the note its [tags](#tags) name, with `#agent`, a block ID, and its
`sase` block. The agent then starts from that task, as it does for a
[request you type in Obsidian](agents.md#requests), and Bob
[links the task in today's note](agents.md#today). The Keep note stays where it
is until a [pull](#notes-for-agents) clears it.
[Launch an agent from your phone](guides/launch-an-agent-from-your-phone.md) is the
short version of this section.

````markdown
- [ ] #task Rotate the relay key #agent
      [💡](https://keep.google.com/u/0/#NOTE/example "Open in Google Keep")
      [created_at:: 2026-12-23T19:58] [created::2026-12-23] ^rotate-relay-key
  ```sase @apollo
  #plan Check the runbook first.
  ```
  - Last done in June.
````

**One note starts one agent, ever.** Editing the note after that changes nothing
for the agent; use redo in Obsidian. The task's block ID is new in its note and in
that note's done archive.

`-d, --dry-run` reads Keep and prints the exact Markdown a sync would write.
`-i, --id REF` hands over only that note and works while `gkeep.sync` is `off`, so
you can try one note first. `-q, --quiet` prints only errors.

### Which notes are handed over

| The note | What happens |
| --- | --- |
| Its tags work and its last change is at least 2 minutes old | Handed over |
| Changed in the last 2 minutes | Waits for the next run |
| Has a picture that can't be downloaded right now | Waits for the next run |
| Has a [tag problem](#tag-problems) | Nothing is filed until you fix the note |
| Was imported before, by a pull or an older Bob | Never handed over: `Already a task · add #agent in Obsidian` |
| Is shared, or [not known to be private](#shared-notes) | Never handed over |
| Is pinned or archived | Left alone |
| Its title has a `⏳`, `🤖`, or `⚠️ Not launched` [mark](#title-marks), and no import record knows it | Left alone: it is a copy of a note that was handed over, or this vault is behind |
| Has no `##`, or no `#+name` | Not a note for an agent; not in the report |

Keep gives two times for a note, its last edit and its last update. The two minutes
start at the later one, because a new label need not count as an edit.

`-i` picks notes. It does not lift any of these rules, not even for a shared or
pinned note.

A picture that can never be copied leaves its `⚠️` line in the task, as in a
[pull](#pictures). A `TODO` in the note is counted in the report and does not stop
the agent.

```text
Google Keep → agents · 1 handed over · 1 launched · 1 needs a fix · 2 already with an agent

  ⏳ Rotate the relay key        dev#^rotate-relay-key · @apollo · 1 TODO
  🤖 Pager jumps when I resize   bob-cli-15k · Dec 23 20:14
  ⚠️ Fix the pager               No project "bbo" · did you mean bob (project · bob.md)?
```

A note that is with its agent has a row in the run that marks it. After that it is
only counted, unless you ask for it with `-i`. A refused note has a row every time.

### How far a note has got

An import record says that a note was handed over. Its task says the rest. Bob finds
the task by its block ID and its 💡 link in any vault note, `done/` included, and
then reads the note of the agent linked on it. A claim or a refusal that a server has
queued for the Mac already counts.

| State | Meaning |
| --- | --- |
| `queued` | The task is open and asks for an agent, or has one that has not started |
| `launched` | The task's agent started: its note has a `launched_at`. A redo does not take that back |
| `refused` | The task has a `⚠️ AGENT:` row, or its agent failed before it started |
| `withdrawn` | The task was closed or removed, or lost its `#agent`, before an agent started |

When the task is closed or gone where it was written, Bob looks for another copy, and
the one that got furthest counts.

### Title marks

After its work in the vault is committed, `sync` puts a mark in front of the note's
title, so your phone shows how far it has got:

| Title in Keep | Meaning |
| --- | --- |
| `⏳ Queued Dec 23 20:02 — Rotate the relay key` | The task is filed. The time is when that happened |
| `🤖 bob-cli-15k · Dec 23 20:14 — Rotate the relay key` | The agent `bob-cli-15k` started then. ` @apollo` follows its name when it runs on another machine than the writer host |
| `⚠️ Not launched: daily cap of 12 reached — Rotate the relay key` | The task is filed and no agent took it |
| `⚠️ No project "bbo" — Rotate the relay key` | Nothing is filed: the note has this [tag problem](#tag-problems) |

Times are in Bob's time zone. A note without a title gets the mark alone.

- **A mark is only a display.** The vault decides what happens to a note. Every
  command reads the title without the mark, so a mark never makes a note look edited,
  never reaches a task, and never hides a tag.
- **Each mark is written once.** Take one off and it stays off. The note gets its
  next mark when it gets further.
- **`🤖` is the last one.** Neither a redo nor a failure changes it. A refused note
  that an agent takes after all does get its `🤖`.
- **A `⚠️` about tags goes away** once you fix the tags or remove them, two minutes
  after your last edit.
- **Bob edits a title only if it is still the one he read.** If you changed it in the
  meantime, the next run marks the new one. An edit of the text does not matter. A
  shared note's title is never touched, because others would see it.
- A title counts as marked only in exactly these forms. `⚠️ Boiler — call the
  plumber` is yours.

`gkeep.marks: off` leaves all titles alone, marked ones included. A Bob from before
title marks takes a mark for an edit and imports the note again as `· revised`, so
upgrade every host that runs pulls first.

### When it runs

`sync` is made for cron, so it never prompts and stays quiet about short trouble.
These checks come before Keep is contacted, in this order:

| Situation | Result |
| --- | --- |
| `gkeep.sync` is `off`, and no `-i` | One dim line; exit 0 |
| This host is not `agents.writer`, or the key is unset | Refused; exit 2 |
| An agent runs it (`agent.name_env`) | Refused; exit 2 |
| A pull, another sync, a `status -r` check, or vault maintenance is busy | Exit 0; the next run tries again. It waits up to 30 seconds for maintenance |
| Google [refused](#failed-sign-ins) the stored token | Exit 1 until another token is stored |
| Google did not finish the last sign-in, and that backoff is open | Exit 0 for the first hour, then exit 1 with the hint to run `bob gkeep login` |
| A rate-limit backoff is open | Exit 0 |

A dry run does not check for other runs. While another command
[downloads from Keep](#google-rate-limit), any run waits for it, a dry run too. If that
takes too long, the run exits 0 as `busy`.

The token is read [without a prompt](#never-prompts). When Keep can't be reached or
the token is locked, a run exits 0 and says why. Once that has lasted 15 minutes it
exits 1 with the fix, and one good answer from Keep starts the count over. A new
rate limit always exits 0; the backoff is the one `status` uses. After a reboot, run
`bob gkeep list` once in a terminal on the writer host to unlock the token.

### Failed sign-ins

Every run asks Google for an access token first. Two things can go wrong there:

| Kind | What Google said | What `sync` does |
| --- | --- | --- |
| `auth` | It refused the token: `BadAuthentication`, `NeedsBrowser`, or HTTP 401 or 403 | Exits 1 at once, and again on every run. It does not ask Google about that token again |
| `signin` | Anything else, such as `Unknown IssueToken error`, or nothing at all | Waits for the `error` [backoff](#cache-only-or-one-check), then tries again |

A `signin` error often passes by itself. For the first 60 minutes a run exits 0 and
says when it tries again. After that every run exits 1 with the hint to run
`bob gkeep login`, whether it asked Google or is still waiting. One good answer ends
it, so a login on this machine takes effect at once. One on another machine has to wait
for the next try. `-i` and `-d` wait like any other run.

After an `auth` error each run reads the stored token, [without a
prompt](#never-prompts), and compares it with the one that Google refused. The same
token changes nothing. Another one gets one try, and so does the stored token when the
[status cache](#the-status-cache) is from an older Bob and does not say which token was
refused. A token that cannot be read leaves everything as it was.

### What a crash leaves

The import record that names the block ID is on disk before the task is. The next
run looks for that block ID beside the note's 💡 link in every vault note, so it
finds the task after you edited, moved, or closed it, and finishes the record. When
the task was never written and its note has not changed since, it is filed then.

When neither can be shown, the run exits 1, names the record, and does not file a second
task. That happens when the task's line lost its block ID or its link, and when the
note was edited before anybody knew whether the task got into it. Look for the task in
the vault. If there is none, delete the named record, and the next run files the task.

Titles come last. After a crash before that step the next run marks them, and after
one behind it the next run finds the mark and only notes that it is Bob's.

A [pull](#notes-for-agents) settles what a stopped sync left in the same way, and
puts the record of a handed-over note in Git before it archives the note. Two machines
can settle the same record at once. [Vault sync](vault-git-sync.md#google-keep-import-history)
makes one record of the two, and there is still one task.

## Status

`bob gkeep status` answers two questions in one call: how many Keep notes a
default `bob gkeep pull` would act on, and how many top-level tasks in
`gkeep_inbox.md` are open. It exists for status bars (the Obsidian footer
and the Mac capture panel both follow `keep.indicator`) and scripts. It
observes and never pulls, archives, or edits the vault.

```text
💡 Keep    3 to pull · 1 new · 1 link → reading queue · 1 pending archive · 1 pinned stays   checked 4m ago
📥 Inbox   1 open in gkeep_inbox.md
→ bob gkeep pull
```

Other Keep lines: `✓ clear · 1 pinned stays   checked 4m ago`;
`3 to pull, as of 14:02 · offline since 14:05 · next try about 14:45` plus a
`hint:` line; `not checked yet · run bob gkeep status -r`;
`sign-in expired · run bob gkeep login`; and
`not set up on this host · run bob gkeep login`. With `-r`, one dim line says
what happened (`checked Keep just now` or `skipped: fresh · next check
14:33`). The `→ bob gkeep pull` line prints only when the count is above 0.
Times are Bob's local clock.

### What the count means

The Keep count is the actionable set of a default pull (no `-i`, `-p`, `-S`,
`-l`, or `-R`), classified by the same planner `list` uses, so a Keep count
of 0 means there is nothing for you to pull. It is a partition:

| Field | Counts |
| --- | --- |
| `new` | New notes that become tasks |
| `links` | URL-only notes a pull clips into the reading queue |
| `revised` | Notes edited in Keep since their import |
| `pending` | Already imported; a pull only archives them |

`stays` (`pinned`, `shared`, `empty`) lists notes a default pull leaves in
Keep; they are not part of `total`. Neither are notes for agents, not even the ones
that a pull would archive, so they never show the [indicator](#keep-indicator).
`agents` counts them:

| Field | Counts |
| --- | --- |
| `waiting` | Tagged, and not handed over yet |
| `queued` | Handed over, and no agent has started |
| `launched` | An agent started |
| `problem` | No agent comes for it the way it is: `problem`, `held`, `refused`, and `withdrawn` notes |

The human line has them as `2 with an agent · 1 waiting for an agent · 1 needs a
look`. The inbox count is the top-level tasks
(lines with the `#task` global filter) in `gkeep.target` whose status is not
`x`, `X`, or `-`; blocked `[?]`, next `[*]`, and in-progress `[/]` tasks
count, and untagged checklist children never do. It is read from the target
note alone, so it is always live.

### Cache only, or one check

By default `status` is **cache only**: no token read (not even after an `auth` error),
no adapter, no network, and no ledger scan. It prints the last observation bob recorded
on this host. `list`, `pull` and `sync` (dry or real), `doctor`, and `login` record an
observation as a side effect of the snapshot they already took, so a human who runs them
keeps the count current for free. A real `pull` marks the cache stale before its first
write and records the post-pull count when every archive outcome is known; an
interrupted or partly failed pull leaves it stale, never an optimistic 0.

`-r, --refresh` runs at most one Keep check, and only if every gate below
allows it. `-m, --max-age DURATION` (`0`, `90s`, `15m`, `2h`) replaces the
freshness gate for that call, and `-r -m 0` is a **forced** check.

The gates run in this order; the first that applies sets `refresh.skipped`:

| # | `skipped` | Gate |
| --- | --- | --- |
| 1 | `unconfigured` | No `gkeep.email`. |
| 2 | `auth` | Google refused the stored token. Forced checks too; run `login`, or any human-run gkeep command that succeeds. [Another token](#failed-sign-ins) passes this gate once. |
| 3 | `busy` | A `bob gkeep pull` or `bob gkeep sync` holds `pull.lock`. |
| 4 | `in_flight` | Another `status -r` is already checking. |
| 5 | `floor` | A status-initiated Keep contact happened in the last 60 s. Forced checks too. |
| 6 | `backoff` | A `rate_limited` backoff is open. Forced checks too. |
| 7 | `backoff` | An `offline`, `locked`, or `error` backoff is open (forced checks bypass it). |
| 8 | `off` / `fresh` | `check_interval: off` with no `-m`; or the observation is newer than `-m` (default `check_interval`) and no pull has invalidated it. |
| 9 | `budget` | 48 automatic checks already ran this local day (forced checks bypass it and are not counted). |

When a check runs, bob reads the token **without ever prompting**, snapshots
Keep with a 30 s deadline (independent of `gkeep.timeout_secs`), classifies
with default pull options, and records the observation or the failure.
Backoff grows with consecutive failures of the same state (a `signin` error counts
apart from other `error` ones), with ±10%
deterministic jitter: `offline` 5 min × 2^(n−1) up to 2 h, `error` 30 min ×
2^(n−1) up to 2 h, `rate_limited` 60 min × 2^(n−1) up to 6 h, and `locked`
a flat 30 min. Runs that overlap count as one failure. At the default `30m`, an
attended eight-hour day makes about 16 checks; overnight, or while nobody is using the vault, none, because clients
only ask while someone is present. `check_interval: off` is the kill switch.

### Never prompts

The token read runs `token_command` with `sh -c` and stdin set to
`/dev/null`, stdout piped, and stderr captured (only one scrubbed line is
kept, with token-shaped words redacted). `GPG_TTY` is removed and
`--pinentry-mode error --batch` is appended to `PASSWORD_STORE_GPG_OPTS`, so
`pass` fails instead of asking for a passphrase. A 10 s deadline kills the
whole process group. Any failure, timeout, or empty output is the `locked`
state (the cached count stays, marked stale); a sign-in cookie in the store
is `auth`. Human-run commands keep their interactive prompt, and a failed
interactive token read is never recorded. After a reboot, run `bob gkeep
list` once in a terminal to unlock `gpg`.

On macOS, a Keychain-backed `token_command` such as
`security find-generic-password -s gkeep -a you@example.com -w` is the usual
way to get a token that never needs a passphrase dialog; point
`gkeep.token_command` at it.

### States and the JSON document

`bob gkeep status -f json` (always `schema_version: 1`; fields are only ever
added) carries no note titles, bodies, or secrets:

```json
{
  "schema_version": 1, "ok": true, "configured": true,
  "keep": {
    "state": "ok", "verified": true, "stale": false,
    "in_flight": false, "busy": false,
    "checked_at": "2026-10-31T14:03:11Z",
    "next_check_at": "2026-10-31T14:33:11Z",
    "source": "status",
    "pull": {"total": 3, "new": 1, "links": 1, "revised": 0, "pending": 1},
    "stays": {"pinned": 1, "shared": 0, "empty": 0},
    "agents": {"waiting": 0, "queued": 1, "launched": 2, "problem": 0},
    "error": null,
    "indicator": {
      "show": true, "tone": "fresh", "count": 3, "reason": "fresh",
      "label": "3 Google Keep notes to pull",
      "lines": [
        "Google Keep · 3 notes to pull",
        "1 new · 1 link → reading queue · 1 archive-only",
        "1 pinned stays in Keep"
      ]
    },
    "refresh": {"ran": true, "skipped": null}
  },
  "inbox": {"path": "gkeep_inbox.md", "exists": true, "open": 1}
}
```

- `state` is `unconfigured`, `unverified` (nothing has succeeded or failed on
  this host yet), `ok`, `offline` (network or deadline), `locked` (token
  unreadable without a prompt), `rate_limited`, `auth` (credentials
  rejected), or `error` (a sign-in that Google did not finish, adapter crash,
  protocol, internal, dependency). A
  recorded failure state wins over `ok`/`unverified`.
- `verified`: a Keep check has succeeded on this host for the current
  config (account, device id, token command, and target).
- `stale`: the count is last-known, not current: a failure state with a prior
  observation, or a pull changed Keep after the observation started.
- `busy` and `in_flight` are transient probes and never persisted.
- `checked_at` is when the last successful snapshot started; `null` when none.
- `next_check_at` is the earliest time an automatic `-r` could contact Keep;
  `null` when automatic checks will not run (`check_interval: off`, `auth`,
  `unconfigured`). Clients schedule from it and never re-implement backoff.
- `source` names the command that produced the observation (`status`, `list`,
  `pull`, `sync`, `doctor`, `login`). `pull`, `stays`, and `agents` are `null`
  until an observation exists.
- `error` is `null` when `ok`, else `{kind, message, hint, since, failures}`
  with one scrubbed message line. `kind` is finer than `state`: under `error`,
  `signin` is a [sign-in that may pass by itself](#failed-sign-ins).
- `indicator` is bob's Keep visibility rule (see [Keep indicator](#keep-indicator)).
  An `ok: false` error document carries no indicator, and clients hide.
- `refresh` appears only with `-r`: `ran` says whether Keep was contacted;
  `skipped` is one of the gate names above, else `null`.
- `inbox.open` is `null` (and `exists` false) when the target note is
  missing.

A missing config file, a missing `gkeep:` section, or a missing `gkeep.email`
is not an error: `status` prints `configured: false` and exits 0.

### Keep indicator

`keep.indicator` is the one rule both the Obsidian footer Keep segment and
the Mac capture panel Keep mark follow. Clients render this block; they do
not re-derive visibility, tone, count, or copy from `state` / `pull` /
`checked_at`. Human `bob gkeep status` output is unchanged.

| Field | Shown | Hidden |
| --- | --- | --- |
| `show` | `true` | `false` |
| `tone` | equal to `reason`: `fresh`, `stale`, or `signin` | `null` |
| `count` | `pull.total` for `fresh` and `stale`; `null` for `signin` | `null` |
| `reason` | `fresh`, `stale`, or `signin` | `clear`, `unknown`, `unverified`, or `unconfigured` |
| `label` | one spoken sentence with no relative age | `null` |
| `lines` | the facts behind the reason | `[]` |

`label` copy: `3 Google Keep notes to pull` (singular `1 Google Keep note to
pull`); stale appends `, as of HH:MM`; sign-in is `Google Keep sign-in
expired`. `lines` is the footer's tooltip copy without its relative
"Checked …" line or click hints, with every clock time in bob's local
`HH:MM` (`Clock::hhmm`):

- **fresh:** `Google Keep · N notes to pull` (singular `1 note to pull`),
  then the breakdown joined with `·` (`N new`, `1 link → reading queue` /
  `N links → reading queue`, `N revised`, `N archive-only`; omitted when
  empty), then stays joined with `·` (`1 pinned stays in Keep` /
  `N pinned stay in Keep`, and the same for shared and empty; omitted when
  empty).
- **stale:** `Google Keep · N notes to pull, as of HH:MM`, then the
  breakdown, then the state lines:
  - `ok`, invalidated by a pull:
    `A pull changed Keep since this count · rechecking soon`.
  - `offline`: `Offline since HH:MM · next try about HH:MM`, or the
    partial forms when `error.since` or `next_check_at` is missing.
  - `locked`: `Can't read the Keep token without a passphrase prompt`, then
    `Run bob gkeep list in a terminal once to unlock`.
  - `rate_limited`:
    `Google asked Bob to slow down · next check after HH:MM`.
  - `error` or anything else: `Keep check failed: <first message line>`,
    then `Run bob gkeep doctor`.
- **signin:** `Google Keep sign-in expired`,
  `Run bob gkeep login in a terminal`.

Recency is decided with bob's clock at report time:
`0 ≤ now − checked_at ≤ 24 h`. The `unconfigured` document carries
`{show:false, reason:"unconfigured", …}`. An error document (`ok: false`,
exit 2) carries no indicator.

### Keep indicator conformance vectors

UTC clock, `now` = 2026-10-31T14:30:00Z unless noted. Rust tests run these
vectors; the Obsidian footer model and the Mac panel are pinned to the same
table.

| Id  | Report setup                                                                 | show · tone · count · reason       | `lines[0]`                                                                                                |
| --- | ---------------------------------------------------------------------------- | ---------------------------------- | --------------------------------------------------------------------------------------------------------- |
| K1  | `configured: false`                                                          | false · null · null · unconfigured | —                                                                                                         |
| K2  | configured, no observation, no failure                                       | false · null · null · unverified   | —                                                                                                         |
| K3  | not verified, `offline` failure                                              | false · null · null · unverified   | —                                                                                                         |
| K4  | ok, total 3 (1 new, 1 link, 1 pending), 1 pinned, checked 14:26              | true · fresh · 3 · fresh           | `Google Keep · 3 notes to pull`                                                                           |
| K5  | ok, total 1, checked 14:26                                                   | true · fresh · 1 · fresh           | `Google Keep · 1 note to pull`                                                                            |
| K6  | ok, total 0                                                                  | false · null · null · clear        | —                                                                                                         |
| K7  | ok, total 3, checked 25 h ago                                                | false · null · null · unknown      | —                                                                                                         |
| K8  | ok, total 3, invalidated by a pull, checked 14:02                            | true · stale · 3 · stale           | `Google Keep · 3 notes to pull, as of 14:02`                                                              |
| K9  | offline failure with a prior total 2, checked 14:02, since 14:05, next 14:45 | true · stale · 2 · stale           | `Google Keep · 2 notes to pull, as of 14:02` (lines contain `Offline since 14:05 · next try about 14:45`) |
| K10 | offline failure with a prior total 0                                         | false · null · null · unknown      | —                                                                                                         |
| K11 | verified, `auth` failure                                                     | true · signin · null · signin      | `Google Keep sign-in expired`                                                                             |
| K12 | rate_limited with a prior total 4, checked 30 h ago                          | false · null · null · unknown      | —                                                                                                         |
| K13 | locked with a prior total 2, checked 14:02                                   | true · stale · 2 · stale           | `Google Keep · 2 notes to pull, as of 14:02` (lines contain the two locked lines)                         |
| K14 | ok, total 3, `checked_at` 10 min in the future                               | false · null · null · unknown      | —                                                                                                         |
| K15 | ok, total 0, 2 notes `launched`, checked 14:26                               | false · null · null · clear        | —                                                                                                         |

### The status cache

The cache is `${XDG_STATE_HOME:-~/.local/state}/bob-cli/gkeep/status.json` (directory
`0700`, file `0600`, written by temp file plus rename). It is host-local, never in the
vault, and never holds a token. It stores the observation, the last failure and its
count, for an `auth` failure the first 12 hex digits of the refused token's SHA-256
(which no command prints), the invalidation time, the last contact time, the day's
automatic-check budget, and when the last good sync started, and it is keyed to the
account, device id, token command, and target, so changing any of them starts a fresh,
unverified cache. `status.lock` serializes writers, so a slow check can never overwrite
a newer pull result, and `status-check.lock` is the single-flight lock held for a whole
`-r` check. A real `pull` waits up to two seconds for `pull.lock`, so the momentary
probe `status` takes can never fail it. Recording never changes a command's exit code or
stdout; a failed cache write prints one warning on stderr.

## Rendering and escaping

One Keep note becomes one top-level task. Keep text is data — never markup
and never capture grammar — so everything from the note is normalized and
escaped. Normalization drops `\r`, turns tabs into a space, removes
zero-width characters (U+200B–U+200D, U+FEFF), trims each line, and drops
blank lines. A note whose text is only zero-width characters counts as
`empty`. The task line comes from `capture::format_task_line` with the Keep
**created** date in local time; status is always `[ ]`. Keep is the
authoritative witness of the note's birth, so the line also carries its
[birth minute](task-instants.md#witness-rule): Keep's own creation instant
in Bob's day zone, seconds dropped, never the time of the pull. A revision
carries the same Keep instant. When Keep's instant does not parse, the date
falls back to the pull's day and the line stays date-only. The note title comes
first, else the first non-blank text line (inner whitespace collapsed, one
leading `- `/`* `/`• ` bullet stripped, then removed from the children), else
the first list item, else a `Google Keep image note` fallback when attachments
exist, else an `Untitled Google Keep list (N items)` fallback
(`1 item` singular). A URL-bearing note gets a linked `💡` immediately after
the escaped task description, titled `Open in Google Keep`; missing, empty, or
blank URLs omit the icon. The task's
`[created_at:: YYYY-MM-DDTHH:MM] [created::YYYY-MM-DD]` pair remains after
the icon, both derived from Keep's local creation instant. Children use the target note's indent unit (what
`bob capture` would use); list children nest one level deeper when indented
or checked. Copied pictures are embeds in Keep's order (see
[Pictures](#pictures)), and a picture that can never be copied gets a
`⚠️ 1 image stays in Google Keep (<kind>): <message>` line in its place.
Attachments that stay in Keep share one summary line
(`📎 N image(s)/drawing(s)/audio clip(s)/file(s) stay(s) in Google Keep`,
with unknown kinds as `other` → `file(s)`), after the pictures. OCR text
nests under the line of the attachment it came from; copied pictures carry
none. Labels appear as one ordinary
`- 🏷 label, ...` child. Revisions append `· revised` to the task description.
There is no bookkeeping in the Markdown: no replacement comment, hidden
field, encoded block ID, or marker in the link URL/tooltip. Ordinary pulls
never rewrite existing tasks. Source URLs percent-encode Markdown delimiters,
quotes, backslashes, and whitespace, so crafted destinations cannot break
the link. Keep text escaping still neutralizes spoofed `%%gkeep:…%%` text
even though Bob emits no markers.

Escaping: `#task` tokens → `\#task`; `#agent`, `#agent_plan`, and
`#agent_research` in any case, also before punctuation (`#agent.`) →
`\#agent`, so a tag typed in Keep never [requests an agent](agents.md)
(`#agents`, code, and links stay as typed); trailing ` ^id` block ids
(including a caret starting the text or following Unicode whitespace/NBSP) →
`\^id`; `%%` → `%&#37;`; every colon in runs of two or more (`:::` →
`\:\:\:`); child-leading `#{1,6} ` headings (including a bare `#`–`######`
with nothing after it), `>`, `N.`/`N)`, `|`, `+ `/`- `/`* ` (including a bare
`-`/`*`/`+` child), thematic breaks (`---`/`***`/`___`, spaces allowed), and
code fences (leading ` ``` `/`~~~`) gain a leading backslash.

```markdown
- [ ] #task Call dentist
      [💡](https://keep.google.com/u/0/#NOTE/example "Open in Google Keep")
      [created_at:: 2026-10-10T08:42] [created::2026-10-10]
  - Ask about the crown
```

## Import history, ledger, and journal

New imports emit no markers. Import history lives in versioned
`.bob/gkeep/imports/<transaction-id>.json` files inside the vault (ordinary
tracked vault data, immutable completed records). A pull writes one file per
destination note.
A prepared entry holds the intended marker-free block plus source
id/fingerprint/URL; the transaction carries before/after file SHA-256 values
and baseline occurrence counts. Verified receipts are compact (ids,
fingerprints, source URLs, original paths, initial block digests, destination
digest) with intended text removed. An entry's optional `attachments` list
names every Keep attachment the import settled
(`{"id", "path", "sha256"}`, with `path` and `sha256` only on a copy bob
made); entries from before pictures were copied have no list. A note whose
text matches a receipt but which has an attachment the list doesn't name is
`revised`, not `pending`, so a picture added after import is never archived
unseen. If crash recovery finds a listed copy missing or changed, the
receipt is finished without that attachment, and the next pull imports it
again. An optional `handoff`
(`{"block_id", "machine", "at"}`) marks a task that `bob gkeep sync` wrote for an
agent: its block ID, the machine it is for, and when it was written, in UTC. It is
in the prepared entry already; versions of Bob from before `sync` ignore it.
Malformed store files fail before any
task write or archive; an absent store is valid for a pre-upgrade vault.
Read-only commands never create the store. In a Git vault every written note and
the records commit together (ignored metadata fails instead of force-adding);
non-Git and `--no-commit` still require durable receipts before archival.
`--no-commit` is not a workaround for a Git-synced vault: history must travel
with the imported tasks.

A vault that ignore-allowlists by extension (root `*` plus `!*/`, with JSON
allowed only under `.obsidian`) must also allow the receipt files:

```gitignore
!/.bob/gkeep/imports/*.json
```

`!*/` already supplies directory traversal. If a parent directory is excluded
(for example `.bob/`), add traversal exceptions for each ancestor
(`!.bob/`, `!.bob/gkeep/`, `!.bob/gkeep/imports/`) before the leaf `*.json`
rule; the leaf exception alone is not enough. Bob never force-adds receipts or
edits `.gitignore`. When a path is ignored, the error names the source file,
line, and pattern, and a JSON failure keeps
`{"schema_version":1,"ok":false,"error":{"kind":…,"message":…,"hint":…}}`.

Inspect a prospective receipt with quiet `git check-ignore` (exit 1 means the
path is not ignored):

```bash
git -C "$BOB_DIR" check-ignore -q -- .bob/gkeep/imports/probe.json; echo $?
git -C "$BOB_DIR" check-ignore -v -- .bob/gkeep/imports/probe.json
```

After allowing the path, retry `bob gkeep pull`. Leave any receipts from a
prior attempt in place so the retry can commit them. `bob gkeep pull --dry-run`
previews Markdown and does not prove the commit step. Do not move or delete
receipts or pass `--no-commit` to skip Git tracking on a synced vault.

**Legacy marker (read-only).** `%%gkeep:v1:<id>:<fp12>%%`, formerly on an
indented, non-bullet final continuation of the task block. Bob no longer
emits markers; existing markers are removed by `bob gkeep migrate-markers`.
Legacy reads remain: a marker stays authoritative for its task. Ids are
percent-encoded outside `[A-Za-z0-9._-]`; parse regex:
`%%gkeep:v1:([A-Za-z0-9._%-]+):([0-9a-f]{12})%%`. History checks an exact
`(id, fp)` in either receipts or markers before checking either for another
revision; a stale marker never outranks a newer exact receipt. Prepared
records never authorize archive. A bare hand-written Keep link without
history neither suppresses an import nor authorizes archival.

**Fingerprint.** `KeepContent {title, text, items: [KeepItem {text, checked,
indented}]}` serializes with `serde_json::to_string` in exactly that field
order; `fp` is the first 12 lowercase hex digits of its SHA-256. Attachment
OCR text is excluded, because it can arrive asynchronously and must not make
a note look revised. The `title` is the one without a [title mark](#title-marks),
for the same reason.

**Ledger (legacy markers).** A scan over every `.md` file in the vault,
including `done/`, skipping the always-excluded note directories. A cheap
`contents.contains("%%gkeep:")` pre-filter skips files without markers; each
hit records `{id, fp, path, line}`. Verified receipts plus markers stay
idempotent across hosts with no local state: copy or clone the whole vault
including `.bob/gkeep/imports/` to a second host with empty local state and
a pull adds nothing; the same holds after task movement/completion, while a
changed Keep revision writes anew. More than one ledger entry with the same
`(id, fp)` warns, naming each `path:line`. Multiple proofs of one import are
one history entry, not a duplicate warning.

**Journal.** `$XDG_STATE_HOME/bob-cli/gkeep/journal.jsonl` (directory `0700`,
file `0600`), append-only and fsynced per batch. Records look like
`{"ts","event":"written"|"ref_created"|"archived"|"archive_refused"|"marked","id","ref","fp","path","commit","status","url","parent"}`.
It never stores note bodies. `path` is the note the task went to. A `marked` record
is a [title mark](#title-marks) that `sync` changed on this host: `mark` is the new
one, or absent when it was taken off, and `over` is the one it replaced. When the
last recorded mark is missing from the title, you took it off. `path` is empty for a
note without a task. A `written` record acts as a lower-priority
ledger entry: the backstop for a task whose marker was deleted during triage
while the note was still in Keep. A `ref_created` record (with the intake
PDF or existing ref note in `path`, the clipped URL in `url`, and the
selected canonical route in `parent`) covers a clipped link the same way: a
re-pull archives it without clipping or re-prompting again, recovering the
parent for reports. Older journal lines carry no `parent` and still load. An
older bob reading a newer journal counts `ref_created` and `marked` lines as
corrupt and warns.

**Archive guard.** Every archive target carries the note's content plus its
live attachment count (`expect_attachments`) and, when Keep named them, its
attachment ids (`expect_attachment_ids`). The adapter refuses the archive
with `changed` when any of them differs, so an attachment added or swapped
mid-pull keeps the note in Keep. The title it compares is the whole one, mark
included.

**Title guard.** The adapter's `retitle` op takes `{"id", "expect_title", "title"}`
per note and answers `retitled`, `changed` (the title is no longer `expect_title`),
`missing` (gone or in the trash), `shared`, or `error`. It never looks at the body.

**Presentation.** A legacy marker stays authoritative for its task.
Otherwise the task's generated 💡 link is matched to the exact emitted URL
in import history (shared encoder/parser, adapter id stored separately); an
unambiguous initial block-digest match may identify a URL-less task. Edited
or ambiguous tasks keep `keep_id`/`keep_state` null rather than attributing
another note's identity. The human table collapses the generated link to 💡
and shows `↺ still in Keep` when identity is known; JSON keeps the full link
and existing field names. Link recognition never creates history.

## Migration

`bob gkeep migrate-markers` is the explicit offline migration for existing
markers. It needs no credentials, adapter, snapshot, network, or configured
target; it walks eligible vault task blocks (including completed and moved
tasks, skipping excluded dirs). Default applies the migration; `-d` reports
exact proposed removals and affected paths with zero writes and no metadata.
It deletes standalone indented marker-only lines entirely and, for the older
`- Source: … %%gkeep:…%%` child, removes only the valid marker token and its
generated separator space, preserving links and text. User comments, code
examples, malformed markers, and tokens outside recognized positions stay;
ambiguous or conflicting markers are retained and reported. Every other byte
(task state, links, children, indentation, CRLF/LF, final newline,
permissions) is preserved. Evidence persists before its marker is removed, so
a crash before cleanup is safe to rerun with no extra import; races leave the
marker recoverable. Only changed notes and generated records commit; a clean
rerun writes nothing and creates no commit.

`bob gkeep migrate-tasks` is a separate offline repair for existing open
tasks. It converts only recognized generated `Source:` children to the
compact `[💡](URL "Open in Google Keep")` task link, keeps labels as a
`🏷` child, moves a proven `revised` flag onto the task line, and removes
the generated timestamp and supported marker. It also removes a redundant
Source child when the matching bulb is already present, or a standalone
marker when the task already has that bulb. URL-less legacy imports may
lose their generated Source wrapper and marker without receiving an invented
link. Marker-backed edits preserve the exact `(id, fp)` in the import store
before changing Markdown. Every changed note also gets an exact-image receipt
under `.bob/gkeep/migrate-tasks/` for crash recovery and commit retries; this
separate journal keeps marker-free cosmetic edits out of the Keep import store
so older pull binaries continue to read it.

The command scans Markdown in the selected vault, including moved open tasks
under `done/`, and follows configured open status types. It excludes closed
tasks, code examples, frontmatter, quotes, and comments. Ambiguous ownership,
different destinations, malformed metadata, or extra Source descendants are
retained and reported for review. It needs no Keep config, credentials,
adapter, or network access. Preview exact proposed edits with
`bob gkeep migrate-tasks -d -f json`; apply with `bob gkeep migrate-tasks`.
Both modes preserve task semantics and use the existing GKeep locks and
scoped vault commits. The journal's before and after file hashes let a rerun
recover a crash between marker cleanup and receipt finalization.

Use `migrate-tasks` for full visual cleanup on open tasks. Keep
`migrate-markers` for marker-only cleanup across every eligible status.

## Exit status

- `0` — success, including "nothing to pull".
- `1` — runtime failure: auth rejected, a sign-in that Google did not finish, network,
  adapter crash or timeout, lock contention, verify or commit failure, unresolved
  migration candidates, a note held in Keep because its pictures did not download, or
  any note that could not be archived.
- `2` — usage or setup error: clap usage errors, missing or invalid `gkeep`
  config, unknown or ambiguous `--id`, a missing note that a task was going to,
  a refused agent request, `uv` not found, or no stored token.

Errors print `bob gkeep <cmd>: <message>` to stderr (red `error` prefix on a
TTY) with an optional dim `  hint: …` line, for example
`hint: run \`bob gkeep login\``. In JSON mode, failures print
`{"schema_version":1,"ok":false,"error":{"kind":…,"message":…,"hint":…}}` to
stdout.

`bob gkeep sync` exits 0 when it stopped early on purpose, and when a note waits
or needs a fix. It exits 1 when a task could not be written or committed, when
Google refuses the sign-in, when Google has not finished one
[for 60 minutes](#failed-sign-ins), and when Keep has been out of reach for 15 minutes.
A [title](#title-marks) that has to wait for the network, a sign-in, a rate limit, or
another download is no failure; one that Keep did not take for another reason exits 1,
with every task in place. A host that is not `agents.writer` exits 2 with `kind: "not_writer"`, and an agent
exits 2 with `kind: "agent_request_refused"`. See [When it runs](#when-it-runs).

`bob gkeep status` exits 0 whenever it prints a status document, because
states such as `offline`, `locked`, and `auth` are data, not failures. It
exits 2 for clap usage errors (such as a bad `-m` duration) and for an
unreadable or invalid `gkeep` config; under `-f json` the config error is
the generic error document with `kind: "config"`.

## JSON output

Every JSON document carries `schema_version: 1`.

`list -f json`:

```json
{
  "schema_version": 1, "ok": true,
  "keep": {
    "account": "bryanbugyi34@gmail.com", "fetched_at": "2026-09-27T21:14:03Z",
    "notes": [{
      "id": "…", "ref": "3f9c2e1", "kind": "note|list",
      "title": "…",
      "state": "new|pending|revised|waiting|queued|launched|refused|withdrawn|problem|held|empty|pinned|shared|archived",
      "stuck": false, "handoff": {…} | null,
      "pinned": false, "shared": false, "archived": false,
      "labels": ["errands"], "created": "2026-09-27T21:14:03Z",
      "edited": "…Z", "url": "https://keep.google.com/…|null",
      "fingerprint": "3f9c2e1d0a7b",
      "lines": 0, "items_open": 0, "items_checked": 0, "attachments": 0,
      "images": 0
      // only on notes a pull would clip:
      // "clip": {"url": "…", "display": "…", "verdict": "not_found|…"}
      // only on tagged notes, one of:
      // "route": {"note": "fleet.md", "matched": "stem|alias:tailnet",
      //   "task": "…", "agent": false, "hint": "…"}
      // "route": {"note": "fleet.md", "matched": "…", "task": "…",
      //   "agent": true|false, "machine": "apollo|null", "recipe": "…"}
      // "route": {"problem": {"kind": "unknown_project", "title": "…", "hint": "…"}}
      // "route": {"hint": "## needs #+project"}
    }]
  } | {"error": {"kind": "…", "message": "…", "hint": "…|null"}} | null,
  "vault": {"path": "gkeep_inbox.md", "tasks": [{
    "line": 7, "status": "[ ]", "description": "…",
    "created": "2026-09-27|null",
    "keep_id": "…|null", "keep_state": "new|…|null"
  }]} | null,
  "summary": {"new": 0, "pending": 0, "revised": 0, "skipped": 0, "duplicates": 0,
    "agents": {"waiting": 0, "queued": 0, "launched": 0, "refused": 0,
      "withdrawn": 0, "problem": 0, "held": 0}}
}
```

`handoff` is there when the note was handed to an agent, whatever its `state`:

```json
{
  "destination": "fleet.md", "block_id": "rotate-relay-key",
  "machine": "apollo", "handed_over_at": "2026-12-23T20:02:00Z"
  // launched: "agent": "bob-cli-15k", "launched_at": "2026-12-23T20:14:00Z",
  //   "launched_on": "apollo"
  // refused: "detail": "daily cap of 12 reached", "hint": "…|null"
  // withdrawn: "reason": "closed|gone|untagged", "detail": "…"
}
```

`stuck` says that a sync should have [got to the note](#notes-that-are-stuck) by now.

`attachments` counts every attachment; `images` counts the pictures a pull
would copy. `route` says what the note's [tags](#tags) mean: `task` is the
task's name without them, `agent` says whether the note has `##`, and `hint`
names a tag that does nothing. `machine` and `recipe` are there when the note has a
recipe; `machine` is `null` when the note names none, even though its block will name
the default one. `keep` is `null` for `-s vault`; `vault` is `null` for `-s keep`. A Keep
snapshot failure reports `keep: {"error": …}` with `ok: false` and still
prints the vault; config, token, and adapter-resolve failures print the
generic error document instead. A missing target in JSON gives `tasks: []`.

`pull -f json`:

```json
{
  "schema_version": 1, "ok": true, "dry_run": false,
  "archive_enabled": true, "commit_enabled": true,
  "target": "gkeep_inbox.md", "commit": "<40-char-sha>|null",
  "notes": [{
    "id": "…", "ref": "3f9c2e1", "title": "…",
    "state": "new|pending|revised|waiting|queued|launched|refused|withdrawn|problem|held|empty|pinned|shared|archived",
    "action": "write|write_revision|archive_only|create_ref|leave|skip",
    "skip_reason": "empty|pinned|shared|archived|null",
    "stuck": false, "handoff": {…} | null,
    "destination": "dev.md|null", "written": true,
    "archive": "archived|already_archived|changed|missing|error|not_requested|not_attempted",
    "detail": "…|null",
    "images": [{"kind": "image|drawing",
      "outcome": "copied|reused|would_copy|held|failed_retryable|failed_permanent",
      "path": "img/…", "size_bytes": 0, "sha256": "…",
      "error": {"kind": "…", "message": "…", "retryable": true}}]
    // only on tagged notes: "route", as in `list -f json`
    // only on URL-only notes:
    // "clip": {"url": "…", "display": "…",
    //   "outcome": "created|already_in_library|already_queued|failed_retryable|failed_permanent|would_clip",
    //   "pdf": "…", "note": "…", "intake": "ingested|queued",
    //   "queue_reason": "…", "existing": "…",
    //   "error": {"kind": "…", "message": "…", "retryable": true}}
  }],
  "markdown": "…|null",
  "summary": {"written": 0, "archived": 0, "skipped": 0, "failed": 0,
    "agents": {"waiting": 0, "queued": 0, "launched": 0, "refused": 0,
      "withdrawn": 0, "problem": 0, "held": 0},
    "refs": {"clipped": 0, "already_in_library": 0, "already_queued": 0,
      "failed_retryable": 0, "failed_permanent": 0},
    "images": {"copied": 0, "failed_retryable": 0, "failed_permanent": 0}},
  "error": {"kind": "…", "message": "…", "hint": "…|null"}
}
```

`commit` is the full 40-character SHA, or `null`; never a short SHA.
`target` is `gkeep.target`; `destination` is the note this note's task goes to,
or `null` when the pull files no task for it (a clip, a skip, or a note that is
already in the vault). `error` appears when the adapter fails during archive or a
destination could not be written. With several failures it is the adapter's, else
the first destination's; each note left behind has its own reason in `detail`.
`markdown` is every inserted block (also on archive failure), grouped by
destination in name order; it is `null` when nothing was written. The action `leave`
is for a [note for an agent](#notes-for-agents) that stays in Keep; `skip_reason` is
`null` on it. `handoff` and `stuck` are as in `list -f json`, and `summary.agents`
counts notes by `state`. The `archive`
values mean: `not_requested` for skipped and left notes and whenever archiving is
disabled with `-n` (including dry runs); `not_attempted` for dry runs with
archiving enabled and whenever archiving was never reached; the rest as
listed. `-q -f json` prints nothing on success.

`images` lists the pictures of a note the pull writes or holds, and is empty
otherwise. `path`, `size_bytes`, and `sha256` appear on `copied`, `reused`,
and `would_copy` rows; `error` appears on failures. A `held` row downloaded
fine, but another picture of the same note holds it in Keep, and that note's
`detail` names the failure and `-I`. `summary.images.copied` counts pictures
on verified writes.

Dry runs report `written: false` per note and `summary.written: 0` with the
preview in `markdown`; a dry run with a held note reports `ok: false` and
exits 1. An archive crash reports exactly one document with
`ok: false`, every due note as `archive: "error"` with the adapter message
as `detail`, and the top-level `error` object.

`sync -f json`:

```json
{
  "schema_version": 1, "ok": true, "dry_run": false,
  "skipped": {"reason": "off|busy|rate_limited|signin|offline|locked", "message": "…"} | null,
  "commit": "<40-char-sha>|null",
  "notes": [{
    "id": "…", "ref": "3f9c2e1", "title": "…",
    "state": "handed_over|queued|launched|refused|withdrawn|waiting|held|problem|failed",
    "mark": "⏳ Queued Dec 23 20:02|null", "mark_changed": true
    // handed_over, queued, launched, refused, and withdrawn:
    // "destination": "fleet.md", "block_id": "rotate-relay-key",
    // "machine": "apollo", "handed_over_at": "2026-12-23T20:02:00Z"
    // handed_over: "todos": 0, "images": [as in `pull -f json`]
    // launched: "agent": "bob-cli-15k", "launched_at": "2026-12-23T20:14:00Z",
    //   "launched_on": "apollo"
    // refused: "detail": "daily cap of 12 reached", "hint": "…|null"
    // withdrawn: "reason": "closed|gone|untagged", "detail": "…"
    // waiting: "reason": "recent_edit|image|unfinished", "detail": "…"
    // held: "reason": "shared|pinned|archived|marked|not_tagged", "detail": "…"
    // problem: "problem": {"kind": "unknown_project", "title": "…", "hint": "…"}
    // failed: "destination": "dev.md", "detail": "…"
  }],
  "markdown": "…|null",
  "title_error": {"kind": "…", "message": "…", "hint": "…|null"} | null,
  "summary": {"handed_over": 0, "queued": 0, "launched": 0, "refused": 0,
    "withdrawn": 0, "waiting": 0, "held": 0, "problems": 0, "failed": 0},
  "error": {"kind": "…", "message": "…", "hint": "…|null"}
}
```

`skipped` is set when a run stopped early and exits 0, so `signin` is there only while a
[sign-in that Google did not finish](#failed-sign-ins) is younger than an hour. After
that the run prints the error document with `kind: "signin"`.

`notes` has every note with `##` and a `#+name`, every note that was handed over
and is still in Keep, and in the run that takes a stale `⚠️` off a note without tags,
that note. With `-i` it has the named notes, and one without those tags is `held` with
`not_tagged`. In a dry run, `handed_over` means it would be, and `markdown` is the
preview. `destination` is where the task is now. A `gone` task has the note it was
written to. `machine` is always a name, the writer host for a note without
`#@machine`; `launched_on` is where the agent really ran, by its
[name](agents.md#machine-hosts) or else by its hostname.

`mark` is the [mark](#title-marks) on the title after the run, `mark_changed` says
whether this run changed it (or a dry run would), and `title` never has the mark.
`title_error` says why some titles are not up to date, whether or not that is a
failure.
`unfinished` means an interrupted run may have filed the note already; a dry run
leaves that for the next real run to settle. `error` is there only when a task could not be
written. `-q -f json` prints nothing on success.

`status -f json` is documented under [Status](#states-and-the-json-document).

`doctor -f json` reports `{ok, checks[]}` with
`checks[]: {name, status: "ok|warn|fail|skip", summary, hint}` where `hint`
may be `null` and `ok` is false (with exit 1) when any check fails. Check
names are `config|account|uv|token|adapter|keep|sync|target|git`. The
[`sync` check](#notes-that-are-stuck) is `skip` while `gkeep.sync` is off.

## Security

The master token is equivalent to a password: it lives in `pass` (via
`token_command` / `token_store_command`), travels only over stdin to the
adapter, and never appears in argv, logs, errors, or JSON. Picture
downloads follow Keep's redirect over HTTPS only, in a separate session that
never carries the Keep token, and the signed download links never reach
errors, logs, or JSON. The adapter state
cache, the status cache, and the journal are `0600`; `status` reads the token
without a prompt and never writes it anywhere. The status cache names a refused token
only by a short piece of its SHA-256. Revoke access by removing the Android
device in the Google account.

## Known limits

Rich text and reminders are not carried into the vault. Audio and other
files stay in Google Keep (a `📎` summary line plus OCR text is all that lands
in the task). Keep may serve a picture smaller than the original; the pull
keeps it and warns. The live media endpoint is checked only by Bryan's own
runs, never by tests. Bob has no daemon of his own: `bob gkeep sync` is made for your
crontab on the `agents.writer` host, and draining the inbox is a `bob gkeep pull` that
you run, or that [`bob tick`](tick.md) runs once you give its `gkeep` step an interval.
`bob gkeep status` only observes: it never pulls on its own. A
[title mark](#title-marks) is only as
fresh as the last `bob gkeep sync`, and putting one on sets the note's edit time.

### Google rate limit

Google allows each user 150 Keep sync requests a minute, on all machines together.
An everyday sync takes a request or two. A full download takes one for each page, and
Google decides how much goes on a page, so a big account may need more than one minute's
worth.

- **Retries.** The adapter tries a request that got HTTP 429 three times (2 s, then
  4 s apart). A 403 that names a rate limit counts as `rate_limit`, not `auth`.
- **A download waits for the next minute.** When the limit stops a download that has
  pages already, the adapter waits 60 seconds and goes on, as often as three quarters of
  `gkeep.timeout_secs` allow. After that, or when the very first request is refused, the
  command fails with `rate_limit`.
- **Finished pages are kept.** They go into the state cache every 10 seconds and
  whenever a request fails, so the next command asks only for the rest. If downloads
  keep running into the timeout, that still gets them done, one part at a time.
- **One download at a time.** Every command that reads Keep, dry runs included, first
  takes `state.json.lock` beside the state cache, for as long as the cache is being
  brought up to date. The next command waits for it, within the same three quarters, and
  then starts from what the first one saved. If the wait is too long, the command fails
  with `lock`; `sync` calls that `busy` and exits 0. The lock is per machine, so two
  machines can still use up the limit together.

## Environment

`BOB_DIR` sets the Bob vault directory. It defaults to `~/bob`.

`BOB_CONFIG_FILE` sets the exact config file holding the `gkeep:` section.
When unset, Bob uses `$XDG_CONFIG_HOME/bob/config.yml`, then
`~/.config/bob/config.yml`.

`BOB_GKEEP_ADAPTER` is the path of an executable that speaks the adapter
protocol and replaces `uv run --script …`. It is the test hook: tests point
it at a fake adapter and configure everything else through a temporary
config file.
