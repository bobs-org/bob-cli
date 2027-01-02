---
title: Bob configuration and environment
description: Configuration file precedence, supported YAML settings, environment variables, and runtime requirements for bob.
---

# Bob configuration and environment

[Obsidian plugin settings](plugins/index.md) are validated separately.

## Configuration file

Bob selects one path by environment variable, even if the file is missing.

1. `$BOB_CONFIG_FILE` when set and nonempty
2. `$XDG_CONFIG_HOME/bob/config.yml` when `XDG_CONFIG_HOME` is nonempty
3. `~/.config/bob/config.yml`

The selected path and `XDG_CONFIG_HOME` expand leading `~` or `~/` only.

```yaml
timezone: America/New_York

properties:
  - name: scheduled
    values: date
  - name: dependsOn
    values: local_task_id
  - name: priority
    values: priority
    schedules: scheduled
    levels:
      - label: P1
        value: high
        min_days: 2
        max_days: 7

plan:
  max_links: 10
  link_unblocked: true
  default_type: CHORE

archive:
  keep_days: 7
  keep_max: 10

types:
  PLAN: blue
  BUILD: yellow
  CHORE: green
```

Missing files use optional-section defaults. `%p<N>` and `bob task reroll`
fail without the `priority` property.

## Supported keys

### `timezone`

| Key | Type and rules | Default or effect |
| --- | --- | --- |
| `timezone` | Valid IANA name such as `America/New_York` | Sets the clock, daily note, and stamps. Unset uses host time and skips automatic snooze sweeps. Invalid names fail. |

A valid `BOB_NOW` overrides `DATE`, which overrides the live clock.
Offset-free values use Bob's timezone; RFC 3339 `BOB_NOW` values preserve the instant.
Created/captured stamps share that zone. Custom `DATE` commands use its `TZ`.
See [Plan](../plan.md).

### `vault`

