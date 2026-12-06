---
summary: >-
  The train tags the bump commit on the exact CI-tested SHA and merges it into
  a moved master; fast-forward when master did not move; conflicts fail closed.
aliases:
  - merge-back rule
  - release bump merge-back
origin: requested
scope: project
---

# Release Bumps Merge Back

**Applies to.** bob-cli.

**Claim.** The train tags the bump commit B on the exact CI-tested SHA S and
merges B into whatever master has become: fast-forward when master did not move,
otherwise a merge whose first parent is the moved tip and whose second parent is
B. Merge conflicts, rewritten history, and exhausted merge attempts fail closed
with nothing tagged.

**Why.** Since v0.6.0, master stayed untouched for a 75-minute window only about
29% of the time (median gap between pushes: 22 minutes), and 7 green runs lost
the fast-forward race between 11-08 and the plan date. Verified from the pinned
release-plz 0.3.173 source at tag `release-plz-v0.3.173`:
`crates/release_plz_core/src/command/update/updater.rs` `get_package_diff` takes
`release_boundaries` from the tag commit, skips the tag commit and all of its
ancestors, and follows every merge lineage, so commits that raced in on the other
side of the merge appear in the next changelog exactly once; and
`crates/release_plz_core/src/command/release.rs` `create_git_tag_and_release`
tags `repo.current_commit_hash()` through the GitHub API on a release path that
supports a detached HEAD, so tagging B while detached is the supported shape. A
scratch-repo rehearsal with the pinned release-plz confirmed the changelog walk:
the post-merge update listed exactly the two raced commits plus one new commit,
nothing from before the tag, and no duplicates.

This refines [[decisions/bob-cli-releases-ride-a-daily-train]], retiring only
its fast-forward-only Cost.

**Cost.** Master gains occasional bot merge commits; a merge conflict still drops
the day.

**Reopens when.** release-plz changes its tag-bounded walk, or the repository
moves to PRs.
