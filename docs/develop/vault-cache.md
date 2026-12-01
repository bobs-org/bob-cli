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

The Tasks namespace fingerprints the effective Tasks settings. The `snapshot-facts`
namespace stores per-note frontmatter and retained bodies for vault snapshots. The
`project-facts` namespace stores per-file project parsing, typed-note membership, and
raw schedules; dash visibility and parent resolution are recomputed after load. The
`reconcile-facts` namespace stores per-note task lines plus the pomodoro theme and
root-area hue inputs derived from the same bytes; the raw Tasks settings bytes (not
just the parsed filter) fingerprint its inputs, and dependency assembly, schedule
judgments, journal folding, edits, and reports are recomputed after load. Reconcile
captures every note's exact bytes up front for its guarded read-set preflight and
reuses facts only by the digest of those captured bytes, path, settings, and build
identity through a captured-bytes entrypoint that never re-reads file contents; the
same storage, maintenance-lock admission, and bypass rules apply. Archive notes loaded
on demand after the initial scan keep their direct parse path. The
`ref-note-facts` namespace stores per-note frontmatter, annotation counts, v1 trackers,
and managed-embed flags; the `ref-task-facts` namespace stores unresolved reading-task
and follow-up candidates. Selection, lineage, archive pairing, identity uniqueness,
blocked reasons, and optional git dates are recomputed after load. Every
namespace also includes the Bob package version and running executable identity: its
canonical path, size, modification time, and available Unix device, inode, and change
time. If Bob cannot identify the vault or executable reliably, it scans normally without
reusing or writing cache data. A copied binary at another path therefore rebuilds its
namespace, even when both binaries have the same package version.

Each file entry includes its relative path, size, nanosecond modification time, and,
on Unix, device, inode, and nanosecond change time. When a file must be read, Bob hashes
its bytes with SHA-256. It compares metadata immediately before and after that read; a
file that changes during the read is parsed for the current result but is not stored as a
stable entry. Paths are part of the key because parsed facts can include path-derived
values.

The inventory is always fresh. The Tasks scan includes regular Markdown files with a
case-insensitive `.md` extension, does not follow symlinks, and skips dot-directories
and Bob's shared excluded note directories. It still includes archived task notes
because they participate in dependency resolution. Other scanners provide their own
membership and error policy when they use the shared cache.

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

Tasks facts retain raw date strings and authored status symbols. On every run, Bob
reconstructs date validity, applies current status settings, recomputes urgency using
the current clock, and resolves dependency state across the full inventory. The
per-file hierarchy is cached because it depends only on that note's bytes.

## Writes and bypass

Cache readers never wait for a writer. Updates use a unique temporary file in the target
directory and an atomic rename, so readers see either the old complete envelope or the
new complete envelope. Only old temporary files owned by the same namespace are swept,
and cleanup runs only when a write is needed.

The cache uses the vault maintenance-lock admission state before creating directories,
sweeping temporary files, or writing an envelope. If maintenance owns the lock, a scan
still returns freshly parsed results in memory and skips persistence. Cache publication
does not acquire the maintenance lock. Shell completion (`bob __complete`) also skips
persistence: it may reuse a warm envelope but never creates directories or writes one.

Set `BOB_NO_CACHE=1` to bypass cache reads, writes, directory setup, and cleanup. The
inventory, parser, and post-load calculations still run. This variable controls the
shared vault fact cache; it does not disable OAuth, script, or other application state.
See [the configuration reference](../reference/configuration.md).

## Related

- [Configuration reference](../reference/configuration.md)
