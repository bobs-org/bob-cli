---
keyword: Servers Queue Note Writes
summary: >-
  Servers queue dispatch and reading-task changes to notes, and vault-sync on the one
  enrolled machine makes them; a queued change never turns into a direct write.
aliases:
  - note queue decision
  - one writer for notes
metadata:
  status: accepted
  decided: 2026-12-22
---

**Applies to.** bob-cli on athena, apollo, and the MacBook: `bob agents anchor`, claims, and
`bob agents refuse`; the reading task that server intake adds; `bob vault-sync`.

**Claim.**

1. **Servers queue, one machine writes.** A host in `notes.servers` appends these changes to
   its own stream, `.bob/note-queue/<host>.jsonl`. `bob vault-sync` on the one enrolled
   machine makes them and commits each together with its outcome.
2. **Enrollment is explicit.** The machine is known by a random installation ID. Being absent
   from `notes.servers` gives no host the right to make changes. A second machine is refused
   until it takes over with `--replace`.
3. **Pending work counts as done for readers.** Dispatch reads, duplicate checks, and scans
   see the notes with queued changes in them, so nothing is claimed or added twice.
4. **No fallback by timeout.** A change that cannot be made safely is held as an open conflict.
   It never becomes a direct write because it took too long.
5. **Only these two writers move.** `bob capture` and other server commands still write notes
   directly and rely on [[decisions:sync-merges-task-blocks]].

Queueing changes where a claim is written, not which machine may make it. That stays with
[[decisions:machine-owns-agent-request]]. A server still files the PDF and the reference
itself; this partly supersedes [[decisions:references-are-ingested-at-birth]], for the
reading task only.

**Why.** Bryan suggested one writer after losing tasks to sync conflicts. A replay of all 15
both-modified conflicts in the sync log found that 8 came from `bob ref create` adding a
reading task on a server and 4 from a claim on athena or apollo. The older record had turned
an outbox down as unneeded "unless real cross-host collisions appear". They had. Rejected
alternatives:

- **Keep direct server writes** and rely on the merge alone. Two writers still race for the
  same lines, and a real disagreement still needs an answer.
- **Apply the queue from `bob tick`.** It runs every five minutes and would have to take the
  lock and fetch by itself. Vault-sync runs every minute on the Mac, already holds the lock,
  and has the incoming changes.
- **Name the Mac in the configuration.** Its host label changes with its network
  (`bob-cli-ew`), so a pinned name would stop matching.

**Cost.** A claim or a reading task reaches its note only when the enrolled machine is awake
and has synced. That machine needs a Bob that knows each type of change and the same `agents:`
machines as the servers. Going back to an older Bob means draining the queue first.

**Reopens when.** The Mac stops being the machine where Bryan edits notes, queued changes wait
so long that they get in his way, or other server writers show up in the conflict journal as
often as these two did.

Evidence: approved plan `plan:202612/conflict_recovery.md` (epic `bob-cli-13q.1`,
`queue_record = yes`); bob-cli `c96707448`, `a9c365192`, and `06be4c18d`;
`docs/vault-git-sync.md` "Note queue"; `tests/cli/conflict_drill.rs`.
