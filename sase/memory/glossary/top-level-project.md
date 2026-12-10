---
keyword: Top-Level Project
aliases:
  - "top project"
---

A [[project-note]] whose `parent` walk reaches an [[area-note]] before any
other project — normally its `parent` is an area, and a sub-area counts.
Every top-level project is a [[root-note]]. A project under another project
is a sub-project at any depth and reports under the top-level project above
it, unless it — or a project between them — sets `root: true`. It is the
project grain of [[root-parent]] reporting: working time groups by root
parent, never by leaf project. "Top" is never folder depth, size, or status; see
`docs/pomodoro-homes.md`.
