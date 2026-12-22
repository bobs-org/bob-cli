---
title: bob-cli CI
description: Triggers, jobs, platform coverage, and local checks for the bob-cli CI workflow.
---

# bob-cli CI

The reusable CI workflow checks Rust code, scripts, and package contents on Linux and
macOS. The release train calls it with full=true for the exact SHA it plans to release.

## Triggers

CI runs on pushes to master and ci/** branches, pull requests, manual workflow
dispatches, and workflow_call. Manual dispatch accepts full, a boolean that defaults to
false. The release workflow passes the SHA and full=true through workflow_call.

## Jobs

| Job | Runner | Checks | Local equivalent |
| --- | --- | --- | --- |
| lint | ubuntu-latest | Format, clippy, scripts, and release-tool tests | just fmt; just lint; just check-scripts; just check-release-tools |
| test | ubuntu-latest and macos-latest | Locked Rust test suite; macOS also lints macOS-only targets | cargo test --locked --no-fail-fast; on macOS also just lint |
| package | ubuntu-latest | Package contents and archive size | just package-check |

The lint job runs release-tool unit tests through check-release-tools. The package job
uses Cargo package verification, checks that required notices are included, and keeps
the archive below its size thresholds: a warning above 8 MiB and a failure above 9 MiB.
CI does not run docs-check; the docs publishing pipeline owns that gate.

The package leaves out files under `src/` that only `#[cfg(test)]` code uses.
`just package-check` walks the module tree and fails in two cases:

- **A test-only file is packaged.** Name it `tests.rs` or `*_tests.rs`, or put it in a
  `tests/` directory, and the existing `include` patterns in `Cargo.toml` leave it out.
  Any other name needs its own `!` pattern there.
- **A module that ships is missing.** This covers modules for every platform. Cargo's
  own verification compiles on Linux and cannot notice a missing macOS module.

## Mac builds

`mac-build.yml` is separate from the CI workflow, so a cancelled test run does not
cancel a build. It builds `bob` for Apple silicon and publishes it to the rolling
[`mac-builds` prerelease](../reference/releases.md#mac-builds), where `just install`
finds it.

It runs on pushes to master, on manual dispatch, and after every Release run on master.
The Release trigger covers the version bump, because the release train pushes with
`GITHUB_TOKEN` and that starts no push workflow.

| Job | Runner | Work |
| --- | --- | --- |
| needed | ubuntu-latest | Take master's tip; skip the rest when a published build has the same build inputs |
| build | macos-latest | Stamp and compile the release binaries, check `bob --version`, and pack them |
| publish | ubuntu-latest | Create the prerelease if it is missing, upload the archive, and prune to 30 builds |
| retry | ubuntu-latest | Start a new run when the build never got a macOS runner |

A running build always finishes. At most one run waits, and it builds the newest commit.
Re-running a failed job removes a half-finished upload first and never replaces a
finished one.

GitHub drops a job that waits 15 minutes for a macOS runner, and the build then shows as
cancelled with no steps. The retry job starts up to four more runs in a row. A build that
fails on a runner is not retried, because it needs a fix.

`scripts/lib/ci_build/` is the contract between the workflow and the installer: asset
names, the four binaries, and `BUILD_INPUTS`, the paths that can change `bob`. A new
entry in `Cargo.toml`'s `include` list also belongs in `BUILD_INPUTS`;
`just check-scripts` fails if it is missing.

## Clippy policy

Linux and macOS share one Clippy gate. `just lint` and `just check` both pass
`rustc_gate` plus the same 48 explicit `-D clippy::<lint>` flags from `clippy_gate`
in the justfile. There is no platform-specific lint policy and no `-D warnings` or
`-D clippy::all`.

Denied mechanical classes:

`bind_instead_of_map`, `bool_assert_comparison`, `bool_comparison`,
`chars_next_cmp`, `clone_on_copy`, `cmp_owned`, `collapsible_else_if`,
`collapsible_if`, `collapsible_match`, `collapsible_str_replace`,
`comparison_to_empty`, `derivable_impls`, `double_comparisons`,
`explicit_auto_deref`, `extend_with_drain`, `filter_map_bool_then`,
`for_kv_map`, `items_after_test_module`, `iter_cloned_collect`, `len_zero`,
`let_and_return`, `manual_contains`, `manual_ignore_case_cmp`,
`manual_is_multiple_of`, `manual_pattern_char_comparison`,
`manual_range_patterns`, `manual_rem_euclid`, `manual_unwrap_or`,
`map_identity`, `needless_as_bytes`, `needless_borrow`,
`needless_borrows_for_generic_args`, `needless_option_as_deref`,
`needless_return`, `op_ref`, `print_literal`, `question_mark`,
`redundant_closure`, `single_char_add_str`, `single_element_loop`,
`single_match`, `unnecessary_lazy_evaluations`, `unnecessary_map_or`,
`unnecessary_to_owned`, `useless_concat`, `useless_conversion`,
`useless_format`, `while_let_on_iterator`.

These remaining classes stay advisory at their default diagnostic levels. Existing
narrow `#[allow]` attributes on them stay. Do not raise them in `clippy_gate`
without a separate review of signatures, ownership, evaluation order, or
readability:

- Design, signatures, ownership, and layout: `too_many_arguments`,
  `result_large_err`, `type_complexity`, `large_enum_variant`,
  `cloned_ref_to_slice_refs`, `ptr_arg`, `needless_lifetimes`,
  `enum_variant_names`, `wrong_self_convention`.
- Evaluation, initialization, iteration, allocation identity, arithmetic bounds,
  and panic diagnostics: `expect_fun_call`, `unnecessary_sort_by`,
  `double_ended_iterator_last`, `int_plus_one`, `replace_box`,
  `needless_range_loop`, `unnecessary_unwrap`, `missing_const_for_thread_local`,
  `explicit_counter_loop`, `manual_clamp`, `field_reassign_with_default`.
- Suggestions that need another intent or readability pass: `nonminimal_bool`,
  `unnecessary_get_then_check`, `format_in_format_args`, `match_single_binding`,
  `redundant_locals`, `doc_lazy_continuation`, `if_same_then_else`,
  `match_like_matches_macro`, `redundant_guards`, `assertions_on_constants`,
  `manual_strip`, `no_effect_replace`, `single_range_in_vec_init`,
  `suspicious_command_arg_space`.

Local commands:

```sh
just lint
just check
```

`just lint` is Clippy only (the CI lint job also runs format, script, and
release-tool checks). `just check` runs format, the shared Clippy gate, and
`cargo test --no-fail-fast`.

`just test` and `just check` run each test binary with at most 16 test threads
(fewer on hosts with fewer logical CPUs); export `RUST_TEST_THREADS` to override.
The shared test spawn helpers also set `BOB_MAX_THREADS=2` on the `bob` children
they start, so concurrent tests do not each start one worker per CPU. A test that needs a
different pool size sets its own `BOB_MAX_THREADS` on the command; the later value
wins. CI runs `cargo test` directly and keeps libtest's default thread count.

When full=true, Linux installs zsh, pandoc, poppler utilities, TeX packages, fonts, and
other tools needed by tests that otherwise self-skip. A ci/full* push also enables this
set of tools. macOS installs Bash 5 for tests that need it while preserving its native
BSD utilities.

## Measured GitHub job times

The CI phase measured these wall times on GitHub Actions:

| Run | Lint | Package | Linux tests | macOS tests |
| --- | --- | --- | --- | --- |
| Normal, full=false | 1m13s | 1m15s | 3m49s | 7m10s |
| Full, full=true | 1m43s | 1m48s | 7m10s | 11m35s |

Runner queues and cache state change these times; use them as a reference, not a
service-level target.

## Keep tests portable

Tests must not depend on a developer's HOME configuration, extra PATH tools, locale, or
timezone. Give tests temporary configuration and directories, put any stub executable
on a test-controlled PATH, and set an available UTF-8 locale or make text assertions
locale-independent. Set TZ explicitly when a test depends on a date.

## Run CI on a scratch branch

Push a ci/** branch to run the normal workflow without changing master. Use a branch
starting with ci/full to run the extra Linux tools. Remove the scratch branch after
review. For release workflow changes, use ci/release/**; those runs are always dry
runs.

## Precommit macOS check

`scripts/dev/macos-ci-check` checks this checkout's current files on GitHub Actions. It snapshots the
working tree into a throwaway commit object through a temporary index, pushes it only to
`refs/heads/ci/precommit/<id>`, follows every required workflow for that exact SHA,
prints each required job's steps, and deletes the remote branch. HEAD, local
branches, the caller's index, and working files stay unchanged. The snapshot includes
tracked modifications, deletions, and non-ignored untracked files as they exist on
disk, including partially staged files' worktree contents. Ignored files and dirty
submodules are not uploaded; dirty submodules are refused.

| Option | Effect |
| --- | --- |
| `-f`, `--fresh` | Never reuse an earlier green run |
| `-l`, `--landed [REV]` | Check a commit already on master (default `HEAD`) instead of the working files |

Prerequisites: `python3`, `git`, authenticated `gh`, push access, and a GitHub origin
that identifies `bobs-org/bob-cli`. The command never prints credentials or logs in
for you.

Default deadlines, overridable with positive finite `BOB_MACOS_CI_*_SECONDS` values:

| Variable | Default | Meaning |
| --- | --- | --- |
| `BOB_MACOS_CI_DISCOVERY_SECONDS` | 300 | Find every required run after the push, and see a requested rerun start |
| `BOB_MACOS_CI_TOTAL_SECONDS` | 5400 | Overall check, including push, wait, and reruns |
| `BOB_MACOS_CI_COMMAND_SECONDS` | 60 | Each git/gh call, capped by remaining time; leftover below 1s (or the command cap) is the deadline |
| `BOB_MACOS_CI_CLEANUP_SECONDS` | 120 | Cancel unfinished runs and delete the ref |
| `BOB_MACOS_CI_POLL_SECONDS` | 10 | Interval between status polls |

### Required coverage

`.github/ci-gate.json` names the workflows, their required jobs, and each job's required
steps. The gate reads it from the revision being tested, so change it in the same commit
as the workflow. Today that is `ci.yml` with job
`test (macos-latest)` and steps `Lint macOS-only targets`, `Run tests`, and
`Run archive-move presenter cases`.

Each named workflow must succeed as a whole, including jobs the file does not name.
Every named job and step must succeed; other steps may be skipped. A missing or
malformed file, or a green run without the named coverage, exits `2`.

A job that depends on others should not run under `always()`. If one of them gets no
runner, that job would fail, and the gate would report a real failure instead of
retrying.

### Runner misses

GitHub sometimes cancels a job after about 15 minutes because no hosted runner picked
it up, and may still mark the whole run failed. The gate treats a cancelled job with no
steps as unverified. It asks for a rerun only when GitHub's annotation confirms the
miss, nothing else failed, and the branch still points at the tested SHA. It retries at
most twice within the total deadline and accepts only results from the new attempt.
Tests that ran, user cancellations, and superseded runs are never retried.

### Reusing a green run

Before pushing, the gate looks for a run from the last 24 hours that tested exactly the
same files. The run must be a push to `ci/precommit/*` or master in this repository.
Every required workflow must be green for one SHA and branch, and the same job and step
checks apply as for a new run. A later real failure of the same files rules the match
out. On a match the gate prints the tested SHA and run URLs and pushes nothing. Use
`--fresh` when you need a new run.

### After landing

`--landed` checks a pushed commit without pushing, deleting, or cancelling anything. It
works in a dirty checkout. If the same files already passed, the
match ends the wait. A failure of the landed commit's own run is
never overridden. Without a match, the gate follows that commit's own master push, with
the same retry rule and exit codes. Use `--landed --fresh` when the exact SHA itself
must pass, such as for a release.

### Results and cleanup

Exit codes: `0` every required workflow, job, and step passed, in this run or a
verified run of the same files, and any pushed branch was verifiably deleted; `1` a
required workflow completed with a real CI failure; `2` verification could not finish
(missing prerequisites, no matching run, deadline, cancellation, no hosted runner after
the reruns, missing coverage, or cleanup failure). Cleanup failure takes precedence and
returns `2` while still reporting any observed CI failure.

SIGINT and SIGTERM stop child processes, cancel this snapshot's unfinished runs when
possible, delete only this invocation's ref, and verify it is gone. An already-absent
ref is success. A ref that now points at a different SHA is not deleted. If deletion
cannot be verified, the printed repository, ref, snapshot SHA, and deletion command
are the recovery path.

Offline tests, which never invoke the live gate:

```sh
python3 -B scripts/dev/test_macos_ci_check.py
```

From a SASE agent, run the live gate through `sase monitor start` with profile
`verify` and a timeout longer than 90 minutes plus the two-minute cleanup budget
(for example `--timeout 95m`). The command snapshots and pushes before waiting, so
`verify` is the right profile. `--next` should inspect the result, repair if needed,
record verification evidence, and close the assigned bead. Wait for
`sase monitor start` itself to exit.

## Related

- [Release train reference](releases/reference.md)
- [Test release workflow changes](releases/test-release-workflow-changes.md)
- [Build the docs](build.md)
