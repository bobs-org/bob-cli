---
keyword: Task Chips Name A Template
summary: A task chip stores a template ID and an optional label. Task text and agent instructions live in Bob's config.
metadata:
  status: accepted
---

**Applies to.** Bob Chips in Obsidian and `bob templates` in bob-cli.

**Claim.** A task chip such as `` `add: week-review` `` names one entry in
`task_templates` in Bob's local config. A label changes only the display.
The chip never holds task text or an agent prompt. Bob resolves the ID when
asked to add the tasks.

**Why.** The draft and its instructions have one home. Embedding a draft in
each synced note would let an edit to that note rewrite the instructions
given to an agent. A note can select a configured template, but only the
config defines what it asks the agent to do.

**Cost.** Each machine needs the named template. A missing ID leaves the chip
unavailable. Revisit this if Bob gains another trusted source for shared
templates that keeps instructions outside synced notes.

**Evidence.** Approved plan `plan:202612/task_templates_and_task_chips_1.md`
(`record = yes`), bob-plugins commit `eb5705d0` and bob-cli commit `98ba6d52b`.
