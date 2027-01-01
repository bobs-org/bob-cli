---
keyword: Bob Reads Capacity From The Gateway
summary: >-
  bob reads each machine's SASE gateway route `GET /api/v1/capacity`; SASE alone decides
  what capacity means, and one allowed Tailscale login opens only that route.
aliases:
  - capacity gateway
  - capacity route
  - gateway capacity login
metadata:
  status: superseded-in-part
  decided: 2026-12-28
  superseded_by:
    - decisions:capacity-days-are-measured-by-sase
---

**Applies to.** `bob agents capacity` and its cache, SASE's capacity publisher, the
sase-core gateway, and every client that shows capacity.

**Claim.**

1. **SASE decides what capacity means.** Its scheduler publishes the verdict it already
   computes, every 15 seconds, to `machine_capacity.json`. bob never reads SASE's state,
   counts agents, or works out a limit.
2. **bob asks the gateway.** `bob agents capacity` calls `GET /api/v1/capacity` at each
   `agents.machines` row's `gateway_url`, one `curl` per machine at the same time. It is
   Bob's only reader of this route. The two apps ask bob, and the machine menu reads
   bob's cache file, so all of them share one fetch.
3. **The gateway only serves the file.** It never scans or starts a process. It sends
   the reading's age by its own clock, so machines need not agree on the time.
4. **A login opens this one route.** The gateway accepts a request without a device
   token only on a loopback listener, with exactly one `Tailscale-User-Login` header
   that equals a login in `mobile_gateway.capacity_logins`, and never through Funnel.
   Every other route still needs a token.

**Why.** The Mac has few resources and shows this all day. A refresh costs it three
small `curl` calls, about 60 ms of CPU once a minute, with no Python start and no
process of its own. The scheduler is already running, so a repeated count costs it
milliseconds. Rejected alternatives:

- **Start `sase` for each reading.** One start costs 0.41 s of CPU on the Mac and 2 to
  4 s on apollo.
- **Compute it in the Rust gateway.** The code that turns agent records into claims is
  Python, so the gateway would be a second accountant beside SASE's own.
- **Read it through SASE's fleet.** That needs new enrollments on the Mac.
- **Let each app ask the gateways.** It puts networking and stored tokens in the Mac
  app.
- **Pair bob with each gateway by device token.** Three stored secrets and a setup step
  on a new Mac, to protect counts. It stays the fallback if the login stops working.

**Cost.** Capacity needs a running scheduler and gateway on each machine, and Tailscale
Serve in front of the gateway. A program on the gateway's own machine can fake the login
header, but it learns only these counts. The file's format is a contract between SASE,
sase-core, and bob, so each side rejects a `schema_version` it does not know.

**Reopens when.** The route has to carry more than counts (task names, prompts, agent
names), someone else needs to read it, the gateway stops sitting behind Tailscale Serve,
or SASE offers a view of all machines that bob can read in one call.

**Evidence.** `plan:202612/machine_capacity_glance.md` with its reviewer answers
`access = login` and `record_decisions = yes`; the 21 login and spoofing probes on
`bob-cli-19n.1.2`;
`research:202612/machine_capacity_at_a_glance/machine_capacity_at_a_glance__final.md`;
sase `a6d05f3737`, sase-core `c24b2d22`, bob-cli `da31297bd`; the gateway crate's README
and "Capacity" in `docs/agents.md`.

What clients show is [[decisions:capacity-glance-shows-room]]. Machine names follow
[[decisions:machine-is-known-by-its-row]].

Clause 4's "A login opens this one route" now covers two capacity routes,
`/api/v1/capacity` and `/api/v1/capacity/days`; see
[[decisions:capacity-days-are-measured-by-sase]].
