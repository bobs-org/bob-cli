# Attachment origins

Every image, video, or file bob copies into the vault remembers where
it came from. The `Z` image viewer copies that path back out (`y`) or
turns the link into it (`r`), and `Z` on a bullet holding only an image
or video path imports it through the same copy rules. One loop:
path → embed → path.

This file is the contract every implementation cites. The Rust side is
`src/native/attachments/` (origin journal, resolution, and both
commands) plus the `%c` recording in `src/native/capture/` and the
shared planner in `src/native/capture_clip/`. The JavaScript twins are
the `attachments` api namespace in bob-ledger-tools and the origin
line, chips, pill, and key actions in bob-navigation-hotkeys. If an
implementation disagrees with this file, fix this doc first in the same
change.

## Shared media catalog

This table is the single catalog both repos cite. Extensions are
matched case-insensitively.

| Kind    | Extensions                                           | Directory | Written as           | `Z`                                                        |
| ------- | ---------------------------------------------------- | --------- | -------------------- | ---------------------------------------------------------- |
| `image` | avif bmp gif heic ico jpeg jpg png svg tif tiff webp | `img/`    | `![[img/NAME\|400]]` | Image viewer (decodable types: all except heic, tif, tiff) |
| `video` | mp4 mov webm mkv                                     | `vid/`    | `![[vid/NAME\|400]]` | Video player                                               |
| `file`  | everything else (including m4v, avi, ogv)            | `file/`   | `[[file/NAME]]`      | —                                                          |

The video set is the intersection of the formats Obsidian renders as a
player and the vault's git allowlist: `m4v` renders as a generic file,
`avi` does not play in Chromium, and the live vault `.gitignore`
ignores `ogv`.

## Copy safeguards

`%c` and `bob attachments import` check every source's metadata before
hashing or writing any attachment. At 50 MiB or more, they continue and
report an `attachment_large` warning with the planned vault path and
size. At 95 MiB or more, they refuse the whole operation: vault-sync
would refuse the same file, so Bob will not create an embed that cannot
sync. Capture reports `attachment_too_large`; import reports
`too_large`.

When the vault has a `.git` entry, the shared planner asks Git about all
planned destinations in one `check-ignore` call, including reused files.
An ignored destination is refused because it would stay on this host;
capture reports `attachment_not_synced`, and import reports
`not_synced`. Previews run the same checks. A non-Git vault, an
unavailable `git`, or a Git exit-128 error skips this guard so a Git
problem does not block capture.

Planning hashes source files through a 64 KiB buffer and retains their
paths, sizes, and hashes rather than their bytes. Saves stream to a
temporary file and verify the copied size and hash before installing it.
If a source changes after planning, Bob removes the temporary file and
aborts with `clipboard attachment changed after planning`. Existing
destination comparisons and origin lookups also hash through a bounded
buffer. Small generated snippets remain in memory.

## Origin journal

The journal is `.bob/attachments/<host>.jsonl`, written through
`pref_journal` with the `ATTACHMENTS` namespace (dir
`.bob/attachments`, noun `attachment`). It records origins rather than
preferences, but follows the shared journal rules: each host appends to
its own file, readers union every `*.jsonl` in the directory and never
rewrite them, and bob is the only writer. One event per copied
attachment:

```json
{"v":1,"ts":"2026-11-03T14:28:40-05:00","host":"apollo","kind":"attachment.import","saved":"img/20261103_142837.png","source":"/Users/bryan/tmp/screenshots/20261103_142837.png","display":"~/tmp/screenshots/20261103_142837.png","sha256":"<64 hex>","via":"capture"}
```

- `source`: the absolute path `%c` resolved (it handles quotes,
  `file://`, and `~/`), the canonical Gmail thread URL when
  `via: "gmail"`, or the Google Keep note URL when `via: "gkeep"`.
- `display`: `source` with the writer's home-directory prefix written
  as `~` for local paths (otherwise identical to `source`).
- `sha256`: hash of the copied bytes.
- `via`: `capture` for `%c`, otherwise the import command's `--via`
  value (default `cli`; the viewer passes `zoom`). Gmail imports use
  `gmail` and record a Gmail thread URL as an external origin.
  `bob gkeep pull` uses `gkeep` and records the Keep note URL the same
  way, one event per copied picture; a note without a URL gets none.

