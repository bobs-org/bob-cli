#!/usr/bin/env python3
"""Integrate the release-train bump commit into a possibly moved master.

After full CI passes on the planned SHA S, `release-plz update` commits the
version bump as B (parent S, detached HEAD). The train used to push B with
fast-forward-only semantics: when master moved during the CI gate, the push
was rejected and the green release was dropped. This script implements the
merge-back rule instead:

- Fetch the remote branch. Fail closed when S is not an ancestor of the
  remote tip (rewritten history).
- When the tip still equals S, push B as a fast-forward.
- Otherwise merge B into the tip in a scratch worktree as M (first parent
  the tip, second parent B, subject `chore(release): merge ...`), then push
  M as a fast-forward of the fetched tip. On a moved tip, refetch, re-merge,
  and retry up to N times, then fail closed.
- On a merge conflict: abort, print the conflicting paths, fail closed.
- When master's workflow files changed since S, fail closed before the push:
  GitHub would then refuse to tag B, and leave the bump on master without
  its release.
- Leave the checkout detached at B, so `release-plz release` tags B (the
  exact CI-tested content plus release-plz edits) and never M (which contains
  untested raced commits).

Stdlib-only (Python >= 3.11). `--dry-run` computes the same plan and merge
locally without pushing.
"""

from __future__ import annotations

import argparse
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


# GitHub lets a token without its `workflows` permission tag a commit only when
# the commit's workflow files match the default branch. GITHUB_TOKEN cannot be
# given that permission.
WORKFLOWS = ".github/workflows"


class IntegrateError(ValueError):
    """A fail-closed integration refusal with a human-readable reason."""


def run_git(
    args: list[str],
    cwd: Path | str,
    check: bool = True,
    capture: bool = True,
) -> subprocess.CompletedProcess[str]:
    """Run `git <args>` in `cwd` and return the completed process."""
    proc = subprocess.run(
        ["git", *args],
        cwd=str(cwd),
        text=True,
        stdout=subprocess.PIPE if capture else None,
        stderr=subprocess.PIPE if capture else None,
        check=False,
    )
    if check and proc.returncode != 0:
        raise IntegrateError(
            f"git {' '.join(args)} failed (exit {proc.returncode}): "
            f"{(proc.stderr or '').strip()}"
        )
    return proc


def rev_parse(repo: Path | str, rev: str) -> str:
    """Resolve `rev` to a full SHA in `repo`."""
    proc = run_git(["rev-parse", "--verify", f"{rev}^{{commit}}"], cwd=repo)
    return (proc.stdout or "").strip()


def is_ancestor(repo: Path | str, old: str, new: str) -> bool:
    """Return True when `old` is an ancestor of `new`."""
    proc = run_git(
        ["merge-base", "--is-ancestor", old, new], cwd=repo, check=False
    )
    return proc.returncode == 0


def raced_count(repo: Path | str, base: str, tip: str) -> int:
    """Count commits in `tip` not reachable from `base`."""
    if base == tip:
        return 0
    proc = run_git(["rev-list", "--count", f"{base}..{tip}"], cwd=repo)
    return int((proc.stdout or "0").strip())


def bump_subject(repo: Path | str, bump: str) -> str:
    """Return the one-line subject of the bump commit."""
    proc = run_git(["log", "-1", "--format=%s", bump], cwd=repo)
    return (proc.stdout or "").strip()


RELEASE_SUBJECT_PREFIX = "chore(release): "


def merge_subject(subject: str, branch: str) -> str:
    """Return the merge-back subject for a bump commit `subject`.

    The bump subject already carries the `chore(release): ` prefix, so it is
    stripped before reuse: `chore(release): v0.7.0` merges as
    `chore(release): merge v0.7.0 into master`. The `chore(release)` type
    never matches `release_commits`, so the merge is not release-worthy.
    """
    label = subject.removeprefix(RELEASE_SUBJECT_PREFIX).strip()
    return f"chore(release): merge {label or 'release bump'} into {branch}"


def result_line(report: dict[str, str | int], dry_run: bool) -> str:
    """Return the one-line stdout verdict; never claims a push on --dry-run."""
    mode = str(report["mode"])
    raced = int(report["raced_commits"])
    if mode == "noop":
        return f"noop: no bump (HEAD is planned SHA {report['planned_sha']})"
    verb = "dry run, would push" if dry_run else "pushed"
    if mode == "ff":
        return f"fast-forward: {verb} {report['bump_commit']} (0 raced commits)"
    return (
        f"merge-back: {verb} {report['merge_sha']} over {raced} raced commits"
    )


