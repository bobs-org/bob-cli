from __future__ import annotations

"""Names, paths, and rules that CI and the installer must agree on."""

import re
from dataclasses import dataclass
from typing import Optional

REPO_SLUG = "bobs-org/bob-cli"
RELEASE_TAG = "mac-builds"
WORKFLOW_FILE = "mac-build.yml"
WORKFLOW_URL = f"https://github.com/{REPO_SLUG}/actions/workflows/{WORKFLOW_FILE}"
RUNS_API = (
    f"https://api.github.com/repos/{REPO_SLUG}/actions/workflows/{WORKFLOW_FILE}/runs"
    "?branch=master&per_page=1"
)
RELEASE_API = f"https://api.github.com/repos/{REPO_SLUG}/releases/tags/{RELEASE_TAG}"
TARGET = "aarch64-apple-darwin"
BINARIES = ("bob", "bob_pomodoro", "bob_notify", "tmux_bob_pomodoro")
KEEP_BUILDS = 30

# Everything that can change the binaries. Cargo.toml's `include` list names the
# same files one by one; test_contract.py keeps the two in step.
BUILD_INPUTS = (
    "Cargo.lock",
    "Cargo.toml",
    "crates",
    "rust-toolchain.toml",
    "scripts/bob_notify",
    "scripts/bob_pomodoro",
    "scripts/build-version",
    "scripts/gkeep_adapter.py",
    "scripts/lib/bob_shell.sh",
    "scripts/tmux_bob_pomodoro",
    "scripts/web_clip/diagram_render.py",
    "scripts/web_clip/snapshot.js",
    "scripts/web_clip/template/reader.css",
    "scripts/web_clip/web_clip_adapter.py",
    "scripts/web_clip/web_clip_render.py",
    "src",
)

SHA_RE = re.compile(r"[0-9a-f]{40}")
_ASSET_RE = re.compile(rf"bob-([0-9a-f]{{40}})-{re.escape(TARGET)}\.tar\.xz")


class InvalidRelease(ValueError):
    """GitHub answered, but not with a usable `mac-builds` release."""


@dataclass(frozen=True)
class Build:
    """One uploaded archive."""

    sha: str
    name: str
    size: int
    digest: str
    created_at: str
    asset_id: int

    @property
    def url(self) -> str:
        return (
            f"https://github.com/{REPO_SLUG}/releases/download/{RELEASE_TAG}/{self.name}"
        )


@dataclass(frozen=True)
class Choice:
    """The best build for a commit."""

    build: Build
    missing: int
    same_inputs: bool


def asset_name(sha: str) -> str:
    if not SHA_RE.fullmatch(sha):
        raise ValueError(f"not a full commit SHA: {sha!r}")
    return f"bob-{sha}-{TARGET}.tar.xz"


def parse_builds(release: object) -> list[Build]:
    """Return the uploaded builds in a GitHub release payload."""
    if not isinstance(release, dict) or release.get("tag_name") != RELEASE_TAG:
        raise InvalidRelease(f"the response is not the {RELEASE_TAG} release")
    assets = release.get("assets")
    if not isinstance(assets, list):
        raise InvalidRelease("the release has no asset list")
    builds = []
    for asset in assets:
        if not isinstance(asset, dict):
            raise InvalidRelease("the release has a malformed asset")
        name = asset.get("name")
        match = _ASSET_RE.fullmatch(name) if isinstance(name, str) else None
        # `starter` marks an upload that never finished.
        if match is None or asset.get("state") != "uploaded":
            continue
        size = asset.get("size")
        if not isinstance(size, int) or isinstance(size, bool) or size <= 0:
            raise InvalidRelease(f"{name} has no size")
        asset_id = asset.get("id")
        builds.append(
            Build(
                sha=match.group(1),
                name=name,
                size=size,
                digest=str(asset.get("digest") or ""),
                created_at=str(asset.get("created_at") or ""),
                asset_id=asset_id if isinstance(asset_id, int) else 0,
            )
        )
    return builds


def choose(repo, builds: list[Build], target: str) -> Optional[Choice]:
    """Pick the build for *target*: equal inputs first, then fewest missing commits.

    Only builds of *target* or its ancestors are eligible, so a build never
    contains a commit that *target* does not.
    """
    ancestors = repo.ancestors(target)
    eligible = [build for build in builds if build.sha in ancestors]
    wanted = repo.inputs_key(target)
    same = [build for build in eligible if repo.inputs_key(build.sha) == wanted]
    ranked = sorted(
        (repo.count(build.sha, target), build.sha, build) for build in same or eligible
    )
    if not ranked:
        return None
    missing, _, build = ranked[0]
    return Choice(build=build, missing=missing, same_inputs=bool(same))
