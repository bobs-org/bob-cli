---
title: Develop Bob
description: Build and maintain Bob's source documentation and behavior contracts.
---

# Develop Bob

The site is built from the documentation in this repository. The root-level contract
pages remain beside the code they specify.

- [Build the documentation](build.md) with the local `bob-docs` tools.
- [Plugin development](plugins/index.md) for architecture, validation, APIs,
  and deployment of the Obsidian plugins.
- [Mac Capture development](mac-capture/index.md) for the capture panel's
  architecture, build recipes, and CI gates.
- [Releases](releases/index.md) for the maintainer release train, preview, and
  operational guides.
- [bob-cli CI](ci.md) for the per-push workflow and contributor checks.
- [Reconcile drift meter](reconcile-drift.md) to replay vault history through
  `bob task reconcile --dry-run` and measure note-local churn.
- [Vault fact cache](vault-cache.md) for the shared incremental cache used by
  read-only note scanners.
- [Capture performance](capture-performance.md) for the capture-lane
  benchmark, host baselines, and provisional Mac p95 budgets.
- Follow [Writing docs](writing-docs.md) when adding or changing a page.
- [Migration notes](migration-notes.md) for old command spellings and retired
  capture tokens.
- [Release checklist](release-checklist.md) for the local smoke checks that
  complement the train.
- Browse the [behavior contracts](contracts.md) and their conformance specifications.
- Read the [design decisions](decisions.md) behind Bob's behavior.
- Look up the generated [CLI reference](../reference/cli/index.md).
