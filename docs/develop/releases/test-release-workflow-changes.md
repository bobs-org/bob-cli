---
title: Test release workflow changes
description: Exercise CI and release workflow edits on disposable ci/** scratch branches.
---

# Test release workflow changes

Use scratch branches to exercise workflow changes before they reach master. Release
scratch branches are forced to dry-run mode.

## Before you start

You need permission to push and delete branches on origin and to inspect GitHub Actions
runs. Start from a clean checkout containing the workflow changes.

## 1. Exercise CI changes

Create and push a ci/** branch:

~~~bash
git switch -c ci/check-workflow-change
git push -u origin HEAD
~~~

The push starts two workflows: ci.yml runs lint, script checks, Linux tests, and package
checking, and macos.yml runs the macOS lint and tests. A branch whose name starts with
ci/full also enables the extra Linux test tools.

## 2. Exercise release workflow changes

Create and push a ci/release/** branch:

~~~bash
git switch -c ci/release/check-workflow-change
git push -u origin HEAD
~~~

The release workflow treats every push in this branch family as a forced dry run. It
can exercise the guard, full CI, and preview without pushing a version bump, tag, GitHub
Release, or crates.io version.

The push starts three runs for one SHA: Release, and the direct ci.yml and macos.yml runs.
They do not cancel each other. Together they ask for four macOS runners, and the account
has five, so expect some macOS jobs to wait.

## 3. Review and remove the scratch branch

Read the run summary and each job result. Once finished, delete the remote scratch
branch:

~~~bash
git push origin --delete ci/release/check-workflow-change
~~~

Use the branch name you created. Delete a ci/** branch the same way after its CI run.

## If it goes wrong

If preview fails with "is not an ancestor of origin/master", the scratch commit is not on
master. Preview has already computed the next version by then; only the merge-back check
that follows needs a commit from master. The run summary still shows the version and
changelog.

GitHub only dispatches workflow files present on the default branch. A dispatch with
`--ref` runs that branch's version of an already registered workflow (`ci.yml`,
`macos.yml`, `release.yml`). Only a brand-new workflow file that is triggered directly
needs a push first so GitHub can register it. Use the `ci/release/**` push trigger to
exercise a changed release.yml before it lands; `binaries_tag` recovery can then be
dispatched against the same scratch ref.

## Related

- [bob-cli CI](../ci.md)
- [Release train reference](reference.md)
