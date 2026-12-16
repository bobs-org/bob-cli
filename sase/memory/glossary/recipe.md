---
keyword: Recipe
aliases:
  - recurring recipe
summary: >-
  The eligible working anatomy Bob carries from a recurring task occurrence into its
  next occurrence.
---

A recurring task's recipe, as set by
[[decisions:bob-owns-recurring-occurrence-spawn]], is the working anatomy carried into
its next occurrence: eligible req subtrees, every named
drawer other than **Notes**, and open nested `#task` subtasks. A req subtree with a
completed or dropped step may travel as a reset copy; `#once` reqs and their subtrees
stay on the closed occurrence. The recipe is defined by task anatomy roles, not by
title text or a per-line pin marker.

Notes, logs, wires, relations, closed subtasks, and skipped-step stubs stay behind as
the occurrence's [[record]].
