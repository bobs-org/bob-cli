---
summary: "A task's machine selects one owner for request reporting and dispatch writes."
metadata:
  status: superseded-in-part
  superseded_by: decisions:machine-is-known-by-its-row
---

# Machine Owns Agent Request

*Requested · project*

aka request machine owner, routed agent request

**Applies to.** Bob CLI `bob agents requests` records and dispatch-origin writes; the
sase-bob intake and reporting bridge consumes this contract.

**Claim.** The direct task SASE opener names a configured owner with `sase @<machine>`.
An absent machine uses `agents.writer` as the default. An unknown explicit name keeps
its requested name and reports `known: false`, but its write owner is the default so
only one host can record the refusal. Every request reports `{name, source, known,
owner, owned}` in `machine`, and every requests envelope reports
`{current_host, default, configured}` in `machines`. Hosts compare as
`vault_sync::hostname_slug`.

Dispatch writes that inspect a task — anchor, claim bind, refusal, and guarded file
read — check the owner from the task bytes read under the vault lock. A dispatch update
checks the claiming note's `dispatch_host`, because the task can move after the claim.
Claims stamp that sparse field with the claiming host; older notes without it belong to
the default. Manual binds remain unpinned. A non-machine or unset default gets
`not_writer`; a configured machine that does not own the request gets `wrong_machine`
without a write. Machine-only fence edits remain intent changes.

**Why.** Two machines can run intake without racing over one task's claim and refusal
state. Keeping unknown names on the default gives the bridge one place to explain the
fix, while `owned` lets each host skip foreign requests before dispatch work starts.
Pinning a later update to the claim note keeps a moved task from transferring an
already-running agent's state.

**Rejected alternatives.**

- **Keep `agents.writer` as the only dispatch writer.** Apollo could report and run
  only Athena's requests, so a machine-addressed task could not claim its owner there.
- **Let either host write after discovering a task.** Both hosts could claim, refuse,
  or read the same request concurrently.
- **Recompute update ownership from the task.** A task can move after claim; the claim
  note is the durable owner of that existing run's state.

**Cost.** Requests schema 3 is a contract break for sase-bob. Owner checks add a locked
task inspection to dispatch writes, and claimed notes gain one sparse frontmatter key.

**Reopens when.** A request needs multiple simultaneous owners, or a task can move an
active agent run to a different machine without a new claim.

**Evidence.** `plan:202612/agent_machine_routing.md`; `docs/agents.md`; `src/native/agents/ownership.rs`;
`src/native/agents/requests.rs`; `tests/cli/agents.rs`; `src/native/agents/requests_tests.rs`.

Supersedes in part [[decisions:task-owned-sase-blocks]]: requests now carry machine
ownership separately from the opaque SASE payload, and the request contract is schema
3. Zone placement, payload handling, and the other SASE block writer rules remain.

Superseded in part by [[decisions:machine-is-known-by-its-row]]: a machine is known by its
row's name and any hostname in the row's `hosts`, and claims stamp the name. Ownership, its
default, and every refusal stay.
