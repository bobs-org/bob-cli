---
title: "Requirements and compatibility"
description: "Tested snapshot plus the minimum Obsidian, platform, and toolchain versions Bob needs."
template: compatibility.html
---

# Requirements and compatibility

Bob runs one Markdown vault through a Rust CLI, Obsidian plugins, and an
optional Mac panel. The snapshot above names the exact revisions this site
was built from. The floors below are the minimum versions readers need.

## Minimum requirements

- **CLI platforms:** Linux and macOS. The CLI, clipboard discovery, and
  browser helpers cover both; Mac-only paths note it where they differ.
- **Obsidian:** 1.8.7 or later. Every bundled Bob plugin manifest sets
  `minAppVersion` 1.8.7, so the floor follows the manifests, not this
  site's builder version. The mounted [Obsidian plugins inventory](plugins/index.md)
  is generated from the manifests, making it the source of truth for this floor
  and current manifest versions.
- **Tasks plugin:** use a current Tasks release with the Dataview task
  format and the `#task` global filter. The native query engine follows
  Tasks 8.4.0 filter behavior for `status.symbol`; the parity fixture and
  goldens run headless without Obsidian. Desktop rendering inside Obsidian
  still awaits a human pass.
- **Rust:** version 1.95.0 or later from the
  [Rust toolchain](https://rust-lang.org/tools/install). The repository pins
  1.95.0 in `rust-toolchain.toml`, and the package declares `rust-version = "1.95"`.
- **Mac Capture (optional):** macOS 26 with Command Line Tools for Xcode
  26+ or Xcode 26+, plus a signed or ad-hoc signed `bob` on `PATH`. See
  [Install](https://bobs-org.github.io/reference/mac-capture/install/),
  [Build](https://bobs-org.github.io/develop/mac-capture/build/),
  [README › Signing](https://github.com/bobs-org/bob-mac-capture#signing),
  and the [protocol compatibility table](https://bobs-org.github.io/reference/mac-capture/protocol/).

## Tested snapshot

The block above the title renders the rolling snapshot from the site
build: per-repository revisions with dirty and branch marks, the build
time and builder, tool versions, and `build.json`. Absent checkouts
report an unknown revision rather than a guessed one, and optional tool
versions appear only when the builder records them.

## Compatibility shims

The installed compatibility binaries map to the preferred interface as
follows:

| Compatibility binary | Preferred command |
| --- | --- |
| `bob_notify` | `bob pomodoro notify` |
| `bob_pomodoro` | `bob pomodoro` |
| `tmux_bob_pomodoro` | `bob pomodoro tmux` |

By default they call the same native Rust implementations as the preferred
commands. With `BOB_CLI_USE_SCRIPT=1`, the notification and Pomodoro
commands and their shims delegate to their embedded shell assets.
Native-only commands ignore the fallback setting. Extracted assets are
cached in a version-and-content-specific subdirectory of
`$XDG_CACHE_HOME/bob-cli/scripts/`. If `XDG_CACHE_HOME` is unset or empty,
the base is `$HOME/.cache`; if neither variable is available, Bob uses the
system temporary directory.

Old top-level spellings remain as hidden aliases. See
[Migration notes](../develop/migration-notes.md).

## Agent requests

`bob agents requests` keeps its schema version and adds `auto: true` to the
[`machine`](../agents.md#writer-pin) of a task whose block says `sase @auto`. Other
requests do not have the key. `known` is still `false` and `source` is still `block`,
so a reader from before this key refuses that one task as an unknown machine and
handles every other request as before.

`bob agents place` and the [note queue](../vault-git-sync.md#queue-records) change
`place_task` version 1 are additions. An enrolled machine with an older Bob does not
list `place_task`, and servers then refuse to pick instead of queueing a change that it
cannot make.

## Capture-language revision

`capture-parse` and `capture-complete` keep `schema_version: 1` and report the
additive top-level `grammar: 70` revision. Clients can use it to distinguish
capture-language updates while continuing to read the same versioned JSON
envelope. Grammar 70 lets note bullets nest as deep as they are
[indented](../capture.md#authored-sub-bullets), each at most one level below the
bullet above it. Drafts that earlier grammars accepted read the same, with these
exceptions. A `%c` deeper than two levels is now filed at its own depth, and a
deep `%p1` or a bullet that skips a level past a `%c` is now refused; earlier
grammars dropped those rows without a word. Under `@notebook+id`, a bullet
nested below another lands one level beneath it instead of two, and a nested
bullet with no bullet above it is refused instead of dropped. In a new
project note, the `%c` of a bullet below the first level lands after that
bullet's children instead of before them. Two `invalid_child_line` messages have new text.

Grammar 69 accepts `%sase:auto` and `sase @auto` in a draft
with [capacity pacing](../agents.md#capacity-pacing) enabled. The machine
span has no hue. A capture reports the resolved name in `machine` and adds
an optional [`machine_pick`](json-capture.md#sase-block-recipes). Saved notes
use the existing named fence format. With pacing off, the reserved word
returns `capacity_pacing_off`. Write `%sase: auto` for literal recipe text.
The setting `agents.capacity_pacing_waits` is an addition that is off by default. With it
on, a capture can also report `machine: "auto"` and a `machine_pick` with the `reason`
`waiting` and no `hue`, and save `sase @auto`. Readers of saved notes from before
[agent requests](#agent-requests) had `auto` refuse such a task.

Grammar 68 is a breaking change: beneath a `!note:block-id`
question, `- record:: no` closes it without a record. `record::no`, without the space, was a plain
detail of the answer before, and so was any other `record::text`, which is
`invalid_question_answer` now. `record:: no` with the space was refused as an unknown
field. `capture-complete` offers `record` and `no` in the field and value menus, and
capture adds `question_declined` and the `decline_edit` of `question_close` and
`question_filed`. Grammar 67 is additive: `x=` accepts a block count of `0`
(`x=question0`) for a past session that
[takes no time](../capture.md#sessions-that-take-no-time), and reports it as
`blocks: 0` with `minutes: 0`. It used to be refused as `invalid_pomodoro_past`.
Grammar 66 is a breaking change for capture editor clients: a
standalone indented `%sase:` or `%sase!` [recipe line](../capture.md#sase-recipes)
beneath a task's first line is now accepted as equal to the inline tail (which
remains valid), while `expand_sase_directive` and `auto_apply.lead` change edit
shape to write that new indented line (`\n  %sase: ` / `\n  %sase:`, or in-place
indentation beneath the task, or turning a child `- %sa` bullet into a recipe
line). A refused child `- %sase: …` bullet now carries a `Make recipe line`
diagnostic rewrite. Grammar 65 is a breaking change: a trailing `^id` on a requirement or
nested note [names that row](../capture.md#naming-a-requirement-or-note), and a
lone `^` there asks for the row's own ID. Both used to be about the bullet's
task. An ID that is already in use, ignoring case, is refused as
`block_id_in_use`.
Grammar 64 is a breaking change for `bob capture` only: tagging a task
`#agent` is refused as `agent_home_required` until the task has a
[home and a name](../capture.md#agent-homes). Every draft parses as before.
Grammar 63 is a breaking change: an answered question files under a
root, so the bullet `root:: NOTE` replaces `topic:: NAME`. Most answers need
neither, because the root of the question's own note is used by itself.
`capture-parse` reports a `topic::` bullet as `invalid_question_answer`, and
`capture-complete` offers `root` in the field and value menus.
Grammar 62 lets a `>` transfer line merge into a record, a notebook,
or a prose section, which grammar 61 refused. `capture-parse` reports those
lines as mode `task_merge`, adds the destination kinds `notebook` and
`note_bullet`, and reports `> @album/` as `incomplete` with the need `record`. The four
`transfer_destination_*` codes stay, with new messages, for the destinations that
take no merge.
Grammar 61 is a breaking change: a `>` transfer line claims its item
before notebooks and records do, so `@a+x > @album/record` and
`@a+x > some text @album/record` are refused where they used to file the whole
line as a record note. `capture-parse` reports a refused destination as mode
`incomplete` with a `transfer_destination_record`, `transfer_destination_album`,
`transfer_destination_notebook`, or `transfer_destination_prose` diagnostic; a
notebook destination was `notebook_holds_no_tasks` before. `\>` keeps the line as
text, and record and notebook text now drop its backslash.
Grammar 60 is a breaking change: whole-draft `/query` and `//query`
are ordinary capture text, so `bob capture` files them instead of refusing them
as Go To searches, and `capture-parse` no longer reports the `task_goto` and
`note_goto` needs. `capture-complete --goto tasks|notes` serves those rows, with
the same `task_goto` and `note_goto` contexts. `capture-rewrite` types `#` for
`/` and `%` for `\` at an empty item start; before, `\` typed `#` there and `/`
stayed literal. The `hash_item_start` alias now reports `key: "/"`.
Grammar 59 lets `%o:<tag>` and one SASE recipe edit share an item
with [notes for the same `@route+id` task](../capture.md#tags), refused before.
The item reports mode and kind `sub_bullet`, and capture adds an optional
[`task_edit`](../capture.md#task-edit). `bob capture --clip '@route+id
%o:<tag>'` now also files the clipboard, so its kind changes from `task_tag` to
`sub_bullet`: omit `--clip` to add only the tag. `capture-parse` adds the
`task_tag_not_applicable` diagnostic for a finished existing-task item that
can't take its tag. Grammar 58 lets a `!note:block-id` that names a question task take
answer bullets, refused as `invalid_task_complete` before and
still refused under every other task. `capture-parse` adds the
`invalid_question_answer` diagnostic. Grammar 57 adds a final `*` to the live `%c` spellings, refused as
`unknown_directive` before. `%c*` asks an editor to read the clipboard through
`capture-rewrite --expand-clip`; its span has `clip.source: "pending"`, and one that
was never expanded is a `clip_not_expanded` error. Grammar 56 adds `%c:<name>` and `%c:<name>!`, refused as
`unknown_directive` before, which file a clip Bob saved earlier. Complete `%c` spans gain
`clip: {source, file, count?}`; `directive` and the outer `count` are unchanged.
Grammar 55 adds the `!` file modifier: `%c!` and `%c<N>!`, refused as
`unknown_directive` before, save clipboard text as a linked file. Grammar 54 is a
breaking change: when `agents.machines` is
configured, `%sase:<machine>` selects an exact configured machine and leaves
the opaque recipe payload after its one separating space. `%sase:#`, `%sase:%`,
`%sase:+`, and `%sase:{` still begin payloads directly. `capture-parse` adds a
colored `sase_machine` span; capture dry runs report `machine` and
`existing_sase_block.machine`. A machine-only `%sase:<machine>` on an existing
task changes its machine and keeps the recipe. Within grammar 54,
`capture-complete` later gained the `sase_machine` context and
`auto_apply.lead`, and `capture-rewrite` the `space_sase_recipe` rule; all
three appear only with two or more configured machines. Within grammar 69,
`auto_apply.lead` and `capture-rewrite` gained the optional `fill`, and the
`sase_machine` candidates an `auto` row without `hue`; both appear only with
`agents.capacity_pacing` on. Grammar 53 is a breaking change: a trailing `^id` on a standalone
task item without an inline `@route` names the new task (previously prose;
`^prj` stays reserved). `&`, `*`, `~`, and `~~` accept draft-local targets
(`-` for the previous task item, `^id` for a named draft task), reported as
`draft_ref` with `resolved_item` / `resolved_text` / `resolved_span` and a
`draft_ref` span; the vault locator fields are omitted on draft entries.
Entries on or naming a new project's task bullets add the optional
`owner_sub_bullet` and `resolved_sub_bullet` indexes; every other entry keeps
its shape.
`capture-parse` reports every `local_ref_*` refusal inline; `bob
capture` wires draft refs in both directions like the matching explicit
locators. It also retires the legacy agent request tags: capture refuses `#agent_plan`, `#agent_research`, `%o:agent_plan`, and `%o:agent_research` with `retired_agent_tag`, and teaches the recipe replacements. Stale `capture.tags` entries for those names are skipped. Grammar 52 is a breaking change: `%sase: <tail>` and a standalone child ```` ```sase ```` fence carry opaque recipe bytes on a new task; on an explicit open `@route+id` target they set or replace the recipe, while `%sase!` clears it. The capture writer places recipes in Zone 3, and dry-run JSON reports the existing state and exact before/after task rows. Parse emits `sase_block_payload` spans with zero-based half-open UTF-8 byte offsets over payload bytes only. Each span has `sase_payload_source` with the physical line start, exact structural indentation prefix, and line ending, including CRLF. Bob markers, routes, links, completion, and rewrites do not interpret payload contents. `schema_version` remains 1. Grammar 51 is a breaking change: a marker-only `@route+id %o:<tag>` is mode `task_tag` and adds a catalog tag to one open existing task without changing its status or other task data. A different stored agent or clock group member refuses with `tag_conflict`; a bare `@route+id` remains Ensure Next. Grammar 50 is a breaking change to the `%o` task directive. `%o:<tag>` writes a configured `#tag` onto the new task its line creates, in typed order; the tag name matches ASCII case-insensitively and is written in its configured spelling. Bare `%o` no longer writes `#off`: write `%o:off`. Editor parse reports bare `%o` (and an empty `%o:`) as incomplete with `needs: ["task_tag"]`, and bare `%o` also gets an Info `incomplete_task_tag` diagnostic whose rewrite is `%o:off`; `bob capture` refuses it with code `incomplete_task_tag`. `%a` is retired before it ever shipped in a release: it refuses with code `retired_agent_marker` and the rewrite `%o:agent`. The `off_clock` and `agent_request` span kinds are replaced by `task_tag_sigil` (over `%o:`) and `task_tag` (over the name), and a resolved `task_tag` span carries `tag` and, when the tag has a color, `hue`. The new diagnostic codes are `tag_not_configured`, `tag_bob_owned`, `incomplete_task_tag`, `retired_agent_marker`, `tag_conflict`, and `misplaced_task_tag`: a `%o:<tag>` that stays task text only because raw reserved tags follow it (`Review %o:agent #off`) refuses, and its rewrite moves the directive last. The Stage-1 `%` menu shows one Tag row (`%o:`, kind `task_tag`) where the `%o` and `%a` rows were. Grammar 49 adds the `%a` agent request task directive, which writes `#agent` onto the new task its line creates (previously `%a` was an unknown directive), and reserves the exact `#agent`, `#agent_plan`, and `#agent_research` tags at the item edge so they are never task types. Grammar 48 makes an exact `+stem` at the token end open with no row selected and returns record-ref `group` as a label with a separate `group_key`. Grammar 47 claims first-level record `- #selector` section groups, reports `record_section` spans and needs, and resolves or creates the matching record H2; `/` aliases the section menu at that bullet start. Grammar 46 recognizes configured single-digit route scopes at ordinary local route slots, reports `route_scope` spans with `needs: ["route"]`, and refuses unresolved scopes before capture writes. Grammar 45 claims `record_ref` for `+` on record note text before `task_parent`, gives `,` its own `record_ref` alias id, and stops the task-type, `/`, and `=` relation menus from opening on record note text. Grammar 44 admits `+stem` record refs in record note text. Grammar 43 restores whole-draft `/query` and `//query` as Go To and makes `\query` and `\\query` ordinary capture text. The item-start alias keys are rewrite-only: an empty task-item start's `\` types `#` and `.` types `@` (see the Sigil alias section of `bob capture-rewrite`); `/` is not an alias at an empty task-item start. An empty task-item start's `.` typing `#` is history from before the restore. Grammar 42 had moved Go To Tasks to a whole-draft `\` token and Go To Notes to `\\`, retired slash queries, and made an empty-item-start `/` type `#`. Grammar 41 scopes `%c` to its physical line: every line's clipboard request files beneath its own anchor, and a bullet holding only `%c` is a slot the clipboard rows replace; previously `%c` was item-wide and every child site folded onto the parent line. Grammar 40 admits the inline Work Log star `x * <text>` (and the
incomplete `x *`) on close and past lines. Grammar 39 admits all-link tails (`@route:id` or `^route:id`) on
past recording parent lines. Link-local session modifiers are refused; Work
Log text stays in authored child bullets. Grammar 38 admits four-digit clock
pins (`x=~HHMM` / `x=~HHMM+`) on past recordings; three-or-more-digit suffixes
were previously reserved.
Grammar 37 adds the `%o` off-clock task directive, which writes
`#off` onto the new task its line creates; previously `%o` was an unknown
directive. Grammar 36 adds the fresh `%f` / `%f0` task directives, which
previously were unknown directives. Grammar 35 replaces the trailing `s:<N>`,
`z:<when>`, and `$<N>` markers with line-owned `%s<N>`, `%z<when>`, and `%p<N>`
task directives at either line edge; the old spellings refuse with
`retired_*_marker` rewrites. Grammar 34 admits authored child bullets under
a note-less existing-task link (`@route:id` or `^route:id`) as task notes,
drawers, and requirements; link closes keep refusing children. Grammar 33
adds the terminal `z:<when>` task snooze marker and the narrow `@route:id!`
snooze-drop spelling (previously literal task text or a block-ID refusal).
Grammar 32 retires ALL-CAPS drawer structure: plain uppercase content remains ordinary, and editor parsing may add the nonblocking `caps_drawer_retired` warning when a nested plain bullet matches a known drawer key. Grammar 31 claims a whole-draft `@route^id` as mode `task_goto` with an additive `goto` payload (found, missing_note, missing_block_id, or duplicate_block_id); previously the same draft was a complete empty-body `task` that execution refused as missing text. Grammar 30 admits whole-bold container drafts for task drawers, project-note sections, `%n` notebook seeds, and record groups; adds `drawer_marker` and title-only `drawer_bullet` spans. Grammar 29 admits requirement bullets: checkbox bullets under a task
or requirement are requirements, nest beyond two levels beneath requirement
chains, report `req_marker` spans with an additive `depth`, and refuse
`req_in_drawer`, `req_parent`, `req_state`, and `req_depth`. Grammar 28 claims whole-draft `//query` as `note_goto` (previously
prose). Grammar 27 adds the additive `record_field` need on record items
with keyless first-level bullets. Grammar 26 adds notebook section bullets
(`- #Section` under a route-only `@nb` list or `%n`) and the additive
`section_action` span field. Grammar 24 restores the established notebook span labels and adds
`notebook: true` to identify those spans without changing other span labels.
Grammar 23 splits `#section^id` into a section selector plus an
optional named bullet ID (a caret inside a quoted title stays title text) and
claims notebook list, global, and forced destinations as notes. Grammar 22
makes sized `Nx` closes execute (older clients parse the size as literal
task text) with an additive `pomodoro_close.size` object.
Grammar 20 claims `@dir/` record routes (older clients parse them as
literal task text) and reports record parse metadata; `capture-complete` adds
`record_field`/`record_value` menus, `-n/--next-missing-field`,
`-F/--record-field KEY`, `record.edit`, `record.assist_version: 1`, and
optional candidate `continuation` without bumping the revision. Grammar 18 treats trailing `+` after a bare start name as later-start
timing (`=fix2+`, `=bugs+2`) and uses `#` for names that end in `+` (`=#c++`).
Grammar 17 adds signed later offsets to whole-item, named, and linked
Pomodoro starts, and reports nonzero `later_units`. Grammar 16 adds offline
Gmail spans, per-item preview data, and saved-thread link substitution at
capture submit. Grammar 8 kept grammar 7's note-pull behavior: an exactly lone
`@route` task-list header is a note pull, `@route` with bullets remains a
list, and a lone `@route#section` remains an empty-list refusal. Grammar 8
also gives `- ^<id>` and `- :<id>` move meanings inside sealed project-note
items. At that position a lone `- ^` or `- :` now needs `project_task_move`
instead of the former `block_id` picker need, so editor clients must handle
that context before enabling the grammar. Grammar 9 adds adjacent target runs
of `@route+block-id` markers at the start or end of a capture line; the run
fills one route slot and applies the same item semantics to each task. Parse
JSON adds `targets[]` for runs and the `duplicate_capture_target` and
`split_capture_targets` diagnostics, without changing `schema_version`.
Grammar 15 adds `<` merge-in grammar, editor parse, and teaching refusals; `bob capture` executes a complete `<` clause as one explicit merge into the new task. Grammar 10 adds `>` transfer lines (`@a+x @b+y > @dest`, always quoted so
the shell keeps the `>`): a complete transfer reports mode `task_move` or
`task_merge` with the `transfer` object and the `transfer_source`,
`transfer_arrow`, and `transfer_destination` spans, while the legacy
`route`/`block_id` describe the destination. A line that used to file the
note `> @dest` now claims a transfer directive, so clients must handle the
new modes before enabling the grammar.

Grammar 11 adds the `^^` project-task move choice to sealed project-note
items. A whole first-level `- ^^` bullet is a move-choice slot, not a
literal task named `^^`. `capture-parse` reports
`project_task_move_choice_marker` and `sub_bullet_move_choices[]`, keeps the
parse complete, and leaves the corresponding `sub_bullet_moves` entry null
so an older client never sees an unfinished `- ^`. `capture-complete` adds
`action_continuation_keys: ["^"]` on a lone `- ^`. `bob capture` adds
`-m/--move-in`, and every capture JSON result carries
`move_choice.supported: true` for capability detection.

The old-bob and old-Mac combinations behave as follows:

| Mac × bob | Behavior |
| --- | --- |
| new × new | Full move-choice flow. |
| old Mac × new bob | The app sends no `--move-in`; bob refuses `move_choice_required` without writing. |
| new Mac × old bob | On the first ⌘↩ for a whole-line `- ^^`, warn `This bob predates - ^^; it would capture a task named ^^ · update bob`. Send `--move-in` only after a preview advertised support. |
| old × old | Unchanged; `^^` remains a literal task. |

Grammar 12 claims whole-item `x=` as a past Pomodoro record: stacks end at
the next five-minute boundary and fill backward, while `!` can trim only an
edge of an older closed row. It adds the `pomodoro_past` mode and object;
clients should treat that as a distinct session operation rather than a
close of the running Pomodoro.

Grammar 13 glues start and past timing to bare Pomodoro names, permits timing
on either side of a bare start name, and retires `@` timing separators and
redundant `#` prefixes. Bare names contain no `-` and do not end in an ASCII
digit; `#` remains for names that cannot be spelled bare.

Grammar 14 records past Pomodoros with an optional segment suffix
(`x=E[s][!][=X]`): `~` starts where the last closed Pomodoro ended, `~n`
starts at segment `n`, `~n+` ends at segment `n`, and `~~` ends where the
first Pomodoro starts. A run hangs from one pin, typed counts stay exact,
untyped counts stop at the segment's far edge, nothing records past now, and
`!` still only trims one edge. Capture JSON gains `pomodoro_past.segment`,
`stack.pin`, and `window.requested_minutes`/`cut`/`wall`/`fit`, all omitted
for unsuffixed drafts.

## Runtime dependencies

Native command execution does not require Bash or Perl. Forced shell
fallback with `BOB_CLI_USE_SCRIPT=1` requires Bash, and the Pomodoro-based
fallback scripts also require Perl.

The documented workflows use these external-tool integrations:

- `obsidian` CLI plus a running desktop Obsidian vault with the Dataview
  plugin only when using `bob query --engine obsidian`
- `git` for `bob vault-sync`, Git-backed `bob task archive`, plugin
  dirty-file checks, plugin deploy-stamp ignore and ancestry probes, and
  the default `bob plugins` repository refresh; remote operations also
  need the credentials required by the configured remote
- `notify-send` for desktop notifications from `bob pomodoro notify`; Bob
  also rings the terminal bell whether or not `notify-send` is available
- platform clipboard tools for `bob capture` clipboard input: `pbpaste` on
  macOS; `wl-paste`, `xclip`, or `xsel` on Linux; or `tmux show-buffer` in
  a display-less tmux session (see `BOB_CLIPBOARD_CMD` in
  [configuration](configuration.md) for the exact fallback order)
- `pandoc` and `xelatex` for `bob ref create` Markdown targets, plus the
  LaTeX packages `bob ref doctor` checks; override pandoc with
  `BOB_PANDOC_COMMAND`. SVG image embeds render as vector PDFs when the
  diagram adapter is available, else a sibling raster or a visible
  placeholder, so rsvg-convert is not required. Doctor prints the
  `tlmgr install` line for any missing packages
- `pandoc` also saves web articles and collections as Markdown with code/link
  catalogs. Without it, web PDF capture can still succeed, but reports
  `source_markdown: none (pandoc unavailable)`; XeLaTeX is not needed for
  this conversion. Reading an existing catalog with `bob ref code` or
  `bob ref links` needs neither renderer
- `pdftotext` from Poppler for `bob ref attach-source` to verify saved or
  candidate Markdown against a library PDF. Search candidates also use
  `pandoc` to record their code/link catalog; `bob ref recatalog` uses
  Pandoc to add links to an existing catalog. Neither command needs XeLaTeX
- `uv` and a discovered browser are optional for Mermaid fences and local
  SVG image embeds in Markdown imports; without them, Mermaid prints as
  source with a visible note and SVG images use the sibling or placeholder
  guard
- `curl` for `bob ref create` PDF URL and arXiv targets; override with
  `BOB_HIGHLIGHTS_CURL`
- `curl` fetches Spotify episode metadata and cover art, plus optional
  publisher notes and transcripts. Then `uv` runs the web-clip adapter with
  a browser (discovery below) to print an episode dossier: a PDF of the
  episode's metadata and text. `pandoc` is optional for saving its Markdown
  source and code/link catalog; missing Pandoc warns but does not block the PDF.
  No Spotify login is required; episode audio is never downloaded
- Audible books and YouTube videos also use `curl` for metadata and artwork,
  then `uv` and a browser for the PDF. YouTube imports work without an API
  key. The optional `highlights.youtube` [settings](configuration.md)
  control extra metadata
- A narration frontend for `bob ref create --listen`, configured as
  `highlights.listen_command` (`sase listen render ...`). Installing Bob
  does not install one. The SASE plugin (`sase plugin install listen`)
  provides `sase listen render {target} -e full -o {audio}`; a direct
  `sase-listen render ...` setting migrates automatically, and
  wrappers/shell programs are rejected
- `uv` plus a browser for `bob ref create` web article targets. `uv`
  fetches Python ≥3.10 and the pinned Playwright, Pillow, and nh3 on first
  run (override the whole spawn with `BOB_WEB_CLIP_ADAPTER`). Discovery
  uses Google Chrome at `/opt/google/chrome/chrome`,
  `/usr/bin/google-chrome`, `/usr/bin/google-chrome-stable`, or the macOS
  Google Chrome app, then Playwright's bundled Chromium, newest installed
  revision first. Bundled Chromium launches by its discovered path, so the
  pinned Playwright's default revision need not be installed (as on apollo
  after revision 1248 replaced 1234). Current macOS Chrome-for-Testing and
  legacy Chromium app layouts are supported. Set `BOB_CHROME` to another
  executable, including a system Chromium package. On Linux,
  `Xvfb` lets it retry bot-protected sites headed; on macOS the retry uses
  an off-screen window
- `bash` for the embedded shell fallback and for sourcing
  `~/.ssh-agent-thing`; the Pomodoro shell fallback additionally uses
  `perl`
- `uv` for `bob gkeep`: it fetches Python ≥3.10 and the pinned `gkeepapi`
  on first run (override the whole spawn with `BOB_GKEEP_ADAPTER`)
- `gog` ≥0.44.0 for `bob gcal`, with a Google Desktop-app OAuth client and
  a read-only Calendar grant established through `bob gcal login`
- `sase` for completion, colors, and diagnostics inside a SASE recipe, in
  Obsidian and Mac Capture. Both apps start `sase lsp` themselves and work
  without it. A SASE build from before 2026-12-22 offers no macros after a
  finished directive, as in `%m:opal #p`, and lists files after plain text
  such as `note:`. Update SASE to fix both
- `pass` for the default `bob gkeep` token store (`token_command` and
  `token_store_command` in the `gkeep:` config section)

No old chezmoi script files are required after installation. Cargo
installs the Rust binaries, and the binaries carry the script assets they
need. Environment variable defaults live in
[configuration](configuration.md).

## Related

- [Install Bob](../start/install.md)
- [Continue in Obsidian](../start/obsidian.md)
- [Continue with Mac Capture](../start/mac-capture.md)
- [Look up Bob](index.md)
- [Configuration](configuration.md)
- [Migration notes](../develop/migration-notes.md)
