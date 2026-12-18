---
title: "Save a link to your reading queue"
description: "Queue a public URL as a background reference job, then inspect job completion and the reading list."
tags:
  - CLI
  - macOS
---

# Save a link to your reading queue

Queue a public URL, then check that Bob filed its PDF, reference note,
and reading task. A background worker fetches the URL after capture.

## Before you start

Point the CLI at your [Git vault](../vault-git-sync.md#vault-git-root) and
check the [import dependencies](../highlights-create.md#prerequisites).
Replace the example URL with a new article and `workshop` with an existing
area or project.

## 1. Preview and queue a supported URL

A new reference needs a parent. This preview shows the missing-parent error.

```bash
bob capture --dry-run 'https://example.com/article'
```

```text { .no-copy title="Output" }
bob capture: example.com/article would become a reference, which needs a home — add `@<area-or-project>`, type `@mac_inbox` to file it later, or use `-R` to keep it a plain task
```

Preview with the parent included.

```bash
bob capture --dry-run 'https://example.com/article @workshop'
```

```text { .no-copy title="Output" }
[dry-run] ok would queue  example.com/article → workshop
  new to your library · reading task lands in workshop.md
```

Confirm the headline says `would queue` and names a parent. Then submit:

```bash
bob capture 'https://example.com/article @workshop'
```

```text { .no-copy title="Output" }
✓ queued  example.com/article → workshop
  clipping in the background · reading task lands in workshop.md
```

`queued … → workshop` confirms the job. Use `@mac_inbox` to decide where
to file the reading task later, or `--no-ref` for an ordinary task.

In Mac Capture, paste the URL with `@workshop`, check the destination,
and choose **Queue**.

## 2. Inspect the job, then the reading queue

```bash
bob ref jobs
```

For `pending` or `clipping`, check again later. For `filed`, check the
reading queue below. For `clipped`, preview the indicated scan with
`--dry-run` before running it. Use `bob ref scan -i` for PDFs waiting
in `xlib/` or `bob ref scan` for incomplete imports in `lib/`.

```bash
bob ref list
```

`bob ref list` shows queued and started reading notes under `ref/`.
`already in library` at capture time means Bob skipped the duplicate.

Hosts without a dot, IP literals, and configured exclude hosts stay tasks.
See [URL routing](../ref.md#url-routing). To import immediately instead of
queueing, run `bob ref create 'https://example.com/article' -P mac_inbox`.

## If it goes wrong

If the job stays `pending`, run `bob ref jobs run`. Look for a failed
clip in the parent note as a URL task with a ⚠️ retry bullet. If that
write failed too, see
[Recover a stuck reference job](recover-reference-job.md). Extra words,
tags, or child lines on the draft keep the URL as a task.

## Related

- [Capture syntax](../reference/capture-syntax.md#bare-public-url)
- [Ref jobs](../ref-jobs.md)
- [Reference library](../ref.md)
- [Recover a stuck reference job](recover-reference-job.md)
- [Capture a task from anywhere on your Mac](capture-from-your-mac.md)
