---
keyword: Capacity Days Are Measured By SASE
summary: >-
  Each machine's SASE measures its own capacity days and the gateway serves them; bob
  combines the machines, notes store a percent and never units, and a day without every
  always-on machine stays blank.
aliases:
  - capacity days
  - daily capacity
  - average capacity
metadata:
  status: accepted
  decided: 2026-12-31
origin: requested
scope: project
---

**Applies to.** SASE's capacity recorder, the sase-core gateway's capacity routes,
`bob agents capacity --day`, and the `capacity`, `agents_queued`, and `queue_minutes`
tallies in daily notes, reports, and strips.

**Claim.**

1. **SASE measures the day.** Each machine's scheduler adds up used and available capacity
   over the time it was running, and counts queued agents by their saved start. It writes
   the last 62 days to `machine_capacity_days.json`. Time it did not measure is left out,
   never filled in.
2. **The gateway only serves it.** `GET /api/v1/capacity/days` sends that file under the
   same login rule as `GET /api/v1/capacity`. The login opens these two capacity routes and
   no other.
3. **bob combines the machines.** `bob agents capacity --day` divides all used capacity by
   all available capacity, so a bigger machine counts for more. It adds up queued agents
   and waits before it rounds.
4. **Notes store a percent, never units.** A period is the mean of its days' percents. Its
   average wait is total minutes over total queued agents. Bob works both out on every
   read.
5. **Every always-on machine, or blank.** A machine must have measured at least 75% of the
   finished day. Only one marked `sleeps: true` may be missing. Otherwise the day stays
   blank. It is never zero and never an average of the machines that answered.

**Why.** Bryan asked for the day's average capacity as a daily tally. On December 30 the
capacity unit changed by a factor of four on every machine, so stored units could not be
compared with the week before, and a percent can. Rejected alternatives:

- **Let bob sample the current reading.** bob asks only when something shows capacity, so
  its samples would miss most of the day.
- **Store `used of limit`.** It stops being comparable whenever the unit or a limit changes.
- **Average the machines' percents.** A small idle machine would hide a large full one.
- **Accept whichever machines answered.** A day without the busiest machine would look
  quiet, and nothing in the note would say so.

**Cost.** A day cannot be measured afterwards, so there is nothing before January 1, 2027,
and a server that is down for more than a quarter of a day leaves that day blank for good.
The file is one more format that SASE, sase-core, and bob must agree on.

**Reopens when.** A server is often down long enough to blank days, machines stop sharing one
time zone, or the percent has to be split by project or model.

**Evidence.** `plan:202612/daily_capacity_tally.md` with its reviewer answer
`record_capacity_days = yes`; epic `dev-54.1`; sase `d041d7c7a6`, sase-core `2ef03199`;
"Capacity" in `docs/agents.md` and "Daily tallies" in `docs/stats.md`.

It extends [[decisions:bob-reads-capacity-from-the-gateway]]. Live views still show room, as
[[decisions:capacity-glance-shows-room]] says; this is history, so it shows use.