Reused destinations still get an event, because the new source is still
this embed's origin. Snippet files (`file/clip-*.md`) get none, because
they are not attachments.

## Resolution

`bob attachments origin <VAULT_PATH>` resolves a vault-relative path
P. If P does not exist, it fails with `not_found`.

1. **Candidates.** First, events whose `sha256` equals P's current
   SHA-256; this survives Obsidian renames and dedupe. If there are
   none, events whose `saved` equals P; this covers a vault copy edited
   after import. If there are none, the result is `origin: null`.
2. **Pick.** Take the newest candidate in writer order that was recorded
   on this host and whose source is present. If there is none, take the
   newest candidate.
3. **State.**
   - Recorded on another host → `elsewhere` (never probed).
   - Source missing → `missing`.
   - Source bytes differ from the event's `sha256` → `changed`.
   - Otherwise → `present`.
   - Gmail thread or Google Keep note URL (`via` is `gmail` or `gkeep`)
     → `external` (the URL is never probed as a local path, on any host).

## `bob attachments`

The group lives in the Vault section. Bare `bob attachments` prints
help: it has no flag-only read-only member. Every public long option
gets a short alias, and options are sorted alphabetically.

- **`bob attachments import [-b DIR] [-f human|json] <PATH>...`** (plus
  the hidden internal `--via CLIENT`).
  - Takes 1–10 paths. Each is classified exactly as a `%c` clipboard
    line is (`classify_path_candidate`) and copied with the `%c`
    planner: `img/` vs `vid/` vs `file/` (see the catalog above), the
    name sanitizer, reuse of an identical file, and the 8-character
    hash suffix on a conflict. It never edits notes.
  - Runs under `bob_sync.lock` with a 3 s wait (`ob::acquire_lock_waiting`;
    busy gives `lock_busy`). It appends journal events after the files
    are saved. If the append fails, it removes the files it created
    (reuse `capture_clip::cleanup_created`) and fails.
  - JSON output:
    `{"schema_version":1,"attachments":[{"source","display","saved","kind","reused","embed","size_bytes","sha256"}],"warnings":[string]}`.
    `kind` is `"image"`, `"video"`, or `"file"`. `embed` is
    `attachment_reference` output (`![[img/x.png|400]]` /
    `![[vid/x.mp4|400]]` / `[[file/x.pdf]]`). `size_bytes` is the
    copied file's size in bytes.
  - Failures reuse the `bob relations hide -f json` error envelope,
    with codes `missing`, `not_a_file`, `not_absolute`, `too_many`,
    `too_large`, `not_synced`, `lock_busy`, and `io`.
  - Exit codes: 0 ok, 1 failure, 2 usage.
  - Human output is one colored line per file:
    `imported  ~/tmp/…/x.png → img/x.png · 242.8 KiB` or
    `reused    ~/tmp/…/x.png → img/x.png · 242.8 KiB`.
    The size is dimmed; byte counts use one-decimal `B`/`KiB`/`MiB`.
- **`bob attachments origin [-b DIR] [-f human|json] <VAULT_PATH>`** is
  read-only.
  - JSON output:
    `{"schema_version":1,"path":"img/x.png","origin":{"source","display","host","ts","via","state"}|null,"warnings":[]}`.
  - Human output:
    `img/x.png ← ~/tmp/…/x.png  present · <host> · 2026-11-03 14:28 · capture`,
    or `img/x.png has no recorded origin`.
  - Exit codes: 0 resolved (including `null`), 1 `not_found` or I/O,
    2 usage.

## `%c` recording

After a non-dry-run capture commits, bob appends one event per committed
attachment (`via: "capture"`, history entries included), next to the
relation-label hide appends. A failed append becomes a capture warning
(`could not record attachment origin: …`) and never fails the capture.
`--dry-run` appends nothing. The capture JSON carries `size_bytes`
alongside each clip attachment; the `sha256` field never serializes.

## Vault copies are never deleted

Neither `import`, `origin`, `%c` recording, nor the viewer's `r` restore
ever deletes a vault copy: other notes may embed the same file, so the
vault copy stays and only links change.

## Related

- [Clipboard capture](capture.md#clipboard)
- [Bob vault Git sync runbook](vault-git-sync.md#attachment-origin-journal)
- [JSON outputs](reference/json-outputs.md)
