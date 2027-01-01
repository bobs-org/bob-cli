---
title: Vault fact cache
description: How Bob caches per-note parser facts for read-only vault scans.
---

# Vault fact cache

Bob's native read-only scanners can reuse parser facts from unchanged Markdown notes.
The shared cache stores inputs derived from one file; each command rebuilds its current
inventory and computes cross-note results after loading those facts. This keeps task
status, dependencies, date judgments, and other runtime results current.

## Storage and identity

Cache files live under
`$XDG_CACHE_HOME/bob-cli/vault-cache/<vault-key>/<namespace>.json`. When
`XDG_CACHE_HOME` is unset, Bob uses `$HOME/.cache`. Each namespace has its own compact
JSON envelope, schema version, and input fingerprint. The envelope repeats the full
canonical vault identity so a hash collision or copied file cannot make another vault
reuse these facts.

Every namespace also includes the Bob package version and running executable identity:
its canonical path, size, modification time, and available Unix device, inode, and change
time. If Bob cannot identify the vault or executable reliably, it scans normally without
reusing or writing cache data. A copied binary at another path therefore rebuilds its
namespace, even when both binaries have the same package version.

Each file entry includes its relative path, size, nanosecond modification time, and,
on Unix, device, inode, and nanosecond change time. When a file must be read, Bob hashes
its bytes with SHA-256. It compares metadata immediately before and after that read; a
file that changes during the read is parsed for the current result but is not stored as a
stable entry. Paths are part of the key because parsed facts can include path-derived
values.

