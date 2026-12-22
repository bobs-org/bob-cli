from __future__ import annotations

"""The Cargo install root: who owns bob's files there, and replacing them safely."""

import json
import os
import re
import shutil
import signal
import subprocess
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, Optional

from ci_build.archive import file_sha256
from ci_build.contract import BINARIES, SHA_RE
from ci_build.gitrepo import Repo

RECEIPT = ".bob-ci-build.json"
_CARGO_STATE = (".crates.toml", ".crates2.json")
_PACKAGE_RE = re.compile(
    r'^"(?P<name>\S+) (?P<version>\S+) \((?P<source>[^"]*)\)"\s*=\s*\[(?P<bins>[^\]]*)\]',
    re.MULTILINE,
)


class RootError(RuntimeError):
    """The install root holds something this recipe must not replace."""


class RestoreError(RuntimeError):
    """A failed install could not put every previous file back."""


@dataclass(frozen=True)
class Ownership:
    """Which existing binaries are ours, and on whose word."""

    present: tuple[str, ...]
    cargo: frozenset[str]
    receipt: frozenset[str]
    receipt_sha: str = ""
    foreign: tuple[str, ...] = field(default=())

    @property
    def missing(self) -> tuple[str, ...]:
        return tuple(name for name in BINARIES if name not in self.present)


class InstallRoot:
    def __init__(self, path: Path) -> None:
        self.path = path
        self.bin = path / "bin"
        self.receipt_path = path / RECEIPT
        self.changed = False

    def _cargo_packages(self) -> list[tuple[str, str, frozenset[str]]]:
        """Return ``(name, source, binaries)`` for each package Cargo tracks here."""
        try:
            text = (self.path / ".crates.toml").read_text("utf-8")
        except FileNotFoundError:
            return []
        except (OSError, UnicodeError) as exc:
            raise RootError(f"cannot read Cargo's install list: {exc}") from exc
        return [
            (
                match["name"],
                match["source"],
                frozenset(re.findall(r'"([^"]+)"', match["bins"])),
            )
            for match in _PACKAGE_RE.finditer(text)
        ]

    def _receipt(self) -> tuple[str, dict]:
        try:
            data = json.loads(self.receipt_path.read_text("utf-8"))
        except (OSError, ValueError):
            return "", {}
        if not isinstance(data, dict) or data.get("v") != 1:
            return "", {}
        sha, files = data.get("sha"), data.get("files")
        if not isinstance(sha, str) or not SHA_RE.fullmatch(sha):
            return "", {}
        if not isinstance(files, dict) or set(files) != set(BINARIES):
            return "", {}
        return sha, files

    def inspect(self) -> Ownership:
        """Classify the four destinations without running any of them."""
        cargo: set[str] = set()
        for name, source, binaries in self._cargo_packages():
            if name == "bob-obsidian":
                cargo |= binaries
            elif name == "bob-cli":
                if not source.startswith(("path+", "git+")):
                    raise RootError(
                        "a registry-installed bob-cli is a different project; "
                        "refusing to replace it"
                    )
                cargo |= binaries
        receipt_sha, hashes = self._receipt()
        present, matching, foreign = [], set(), []
        for name in BINARIES:
            path = self.bin / name
            if not os.path.lexists(path):
                continue
            present.append(name)
            regular = path.is_file() and not path.is_symlink()
            if hashes and regular and file_sha256(path) == hashes[name]:
                matching.add(name)
            elif name not in cargo or path.is_dir():
                foreign.append(name)
        return Ownership(
            present=tuple(present),
            cargo=frozenset(cargo & set(present)),
            receipt=frozenset(matching),
            receipt_sha=receipt_sha,
            foreign=tuple(foreign),
        )

    def owned(self) -> Ownership:
        """Like :meth:`inspect`, but refuse files that are not ours."""
        found = self.inspect()
        if found.foreign:
            paths = ", ".join(str(self.bin / name) for name in found.foreign)
            raise RootError(
                f"just install did not put {paths} there; move it away and try again"
            )
        return found

    def needs_force(self) -> bool:
        """True when Cargo would refuse to replace files that a CI build installed."""
        found = self.inspect()
        untracked = set(found.present) - found.cargo
        return not found.foreign and bool(untracked) and untracked <= found.receipt

    def installed_commit(self, repo: Repo, found: Ownership) -> Optional[str]:
        """Return the clean commit the installed `bob` was built from, if provable."""
        if "bob" not in found.present:
            return None
        if set(found.present) == found.receipt:
            return repo.commit(found.receipt_sha)
        version = read_version(self.bin / "bob")
        return repo.resolve_version(version) if version else None

    def replace(
        self,
        staged: Path,
        sha: str,
        hashes: dict,
        prepare: Callable[[], None],
        backups: Path,
    ) -> None:
        """Move the staged binaries into place, or put everything back.

        *prepare* may uninstall a legacy package, so backups come first and
        include Cargo's own records.
        """
        backups.mkdir()
        saved = [self.receipt_path] + [self.path / name for name in _CARGO_STATE]
        saved = [path for path in saved if path.exists()]
        for path in saved:
            shutil.copy2(path, backups / path.name)
        for name in BINARIES:
            if os.path.lexists(self.bin / name):
                _snapshot(self.bin / name, backups / name)
        try:
            prepare()
            # `bob` goes last: its version is what later installs trust.
            for name in (*BINARIES[1:], BINARIES[0]):
                os.replace(staged / name, self.bin / name)
            receipt = {"v": 1, "sha": sha, "files": hashes}
            pending = staged / RECEIPT
            pending.write_text(json.dumps(receipt, indent=2, sort_keys=True) + "\n")
            os.replace(pending, self.receipt_path)
        except BaseException:
            self._restore(backups)
            raise
        self.changed = True

    def _restore(self, backups: Path) -> None:
        # Cargo's records only change when *prepare* uninstalled a legacy package.
        targets = [self.bin / name for name in BINARIES] + [self.receipt_path]
        targets += [
            self.path / name for name in _CARGO_STATE if (backups / name).exists()
        ]
        # A second Ctrl-C must not leave half of the old files behind.
        previous = signal.signal(signal.SIGINT, signal.SIG_IGN)
        failed = []
        try:
            for target in targets:
                try:
                    _put_back(backups / target.name, target)
                except OSError as exc:
                    failed.append(f"{target}: {exc}")
        finally:
            signal.signal(signal.SIGINT, previous)
        if failed:
            raise RestoreError(
                f"could not put back {'; '.join(failed)}. The old files are in {backups}"
            )


def _snapshot(source: Path, backup: Path) -> None:
    if source.is_symlink():
        os.symlink(os.readlink(source), backup)
        return
    try:
        os.link(source, backup)
    except OSError:
        shutil.copy2(source, backup)


def _put_back(backup: Path, target: Path) -> None:
    if os.path.lexists(backup):
        os.replace(backup, target)
    elif os.path.lexists(target):
        os.unlink(target)


def read_version(binary: Path) -> Optional[str]:
    """Return what `bob --version` prints after the name, or None."""
    try:
        proc = subprocess.run(
            [str(binary), "--version"],
            check=False,
            capture_output=True,
            text=True,
            errors="replace",
            stdin=subprocess.DEVNULL,
            timeout=30,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    match = re.fullmatch(r"bob (\S+)", proc.stdout.strip())
    return match.group(1) if proc.returncode == 0 and match else None
