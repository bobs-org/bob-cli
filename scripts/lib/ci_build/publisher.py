from __future__ import annotations

"""The CI side: decide whether to build, publish to the prerelease, and retry."""

import json
import subprocess
from pathlib import Path
from typing import Optional

from ci_build.archive import file_sha256
from ci_build.contract import (
    KEEP_BUILDS,
    RELEASE_TAG,
    REPO_SLUG,
    WORKFLOW_FILE,
    asset_name,
    choose,
    parse_builds,
)
from ci_build.gitrepo import Repo

_BUILD_JOB = "build"
_MAX_RETRIES = 4
_TITLE = "Mac builds of master"
_NOTES = f"""\
Apple silicon builds of `master`, downloaded by `just install`. These are not Bob \
versions: see https://bobs-org.github.io/reference/releases/#mac-builds.

Each archive is named after the commit it was built from. Only the newest \
{KEEP_BUILDS} are kept.
"""


class PublishError(RuntimeError):
    """GitHub refused a step, or the published asset is wrong."""


def _gh(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["gh", *args], check=False, capture_output=True, text=True, timeout=900
    )


def _gh_ok(*args: str) -> str:
    proc = _gh(*args)
    if proc.returncode != 0:
        raise PublishError(f"gh {' '.join(args[:3])}: {proc.stderr.strip()}")
    return proc.stdout


def fetch_release() -> Optional[dict]:
    """Return the prerelease, or None when it does not exist yet."""
    path = f"repos/{REPO_SLUG}/releases/tags/{RELEASE_TAG}"
    proc = _gh("api", path)
    if proc.returncode != 0:
        if "HTTP 404" in proc.stderr:
            return None
        raise PublishError(f"gh api {path}: {proc.stderr.strip()}")
    return json.loads(proc.stdout)


def needed(repo: Repo, sha: str) -> tuple[bool, str]:
    """Say whether *sha* needs a build, and why."""
    release = fetch_release()
    choice = choose(repo, parse_builds(release), sha) if release else None
    if choice is None:
        return True, "no earlier Mac build covers this commit"
    if choice.same_inputs:
        return False, f"{choice.build.sha[:7]} was built from the same files"
    return True, f"build inputs changed since {choice.build.sha[:7]}"


def _delete_asset(asset_id: int) -> None:
    _gh_ok(
        "api", "--method", "DELETE", f"repos/{REPO_SLUG}/releases/assets/{asset_id}"
    )


def publish(archive: Path, sha: str) -> list[str]:
    """Upload *archive* for *sha*, prune old builds, and return a log."""
    name = asset_name(sha)
    if archive.name != name:
        raise PublishError(f"{archive.name} is not named {name}")
    log = []
    release = fetch_release()
    if release is None:
        _gh_ok(
            "release", "create", RELEASE_TAG,
            "--repo", REPO_SLUG,
            "--prerelease",
            "--latest=false",
            "--title", _TITLE,
            "--notes", _NOTES,
        )  # fmt: skip
        log.append(f"created the {RELEASE_TAG} prerelease")
        release = {"assets": []}
    existing = [a for a in release.get("assets", []) if a.get("name") == name]
    upload = not any(asset.get("state") == "uploaded" for asset in existing)
    if not upload:
        log.append(f"{name} is already published")
    else:
        for asset in existing:
            _delete_asset(asset["id"])
            log.append(f"removed an incomplete upload of {name}")
        _gh_ok("release", "upload", RELEASE_TAG, str(archive), "--repo", REPO_SLUG)
        log.append(f"uploaded {name}")

    builds = parse_builds(fetch_release())
    published = next((build for build in builds if build.name == name), None)
    if published is None:
        raise PublishError(f"{name} is missing after the upload")
    if upload and published.digest != f"sha256:{file_sha256(archive)}":
        raise PublishError(f"{name} does not match the local archive")
    newest = sorted(builds, key=lambda b: (b.created_at, b.asset_id), reverse=True)
    for build in newest[KEEP_BUILDS:]:
        _delete_asset(build.asset_id)
        log.append(f"pruned {build.name}")
    return log


def retry(run_id: int, retries: int) -> str:
    """Start another run if GitHub never gave *run_id*'s build a runner."""
    path = f"repos/{REPO_SLUG}/actions/runs/{run_id}/jobs"
    jobs = json.loads(_gh_ok("api", path))["jobs"]
    build = next((job for job in jobs if job["name"] == _BUILD_JOB), None)
    if build is None:
        raise PublishError(f"run {run_id} has no {_BUILD_JOB} job")
    if build["runner_id"]:
        return "the build ran and failed, so it needs a fix, not a retry"
    if retries >= _MAX_RETRIES:
        raise PublishError(f"no macOS runner after {retries} retries; giving up")
    _gh_ok(
        "workflow", "run", WORKFLOW_FILE,
        "--repo", REPO_SLUG,
        "--ref", "master",
        "--field", f"retry={retries + 1}",
    )  # fmt: skip
    return f"no macOS runner was free; started retry {retries + 1} of {_MAX_RETRIES}"
