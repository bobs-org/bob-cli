---
summary: >-
  On Apple silicon, just install downloads a bob that CI built from master out of the
  rolling mac-builds prerelease; those per-commit builds are not versions, and a failed
  download stops instead of compiling.
aliases:
  - mac builds
  - mac-builds prerelease
origin: requested
scope: project
---

# Mac bob Comes From CI Builds

**Applies to.** bob-cli.

**Claim.** On an Apple silicon Mac, `just install` and `just install-all` install a
`bob` that GitHub Actions built from `master`, taken from one rolling prerelease tagged
`mac-builds`. It is the best build of `HEAD` or an ancestor, never of a commit the
checkout lacks. When the lookup, download, or verification fails, the install stops and
keeps the current `bob`; compiling is an explicit choice (`BOB_INSTALL_FROM=source`).
These builds are not versions: they make no `v*` tag or changelog entry, never become
the latest release, and do not count for the train's daily guard. This refines
[[decisions/bob-cli-releases-ride-a-daily-train]], retiring only its "ships only
through" wording: the train remains the only way a version ships.

**Why.** Compiling `bob_cli` peaks at about 8.7 GB and the Mac has 8 GB, so it swaps;
installs on 2026-12-21 took up to 43 minutes
(research:202612/mac_install_compile_time/mac_install_compile_time.md). The credible
alternatives in plan:202612/mac_ci_install.md lost:

- **Actions artifacts** need a GitHub login to download, and the Mac had no working `gh`
  login over SSH. Public release assets need only `curl`.
- **Compiler flags** do not bring the peak below the Mac's memory: it is 6.5 GB before
  optimization starts, and every setting tried peaked near or above 8 GB.
- **Compiling on the Mac** as before, or as the automatic fallback, brings the swapping
  back without anyone asking for it.

**Cost.** The Mac trails `master` by at least one build, about 23 minutes. Each change to
the build inputs uses a macOS runner. A new file that goes into `bob` must be listed in
the installer's build inputs as well as in `Cargo.toml`.

**Reopens when.** `bob_cli` is split so that it compiles comfortably in 8 GB; the Mac
gets more memory; or the builds trail `master` often enough to get in the way.