def fetch_tip(repo: Path | str, remote: str, branch: str) -> str:
    """Fetch `branch` from `remote` and return the remote tip SHA."""
    run_git(["fetch", remote, branch], cwd=repo)
    proc = run_git(["rev-parse", "FETCH_HEAD"], cwd=repo)
    tip = (proc.stdout or "").strip()
    if not tip:
        raise IntegrateError(f"could not resolve {remote}/{branch} tip")
    return tip


def try_push(
    repo: Path | str, sha: str, remote: str, branch: str
) -> tuple[bool, str]:
    """Push `sha` as `refs/heads/<branch>`; return (ok, stderr)."""
    proc = run_git(
        ["push", remote, f"{sha}:refs/heads/{branch}"], cwd=repo, check=False
    )
    return proc.returncode == 0, (proc.stderr or "").strip()


def changed_workflows(repo: Path | str, bump: str, tip: str) -> list[str]:
    """List workflow files that differ between `bump` and `tip`."""
    proc = run_git(["diff", "--name-only", bump, tip, "--", WORKFLOWS], cwd=repo)
    return (proc.stdout or "").splitlines()


def conflicting_paths(repo: Path | str) -> list[str]:
    """List unmerged paths in `repo` (empty when none)."""
    proc = run_git(
        ["diff", "--name-only", "--diff-filter=U"], cwd=repo, check=False
    )
    return [line for line in (proc.stdout or "").splitlines() if line.strip()]


def merge_in_worktree(
    repo: Path, tip: str, bump: str, message: str
) -> tuple[str | None, list[str]]:
    """Merge `bump` into `tip` in a scratch worktree.

    Return `(merge_sha, [])` on success or `(None, conflicts)` when the
    merge conflicts. The worktree is always removed before returning.
    """
    workdir = Path(tempfile.mkdtemp(prefix="integrate-bump-"))
    try:
        run_git(["worktree", "add", "--detach", str(workdir), tip], cwd=repo)
        merge = run_git(
            ["merge", "--no-ff", "--no-commit", bump],
            cwd=workdir,
            check=False,
        )
        if merge.returncode != 0:
            conflicts = conflicting_paths(workdir)
            run_git(["merge", "--abort"], cwd=workdir, check=False)
            return None, conflicts
        run_git(["commit", "--no-verify", "-m", message], cwd=workdir)
        sha = rev_parse(workdir, "HEAD")
        return sha, []
    finally:
        run_git(
            ["worktree", "remove", "--force", str(workdir)],
            cwd=repo,
            check=False,
        )
        shutil.rmtree(workdir, ignore_errors=True)


def append_output(name: str, value: str) -> None:
    """Append one `name=value` line to `$GITHUB_OUTPUT` (or stdout locally)."""
    line = f"{name}={value}\n"
    path = os.environ.get("GITHUB_OUTPUT")
    if path:
        with open(path, "a", encoding="utf-8") as handle:
            handle.write(line)
    else:
        sys.stdout.write(line)


def append_summary(markdown: str) -> None:
    """Append Markdown to `$GITHUB_STEP_SUMMARY` (or stdout locally)."""
    path = os.environ.get("GITHUB_STEP_SUMMARY")
    if path:
        with open(path, "a", encoding="utf-8") as handle:
            handle.write(markdown)
    else:
        sys.stdout.write(markdown)


def format_summary(
    *,
    mode: str,
    planned_sha: str,
    bump_commit: str,
    raced: int,
    merge_sha: str,
    dry_run: bool,
) -> str:
    """Render the Markdown integration report."""
    lines = ["### Bump integration", ""]
    lines.append(f"- mode: `{mode}`")
    lines.append(f"- planned sha: `{planned_sha}`")
    lines.append(f"- bump commit: `{bump_commit}`")
    lines.append(f"- raced commits: `{raced}`")
    if merge_sha:
        lines.append(f"- merge commit: `{merge_sha}`")
    if dry_run:
        lines.append("- dry run: no push made")
    lines.append("")
    return "\n".join(lines)


