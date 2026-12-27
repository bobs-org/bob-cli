---
aka:
  - agent wait
  - waiting agent
  - agent wait label
summary: "A task that waits for another keeps its unclaimed `#agent` tag, with no agent behind it, and only bob-cli says when it may start."
---

# A Waiting Agent Is Held As An Unclaimed Tag, And Bob Alone Gives The Verdict

*Requested · project*

**Applies to.** bob-cli, sase-bob's dispatch bridge, bob-plugins, and
`relations.agent_wait_labels` in the shared Bob config.

**Claim.** When task B is linked "starts after" task A and tagged `#agent`, B keeps its
tag until A's work has landed. Until then it has no agent, bead, workspace or claim.
Then it launches by the normal path.

- **Bob gives the verdict, and nothing else judges.** `bob agents requests` reports
  every link in `waits_for[]`. sase-bob launches only when each one is `finished`, and
  the plugin shows the same verdict from the shared vectors.
- **B waits for A's task, never for one named agent.**
- **Landed means Done, or an agent in Review or accepted with outcome `done`.** Failed,
  partial, declined and canceled work holds B.
- **The task is never Blocked.** The label holds an agent, not B.

**Why.** Every other design needs this hold anyway, because A may have no agent or bead
when the link is made. The tag alone is enough: a redo of A is followed, both tasks can
be tagged in one sitting, and an edit to B is simply read at launch. It needs a verdict
and a skip. With one judge, the chip can never disagree with what dispatch does.

**Rejected alternatives.**

- **A held claim.** Bob would claim B at once and hold the launch. A redo of A must then
  retarget the hold, A must be claimed first, and an edit to B must be checked again. It
  also needs ledger state, a launch guard and protection from the 24-hour hand-back.
- **A parked agent with `%wait`.** SASE's bead wait checks only that a bead is closed, so
  canceling A would release B. Text before a swarm reaches only its first agent. A task
  without a bead has nothing to wait for, a redo leaves B on the old bead, and SASE and
  its Rust core would have to change.

**Cost.** SASE's own interface shows no Waiting row, so `sase bob dispatch status` and
the plugin have to. Landed is not reviewed: use `Depends On` to check A first. Between
machines the vault sync sets the pace, and a link added after B has started does nothing.

**Reopens when.** SASE can hold a launch on something other than a closed bead, Bryan
wants B's workspace or bead before A lands, or B has to start from A's branch.

**Evidence.** `research:202612/relation_agent_waits/relation_agent_waits__final.md`;
`plan:202612/relation_agent_waits.md` with its reviewer answers `hold_without_agent =
yes`, `thin_review_releases = yes`, `cancel_releases = no` and `record_wait_decision =
yes`; bob-cli commit `f70364193`; `docs/task-relations.md` §24 and
`tests/fixtures/agent_waits/vectors.json`. It builds on
[[decisions:machine-owns-agent-request]], [[decisions:task-deps-are-depends-on-links]]
and [[decisions:unblocked-tasks-are-offered]].