| Key | Type and rules | Default or effect |
| --- | --- | --- |
| `vault.root_file` | Trimmed `^[a-z0-9_][a-z0-9_-]*$` with a lowercase letter (no `.md`), excluding reserved `area`, `project`, `type`, `bank`, `dash`, `all_time`, `inbox`, `mac_inbox`, `gmail_inbox`, `gkeep_inbox`, `meet_inbox` | `root`. Exact top-level `<root_file>.md` [vault root](vault-format.md#vault-root). |

```yaml
vault:
  root_file: life
```

Unset, `null`, missing, or unparseable config uses `root`. Invalid values or non-mapping `vault` fail startup (exit 2); `bob __complete` fails quietly. Keep the same key across hosts for `bob` and plugins.

### `agent`

`agent.name_env` lists environment variables; the first one set signs agent
record notes: its **value is written into the vault**
([Agent-signed notes](../records.md#agent-signed-notes)).

### `agents`

- `agents.folder` ([agent notes](../agents.md#species)) defaults to `agents`.
- `agents.writer` names the [default owner](../agents.md#writer-pin).
  `sase @machine` overrides it. Updates follow the claim's `dispatch_host` while listed.
- `agents.capacity_pacing` enables [automatic picks](../agents.md#capacity-pacing).
  `agents.capacity_pacing_waits` [delays some](../agents.md#pacing-waits). Both default
  to `false`; each machine's `capacity_pacing`, to `true`.
- `agents.machines` (absent/null for single-host dispatch) requires unique
  lowercase `name` slugs, `label` and `color` (blue, orange, aqua, yellow,
  magenta, green, violet or red). Optional: `hosts` (unshared
  [hostnames](../agents.md#machine-hosts)), `key` (unique letter from the name),
  `gateway_url` (string) and [`sleeps`](../agents.md#capacity-day)
  (default `false`). `auto` is reserved in `name` and `hosts`.
  Any writer must be listed and leads the menu. Only listed machines touch the
  [agent task marker](../vault-git-sync.md#agent-task-marker) during sync.
- Dispatch errors include `config_invalid`, `not_writer` (unset/unauthorized)
  and `wrong_machine` (different owner). List, show and manual binds need no ownership.
- `agents.evidence_link_hosts` allows exact hosts without scheme/port
  (default `[github.com]`). Empty disables links.
- `agents.run_log` (default `false`) allows
  [`bob agents drop --log`](../agents.md#drop-log).

### `properties` and priority windows

Bob reads the first property with exactly `values: priority`.

| Key | Type and rules | Default or effect |
| --- | --- | --- |
| `properties` | Sequence of mappings | No priority fallback; priority rolls require an entry with `values: priority`. |
| `name` | String | Commonly `priority`; required in practice. |
| `values` | Scalar | Set to `priority` on the priority entry. Other values, such as `date` and `local_task_id`, declare the property kind. |
| `schedules` | String | The priority entry must use `scheduled`. |
| `levels` | Nonempty sequence | Ordered priority levels. |
| `levels[].label` | Nonempty string, unique ignoring case | Display label such as `P1`. |
| `levels[].value` | Unique, nonempty string, number, or boolean | Value written in the task's priority property. It cannot contain brackets, `::`, or a newline. |
| `levels[].min_days`, `max_days` | Nonnegative integers; minimum cannot exceed maximum | Inclusive offset window used to roll a scheduled date. |

See [priority and schedule rolls](../plan.md#config) and
[`bob task reroll`](cli/task.md).

### `capture`

| Key | Type and allowed value | Default | Effect |
| --- | --- | --- | --- |
| `capture.max_saved_templates` | Integer, 0–36 | `36` | Maximum saved `%t` templates; `0` disables saving. |
| `capture.clipboard_history` | `auto`, `alfred`, `clipy`, `command`, or `off` | `auto` | `%c<N>` (N ≥ 2). Auto tries Alfred then Clipy (macOS only). `command` uses the next setting. `off` disables history. |
| `capture.clipboard_history_command` | Non-empty list of non-empty strings | Unset | Argv for `command`; Bob appends count and expects newest-first JSON. |
| `capture.type_leads` | Type → one-line lead or `null` | Unset | [Editor title prefix](../capture.md#typing-tasks-with-type), trimmed and validated, ≤64 characters. |
| `capture.type_accelerators` | Type → one ASCII letter from its name, or `null` | Unset | Key in `#`, `=`, and `x=` menus; duplicate letters and clock-tag prefixes warn and are skipped. |
| `capture.copy_template` | Copy-card template string | Unset | Text for `bob capture -y` ([copying text](../capture.md#copying-new-tasks-text-with-copy-text)). |
| `capture.route_scopes` | Mapping of digits `1`–`9` to kinds below | Unset | Restrict `@<digit>` route menus; integer and quoted keys match; invalid entries warn and are skipped. |
| `capture.route_scope_expand` | `off` or `unique` | `off` | Expand a unique filename-stem or `_`/`-` segment prefix in configured scopes. |
| `capture.tags` | Ordered list below | Four built-ins | [Catalog](../capture.md#tags) for `bob tags`, `%o:`, and Task Card Tags. |

Scope kinds: `album`, `notebook`, `prose`, `leaf`, `root`, `project`, `area`.
Unresolved scopes refuse capture ([route scopes](../capture.md#route-scopes)).

```yaml
capture:
  # The %o:<tag> catalog in menu order; the key-absent default is shown.
  # Entries are names (no '#') or {tag, description, accelerator} maps; an
  # accelerator is one letter of the name. The list sets membership, order,
  # descriptions, and accelerators, but agent, off, and on always parse.
  # Retired agent_plan and agent_research entries warn and are skipped.
  # Bad entries warn and are skipped. Quote "off"
  # and "on" for YAML 1.1 readers.
  tags:
    - tag: agent
      accelerator: a
    - "off"
    - "on"
    - hide
```

See [capture templates](../capture.md#saved-templates);
[`bob clipboard`](cli/clipboard.md) diagnoses the history provider.

### `task_templates`

A list of [task templates](../task-templates.md#the-config-block).

### `copy`

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `copy.templates` | List of `{label, template, key?}` | `[]` | Adds rows to the Obsidian `Cmd+Y` Copy card; the CLI ignores it |

```yaml
copy:
  templates:
    - label: Task ref
      key: t
      template: "the ^{block_id} task in the {path}"
```

See [Copy card](plugins/copy-card.md).

### `cabinets`

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `cabinets.<type>.<cabinet>` | `open`, `closed`, or `{ open_up_to: N }` | `closed` | Cabinet first-load; CLI ignores |

```yaml
cabinets:
  all:
    notebooks: { open_up_to: 5 }
  album:
    schema: open
```

See `plugins/cabinets.md`.

### `plugins`

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `plugins.sync` | Sequence of nonempty plugin ids | Unset (sync exits 2) | Only ids `bob plugins sync` deploys; `[]` deploys nothing |

```yaml
plugins:
  sync:
    - bob-ledger-tools
    - bob-navigation-hotkeys
```

Blank, non-string, or duplicate entries are `plugins.sync` errors; `plugins` must be a mapping. See [Bob Plugins](../plugins.md).

### `plan`

Caps report excess. `bob ready --check` exits 3 for crowded notes.
Invalid settings normally cause exit 2 in `bob plan` and `bob ready`.
Invalid `split_lane_sections` fails only `bob plan`. Writers warn and
preserve the layout.

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `plan.max_links` | Positive integer | `10` | Distinct on-clock Task Links in today's open Pomodoros; off-clock links are uncapped. |
| `plan.max_next` | Positive integer | `15` | NEXT lane cap. |
| `plan.max_pending` | Positive integer | `10` | PENDING (WIP) cap, excluding REVIEW. |
| `plan.max_ready` | Positive integer | `100` | Dashboard READY backlog cap. |
| `plan.max_ready_per_note` | Integer, 1–999 | `5` | Ready cap per area or project, overridden by `ready_cap`. |
| `plan.max_review` | Positive integer | `8` | [REVIEW](../plan.md#the-review-lane) cap for In Progress tasks whose agent awaits you. |
| `plan.link_unblocked` | Boolean | `true` | Offer recovered dependents after a managed close. Recovery still runs when disabled. |
| `plan.exempt` | List of nonempty strings | `[PLAN]` | Omit exempt names from `theme_names`. Skip links only for wholly exempt Pomodoros. |
| `plan.split_lane_sections` | Boolean or `null` | Unset | `true` separates [Review, In Progress and Next](../task-status-hooks.md#one-section-or-three). `false` joins them. Unset or `null` preserves each layout. |
| `plan.inventory_labels` | Sequence of nonempty strings | `[LATER, MISC, NEW FEATURES, SASE]` | Labels that warn as open Task types. |
| `plan.default_type` | Type name, `off` or `null` | Unset | Fallback after task, reading and note defaults. Unlisted names apply with a warning. `off` and `null` disable it. |
| `plan.reading_type` | Type name or `off` | `READ` | Reading task suggestion. `off` disables it. Mutually exclusive with `plan.reading_theme`. |

See [plan configuration contract](../plan.md#config) and
[dependency successor offers](../task-dependencies.md#12-successor-offers).

### `archive`

| Key | Type and range | Default | Effect |
| --- | --- | --- | --- |
| `archive.keep_days` | Integer, 1–3650 | `7` | Calendar-day window in which closures may be kept. |
| `archive.keep_max` | Integer, 1–999 | `10` | Recent closures kept per note. `archive_keep: N` overrides it. `archive_keep: off` keeps all except archived copies. |

Invalid archive settings fail `bob task archive` and its nightly step before
planning. See [archive contract](../task-archive.md#command).

### `types` (legacy alias: `themes`)

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `types` | Mapping from task type name to palette slot, `auto`, or empty | Unset | Declares task types and colors. |

Quote numeric and boolean names. Values are palette slots (`blue`, `orange`,
`aqua`, `yellow`, `magenta`, `green`, `violet`, `red`), `auto`, or null (case-insensitive);
`auto` and null fall through to pin, exempt, area, then hash. Invalid values, duplicates,
non-mappings, or setting both `types` and `themes` warn and discard the map in
`bob types list`, `bob plan`, and `bob capture`. Configured colors override pins;
`bob types color` refuses them (`config_color`).

When types are configured, each `+` component of a new [Pomodoro name](capture-syntax.md#equals-named)
must match one. Existing open names remain selectable.

See [task type suggestions](../task-types.md#pt12-type-vocabulary-and-display).

### `questions`

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `questions.type` | Task type name | Required | Identifies [question tasks](../questions.md) by effective type. |
| `questions.album` | Name without `.md` | Required | [Answer album](../questions.md#answer-album) with `root`, `ask` and `answer`. |

Omitted or null disables questions. `bob types list` and captures reading types warn on invalid settings.

### `dependencies`

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `dependencies.blocks_lines` | Boolean | `true` | Show generated BLOCKS lines for open dependents. |

See [task dependency links](../task-dependencies.md#14-blocks-lines).

### `relations`

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `relations.linked_from_lines` | Boolean | `true` | Write `🪢 LINKED FROM` mirrors; `false` removes writable mirrors, suppresses mints, and disables plain-link folding. |
| `relations.linked_from_mentions` | Boolean | `true` | Write inert [(💬 mentions)](../task-relations.md#19-text-mentions); `false` removes writable entries and mints none. |
| `relations.cancel_labels` | Label list | `[]` | [Cancel the source](../task-relations.md#17-cancel-labels) on commit. |
| `relations.complete_labels` | Label list | `[]` | [Complete the source](../task-relations.md#18-complete-labels) on commit. |
| `relations.successor_labels` | Label list | `[]` | With `plan.link_unblocked`, [offer sources](../task-relations.md#20-successor-labels) when Bob parks or completes the target. Later links make no offer. |
| `relations.agent_wait_labels` | Label list | `[]` | [Hold the source's agent](../task-relations.md#24-agent-wait-labels) until the target lands. |
| `relations.merge_labels` | Label list | `[]` | [Merge an open source](../task-relations.md#21-merge-labels) on commit. Explicit task and drawer merges use the first label, defaulting to `merged into`. |

Invalid `linked_from_*` values [warn](../task-relations.md#12-kill-switch-outputs-and-warnings)
and default to `true`. Parked means `[/]` without a Today link.

Matching ignores case, spacing and a trailing colon. Missing or `null` lists
are empty. Other non-lists warn and count as empty. Bob skips invalid entries,
combines duplicates and drops conflicting keys with a warning. Only successor
and agent wait labels may overlap. Invalid wait labels stop `bob agents requests`.
`recurred from`/`recurred to` are reserved. `||` hides suggestions but keeps effects.

Cancel and complete also accept `{label, dependents: free|move}`
([§23](../task-relations.md#23-moving-dependents)); invalid mappings skip whole.
Merge always moves dependents.

### `recur`

`recur.auto_link`: `smart` (default), `all`, `non_checklist`, or `off`.
`smart` [links occurrences](../recurring-tasks.md#occurrence-chain) except
PRE/POST checklists without records or authored IDs. Capture and Pomodoro
closes fall back to `smart` for invalid values.

### `freshness`

Intervals use whole days. Disabling review preserves planning caps.

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `freshness.interval` | Integer, 1–365 | `7` | Ready task confirmation cadence. |
| `freshness.pending_interval` | 1–365 days or `false` | `1` | REVIEW and PENDING (`[/]`). `false` skips both during review. |
| `freshness.next_interval` | 1–365 days or `false` | `1` | NEXT (`[*]`). `false` skips it during review. |
| `freshness.project_interval` | Integer, 1–365, or `null` | `null` | Explicit cadence for `^prj` tasks; null inherits the existing Ready chain. |
| `freshness.rotten_daily_budget` | Positive integer or `null` | `null` (off) | Optional daily allowance for Rotten keep decisions; it never hides tasks. |
| `freshness.decay` | Mapping, `true`, `false`, or `null` | Enabled; 3 keeps | Task-decay settings for repeatedly kept due tasks on each rung. |
| `freshness.decay.keeps` | Integer, 0–999 | `3` | Fallback keeps before a decision is offered on a rung; `0` offers on each due re-confirmation. |
| `freshness.decay.pending_keeps` | Integer, 0–999, or `false` | `keeps`, else `3` | WIP (`[/]`) allowance; `false` counts and displays but never asks. |
| `freshness.decay.next_keeps` | Integer, 0–999, or `false` | `keeps`, else `3` | Next (`[*]`) allowance; `false` counts and displays but never asks. |
| `freshness.decay.ready_keeps` | Integer, 0–999, or `false` | `keeps`, else `3` | Ready (`[ ]`) and P-level allowance; `false` counts and displays but never asks. |
| `freshness.decay.enter` | Nonempty priority label or `null` | `null` | Priority value to enter on an approved decay decision; null uses the interval-aware entry. |
| `freshness.pre_stages` | List of tag names | `[]` (file order) | PRE checklist stages in walk order; staged rows walk first. |
| `freshness.post_stages` | List of tag names | `[]` (file order) | POST checklist stages in walk order; unstaged rows walk last. |

`decay: false` disables asking while retaining keep counts and display. A
rung's effective allowance is its `*_keeps` key, then `keeps`, then 3. The
deprecated `stale_daily_budget` key still works; use
`rotten_daily_budget`. See [freshness fields and configuration](../freshness.md#2-fields-overrides-and-config).

### `highlights`

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `highlights.pre_scan_hook` | String command | Unset | Command run by `bob ref scan` before scanning; `BOB_HIGHLIGHTS_PRE_SCAN_HOOK` overrides it. `bob ref scan --no-hooks` skips it. |
| `highlights.audio_link_template` | String template | `obsidian://open?vault={vault}&file={path}` | URI used for the PDF's audio button. `{vault}` and `{path}` are percent-encoded; empty disables the button. |
| `highlights.audio_library` | Path | `$XDG_DATA_HOME/sase-listen/library`, else `~/.local/share/sase-listen/library` | SASE Listen library searched for companion audio. |
| `highlights.listen_command` | String command template | Unset | Optional `bob ref create --listen` command. It must be a direct `sase listen render {target} ... -o {audio}` invocation; Bob does not run a shell. |
| `highlights.ingest_on_create` | Boolean | `true` | Whether create-time intake files the PDF and reference note immediately when safe. `BOB_HIGHLIGHTS_INGEST_ON_CREATE` overrides it. |
| `highlights.podcasts.enrich` | `auto` or `off` | `auto` | Add publisher notes, chapters, and transcripts (`off` skips feeds). See [Publisher feed](../highlights-create.md#publisher-feed). |
| `highlights.youtube.enrich` | `auto` or `off` | `auto` | Run `/shorts/<ID>`, `ytInitialData`, and Data API enrichment (`off` keeps oEmbed). See [YouTube videos](../highlights-create.md#youtube). |
| `highlights.youtube.api_key` | Non-empty string or unset | Unset | Optional YouTube Data API v3 key; `BOB_YOUTUBE_API_KEY` overrides it. |
| `highlights.audible.chapters` | `auto` or `off` | `auto` | Fetch first-party chapters (`off` skips; failures warn only). See [Metadata ladder](../highlights-create.md#metadata-ladder). |
| `highlights.coordinate_pdf_writes` | Boolean | `false` | Wrap PDF marker writes in macOS `.forMerging` checks; hold while Highlights holds the file. See [PDFs open in Highlights](../highlights-ref-sync.md#pdfs-open-in-highlights). |
| `highlights.table_layout` | `auto`, `records`, or `grid` | `auto` | Default PDF table layout; `bob-records`/`bob-grid` Divs and `bob-tables` override it. See [Tables](../highlights-create.md#tables). |
| `highlights.table_prose_words` | Integer 1–200 | `12` | Prose threshold: minimum words in a column-2+ body cell. See [Tables](../highlights-create.md#tables). |
| `highlights.url_routing.capture` | Boolean | `true` | Queue jobs for eligible bare links in capture. |
| `highlights.url_routing.gkeep` | Boolean | `true` | Clip eligible URL-only Keep notes on pull. |
| `highlights.url_routing.exclude_hosts` | Sequence of host strings | `[google.com, googleplex.com, github.com, x.com, twitter.com]` | Replaces built-in exclusions (`[]` excludes none); matches host and subdomains. |
| `highlights.annotation_task_relation` | String relation label | Unset (off) | When set, each task created from a Highlights `#task` annotation gains a 🪢 LINKS child pointing at its reference's reading task with this label. An invalid label fails scans that create annotation tasks. See [Relation to the reading task](../highlights-ref-sync.md#relation-to-the-reading-task). |

The old `highlights.pre_scan_command` key is rejected; use
`pre_scan_hook`. Invalid URL-routing config warns and leaves the URL as a task.

### `meetings`

| Key | Type and rules | Default | Effect |
| --- | --- | --- | --- |
| `meetings.producer` | String or unset | Unset | Dossier/marker producer; `--producer` overrides it. |
| `meetings.relation_label` | Valid relation label | `notes from` | Inert task-to-event relation; effect-bearing labels refuse. |
| `meetings.status` | `next`, `ready`, `wip`, `read` | `next` | New reading-task status. |
| `meetings.window_days` | Integer, 1–365 | `7` | Default lookback; `--window` overrides it. |

Flag, key, then default. See [Meeting notes](../meeting-notes.md).


### `gkeep`

| Key | Type and rules | Default | Effect |
| --- | --- | --- | --- |
| `gkeep.email` | String containing `@` | Required to connect to Keep | Account identity; `bob gkeep login -e` overrides it once. |
| `gkeep.token_command` | String command | `pass show gkeep/master_token` | Prints the Keep master token. |
| `gkeep.token_store_command` | String command | `pass insert -m -f gkeep/master_token` | Stores the token `bob gkeep login` reads. |
| `gkeep.device_id` | 1–16 hexadecimal digits | Derived from the email | Stable device identifier. |
| `gkeep.target` | Vault-relative `.md` path without `..` | `gkeep_inbox.md` | Destination for tasks without a `#+name`. |
| `gkeep.timeout_secs` | Positive integer | `300` | Adapter timeout in seconds. |
| `gkeep.check_interval` | `Nm` or `Nh` from `5m` to `24h`, or `off` (or `false`) | `30m` | Cache age at which `bob gkeep status -r` re-checks Keep; `off` stops automatic checks. |
| `gkeep.sync` | `off` or `on` | `off` | Reserve [agent requests](../gkeep.md#notes-for-agents) for `bob gkeep sync`. |
| `gkeep.marks` | `off` or `on` | `on` | Whether `sync` puts [marks on titles](../gkeep.md#title-marks). |

`BOB_GKEEP_ADAPTER` replaces the adapter. See the
[Google Keep contract](../gkeep.md#configuration).

### `gcal`

| Key | Type and rules | Default | Effect |
| --- | --- | --- | --- |
| `gcal.account` | String containing `@` | Optional when the isolated `bob-gcal` bucket holds exactly one unique email, else when gog as a whole holds exactly one | Account identity; `bob gcal login -a` overrides it per invocation. Commands prefer the Bob bucket before gog's default accounts. |
| `gcal.writer` | Hostname slug | Unset (this host may write) | The one host label allowed to sync; `doctor` compares it to vault-sync's hostname slug. |
| `gcal.root` | Bare note name | `meet_inbox` | Default `[root::]` for Event Tasks. |
| `gcal.calendars` | `primary`/account-email ids or `{id, mark, root?}` maps | `[primary]` | Calendars to sync; every non-primary one needs a unique `mark`. |
| `gcal.colors` | Mapping of Google event colour names or ids (`lavender`/`1` through `tomato`/`11`) to roots | `{}` | Event-colour root source, checked after an `@route` token and before the calendar's root. Unknown colour keys are a setup error. |
| `gcal.tentative` | `context` or `task` | `context` | Whether a busy Maybe event becomes a context row or an Event Task. |
| `gcal.ack` | `external` or `off` | `external` | Whether the external-event acknowledgement workflow runs; `off` is the kill switch. |
| `gcal.description` | `bullets` or `off` | `bullets` | Whether sync copies event descriptions as Event Task bullets; `off` is the kill switch. |
| `gcal.description_lines` | Integer at least 2 | `8` | Most copied description lines per Event Task, overflow line included; buffer reasons are extra. |
| `gcal.gog` | Absolute executable path; a leading `~/` is expanded | `gog` on `PATH`, then standard install locations | Configured gog executable for Calendar. |
| `gcal.timeout_secs` | Integer greater than 0 | `60` | gog timeout in seconds. |

Missing `gcal:` uses defaults; unknown keys are ignored. A wrong-typed
value exits 2 naming the key, never breaking other config loaders. Every gog child gets `XDG_CONFIG_HOME` set to
Bob's config root: the non-empty value from Bob's environment after `~/`
expansion, or `$HOME/.config`. gog therefore uses `<root>/gogcli`; a macOS
store left under `~/Library/Application Support/gogcli` is not read. Rerun
`bob gcal login` or move `gogcli` into the configured root.
`BOB_GCAL_GOG` overrides `gcal.gog` and `gog` on `PATH`. See the
[Google Calendar contract](../gcal.md#configuration).

### `gmail`

| Key | Type and rules | Default | Effect |
| --- | --- | --- | --- |
| `gmail.account` | String containing `@` | Same rule as `gcal.account`, with the `bob-gmail` bucket | Account identity; `bob gmail login -a` overrides it per invocation. |
| `gmail.writer` | Hostname slug | Unset (this host may write) | The one host label allowed to write; `doctor` compares it to vault-sync's hostname slug. |
| `gmail.body` | `full` or `headers` | `full` | `save` keeps full bodies or headers plus snippet; `doctor` reports the mode. |
| `gmail.folder` | Nonempty relative path without parent segments | `mail` | Vault folder for mail notes. |
| `gmail.link_label` | String containing `{subject}` | `✉️ {subject} · {who}` | Link label template used by save and sync. |
| `gmail.never_save.from` | Sequence of strings | `[]` | Addresses or `@domains` that `save` refuses. |
| `gmail.never_save.labels` | Sequence of strings | `[]` | Gmail label names that `save` refuses. |
| `gmail.pull.inbox` | Safe relative path inside the vault | `gmail_inbox.md` | Older spelling of `gmail.sync.inbox`. |
| `gmail.pull.label` | String or unset | `bob` | Older spelling of `gmail.sync.label`. A missing value falls through to `bob`; an empty string disables sync. |
| `gmail.signature` | `gmail` or `none` | `gmail` | Include the account's Gmail signature in remote drafts, or omit it. The stored-draft preview shows the result. |
| `gmail.sync.inbox` | Safe relative path inside the vault | `gmail.pull.inbox`, then `gmail_inbox.md` | Task file for unrouted threads and route problems. |
| `gmail.sync.label` | String or unset | `gmail.pull.label`, then `bob` | Enrollment label; an empty string disables sync. |
| `gmail.sync.reply_wait_days` | Integer at least 1 | `3` | Calendar days from your send to the awaiting-reply nudge date; changing it never reschedules existing holds. |
| `gmail.sync.route_prefixes` | Sequence of distinct quoted strings without `/` or whitespace | `[]` (no-prefix mode) | A user label `<prefix>/<note>` routes a thread to that area or project note; `[]` routes by any label that names one. |
| `gmail.sync.archive` | `off` or `on`; booleans are rejected | `off` | Sync archives saved messages in enrolled threads after observing open tasks and later finding every linking task closed; requires enabled sync and the writer's modify grant. |
| `gmail.sync.archive_label` | Nonempty, non-reserved Gmail label distinct from enrollment | `<sync label>/closed`; `bob/closed` if sync is disabled | Receipt for Bob-owned archives. Changing it resets observations; already-closed threads need confirmation. |
| `gmail.sync.archive_max` | Integer, 1–4294967295 | `10` | Maximum threads per unconfirmed run. Larger batches and already-closed backlog need `bob gmail sync -c DIGEST` from a `-d` preview. |
| `gmail.gog` | Absolute executable path; a leading `~/` is expanded | `gog` on `PATH`, then standard install locations | Configured gog executable for Gmail. |
| `gmail.timeout_secs` | Integer greater than 0 | `60` | gog timeout in seconds. |

Missing `gmail:` uses defaults; unknown keys are ignored. Wrong types exit
2. Gmail shares [Calendar's gog config root](#gcal).
`BOB_GMAIL_GOG` overrides `gmail.gog`. See
[Gmail configuration](../gmail.md#configuration) and
[archive eligibility and undo](../gmail.md#archive-on-close).

### `snooze`

`snooze.notify` is `auto` (default), `desktop`, or `off`. Invalid values
exit 2 before mutation. See [Snoozed tasks](../snooze.md).

### `notes`

`notes.servers` lists [server hosts](../vault-git-sync.md#conflict-policy) (default none).
They [queue](../vault-git-sync.md#note-queue) dispatch edits and reading tasks once an enrolled machine supports them.

### `gaps`

`gaps.note_prompt` is `1`–`240` or `off` (default `15`).
`gaps.track_empty` is `true` or `false` (default `true`). When false, or
`note_prompt` is `off`, writers insert no new empty gap bullets; an
explicit `bob gaps sync` still prunes childless ones. See [Gap
Notes](../gap-notes.md).

### `tick`

| Key | Values | Default |
| --- | --- | --- |
| `tick.writer` | Nonempty host label | `gcal.writer`, else any host |
| `tick.steps.snooze`, `tick.steps.agents` | Cadence | `5m` |
| `tick.steps.gcal`, `tick.steps.gmail` | Cadence | `1h` |
| `tick.steps.gkeep` | Cadence | `manual` |
| `tick.steps.refs`, `tick.steps.projects`, `tick.steps.tasks`, `tick.steps.ideas`, `tick.steps.tidy` | Cadence | `15m` |

Cadences are integer `m`/`h`/`d` intervals (`5m`–`7d`), `manual`, or `off`
(`false` disables a step). `manual` runs only when named or under
`--all`; `off` prevents execution. Only `bob tick` validates this block's
keys, steps, and values. See [scheduler gates and results](../tick.md).

### `stats`

| Key | Type and allowed values | Default | Effect |
| --- | --- | --- | --- |
| `stats.range` | Range string: `7d`, `4w`, `3m`, `1y`, `Nd/Nw/Nm/Ny`, `all`, or inclusive `YYYY-MM-DD..YYYY-MM-DD` | `4w` | Default report window. |
| `stats.overview` | Sequence of nonempty metric IDs | `[worked, reviewed, done, created, net, review_closed]` | Metric IDs shown in the overview; repeats are deduplicated. |
| `stats.hide` | Sequence of nonempty metric IDs | `[]` | Hides metrics from lists and selection, keeping evaluation. |
| `stats.since` | ISO date `YYYY-MM-DD` | Unset | Lower bound for metric start dates. |
| `stats.numbers` | Up to six mappings: `id`; optional `label`, `from` with `value`/`percent`, `since`, `detail` | `[]` | [Daily tallies](../stats.md#daily-tallies). |
| `stats.collect.host` | Host name | Unset; sources require it | The collecting host. |
| `stats.collect.sources` | Name to `command` (with `{date}`), optional `require`, `timeout` | `{}` | Tally sources. |
| `stats.metrics` | Mapping from ID to metric definition | `{}` | Adds or replaces a metric; see below. |
| `stats.bank_badge` | Boolean | `true` | Badge gate. |
| `stats.bank_chip` | Boolean | Unset | Badge alias. |
| `stats.bank_period` | Boolean | `true` | Period Charts gate. |
| `stats.day_ribbon` | Boolean | `true` | Day ribbon gate. |

Each `stats.metrics.<id>` entry uses `label` plus `kind`: `pomodoro`,
`tasks`, `checklist`, `field`, `journal`, `formula`, or `span`.
`pomodoro` accepts `measure` and `in`; tasks accept `event` and
`task_kind`; checklist accepts `tags` and `measure`; field accepts
`field`, `source`, and `unit`; journal accepts `select` and `tiers`;
formulas accept `expr` and `unit`; span requires `measure: gaps` or
`coverage`. See [stats configuration](../stats.md#stats-config).
Opt in with `overview: [worked, gaps, coverage]`.

Malformed definitions warn without blocking other metrics, but invalid
`stats.numbers` or `stats.collect` entries stop `bob stats collect`.

## `BOB_*` environment variables

Unless specified, empty means unset, paths preserve `~`, and commands split
on whitespace without shell quoting.

### Vault, clock, and state

| Variable | Default or unset behavior | Effect |
| --- | --- | --- |
| `BOB_DIR` | `$HOME/bob` | Default vault root when `--bob-dir` is omitted; `~` expands. |
| `BOB_CONFIG_FILE` | `XDG_CONFIG_HOME/bob/config.yml`, else `~/.config/bob/config.yml` | Exact config file; blank means unset; `~` and `~/` expand. |
| `BOB_DAY_FILE` | `<BOB_DIR>/YYYY/YYYYMMDD.md` for selected day | Daily note override; `timezone` selects the day. |
| `BOB_NOW` | Live clock (configured or host timezone) | `YYYY-MM-DD`, space/`T` timestamps, or RFC 3339 offsets/`Z`; invalid values ignored. |
| `BOB_NO_CACHE` | Shared cache enabled | `1` bypasses shared cache reads and writes for one command. |
| `BOB_PRIORITY_ROLL_SEED` | Time/process seed | Nonnegative integer seed for reproducible `%p<N>` rolls. |
| `BOB_CAPTURE_TEMPLATES_FILE` | `$XDG_STATE_HOME/bob-cli/capture/templates.json` | Exact saved-template shelf file. |
| `BOB_VAULT_SYNC_LOCK_FILE` | `$XDG_RUNTIME_DIR/bob_sync.lock`, else `/tmp/bob_sync.lock` | Shared maintenance lock for sync, nightly, reconcile, reroll, and theme/relation journals. |
| `BOB_VAULT_SYNC_NOTIFY` | Notify on clobbers | `0`/`false`/`no` suppresses desktop notifications (sync clobbers, Gmail archives, unattended `bob ref scan` reverts; `osascript`/`notify-send`). |
| `BOB_VAULT_SYNC_STATE_FILE` | `$XDG_STATE_HOME/bob-cli/vault-sync.json` | Vault-sync status JSON path. |
| `BOB_CLI_USE_SCRIPT` | Native Rust path | `1` selects embedded shell shims where supported ([compatibility shims](compatibility.md#compatibility-shims)). |
| `BOB_MAX_THREADS` | One per CPU | Positive integer cap on parallel scan workers (including `bob ref scan --jobs`). |
| `BOB_PROGRESS` | TTY stderr only | `1` enables line progress on non-TTY stderr (`bob ref create`, `bob gkeep`). |
| `BOB_RUN_RECEIPT` | No receipt | JSON receipt path (existing parent) for every command including shims and EPIPE exit 0: `{"schema_version":1,"exit_code":N,"finished_at":"<RFC3339>"}`. Atomic write; failure warns without altering exit code; panics/signals write none. |

### Capture and query adapters

| Variable | Default or unset behavior | Effect |
| --- | --- | --- |
| `BOB_CLIPBOARD_CMD` | Platform clipboard discovery | Whitespace-split command that prints live clipboard text; takes precedence over `pbpaste`, Linux clipboard tools, and tmux buffer fallback. Runs with a 5-second deadline and a 16 MiB stdout cap. |
| `BOB_CLIPBOARD_HISTORY_CMD` | `capture.clipboard_history`, whose `auto` reads Alfred, then Clipy, on macOS; no automatic provider elsewhere | Command receives the requested total count as its final argument and prints a newest-first JSON array of clipboard strings; the first entry must equal the live clipboard or `%c<N>` refuses. Runs with a 5-second deadline and a 16 MiB stdout cap. |
| `BOB_DATAVIEW_OBSIDIAN_COMMAND` | `obsidian` found on `PATH` | Executable used for `bob query --engine obsidian`. |
| `BOB_DATAVIEW_VAULT` | Obsidian's default vault selection | Vault name or ID forwarded to `obsidian eval`. |

See [capture command reference](cli/capture.md) and
[Dataview query contract](../dataview.md).

### References and integrations

| Variable | Default or unset behavior | Effect |
| --- | --- | --- |
| `BOB_HIGHLIGHTS_LIB_DIR` | `lib` under vault | PDF library dir; relative to vault, `~` expands. |
| `BOB_HIGHLIGHTS_REF_DIR` | `ref` under vault | Reference-note dir; relative to vault, `~` expands. |
| `BOB_HIGHLIGHTS_XLIB_DIR` | `xlib` under vault | Intake dir for unscanned PDFs; relative to vault, `~` expands. |
| `BOB_HIGHLIGHTS_AUDIO_LIBRARY` | `highlights.audio_library`, XDG data, or `~/.local/share/sase-listen/library` | Companion-audio root; `~` expands. |
| `BOB_HIGHLIGHTS_AUDIO_LINK_TEMPLATE` | `highlights.audio_link_template`, then the default URI template | Overrides the PDF audio-button URI; empty disables the button. |
| `BOB_AGENTS_CURL` | `curl` on `PATH` | `curl` executable for `bob agents capacity`. |
| `BOB_HIGHLIGHTS_CURL` | `curl` on `PATH` | Executable for Highlights downloads (PDF, arXiv, Spotify, Audible, YouTube). |
| `BOB_YOUTUBE_API_KEY` | `highlights.youtube.api_key` | Optional YouTube Data API v3 key; non-empty overrides config. Zero-config works without it. |
| `BOB_HIGHLIGHTS_DIAGRAMS` | Render Mermaid diagrams and local SVGs when adapter is available | `off`, `0`, `false`, or `no` skips vector rendering; SVGs still check siblings/placeholders. |
| `BOB_HIGHLIGHTS_INGEST_ON_CREATE` | `highlights.ingest_on_create`, default `true` | `0/false/no/off` disables inline intake; `1/true/yes/on` enables; blank inherits config. |
| `BOB_HIGHLIGHTS_KEEP_WORKDIR` | Remove temporary work files | `1` keeps Markdown, TeX, logs, fonts, and staged assets. |
| `BOB_HIGHLIGHTS_LISTEN_COMMAND` | `highlights.listen_command` | Direct SASE Listen render command template for `bob ref create --listen`. |
| `BOB_HIGHLIGHTS_PRE_SCAN_HOOK` | `highlights.pre_scan_hook` | Hook command override before `bob ref scan`; empty disables configured hook. |
| `BOB_PANDOC_COMMAND` | `pandoc` on `PATH` | Pandoc executable for reference rendering. |
| `BOB_XELATEX_COMMAND` | `xelatex` on `PATH` | XeLaTeX executable for PDF rendering. |
| `BOB_WEB_CLIP_ADAPTER` | Pinned adapter via `uv` | Replaces the web-article adapter invocation. |
| `BOB_WEB_CLIP_TIMEOUT_SECS` | `300` seconds | Adapter timeout; diagram requests scale up to this cap. |
| `BOB_WEB_CLIP_KEEP_WORKDIR` | Remove work files | `1` retains web-clip scratch directory. |
| `BOB_CHROME` | Google Chrome, then Playwright Chromium (newest revision first) | Browser executable for capture and Mermaid rendering. |
| `BOB_REF_JOBS_KICK` | Start background worker on eligible capture | `off`, `0`, or `false` skips worker kick; jobs stay queued for `bob ref jobs run`. |
| `BOB_REF_FRONTMOST_BUNDLE_ID` | Unset | Test override for reading-probe frontmost app bundle id. |
| `BOB_REF_HID_IDLE_SECONDS` | Unset | Test override for HID idle seconds (`BOB_REF_READING_PROBE` or `BOB_REF_FRONTMOST_BUNDLE_ID`). |
| `BOB_REF_INTAKE_LOCK_WAIT_SECONDS` | `60`s maintenance / `30`s scan | Lock wait caps for inline intake. |
| `BOB_REF_PDF_SCAN_BUDGET_SECONDS` | `30` | Internal override for the coordinated-write scan-wide cap. |
| `BOB_REF_PDF_WRITE_BUDGET_SECONDS` | `10` | Internal override for the per-PDF coordinated-write budget. |
| `BOB_REF_READING_PROBE` | Unset | Internal override: `reading` or `away` forces the Highlights reading-activity probe. |
| `BOB_REF_READING_WINDOW_SECONDS` | `30` | Internal override for how recently HID input must be for an `editor_active` hold. |
| `BOB_GKEEP_ADAPTER` | `uv` runs Bob's pinned Keep adapter | Replaces the whole Keep adapter invocation. |
| `BOB_GCAL_ASSUME_TTY` | Real TTY detection | `1` or `true` treats stdin as a TTY for login/logout prompts. |
| `BOB_GCAL_BROWSER` | `open` (macOS), `xdg-open` (Linux) | Non-empty selects browser sign-in and names the opener executable. |
| `BOB_GCAL_CONSENT_SECS` | 600s | Positive integer override for the interactive Google consent window. |
| `BOB_GCAL_GOG` | `gcal.gog`, `gog` on `PATH`, `~/.local/bin`, `/opt/homebrew/bin`, `/usr/local/bin` | Highest-priority `gog` override for `bob gcal` (≥ v0.44.0). |
| `BOB_GMAIL_ASSUME_TTY` | Real TTY detection | `1` or `true` treats stdin as a TTY for login/logout prompts. |
| `BOB_GMAIL_BROWSER` | `open` (macOS), `xdg-open` (Linux) | Non-empty selects browser sign-in and names the opener executable. |
| `BOB_GMAIL_CONSENT_SECS` | 600s | Positive integer override for the interactive Google consent window. |
| `BOB_GMAIL_GOG` | `gmail.gog`, `gog` on `PATH`, `~/.local/bin`, `/opt/homebrew/bin`, `/usr/local/bin` | Highest-priority `gog` override for `bob gmail` (≥ v0.44.0). |
| `BOB_GMAIL_KICK` | Eligible capture starts the background linker | Exact values `off`, `0`, or `false` suppress both enqueue and worker launch. URLs remain available to explicit `bob gmail link` runs. |
| `BOB_GMAIL_LINK_WORKER` | Unset | Internal launch marker: `1` makes `bob gmail link` drain the host-local capture queue under its single-worker lock. Set by capture. |

See [reference jobs](../ref-jobs.md), [reference intake](../highlights-ref-sync.md),
[web article capture](../highlights-clip.md#hosts-and-browsers), and the
[Keep adapter contract](../gkeep.md#configuration), the
[Google Calendar contract](../gcal.md#environment), and the
[Bob Gmail contract](../gmail.md#environment).

### Plugins and shell completion

| Variable | Default or unset behavior | Effect |
| --- | --- | --- |
| `BOB_PLUGINS_DIR` | `~/projects/github/bobs-org/bob-plugins` | Plugins repository root; a leading `~` expands. |
| `BOB_PLUGIN_BACKUPS_DIR` | `~/.local/state/bob-cli/plugin-backups` | Backup directory for overwritten plugin files; a leading `~` expands. |
| `BOB_COMPLETE_DEBUG` | No completion debug file | Appends hidden shell-completion request and response diagnostics to the exact path supplied. |

See [`bob completion`](cli/completion.md), [plugin deployment](../plugins.md),
the [Obsidian plugins reference](plugins/index.md), and the
[plugin deployment guide](../develop/plugins/deployment.md).

Plugin source precedence: `--repo`, enclosing bob-plugins checkout,
`BOB_PLUGINS_DIR`, then `~/projects/github/bobs-org/bob-plugins`.
`--no-pull` skips the default repository refresh. `plugins.sync` controls
which ids deploy; a missing list exits 2. Sync copies files without enabling
plugins in Obsidian.

## Other runtime environment

| Variable | Use |
| --- | --- |
| `HOME` | Home-directory fallback for the default vault, config, and XDG paths. |
| `XDG_CONFIG_HOME` | Base for `bob/config.yml`; defaults to `$HOME/.config`. |
| `XDG_STATE_HOME` | Base for Bob's mutable state; defaults to `$HOME/.local/state`. |
| `XDG_CACHE_HOME` | Base for Bob's local cache; defaults to `$HOME/.cache`. |
| `XDG_DATA_HOME` | Base for SASE Listen audio discovery and shell-completion data; defaults to `$HOME/.local/share`. |
| `XDG_RUNTIME_DIR` | Location of the shared vault-sync lock when it exists, else `/tmp`. |
| `DATE` | Optional clock fallback after `BOB_NOW`: an ISO date/time, or a command whose output accepts Bob's date-time format. A command runs in `timezone` when set. |
| `TZ` | Time zone for the operating system's local clock and calendar formatting. |
| `NO_COLOR` | Any set value disables ANSI colors in terminal output. Wins over `CLICOLOR_FORCE`. |
| `CLICOLOR_FORCE` | A non-empty value other than `0` enables ANSI color even when stdout is not a TTY. Native help and `Styler::detect` honor it. Compatibility shims (`BOB_CLI_USE_SCRIPT=1`) print plain text. |
| `COLUMNS` | Positive integer width for `bob plugins list` and `bob gkeep`; otherwise 100 columns. |
| `PATH` | Discovery for `git`, `curl`, `pandoc`, `xelatex`, `uv`, browser tools, and configured command names. |
| `TMPDIR` | Temporary-directory base for reference rendering scratch files. |
| `WAYLAND_DISPLAY`, `DISPLAY`, `TMUX` | Detect Wayland, X11, or a display-less tmux session when choosing a Linux clipboard source. |
| `SHELL`, `BASH_COMPLETION_USER_DIR`, `ZSH`, `ZSH_CUSTOM`, `XDG_DATA_HOME` | Shell completion installation target discovery. |
| `GIT_SSH_COMMAND` | Passed through to Git; Bob's SSH wrapper is used only when this is unset. |

See [runtime dependency list](compatibility.md#runtime-dependencies)
and each command reference for external tools and command-specific
requirements.

## Mac Capture hotkeys

Bob CLI owns no hotkey. For a Mac menu-bar conflict, see
[Resolve a Mac Capture hotkey conflict](../guides/resolve-mac-capture-hotkey-conflict.md);
live chords are in
[Mac Capture settings](mac-capture/settings.md#hotkey)
and [Keyboard](mac-capture/keyboard.md).

## Related

- [Your first Bob day](../start/first-bob-day.md)
- [Requirements and compatibility](compatibility.md)
- [Plan](../plan.md#config), [freshness](../freshness.md#2-fields-overrides-and-config), and [stats](../stats.md#stats-config) configuration contracts
- [Capture](../capture.md) and [reference library](../ref.md)
