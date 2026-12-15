---
title: Agent notes
description: The agent note species at agents/<YYYY>/<stem>.md, its v1 frontmatter, states, Bob-managed region, inert agent text, and bob agents list/show/update JSON.
---

# Agent notes

This page is the storage and command contract for agent notes. An agent note
names one agent run that Bryan delegated a Bob task to. bob-cli owns the
species (`src/native/agents/`): it parses, renders, and writes every byte Bob
manages, and it knows nothing about the tool that launched the agent. Other
tools reach agent notes only through `bob agents`.

## Species

An agent note lives at `agents/<YYYY>/<stem>.md`, where `<YYYY>` is the launch
year and the stem is the agent's name. `agents.folder` moves the folder:

| Key | Type and rules | Default |
| --- | --- | --- |
| `agents.folder` | Nonempty relative path without parent (`..`) or hidden (`.name`) segments; a trailing `/` is dropped | `agents` |

A missing `agents:` block uses the default and unknown keys are ignored. A
wrong-typed or unsafe value makes every `bob agents` command exit 2 with
`config_invalid`, while Go To Notes falls back to the default folder.
`agents:` is unrelated to the `agent:` signature block for record notes.

The species is classified by folder, like [mail notes](reference/vault-format.md#mail-notes),
not by a configured type: [Go To Notes](capture.md#going-to-a-note-with) lists a Markdown file under
the agents folder as kind `agent` (rank 4). It is **not** a
[property-card](props.md) species in v1, so no `=` editor owns its keys.

The task line links the note once, when the agent is bound. Every later state
change is written to the agent note only, never to the task line.

## Example

```markdown
---
parent: "[[work]]"
agent: bob-cli-k3
run: run-7f3a
task: "[[work#^gkeep-images]]"
project: bob-cli
mode: manual
origin: bind
state: review
state_since: "2026-12-14T19:05:00-05:00"
model: opus
host: athena
launched_at: "2026-12-14T18:33:00-05:00"
ended_at: "2026-12-14T19:05:00-05:00"
outcome: done
summary: Pictures copy into img/
verify: Run bob gkeep pull on a note with a picture
evidence: 2
content: agent-authored
---
<!-- bob:agent:begin v1 -->
> [!success] ✓ Review · since 2026-12-14 19:05
> **Outcome:** done
> **Summary:** Pictures copy into img/
> **Verify:** Run bob gkeep pull on a note with a picture

**Evidence (2)**

- abc1234
- https://github.com/bobs-org/bob-cli/pull/7

**Timeline**

- *2026-12-14 18:33* — running · picked up on athena
- *2026-12-14 19:05* — review
<!-- bob:agent:end -->

## Notes
```

## Frontmatter {#frontmatter}

Bob owns these v1 keys and writes every one, empty (`null`) when unknown, in
this order when it creates a note. Other keys are kept as written, and an
existing owned key keeps its position.

| Key | Meaning |
| --- | --- |
| `parent` | The task's residence note, per the vault rule that notes carry a `parent` |
| `agent` | The agent's name (the file stem) |
| `run` | The run key of the current generation |
| `task` | `[[note#^block-id]]` link to the bound task |
| `project` | The project the agent ran in |
| `mode` | `direct`, `plan`, `research`, or `manual` |
| `origin` | `bind` (a launch gesture) or `dispatch` (reserved for the dispatch loop) |
| `state` | Lifecycle [state](#states) |
| `state_since` | RFC 3339 instant the state was entered |
| `model`, `host` | Where the agent ran |
| `launched_at` | RFC 3339 instant the run started |
| `ended_at` | RFC 3339 instant of the run's first terminal state |
| `outcome` | The agent's verdict: `done`, `partial`, or `declined` |
| `summary` | One-line return summary |
| `verify` | How Bryan checks the work |
| `evidence` | Count of returned evidence items |
| `content` | Always `agent-authored` |

`agent`, `run`, `state`, and `evidence` must parse; a note without them is
damaged and refused.

## States {#states}

All twelve state words are reserved:

| State | Terminal | Written in v1 | Callout |
| --- | --- | --- | --- |
| `claimed` | no | no | |
| `queued` | no | no | |
| `held` | no | no | |
| `running` | no | yes | `[!info] ● Running` |
| `needs_you` | no | no | |
| `review` | yes | yes | `[!success] ✓ Review` |
| `review_thin` | yes | yes | `[!warning] ✓ Review · no evidence` |
| `declined` | yes | yes | `[!note] ⊘ Declined` |
| `failed` | yes | yes | `[!failure] ✕ Failed` |
| `unknown` | yes | yes | `[!question] ? Unknown` |
| `accepted` | yes | no | |
| `dropped` | yes | no | |

`bob agents update` refuses a state this release does not write
(`reserved_state`). Within one run a terminal state never returns to an
active one (`state_regression`), though it may settle into another terminal
state.

## Body {#body}

Bob owns exactly the region between `<!-- bob:agent:begin v1 -->` and
`<!-- bob:agent:end -->`, in this order:

1. The return callout: the state's callout head followed by
   ` · since YYYY-MM-DD HH:MM`, then `> **Outcome:**`, `> **Summary:**`, and
   `> **Verify:**` lines for the facts that are known.
2. The evidence list: `**Evidence (N)**` and one `- item` per entry, or
   `**Evidence** — none: <reason>` for an explicit `no_evidence` return.
   Nothing is shown before the agent reports evidence.
3. The timeline: `**Timeline**` and one `- *YYYY-MM-DD HH:MM* — <text>`
   entry per event, oldest first. Entries are only ever appended.

The `## Notes` section and every byte outside the region and Bob's keys belong
to Bryan and are never rewritten. Line endings and a byte-order mark are kept.

A note whose markers are duplicated, out of order, or unknown
(`<!-- bob:agent:` with another suffix) is damaged: Bob refuses it
(`agent_note_damaged`) and never overwrites it. Markers inside a code fence do
not count. A note with no markers at all gets a fresh region after the
frontmatter.

## Inert agent text {#inert-text}

Agent-authored strings (summary, verify, evidence items, events, and identity
strings) pass through the same inert boundary as Gmail sender text before
they are written. A stray `#task` or other tag, a `[k:: v]` field, a
`[[link]]`, a Templater `<% %>` opener, an HTML comment, `%%`, or a trailing
`^id` renders as visible escaped text and never becomes a task, field, link,
tag, or marker. Multi-line text collapses to one line, and a line-start
character that would open a list, heading, or quote is escaped.

## Commands {#commands}

`bob agents` with no subcommand runs `bob agents list`. Every subcommand takes
`-b DIR` (else `BOB_DIR`) and `-f text|json`.

| Command | Effect |
| --- | --- |
| `bob agents list` | Read-only. Every agent note, newest `state_since` first |
| `bob agents show -a STEM` | Read-only. One agent note |
| `bob agents update -a STEM -r RUN [...]` | Records a state change, return, or event |

`bob agents update` takes any of `-s STATE`, `-o OUTCOME`, `-S SUMMARY`,
`-v VERIFY`, `-E EVIDENCE`, and `-e EVENT`. It rewrites only changed Bob keys
and the managed region, under the vault lock, with an atomic write, and never
commits:

- A state change restamps `state_since`, stamps `ended_at` on the first
  terminal state, and appends one `<state>[ · <event>]` timeline entry.
- `-E` takes evidence JSON from `@FILE`, `FILE`, or `-` (stdin): a list of
  strings, `{"evidence": [...]}`, `{"items": [...]}`, or
  `{"no_evidence": "<reason>"}`.
- A `-r` that differs from the note's `run` is an older generation: one
  `older run <run> · <state>[ · <event>]` entry is appended and nothing else
  changes. The note never regresses to an older run's state.
- Updates are idempotent. An unchanged state adds no entry, and an event
  already on the timeline is not repeated, so a replay leaves the file
  byte-identical.

A missing note exits 2 with `agent_note_missing`: binding an agent to a task
creates its note, not `bob agents update`.

## JSON {#json}

Every `-f json` payload carries `ok` and `schema_version: 1`.

| Command | Shape |
| --- | --- |
| `bob agents list` | `folder`, `count`, `agents[]`, `warnings[]` naming damaged notes |
| `bob agents show` | `agent_note` |
| `bob agents update` | `path`, `changed`, `stale_run`, `state_before`, `state`, `events_added`, `agent_note` |

```bash
bob agents list -f json
```

```text { .no-copy title="Output (one row)" }
{"ok":true,"schema_version":1,"folder":"agents","count":1,"agents":[{"stem":"bob-cli-k3","path":"agents/2026/bob-cli-k3.md","agent":"bob-cli-k3","run":"run-7f3a","state":"running","state_since":"2026-12-14T18:33:00-05:00","terminal":false,"task":"[[work#^gkeep-images]]","project":"bob-cli","host":"athena","mode":"manual","origin":"bind","outcome":null,"evidence":0}],"warnings":[]}
```

A `list` row carries `stem`, `path`, `agent`, `run`, `state`, `state_since`,
`terminal`, `task`, `project`, `host`, `mode`, `origin`, `outcome`, and
`evidence`. `agent_note` carries every [frontmatter](#frontmatter) fact plus
`stem`, `path`, `terminal`, `evidence_reported`, `evidence_items[]`,
`no_evidence` (the reason string, or null), and `timeline[]` as `{at, text}`
with `at` in `YYYY-MM-DD HH:MM`. Unknown facts are null. Agent-authored
strings come back exactly as stored, already inert. `changed: false` means the
file was left byte-identical; `stale_run: true` means the update came from an
older run and only appended a timeline entry.

Refusals print `{"ok":false,"schema_version":1,"path"?,"error":{"code","message"}}`:

| Code | Exit | Cause |
| --- | --- | --- |
| `config_invalid` | 2 | Bad `agents:` config |
| `invalid_agent` | 2 | Stem is empty, padded, hidden, ends in `.md`, or has a path separator, `:`, or control character |
| `agent_note_missing` | 2 | No note with that stem |
| `agent_note_ambiguous` | 2 | The stem exists under more than one year |
| `agent_note_damaged` | 2 | Missing identity keys or damaged markers |
| `reserved_state` | 2 | A state v1 does not write |
| `state_regression` | 2 | A terminal state would return to an active one |
| `evidence_invalid` | 2 | `-E` is unreadable or not one of the accepted shapes |
| `invalid_value` | 2 | `-r` is empty |
| `io_error` | 1 | Read or write failure |
| `lock_busy` | 1 | The vault lock stayed held |
