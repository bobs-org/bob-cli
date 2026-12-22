from __future__ import annotations

"""Read-only Git queries against the bob-cli checkout."""

import os
import re
import subprocess
from typing import Optional

from ci_build.contract import BUILD_INPUTS

_VERSION = r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?"
_TAGGED_RE = re.compile(rf"({_VERSION})")
_STAMPED_RE = re.compile(rf"{_VERSION}\+(?:\d+\.)?g([0-9a-f]{{7,40}})")


class GitError(RuntimeError):
    """A Git query failed."""


class Repo:
    def __init__(self, directory: str) -> None:
        self.directory = str(directory)

    def _run(self, *args: str, stdin: Optional[str] = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, GIT_CONFIG_NOSYSTEM="1")
        command = ["git", "--no-optional-locks", "-C", self.directory, *args]
        try:
            return subprocess.run(
                command,
                check=False,
                capture_output=True,
                text=True,
                errors="replace",
                input=stdin,
                stdin=subprocess.DEVNULL if stdin is None else None,
                timeout=60,
                env=env,
            )
        except (OSError, subprocess.TimeoutExpired) as exc:
            raise GitError(f"git {args[0]}: {exc}") from exc

    def _read(self, *args: str, stdin: Optional[str] = None) -> str:
        proc = self._run(*args, stdin=stdin)
        if proc.returncode != 0:
            detail = proc.stderr.strip() or f"exit {proc.returncode}"
            raise GitError(f"git {args[0]}: {detail}")
        return proc.stdout.strip()

    def commit(self, ref: str) -> Optional[str]:
        """Return the full SHA of *ref*'s commit, or None when it has none here."""
        proc = self._run("rev-parse", "--verify", "--quiet", f"{ref}^{{commit}}")
        return proc.stdout.strip() if proc.returncode == 0 else None

    def head(self) -> str:
        sha = self.commit("HEAD")
        if sha is None:
            raise GitError("this checkout has no commit")
        return sha

    def is_ancestor(self, base: str, tip: str) -> bool:
        """True when *base* is *tip* or one of its ancestors."""
        proc = self._run("merge-base", "--is-ancestor", base, tip)
        if proc.returncode not in (0, 1):
            raise GitError(f"git merge-base: {proc.stderr.strip()}")
        return proc.returncode == 0

    def ancestors(self, tip: str) -> set[str]:
        """Return *tip* and every commit it contains."""
        return set(self._read("rev-list", tip).split())

    def count(self, base: str, tip: str, *paths: str) -> int:
        """Count commits in ``base..tip``, optionally only those touching *paths*."""
        spec = [f"{base}..{tip}"] + (["--", *paths] if paths else [])
        return int(self._read("rev-list", "--count", *spec))

    def inputs_key(self, sha: str) -> str:
        """Identify the content of every build input at *sha*."""
        return self._read("ls-tree", "--full-tree", sha, "--", *BUILD_INPUTS)

    def changed_inputs(self) -> bool:
        """True when a build input has staged, unstaged, or untracked changes."""
        return bool(
            self._read("status", "--porcelain=v1", "-uall", "--", *BUILD_INPUTS)
        )

    def _unique_commit(self, prefix: str) -> Optional[str]:
        names = self._read("rev-parse", f"--disambiguate={prefix}")
        if not names:
            return None
        kinds = self._read("cat-file", "--batch-check", stdin=names + "\n")
        commits = [
            fields[0]
            for fields in (line.split() for line in kinds.splitlines())
            if len(fields) > 1 and fields[1] == "commit"
        ]
        return commits[0] if len(commits) == 1 else None

    def resolve_version(self, version: str) -> Optional[str]:
        """Return the commit a `bob --version` stamp proves, or None.

        Dirty and unstamped versions, and prefixes shared by two commits, prove
        nothing.
        """
        stamped = _STAMPED_RE.fullmatch(version)
        if stamped:
            return self._unique_commit(stamped.group(1))
        tagged = _TAGGED_RE.fullmatch(version)
        if tagged:
            return self.commit(f"refs/tags/v{tagged.group(1)}")
        return None


def compile_reason(repo: Repo) -> str:
    """Say why this checkout cannot use a CI build, or return ``""``."""
    if repo.commit("refs/remotes/origin/master") is None:
        return "this checkout has no origin/master"
    if repo.changed_inputs():
        return "files that go into bob have local changes"
    local = repo.count("refs/remotes/origin/master", "HEAD", *BUILD_INPUTS)
    if local:
        noun = "commit that changes" if local == 1 else "commits that change"
        return f"{local} {noun} bob {'is' if local == 1 else 'are'} not on origin/master"
    return ""