def integrate(
    repo: Path,
    planned_sha: str,
    bump_commit: str,
    remote: str,
    branch: str,
    attempts: int,
    dry_run: bool,
) -> dict[str, str | int]:
    """Integrate `bump_commit` into `remote`/`branch`; return the report.

    Raises `IntegrateError` (fail closed) when history was rewritten, a raced
    commit changed a workflow file, the merge conflicts, or the push cannot
    land within `attempts` tries.
    """
    planned = rev_parse(repo, planned_sha)
    bump = rev_parse(repo, bump_commit)
    if attempts < 1:
        raise IntegrateError("--attempts must be at least 1")

    if bump != planned and not is_ancestor(repo, planned, bump):
        raise IntegrateError(
            f"planned SHA {planned} is not an ancestor of bump {bump}"
        )

    # No bump (release-plz found nothing new): nothing to integrate. The
    # release step still runs so a bump left over from a failed run ships.
    if bump == planned:
        run_git(["checkout", "--detach", bump], cwd=repo)
        return {
            "mode": "noop",
            "planned_sha": planned,
            "bump_commit": bump,
            "raced_commits": 0,
            "merge_sha": "",
        }

    merge_message = merge_subject(bump_subject(repo, bump), branch)
    last_error = ""
    merge_sha = ""
    raced = 0
    for attempt in range(1, attempts + 1):
        tip = fetch_tip(repo, remote, branch)
        if not is_ancestor(repo, planned, tip):
            raise IntegrateError(
                f"planned SHA {planned} is not an ancestor of "
                f"{remote}/{branch} tip {tip}: history was rewritten"
            )
        raced = raced_count(repo, planned, tip)
        if tip == planned:
            if dry_run:
                merge_sha = ""
                run_git(["checkout", "--detach", bump], cwd=repo)
                return {
                    "mode": "ff",
                    "planned_sha": planned,
                    "bump_commit": bump,
                    "raced_commits": 0,
                    "merge_sha": "",
                }
            ok, error = try_push(repo, bump, remote, branch)
            if ok:
                merge_sha = ""
                run_git(["checkout", "--detach", bump], cwd=repo)
                return {
                    "mode": "ff",
                    "planned_sha": planned,
                    "bump_commit": bump,
                    "raced_commits": 0,
                    "merge_sha": "",
                }
            last_error = error or "fast-forward push rejected"
            continue
        workflows = changed_workflows(repo, bump, tip)
        if workflows:
            raise IntegrateError(
                f"{remote}/{branch} changed {', '.join(workflows)} after "
                f"{planned} was planned, so GitHub would refuse to tag {bump}. "
                "Nothing was pushed; the next run plans the new tip"
            )
        merged, conflicts = merge_in_worktree(repo, tip, bump, merge_message)
        if merged is None:
            names = ", ".join(conflicts) if conflicts else "unknown paths"
            raise IntegrateError(
                f"merge conflict integrating {bump} into "
                f"{remote}/{branch} tip {tip}: {names}"
            )
        if dry_run:
            run_git(["checkout", "--detach", bump], cwd=repo)
            return {
                "mode": "merge",
                "planned_sha": planned,
                "bump_commit": bump,
                "raced_commits": raced,
                "merge_sha": merged,
            }
        ok, error = try_push(repo, merged, remote, branch)
        if ok:
            merge_sha = merged
            run_git(["checkout", "--detach", bump], cwd=repo)
            return {
                "mode": "merge",
                "planned_sha": planned,
                "bump_commit": bump,
                "raced_commits": raced,
                "merge_sha": merge_sha,
            }
        last_error = error or f"merge push rejected (attempt {attempt})"
    raise IntegrateError(
        f"could not integrate {bump} into {remote}/{branch} "
        f"after {attempts} attempts: {last_error}"
    )


def build_parser() -> argparse.ArgumentParser:
    """Build the `integrate_bump.py` argument parser."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--planned-sha",
        required=True,
        help="exact CI-tested SHA the release planned from (S)",
    )
    parser.add_argument(
        "--bump-commit",
        default="HEAD",
        help="bump commit to integrate (default HEAD)",
    )
    parser.add_argument("--remote", default="origin", help="default origin")
    parser.add_argument("--branch", default="master", help="default master")
    parser.add_argument(
        "--attempts",
        type=int,
        default=5,
        help="max fetch/merge/push rounds (default 5)",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="compute the plan and merge locally without pushing",
    )
    parser.add_argument(
        "--repo",
        default=".",
        help="repository checkout to operate in (default .)",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    """CLI entry point: integrate the bump commit, report, fail closed."""
    parser = build_parser()
    args = parser.parse_args(argv)
    repo = Path(args.repo)
    try:
        report = integrate(
            repo=repo,
            planned_sha=args.planned_sha,
            bump_commit=args.bump_commit,
            remote=args.remote,
            branch=args.branch,
            attempts=args.attempts,
            dry_run=args.dry_run,
        )
    except IntegrateError as exc:
        sys.stderr.write(f"integrate-bump: {exc}\n")
        return 1
    mode = str(report["mode"])
    raced = int(report["raced_commits"])  # type: ignore[arg-type]
    merge_sha = str(report["merge_sha"])
    bump = str(report["bump_commit"])
    planned = str(report["planned_sha"])
    append_output("mode", mode)
    append_output("raced_commits", str(raced))
    append_output("merge_sha", merge_sha)
    append_summary(
        format_summary(
            mode=mode,
            planned_sha=planned,
            bump_commit=bump,
            raced=raced,
            merge_sha=merge_sha,
            dry_run=args.dry_run,
        )
    )
    sys.stdout.write(result_line(report, args.dry_run) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
