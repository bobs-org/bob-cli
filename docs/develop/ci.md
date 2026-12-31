---
title: bob-cli CI
description: Triggers, jobs, platform coverage, and local checks for the bob-cli CI workflows.
---

# bob-cli CI

Two reusable workflows check bob-cli. `ci.yml` checks Rust code, scripts, and package
contents on Linux. `macos.yml` lints and tests on macOS. The release train calls both for
the exact SHA it plans to release, with full=true on Linux.

## Triggers

Both workflows run on pushes to master and ci/** branches, pull requests, manual
workflow dispatches, and workflow_call. The release workflow passes the SHA to both
through workflow_call. Only `ci.yml` accepts full, a boolean that defaults to false.

| Workflow | When a newer push arrives |
| --- | --- |
| `ci.yml` | Every push keeps its own run. Nothing is cancelled. |
| `macos.yml` | On master, the current run finishes and only the newest waiting push runs next. Other branches, pull requests, and the train never wait for each other. |

A busy master can therefore skip macOS for a commit, but always tests its latest one.

### Missed macOS runners

GitHub sometimes cancels a macOS job because no runner was free. The run then ends red
without testing anything. `rerun-missed.yml` starts after each macOS run on master and
each scheduled release. It reruns only the missed jobs, on the same commit, up to four
times. `tools/ci/rerun_missed.py` decides, and leaves the run alone when:

- a job failed, timed out, or was cancelled after it started;
- GitHub's annotation does not confirm the missing runner;
- a newer run of the same workflow exists;
- for a macOS run, master has moved on;
- for a release, `RELEASES_PAUSED` is not `false`, or master's workflow files have changed
  since, because [GitHub would then refuse the
  tag](releases/recover-a-failed-release.md#a-workflow-file-changed-during-the-run).

A rerun release can publish with nobody watching. It still needs every Linux and macOS
job to pass on the planned commit. A release that someone dispatched by hand is never
rerun.

Pass `--dry-run` and a run ID to see its decision for any finished run. For a release,
also set `RELEASES_PAUSED=false`.

## Jobs

| Workflow | Job | Checks | Local equivalent |
| --- | --- | --- | --- |
| `ci.yml` | lint | Format and clippy | just fmt; just lint |
| `ci.yml` | scripts | Script checks and release-tool tests | just check-scripts; just check-release-tools |
| `ci.yml` | unit | Library unit tests | python3 tools/ci/lanes.py run linux unit |
| `ci.yml` | cli | The `cli` integration test | python3 tools/ci/lanes.py run linux cli |
| `ci.yml` | integration | Every other integration test, the binaries' own tests, doctests, and the assets package | python3 tools/ci/lanes.py run linux integration |
| `ci.yml` | package | Package contents and archive size | just package-check |
| `macos.yml` | unit | macOS lint, library unit tests, and the archive-move presenter cases | just lint; python3 tools/ci/lanes.py run macos unit |
| `macos.yml` | integration | Everything the Linux cli and integration jobs run | python3 tools/ci/lanes.py run macos integration |

`ci.yml` runs on ubuntu-latest and `macos.yml` on macos-latest.

The scripts job runs release-tool unit tests through check-release-tools. The package job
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

## Test lanes and memory

`src/` is one crate of more than a million lines. Compiling it takes about 8 GB as a
library and 11 GB as the library's own test build. `cargo test --workspace` can run both
at once, which is more than a 16 GB Linux runner has. So the tests are split into lanes,
and no cargo call in a lane builds both forms.

`tools/ci/lanes.py` owns the split:

- `lanes.py check` compares the lanes with `cargo metadata` and fails unless every test
  target runs exactly once per platform. `just check-scripts` runs the same check.
- A new file in `tests/` joins the integration group by itself. A new workspace package
  needs a group.
- `lanes.py run PLATFORM LANE` runs each group even when an earlier one fails. It builds
  before it tests, so the log shows both times.

Two more rules keep the big compiles apart. Clippy checks both forms, so CI runs it with
one cargo job. The unit lane builds `bob` before its tests start, because a test in
`src/native/ref_jobs/kick.rs` runs that build itself.

`tools/ci/resources.py` wraps each heavy step. It prints memory, swap, disk, and compiler
use every 30 seconds and adds the peaks to the run summary. Its limit is shorter than the
step's: a step that hangs lists its running processes and then stops, while the log can
still be saved.

## Mac builds

`mac-build.yml` is separate from both CI workflows, so a cancelled test run does not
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

GitHub drops a job that waits too long for a macOS runner, and the build then shows as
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

`just lint` is Clippy only (the CI lint job also checks formatting). `just check` runs
format, the shared Clippy gate, and `cargo test --no-fail-fast`.

SASE agents run `sase tool run check` instead of `just check`. A guard in
`tools/require_tool_run` refuses the raw recipe; [Build the docs](build.md#bob-cli)
explains it and its bypass. The guard does nothing in CI, where `SASE_AGENT` is not set.

`just test` and `just check` run each test binary with at most 16 test threads
(fewer on hosts with fewer logical CPUs); export `RUST_TEST_THREADS` to override.
The shared test spawn helpers also set `BOB_MAX_THREADS=2` on the `bob` children
they start, so concurrent tests do not each start one worker per CPU. A test that needs a
different pool size sets its own `BOB_MAX_THREADS` on the command; the later value
wins. CI calls `cargo test` through the lanes and keeps libtest's default thread count.

When full=true, every Linux test job runs `tools/ci/install_full_tools`, which installs
zsh, pandoc, poppler utilities, TeX packages, fonts, and other tools needed by tests
that otherwise self-skip. A ci/full* push also enables this set of tools. A download
that is too slow is retried from another Ubuntu mirror. macOS installs Bash 5 for tests
that need it while preserving its native BSD utilities.

## Measured GitHub job times

Measured on 2026-12-22 from 06:00 to 17:20 UTC, without a build cache. Job times are
medians with the range in parentheses. They leave out the wait for a runner. The macOS
runners differ a lot in speed.

| Workflow | Job | Normal | With the full Linux tools | Peak memory |
| --- | --- | --- | --- | --- |
| `ci.yml` | lint | 5m56s (4m29s to 7m43s) | same steps | 8.8 GiB |
| `ci.yml` | scripts | 5m26s (4m31s to 7m05s) | same steps | 8.5 GiB |
| `ci.yml` | unit | 6m46s (5m50s to 8m15s) | 9m18s (8m06s to 10m26s) | 12.1 GiB |
| `ci.yml` | cli | 9m48s (8m15s to 11m06s) | 11m47s (10m15s to 13m21s) | 8.8 GiB |
| `ci.yml` | integration | 5m30s (5m05s to 6m38s) | 7m18s (6m47s to 10m04s) | 8.8 GiB |
| `ci.yml` | package | 2m49s (1m58s to 3m37s) | same steps | 9.1 GiB |
| `macos.yml` | unit | 30m45s (20m09s to 38m28s) | not used | 5.8 GiB, plus 1.0 GiB of swap |
| `macos.yml` | integration | 27m10s (22m09s to 30m22s) | not used | 5.7 GiB |

The normal Linux times come from 11 runs, and the full-tools times from three or four.
The macOS times come from six unit jobs and eight integration jobs, including those the
release train ran. The runners have 16 GB on Linux and 7 GB on macOS.

Use these times as a reference, not a service-level target.

### Before and after the split

Before the split, one workflow ran a single test job per platform, and a newer push
cancelled the older run.

| Measure | Before | After |
| --- | --- | --- |
| Linux, push to green on master | No Linux-only result; its test job alone took 18m47s (2 runs) | 10m05s (8m21s to 11m13s, 9 runs) |
| Linux runs cancelled by a newer push | 152 of the last 200 `ci.yml` runs were cancelled | 0 of 9 master pushes |
| Longest macOS job | 48 to 88 minutes | 38m28s |
| macOS, push to green | One full run: 87m32s, Linux included | 65m41s (59m04s to 124m03s, 5 runs) |

- **Linux** meets its target of about 12 minutes. A Linux job waits about seven seconds
  for a runner. The slowest step left is the `cli` job's test step, at 9m35s.
- **macOS** jobs are shorter, but often wait longer than they run. The median wait was
  32m13s for `unit` and 20m29s for `integration`. The slowest steps left are in `unit`:
  its tests, at 19m31s, and Clippy, at 12m10s. The longest compiles are Clippy, at up to
  14m31s, and the library's unit tests, at up to 11m39s.

### macOS runs without a result

Only three of the nine master pushes got a macOS result. Three waiting runs were replaced
by a newer push, as intended. The other three failed because GitHub had no runner for a
job. Counting every branch and the release train, that happened to 5 of 11 `unit` jobs and
3 of 11 `integration` jobs. A missed job waited a median of 45 minutes before GitHub
cancelled it.

The account can run five macOS jobs at once, shared with bob-mac-capture. That limit was
not the cause: the two repositories averaged 2.7 running macOS jobs and reached five in
2% of minutes. [Mac Capture CI](mac-capture/ci.md) has its own times from the same day.

## Keep tests portable

Tests must not depend on a developer's HOME configuration, extra PATH tools, locale, or
timezone. Give tests temporary configuration and directories, put any stub executable
on a test-controlled PATH, and set an available UTF-8 locale or make text assertions
locale-independent. Set TZ explicitly when a test depends on a date.

## Run CI on a scratch branch

Push a ci/** branch to run both workflows without changing master. Use a branch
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
| `-f`, `--fresh` | Never use an earlier run, green or unfinished |
| `-l`, `--landed [REV]` | Check a commit already on master (default `HEAD`) instead of the working files |

Prerequisites: `python3`, `git`, authenticated `gh`, push access, and a GitHub origin
that identifies `bobs-org/bob-cli`. The command never prints credentials or logs in
for you.

Waiting for a runner and running have separate limits, so a long queue cannot use up a
job's time. Override any limit with a positive finite `BOB_MACOS_CI_*_SECONDS` value:

| Variable | Default | Meaning |
| --- | --- | --- |
| `BOB_MACOS_CI_QUEUE_SECONDS` | 14400 | Time when no required job is running, across all reruns |
| `BOB_MACOS_CI_RUN_SECONDS` | 5400 | Time since the newest running job started |
| `BOB_MACOS_CI_TOTAL_SECONDS` | unset | If set, caps the whole check |
| `BOB_MACOS_CI_DISCOVERY_SECONDS` | 300 | Find every required run after the push, and see a requested rerun start |
| `BOB_MACOS_CI_COMMAND_SECONDS` | 60 | Each git/gh call, capped by remaining time; leftover below 1s (or the command cap) is the deadline |
| `BOB_MACOS_CI_CLEANUP_SECONDS` | 120 | Find and cancel unfinished runs, and delete the ref |
| `BOB_MACOS_CI_POLL_SECONDS` | unset | If set, a fixed interval between status polls; by default about 15 seconds while a job runs and 45 while all wait |
| `BOB_MACOS_CI_RETRY_SECONDS` | 10 | Pause before trying a failed call again, or rereading a result that GitHub has not finished updating |

### GitHub's rate limit

Every agent shares one quota of 5,000 GitHub calls an hour. Two rules keep the gate from
losing a check to it:

- **Polling is free while nothing changes.** Each poll sends back the last `ETag`, and
  GitHub does not charge for an unchanged answer.
- **A spent quota is a pause.** The gate waits until the reset time in the refused call's
  own headers, then goes on. This covers every `gh` call, from the login check at startup
  to the cancel during cleanup. If the reset comes after the total limit or the cleanup
  time, the gate stops with exit code `2`. A real login or permission error stops it at
  once.

Do not check the quota with `gh api rate_limit`. It has reported thousands of calls left
while GitHub was refusing real ones. `gh api -i repos/bobs-org/bob-cli` shows the true
`X-RateLimit` headers.

### Required coverage

`.github/ci-gate.json` names the workflows, their required jobs, and each job's required
steps. The gate reads it from the revision being tested, so change it in the same commit
as the workflow. Today that is every job in `ci.yml` and `macos.yml`, so a precommit check
gives the Linux verdict too. `just check-release-tools` fails if the file and the
workflows disagree.

Each named workflow must succeed as a whole, including jobs the file does not name.
Every named job and step must succeed; other steps may be skipped. A missing or
malformed file, or a green run without the named coverage, exits `2`.

A job that depends on others should not run under `always()`. If one of them gets no
runner, that job would fail, and the gate would report a real failure instead of
retrying.

### Runner misses

GitHub sometimes cancels a job because no hosted runner picked it up, and may still mark
the whole run failed. This can take 15 minutes, or more than an hour when runners are
short. The gate treats a cancelled job with no
steps as unverified. It asks for a rerun only when GitHub's annotation confirms the
miss, nothing else failed, and the branch still points at the tested SHA. It retries at
most four times within the queue limit. Tests that ran, user cancellations, and
superseded runs are never retried.

Only the missed jobs run again, and they must report a new result. Finished jobs keep
theirs, so they do not wait for another Mac. The gate reruns the whole workflow only if
GitHub refuses the smaller request.

### Reusing a green run

Before pushing, the gate looks for a run from the last 24 hours that tested exactly the
same files. The run must be a push to `ci/precommit/*` or master in this repository.
Every required workflow must be green for one SHA and branch, and the same job and step
checks apply as for a new run. A later real failure of the same files rules the match
out. On a match the gate prints the tested SHA and run URLs and pushes nothing. Use
`--fresh` when you need a new run.

### Keeping a pass after a rebase

A green check still counts after a conflict-free rebase onto a newer master. The gate
then exits `0` without a push. It proves the rebase itself, so nobody has to judge it.
All of these must hold:

- A `ci/precommit/*` snapshot from the last 24 hours passes every rule for reusing a
  green run.
- Its commit exists in this checkout. A snapshot made in another checkout does not count.
- Its base is an ancestor of the new base. A base is the newest commit of the local
  `origin/master` that the snapshot or the current `HEAD` contains, so committed work
  can be rebased too.
- `git merge-tree` moves the snapshot to the new base without a conflict, and the result
  is exactly the files being checked. This needs git 2.40 or newer.
- No run of the combined files has really failed in the last 24 hours.

The gate prints the tested SHA and both bases. **Nobody has tested the combined files at
that point.** The landing check does that, so always run `--landed` after the push. A
further edit, a conflict, an older git, or `--fresh` leads to a normal check.

### Joining an unfinished run

If a run on master or `ci/precommit/*` is already testing exactly the same files, and
nothing in it has failed, the gate follows it instead of pushing a second one.

- **It is never cancelled.** An interrupt or a passed limit only stops the watching.
- **Its own check reruns a missed job first.** The gate asks for the rerun itself after
  two minutes, in case that check is gone.
- **Its branch is deleted only after the run has passed or failed.**
- **A run that ends without a result is replaced.** The gate pushes a snapshot as usual.
  The time already spent in the queue still counts toward the limit.

### After landing

`--landed` checks a pushed commit without pushing, deleting, or cancelling anything. It
works in a dirty checkout. If the same files already passed, the
match ends the wait. A failure of the landed commit's own run is
never overridden. Without a match, the gate follows that commit's own master push, with
the same retry rule and exit codes. It never joins another run or accepts a rebase,
because rebased files are new files. Use `--landed --fresh` when the exact SHA itself
must pass, such as for a release.

### Results and cleanup

Exit codes: `0` every required workflow, job, and step passed, in this run or in a
verified run of the same files or of the snapshot they were rebased from, and any pushed
branch was verifiably deleted; `1` a
required workflow completed with a real CI failure; `2` verification could not finish
(missing prerequisites, no matching run, a passed limit, cancellation, no hosted runner
after the reruns, missing coverage, or cleanup failure). Cleanup failure takes precedence and
returns `2` while still reporting any observed CI failure.

SIGINT and SIGTERM stop child processes, cancel this snapshot's unfinished runs, delete
only this invocation's ref, and verify it is gone. An already-absent ref is success. A
ref that now points at a different SHA is not deleted. If deletion cannot be verified,
the printed repository, ref, snapshot SHA, and deletion command are the recovery path.

A failed cancel is tried again until the cleanup time ends. GitHub can list a run minutes
after the push, so the gate also keeps looking for runs it has not seen yet, for at most
three quarters of that time. It cancels only a run that matches the workflow, the push
event, the SHA, and the branch.

**While a run may still be going, the gate keeps the branch and exits `2`.** That happens in
two cases:

- **A known run could not be cancelled.** The gate prints its URL and the exact
  `gh run cancel` command.
- **A workflow's run was never seen.** Only GitHub's own empty answers over the full
  discovery time prove that there is none. An interrupt or a failed search does not. The
  gate names the workflow and prints the commands to find its run, cancel it, and then
  delete the branch.

Run the printed commands, because a run holds a place in the macOS queue until it ends. The
deletion works only while the branch still points at the snapshot.

Offline tests, which never invoke the live gate:

```sh
python3 -B scripts/dev/test_macos_ci_check.py
```

From a SASE agent, run the live gate through `sase monitor start` with profile
`verify` and `--timeout 6h`, which covers the queue limit, the run limit, and cleanup.
The command snapshots and pushes before waiting, so `verify` is the right profile.
`--next` should inspect the result, repair if needed, record verification evidence, and
close the assigned bead. Wait for `sase monitor start` itself to exit.

## Related

- [Release train reference](releases/reference.md)
- [Test release workflow changes](releases/test-release-workflow-changes.md)
- [Build the docs](build.md)