The inventory is always fresh. Each scanner provides its own membership and error policy
when it uses the shared cache (see [Namespaces](#namespaces)).

## Namespaces

| Namespace | Schema | Input fingerprint | Membership | Cached | Recomputed after load |
| --- | --- | --- | --- | --- | --- |
| `tasks` | 2 | Serialized Tasks plugin settings | Case-insensitive `.md`; skip dot-directories and Bob's shared excluded note directories (`.bob`, `.git`, `.obsidian`, `_conflicts`, `_generated`, `_templates`). Includes archived task notes for dependency resolution. | Canonical per-file task facts: raw date strings, authored status symbols, and the per-file hierarchy. | Date validity, current status settings, urgency from the current clock, and dependency state across the full inventory. |
| `snapshot-facts` | 3 | `snapshot-facts-v3` | Notebooks/projects membership: ordinary Markdown, skipping excluded directories. | Per-note frontmatter, and the bodies of notebooks, areas, projects, album notes, and [idea notes](../idea-notes.md). | Album claims, role classification, links, overlays, and whole-vault record-id uniqueness. |
| `project-facts` | 1 | `project-facts-v2` | Project scan membership: typed notes, skipping archives, templates, and non-`.md` names. | Per-file project parsing, typed-note membership, and raw schedules. | Dash visibility, parent resolution, and today's schedule judgments. |
| `ref-note-facts` | 1 | `ref-note-facts-v1` | Reference library members, applying `.assets` and conflict-copy rules. Paths outside the vault parse without the cache. | Per-note frontmatter, annotation counts, v1 trackers, and managed-embed flags. | Selection, lineage, archive pairing, identity uniqueness, blocked reasons, and optional git dates. |
| `ref-task-facts` | 1 | `ref-task-facts-v2` | Source notes that may contain `#ref` candidates. | Unresolved reading-task and follow-up candidates. | Target resolution, archive residence, capture-route membership, and uniqueness. |
| `dependency-task-facts` | 6 | `dependency-task-facts-v6` plus serialized Tasks settings and the configured agents folder | Every Markdown note included by dependency-task discovery; open-only `*` and `!` inventories skip top-level `done/` and keep its cached entries. | Per-note task rows, block IDs (quoted lines apart), ID suggestions, dependency edges, LINKS entries, idea-note links, schedules, recurrence facts, `#task`, agent links, and `#agent`/SASE-recipe facts on each task line. | Vault-wide locators, basename uniqueness, dependency target resolution, relation target resolution, idea-note owners, picker order, and picker marks. |
| `agent-note-facts` | 2 | `agent-note-facts-v2` | `<agents.folder>/<YYYY>/*.md` (full directory for task pickers; linked-note subset with unrequested entries retained for `capture-related`). | One agent note's `agent`, `bead`, `for_bead`, `task` link, `state_since`, and parsed agent-chip run state (`state`, `origin`, `host`, `dispatch_host`, `observed_at`, `reason`, `evidence`, `missed_changes`, `superseded`). A damaged note has no facts. | Which task a note's `task` names, the order of a task's agent IDs, each picker's rank, machine routing, and time-sensitive Working/Checking pips. |
| `wikilink-facts` | 1 | `wikilink-facts-v2` | Every Markdown note in the vault, skipping dot-directories and Bob's shared excluded note directories. | Per-note `[[` facts: aliases (plus alias warnings), headings, blocks, and outbound link targets. | Path tiers (recomputed from paths) and cross-note inbound counts derived from the cached outbound targets. |
| `archive-pairs` | 1 | `archive-pairs-v1` | Every Markdown note the pair census walks (dot-directories skipped; `done/` included). | Per-note `done_tasks:` / archive `parent:` targets. Unreadable notes stay failures so lookups refuse instead of claiming no pair. | Source/archive bindings, refusals, and orphans. Mutating consumers (`collect-done`, writers) keep a fresh uncached census. |
| `gmail-list-facts` | 1 | Configured mail-folder path | Hidden mail directories are included. Index membership is lowercase `.md` inside the mail folder; backlink input is case-insensitive Markdown across the vault. | Saved-mail frontmatter, note-local wikilink targets, Gmail URL digests, and zorg-generated flags. | Live archive and dead-link journals, account scoping, and the configured link template. |
| `log-recall-facts` | 1 | `log-recall-facts-v2` | Every Markdown note the shared note walk lists, including `done/`; dot-directories, Bob's shared excluded note directories, and album track projections are skipped. Non-UTF-8 and unreadable notes leave no entry and warn on every run. | Per-note managed-log and Gap Note entries with their written stamps, plus exclusion counts. Legacy Schedule entries keep their uncapped transition date. | The cap at Bob's day, deduplication across notes, frecency scores, and recency ranks. |
| `agent_requests` | 5 | `agent-requests-v5` plus Tasks settings | Live notes scanned by `bob agents requests`. | Presence of a live tagged task, presence of a live untagged one that owns a `sase` block, and the open state of each Tasks ID. | Request snapshots, blocked reasons, and parent chains. |
| `note-block-ids` | 2 | `note-block-ids-v2` plus the parsed Tasks settings | The notes that drafts write named rows to, and the other note of each [idea-note pair](../idea-notes.md). Entries of other notes stay. | Every live line that ends in a block ID: the ID, its line, its text, and its task status. Also the note's idea-note links. | Which name of the draft is taken, and the free name to suggest. |
| `reconcile-facts` | 1 | `reconcile-facts-v2` plus the raw Tasks settings bytes (not just the parsed filter) | The reconcile captured read-set. Archive notes loaded on demand after the initial scan keep their direct parse path. | Per-note task lines plus the pomodoro theme and root-area hue inputs derived from the same captured bytes. | Dependency assembly, schedule judgments, journal folding, edits, and reports. |

`stats` and `periods` use no vault-cache namespace. They run a parallel
direct scan (`read_markdown_parallel` plus `parse_markdown_files_parallel`)
over ordinary Markdown — skipping dot-directories plus `_conflicts`,
`_generated`, and `_templates`, including notes the Tasks inventory may
omit — and rebuild archive residence, parent resolution, date validity,
day spans, Gap Time, Gap Notes joins, and clock attribution on every run.
Journal state (`.bob/stats/review/*.jsonl`) is reread every time.

## Loader variants

Callers pick one entrypoint:

- **Strict** (`load_namespace`): used by Tasks. A source-file read or parse
  error is fatal to the command. Cache-storage failures stay silent misses.
- **Lenient** (`load_namespace_lenient`): used by projects, refs, Gmail, notebooks, and
  the archive pair census. Unreadable files leave no cache entry so the next load
  retries; the caller decides which errors are fatal.
- **Read-only lenient** (`load_namespace_lenient_read_only`): used by snapshot loads that
  must not persist, including `bob __complete`. A warm envelope may be reused; a miss is
  parsed in memory and never written. `capture-complete` uses the writable lenient
  loader for `dependency-task-facts` and `wikilink-facts` and is each namespace's
  populating reader. `capture-parse` and `capture-complete` both fill
  `note-block-ids`. `log-recall-facts` is filled by `capture-complete` and
  `bob logs list`. `agent-note-facts` is filled by `capture-complete`, `bob capture`,
  and (for linked agent notes only, via the subset lenient loader that retains
  unrequested entries) `capture-related`, at most once per request; `bob __complete`
  only reads it.
- **Captured-bytes** (`load_namespace_captured`): used by reconcile. The caller already
  holds the exact bytes its read-set preflight will check. The cache never re-reads file
  contents. A hit reuses facts whose stored content digest matches those bytes; a miss
  parses those bytes. One current stat per file gates persistence (trustworthy,
  size-matching, non-racy).

## Revalidation and fallback

Files modified within two seconds of the real filesystem read start are marked racy.
Bob rereads a racy file on the next invocation even when its stat fingerprint matches.
Once a reread is outside that window and metadata stays stable, later warm runs can use
the stored facts without opening the Markdown file. After a required reread, identical
content can reuse parsed facts by digest.

New, deleted, renamed, or edited files are reflected from the fresh inventory and
fingerprints. A warm run that leaves all facts and trust states unchanged does not
rewrite its cache envelope. Cache files with invalid JSON, the wrong vault or build,
or a mismatched schema are ignored and rebuilt. Unavailable or unwritable cache storage
also falls back to the normal parser. Errors reading actual vault notes or settings keep
their normal command behavior.

## Writes and bypass

Cache readers never wait for a writer. Updates use a unique temporary file in the target
directory and an atomic rename, so readers see either the old complete envelope or the
new complete envelope. Only old temporary files owned by the same namespace are swept,
and cleanup runs only when a write is needed.

The cache uses the vault maintenance-lock admission state before creating directories,
sweeping temporary files, or writing an envelope. If maintenance owns the lock, a scan
still returns freshly parsed results in memory and skips persistence. Cache publication
does not acquire the maintenance lock. Shell completion (`bob __complete`) is read-only
for the cache: it may reuse a warm envelope but never creates directories or writes one.

Set `BOB_NO_CACHE=1` to bypass cache reads, writes, directory setup, and cleanup. The
inventory, parser, and post-load calculations still run. This variable controls the
shared vault fact cache and [Log Recall's 30-second catalog](../log-recall.md#catalog-sources);
it does not disable OAuth, script, or other application state.
See [the configuration reference](../reference/configuration.md).

## Measured limitations

These are the residual costs after the note-cache landing (bob-cli-s9.10.1). Exact
medians live in that epic's acceptance artifact.

- Reconcile parsing is about 5% of `task reconcile --dry-run` runtime (warm 4.43 s
  versus bypass 4.68 s on the author's vault); the rest is mandatory capture of the
  read-set.
- `gmail list` is the closest scan to a 3× warm gain (warm 89 ms versus bypass 228 ms).
  A Markdown walk+stat of the same vault is about 34 ms, so most of the remaining warm
  time is list assembly and JSON emit.
- `stats` and `periods` run a parallel direct scan on every invocation, so
  there is no warm envelope to decode: each run rereads the vault, and
  `BOB_NO_CACHE=1` output is identical by construction.
- The drawer and relation-label catalogs are separate per-note indexes. Capture writes
  and relation renames mark only the paths they wrote stale; the next catalog load
  rereads those notes and retains the other cached facts. An unchanged TTL sweep stats
  the current inventory but does not rewrite its cache. Theme-history sweeps likewise
  reread changed daily notes only and leave the catalog, completion, and known-key cache
  files untouched when their contents are unchanged.
- Capture-related open-task discovery reuses the lean task-bearing scan and the
  `archive-pairs` namespace; wall-clock gates are replaced by body-open, census-rebuild,
  and vault-walk counters. Athena warm p95 on this SHA is 312 ms (`buy milk`, 5
  measured runs, private per-binary cache). Mac p95 against the 50 ms budget is
  left to the latency epic's accept phase.
- Task-link completion uses the `dependency-task-facts` namespace, resolving
  `bob-cli-sl`. `capture-complete` populates it; guarded `bob __complete` reads warm
  entries but never writes. Its facts also provide dependency graphs and LINKS rows
  without reopening unchanged notes.
- The archive pair census uses `archive-pairs`, resolving `bob-cli-jg`. Read-only
  consumers (`capture-related`, `ref list`) reuse warm facts; `stats` builds
  its pair index from the scan's buffers. Mutating consumers keep
  `ArchivePairIndex::read_vault`.

## Related

- [Configuration reference](../reference/configuration.md)
