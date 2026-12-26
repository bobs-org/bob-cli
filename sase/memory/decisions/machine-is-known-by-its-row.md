---
keyword: Machine Is Known By Its Row
summary: >-
  A computer is the `agents.machines` row whose name is its hostname or whose `hosts` list
  has it; Bob compares and stamps the row's name, and `host` stays the real hostname.
aliases:
  - machine hosts
  - hosts list
metadata:
  status: accepted
  decided: 2026-12-26
---

**Applies to.** bob-cli wherever it decides who owns an agent request: `bob agents`, the
note queue's owner check, the agent task marker, and the machine names in `bob gkeep`.

**Claim.**

1. **A row has one name and any number of hostnames.** `agents.machines[].hosts` lists the
   hostnames of a computer besides its `name`. Both match exactly, as slugs. A hostname in
   two rows makes the whole list invalid.
2. **Ownership uses the name.** `current_host` in the requests envelope and `dispatch_host`
   in a claim are the row's name. A hostname that comes from elsewhere, such as the one on a
   queued change, is turned into the name before it is compared.
3. **The hostname stays where the real computer matters.** `host` on agent notes,
   `notes.servers`, locks, journals, and the queue's own streams keep it.
4. **No row, no guess.** A computer that no row lists keeps its hostname and cannot dispatch.

This changes only how a machine recognizes itself. Who owns a request stays with
[[decisions:machine-owns-agent-request]].

**Why.** `sase @mac` was valid and did nothing: the Mac's hostname is
`kellys-macbook-pro-local`, and it changes with the network. Bryan wants `@mac` to run tasks
there. [[decisions:servers-queue-note-writes]] turned down one pinned hostname for that
reason, and a list answers it. Rejected alternatives:

- **Name the row after the hostname.** Tasks would say `@kellys-macbook-pro-local`, and stop
  matching when the hostname changes.
- **Set `HOSTNAME=mac` on the Mac.** Every cron job, service, and shell would need it, and
  journals and locks would lose the real computer.
- **Match a prefix of the hostname.** Two Macs could match one row, and then two machines own
  one request.

**Cost.** A new hostname has to be added to the row before that computer can dispatch again.
An older Bob ignores `hosts`, so it has to be updated before a row relies on it.

**Reopens when.** A computer's hostname changes so often that the list is always behind, or
SASE gives machines an identity of their own that Bob can read.

**Evidence.** `plan:202612/mac_bob_machine.md` (`ownership_record = yes`);
`research:202612/mac_obsidian_agent_target/mac_obsidian_agent_target__final.md`;
`docs/agents.md` "Which machine this is"; `src/native/config/agents.rs`.
