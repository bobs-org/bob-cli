---
keyword: Agent Machine
aliases:
  - "owning machine"
  - "request machine"
summary: The one host that claims and runs a task's `#agent` request.
origin: requested
scope: project
---

The one host that claims and runs a task's `#agent` request. Hosts are listed in
`agents.machines` (`name`, `label`, `color`, optional `hosts`, `key`, and `gateway_url`),
and `agents.writer` names the default. A computer is the machine whose `name` is its
hostname, or whose `hosts` has it. A task names its machine on the opener of its
[[sase-block]] (`sase @apollo`), never with a tag; a task that names none belongs to the
default, and so does one with an unknown name, so that only the default writes its
refusal row. No other machine takes over: a task for a machine that is down waits.

In [[capture]], the machine is the word glued to the recipe marker (`%sase:apollo`),
picked from the MACHINE menu. Obsidian shows it as `@apollo` in its configured color on
task requests, task links and recipes. The claim stamps the machine's name as
`dispatch_host` on the agent note, so a run stays with the machine that claimed it even if
the task is moved later; `host` is only the hostname where the agent was last seen.

Not SASE's `%dispatch` directive, which Bob recipes refuse, and not the computer Bryan
captures from.
