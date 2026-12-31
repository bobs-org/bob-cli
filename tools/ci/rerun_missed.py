#!/usr/bin/env python3
"""Rerun the jobs of a finished run that GitHub never gave a runner.

GitHub cancels a job that waits too long for a hosted runner. Nothing was tested, so
asking again on the same SHA hides no failure. Every other bad ending needs a person,
and this tool leaves it alone.

Rerunning a scheduled release can publish it, and the daily guard is not asked again. So
releases must still be armed, and the train must still be able to tag this one.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys

MAX_RETRIES = 4
BRANCH = "master"
RUNNER_MISS = "not acquired by runner of type hosted"
# The workflows this may rerun, and the only event each may have started from.
RELEASE = ".github/workflows/release.yml"
EVENTS = {".github/workflows/macos.yml": "push", RELEASE: "schedule"}
FINE = {"success", "skipped"}


class GitHubError(RuntimeError):
    """GitHub refused a request, or answered with something unreadable."""


def gh(*args: str) -> str:
    proc = subprocess.run(
        ["gh", *args], check=False, capture_output=True, text=True, timeout=120
    )
    if proc.returncode != 0:
        raise GitHubError(f"gh {' '.join(args[:3])}: {proc.stderr.strip()}")
    return proc.stdout


def api(path: str) -> dict | list:
    try:
        return json.loads(gh("api", path))
    except ValueError as exc:
        raise GitHubError(f"gh api {path}: {exc}") from exc


def never_ran(job: dict) -> bool:
    return job["conclusion"] == "cancelled" and not job["steps"] and not job["runner_id"]


def confirmed(repo: str, job: dict) -> bool:
    """Whether GitHub itself says that no runner took *job*."""
    notes = api(f"repos/{repo}/check-runs/{job['id']}/annotations")
    return any(RUNNER_MISS in (note.get("message") or "").lower() for note in notes)


def workflow_files(repo: str, ref: str) -> str:
    """The ID of the tree that holds every workflow file at *ref*."""
    for entry in api(f"repos/{repo}/contents/.github?ref={ref}"):
        if entry["name"] == "workflows":
            return entry["sha"]
    raise GitHubError(f"no .github/workflows at {ref}")


def release_is_blocked(repo: str, run: dict) -> str:
    """Why the train could not publish *run* now, or an empty string."""
    if os.environ.get("RELEASES_PAUSED") != "false":
        return "RELEASES_PAUSED is not false"
    # tools/release/integrate_bump.py refuses this too, but only after the Mac jobs.
    if workflow_files(repo, run["head_sha"]) != workflow_files(repo, BRANCH):
        return f"{BRANCH} changed a workflow file, so GitHub would refuse the tag"
    return ""


def reason_to_stop(repo: str, run: dict) -> str:
    """Why *run* must not be rerun, or an empty string when it may be."""
    workflow = run["path"].partition("@")[0]
    if EVENTS.get(workflow) != run["event"] or run["head_branch"] != BRANCH:
        return f"{workflow} from {run['event']} on {run['head_branch']} is not covered"
    if run["status"] != "completed":
        return f"the run is {run['status']}, so it has no result yet"
    if run["conclusion"] in FINE:
        return "the run passed"

    listing = api(f"repos/{repo}/actions/runs/{run['id']}/jobs?per_page=100")
    jobs = listing["jobs"]
    if len(jobs) != listing["total_count"]:
        return "GitHub did not list every job"
    bad = [job for job in jobs if job["conclusion"] not in FINE]
    ran = [job["name"] for job in bad if not never_ran(job)]
    if ran:
        return f"it needs a fix, not a rerun: {', '.join(ran)}"
    if not bad:
        return "no job is missing a result"
    unclear = [job["name"] for job in bad if not confirmed(repo, job)]
    if unclear:
        return f"GitHub did not report a missing runner for {', '.join(unclear)}"

    if run["run_attempt"] > MAX_RETRIES:
        return f"no runner after {MAX_RETRIES} reruns; giving up"
    # Last, so that little time passes between these answers and the request.
    newest = api(
        f"repos/{repo}/actions/workflows/{run['workflow_id']}/runs"
        f"?branch={BRANCH}&per_page=1"
    )["workflow_runs"]
    if not newest or newest[0]["id"] != run["id"]:
        return "a newer run replaces it"
    if workflow == RELEASE:
        # The train merges its bump into a master that moved, so the tip may differ.
        return release_is_blocked(repo, run)
    tip = api(f"repos/{repo}/commits/{BRANCH}")["sha"]
    if tip != run["head_sha"]:
        return f"{BRANCH} has moved on"
    return ""


def rerun(repo: str, run_id: int, *, dry_run: bool = False) -> str:
    run = api(f"repos/{repo}/actions/runs/{run_id}")
    stop = reason_to_stop(repo, run)
    if stop:
        return f"Left run {run_id} alone: {stop}."
    count = f"rerun {run['run_attempt']} of {MAX_RETRIES}"
    if dry_run:
        return f"Would start {count} of run {run_id}."
    # `--failed` includes cancelled jobs and keeps the finished ones and the SHA.
    gh("run", "rerun", str(run_id), "--failed", "--repo", repo)
    return f"No runner was free; started {count} of run {run_id}."


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("run_id", type=int, help="the finished run")
    parser.add_argument(
        "-n", "--dry-run", action="store_true", help="decide, but do not rerun"
    )
    parser.add_argument(
        "-r",
        "--repo",
        default=os.environ.get("GITHUB_REPOSITORY", "bobs-org/bob-cli"),
        help="owner/name (default: $GITHUB_REPOSITORY, else %(default)s)",
    )
    args = parser.parse_args(argv)
    try:
        message = rerun(args.repo, args.run_id, dry_run=args.dry_run)
    except GitHubError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    print(message)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as handle:
            handle.write(message + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
