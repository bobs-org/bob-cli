---
title: How the release train works
description: Why bob-cli uses a scheduled, guarded release workflow and how it gates a release.
search:
  boost: 2
---

# How the release train works

The release train manages the independently versioned `bob-obsidian` and
`bob-obsidian-assets` workspace packages. A `bob-obsidian` release creates the GitHub
Release and selects its binary build; the assets package gets its own version tag and
does not create a GitHub Release. The train runs in rehearsal mode today; changing the
same workflow configuration switches it to crates.io.

## A train day

~~~mermaid
flowchart LR
  schedule[Scheduled slot] --> guard[Daily guard]
  guard -->|GO| ci[Full CI on exact SHA]
  ci --> update[release-plz update]
  update --> integrate[Fast-forward or merge back]
  integrate --> release[release-plz release]
  release --> binaries[Linux and macOS archives]
  guard -->|SKIP| done[Wait for next slot]
~~~

The workflow has two UTC schedule slots. The second is a retry if the first found a
failure or a push race; after a release, the daily guard makes it a no-op. When a slot
fails only because GitHub had no free runner, the missed jobs [run again by
themselves](../ci.md#missed-macos-runners) on the same commit. A manual dispatch can run
the same workflow or request a dry run.

## Why this design

The release-plz quickstart publishes on every push, which does not impose a daily
ceiling. Replacing push with a cron still does not prevent a same-day retry from
publishing twice. A release pull request with a scheduled merge adds a persistent,
rapidly changing PR and a merge flow this repository does not use. An hourly guarded
publisher adds frequent runs without improving the release decision.

The research report also rejected cargo-semver-checks for this project because
src/lib.rs is an internal seam rather than the product contract. cargo-dist packages
and distributes binaries; it does not replace release-plz's version and changelog
work. See the [release-train decision record](../decisions.md).

## What once a day and green mean

The ceiling uses the calendar date in America/New_York, not a rolling 24-hour window.
The guard compares the most recent release date with today's New York date. A prior-day
release permits a run; a same-day release skips it unless a non-empty hotfix reason is
provided.

Green means the reusable Linux and macOS CI workflows passed in full for the exact SHA
selected by the guard. The release workflow passes that SHA to both. It does
not accept an earlier green master run as evidence for a newer revision.

The rehearsal guard uses the newest `bob-obsidian` GitHub Release creation time. Live
mode uses `bob-obsidian`'s crates.io sparse-index publication time, including yanked
versions. The registry timestamp matters because a successful publish is permanent even
if creating its tag or GitHub Release later fails.

## The bump commit and the merge-back

After full CI passes, release-plz updates the manifest and changelog for each package
whose version changes. The packages are versioned independently, so a run can update
`bob-obsidian`, `bob-obsidian-assets`, or both. The workflow commits those generated
changes with the GitHub Actions bot identity as the bump commit B (whose parent is the
CI-tested SHA S), then integrates B into whatever master has become
(`tools/release/integrate_bump.py`):

- When master did not move, B lands as a fast-forward.
- Otherwise the train merges B into the moved tip. The merge's first parent is the
  tip and its second parent is B, with a `chore(release)` subject that never matches
  `release_commits`, so the merge itself is never release-worthy. If master moves
  again mid-push, the train refetches, re-merges, and retries up to 5 times.
- A merge conflict, rewritten history, a raced change to `.github/workflows`, or
  exhausted attempts fails the run closed: nothing is pushed, tagged, or shipped. GitHub
  would refuse to tag B once master's workflow files differ from B's.

The release step runs with HEAD detached at B, so release-plz tags the exact CI-tested
content plus release-plz's edits, never the merge (which contains untested raced
commits). Raced commits that arrive on the other side of the merge appear in the next
changelog exactly once, because release-plz walks every merge lineage from the tag.
See the [release-bumps-merge-back decision](../decisions.md).

## Rehearsal, live publishing, and Trusted Publishing

release-plz.toml currently sets git_only to true. Rehearsal creates package Git tags and
`bob-obsidian` GitHub Releases, but does not publish to crates.io. The assets package
uses a distinct tag and has no GitHub Release. To go live, the configuration changes to
git_only = false. The guard then reads crates.io publication times instead of GitHub
Release times.

The live workflow grants the release job contents write and id-token write in the
release environment. release-plz performs the Trusted Publishing OIDC exchange; the
workflow does not store or pass a crates.io API token. Trusted Publishing must be
configured for both crates with owner bobs-org, repository bob-cli, workflow release.yml,
and environment release. The first publication of each crate must be done manually
because Trusted Publishing cannot create a new crate.

## One-way doors and operating costs

Once published, a crates.io version cannot be replaced or deleted. The package name
bob-obsidian is public and permanent, and the 10 MiB upload limit is a hard cliff.
Yanking a version does not undo its publication timestamp or reopen that day's guard.

Publishing is separate from deployment: Bryan's hosts and companion repositories track
bob-cli master, so a release may lag their source by up to a day. The train merges a
raced bump back instead of dropping the release, and it waits for the full Linux and
macOS gate. That takes 20 to 35 minutes once the macOS jobs have runners; see the
[measured job times](../ci.md#measured-github-job-times).

The Cargo workspace packages `bob-obsidian` and `bob-obsidian-assets` separately, and
checks each archive against its own 8 MiB warning and 9 MiB failure thresholds. The
embedded-assets split is implemented. See [Keep the package under the size cap](keep-the-package-under-the-size-cap.md)
for current package contents, measurements, and size guidance. About one month after the
first live release, review crates.io downloads. If there are no outside users, consider
a slower crates.io cadence while keeping GitHub Releases useful.

## Related

- [Release train reference](reference.md)
- [Pause and resume releases](pause-and-resume-releases.md)
- [The release-train decision](../decisions.md)
