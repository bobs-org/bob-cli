from __future__ import annotations

"""Install the best CI build for this checkout, or say why not."""

import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from datetime import datetime
from pathlib import Path
from typing import Optional

from ci_build import net
from ci_build.archive import ArchiveError, file_sha256, unpack
from ci_build.contract import WORKFLOW_URL, Build, Choice, choose
from ci_build.gitrepo import GitError, Repo
from ci_build.root import InstallRoot, RestoreError, RootError, read_version
from install_ui import estimate, history, live, term

# Tells the recipe to run its Cargo path instead.
COMPILE_HERE = 10

# History key for downloads, so their median never mixes with compile times.
# install_all passes the same name to `install_ui plan --aux`.
HISTORY_STEP = "bob-cli-ci"

_STAGING_PREFIX = ".bob-ci-"
_BACKUPS = "previous"
_STAGING_MAX_AGE = 24 * 60 * 60
_FALLBACK = "BOB_INSTALL_FROM=source just install"
_DIGEST_RE = re.compile(r"sha256:([0-9a-f]{64})")


class Stop(Exception):
    """End the install with bob unchanged."""

    def __init__(self, reason: str, *, compile_helps: bool = True) -> None:
        super().__init__(reason)
        self.compile_helps = compile_helps


def plural(count: int, noun: str) -> str:
    return f"{count} {noun}" if count == 1 else f"{count} {noun}s"


class Display:
    """Install rows, plus one live row when the terminal can redraw it."""

    def __init__(self) -> None:
        self.rows = 0
        self.live = (
            sys.stdout.isatty()
            and os.environ.get("TERM") != "dumb"
            and os.environ.get("BOB_INSTALL_UI") != "0"
            and os.environ.get("BOB_INSTALL_VERBOSE") != "1"
        )
        self._frame = 0

    def row(self, color: str, glyph: str, text: str, *, stream=None) -> None:
        self.clear()
        stream = stream or sys.stdout
        line = f"  {term.paint(color, glyph, stream=stream)} {text}"
        stream.write(line + "\n")
        stream.flush()
        cols, _ = term.terminal_size(sys.stdout)
        self.rows += live._rows_for_line(line, cols)

    def clear(self) -> None:
        if self.live and self._frame:
            sys.stdout.write("\r\033[K")
            sys.stdout.flush()

    def working(self, text: str, done: Optional[float] = None) -> None:
        """Redraw the live row; *done* is a fraction from 0 to 1."""
        if not self.live:
            return
        cols, _ = term.terminal_size(sys.stdout)
        spinner = live.SPINNER[self._frame % len(live.SPINNER)]
        self._frame += 1
        bar = ""
        if done is not None and cols >= estimate.BAR_MIN_COLS:
            bar = estimate.paint_bar(estimate.render_bar(done), "35") + "  "
        plain = term.truncate_cells(text, max(1, cols - 5 - term.cell_width(bar)))
        sys.stdout.write(f"\r\033[K  {term.paint('36', spinner)} {bar}{plain}")
        sys.stdout.flush()


def _megabytes(size: int) -> str:
    return f"{max(1, round(size / 1_000_000))} MB"


def _fetch(build: Build, target: Path, display: Display) -> None:
    label = f"downloading Mac build {build.sha[:7]}"
    total = _megabytes(build.size)
    if not display.live:
        display.row("2", "⇣", f"{label} · {total}")
    net.download(
        build.url,
        target,
        lambda size: display.working(
            f"{label} · {round(size / 1_000_000)} of {total}", size / build.size
        ),
    )


def _verify(repo: Repo, build: Build, archive: Path, staged: Path) -> tuple[str, dict]:
    """Check the download end to end; return its version and file digests."""
    size = archive.stat().st_size
    if size != build.size:
        raise Stop(f"the download has {size} bytes, not {build.size}")
    digest = _DIGEST_RE.fullmatch(build.digest)
    if digest is None:
        raise Stop("GitHub lists no SHA-256 for this build")
    if file_sha256(archive) != digest.group(1):
        raise Stop("the download does not match its SHA-256")
    staged.mkdir()
    hashes = unpack(archive, staged)
    version = read_version(staged / "bob")
    if version is None:
        raise Stop("the downloaded bob does not run here")
    if repo.resolve_version(version) != build.sha:
        raise Stop(
            f"the downloaded bob says {version}, which this checkout cannot match to "
            f"{build.sha[:7]} (git fetch --tags may help)"
        )
    return version, hashes


def _prepare_with_cargo(repo: Repo, root: InstallRoot) -> None:
    """Run the recipe's own legacy migration when Cargo is here to do it."""
    if shutil.which("cargo") is None:
        return
    library = Path(repo.directory) / "scripts" / "lib" / "bob_shell.sh"
    script = 'source "$1"; bob_prepare_install_root "$2"'
    proc = subprocess.run(
        ["bash", "-c", script, "just install", str(library), str(root.path)],
        check=False,
        cwd=repo.directory,
    )
    if proc.returncode != 0:
        raise Stop("Cargo could not prepare the install root", compile_helps=False)


def _drop_stale_staging(directory: Path) -> None:
    """Remove staging left by a killed install, unless it holds the old files."""
    for path in directory.glob(_STAGING_PREFIX + "*"):
        try:
            age = time.time() - path.stat().st_mtime
            if age > _STAGING_MAX_AGE and not (path / _BACKUPS).exists():
                shutil.rmtree(path)
        except OSError:
            continue


def _download_and_replace(
    repo: Repo, root: InstallRoot, build: Build, display: Display
) -> str:
    """Install *build* and return its version."""
    root.bin.mkdir(parents=True, exist_ok=True)
    _drop_stale_staging(root.bin)
    # Same directory as the destinations, so every rename stays on one filesystem.
    staging = Path(tempfile.mkdtemp(prefix=_STAGING_PREFIX, dir=root.bin))
    keep = False
    try:
        archive = staging / "archive"
        _fetch(build, archive, display)
        display.working("checking the download")
        version, hashes = _verify(repo, build, archive, staging / "new")
        display.clear()
        root.replace(
            staging / "new",
            build.sha,
            hashes,
            lambda: _prepare_with_cargo(repo, root),
            staging / _BACKUPS,
        )
        return version
    except RestoreError:
        keep = True
        raise
    finally:
        if not keep:
            shutil.rmtree(staging, ignore_errors=True)


def _build_status() -> tuple[bool, str]:
    """Return whether a Mac build is on its way, and how to say so."""
    try:
        run = net.latest_run()
    except net.NetError:
        return False, "could not check the Mac build"
    status = run.get("status") if run else None
    if status == "in_progress":
        started = str(run.get("run_started_at") or run.get("created_at") or "")
        try:
            when = datetime.fromisoformat(started.replace("Z", "+00:00"))
        except ValueError:
            return True, "Mac build running"
        return True, f"Mac build running (started {term.format_relative(when)})"
    if status in ("queued", "requested", "waiting", "pending"):
        return True, "Mac build queued"
    if run and run.get("conclusion") in ("failure", "timed_out", "startup_failure"):
        return False, "the last Mac build failed"
    return False, "no Mac build is running"


def _report_gap(repo: Repo, sha: str, head: str, display: Display) -> tuple[str, int]:
    """Show what the installed bob lacks; return the text and a warning count."""
    if sha == head or repo.inputs_key(sha) == repo.inputs_key(head):
        return "", 0
    missing = repo.count(sha, head)
    verb = "is" if missing == 1 else "are"
    coming, status = _build_status()
    gap = f"{plural(missing, 'newer commit')} {verb} missing · {status}"
    if coming:
        display.row("2", "–", gap)
        return gap, 0
    display.row("33", "⚠", f"{gap} · {WORKFLOW_URL}")
    return gap, 1


def _install(repo: Repo, root: InstallRoot, display: Display) -> dict:
    started = time.monotonic()
    head = repo.head()
    display.working("looking for a Mac build")
    builds = net.fetch_builds()
    choice: Optional[Choice] = choose(repo, builds, head) if builds else None
    if choice is None:
        display.row("2", "–", "no Mac build covers this checkout yet · compiling here")
        return {}
    build = choice.build

    found = root.owned()
    current = root.installed_commit(repo, found)
    newer = (
        current is not None
        and repo.is_ancestor(build.sha, current)
        and repo.is_ancestor(current, head)
    )
    warnings = 0
    if newer and not (found.missing and current == build.sha):
        sha = current
        from_ci = set(found.present) == found.receipt
        version = read_version(root.bin / "bob") or sha[:7]
        name = "CI build" if from_ci else "bob"
        display.row("32", "✓", f"{name} {version} · already installed")
        if found.missing:
            # Every published build is older than the installed bob.
            warnings += 1
            display.row(
                "33",
                "⚠",
                f"{', '.join(found.missing)} missing until a newer Mac build is ready, "
                f"or run {_FALLBACK}",
            )
    else:
        sha = build.sha
        version = _download_and_replace(repo, root, build, display)
        seconds = time.monotonic() - started
        display.row(
            "32",
            "✓",
            f"CI build {version} · {_megabytes(build.size)} · "
            f"{term.format_duration(seconds)}",
        )
        if os.environ.get("BOB_INSTALL_UI") != "0":
            history.record(
                step=HISTORY_STEP, phase=HISTORY_STEP, secs=seconds, outcome="ok"
            )
    try:
        gap, gap_warnings = _report_gap(repo, sha, head, display)
    except GitError:
        gap, gap_warnings = "", 0
    return {"sha": sha, "gap": gap, "warnings": warnings + gap_warnings}


def _write_result(path: str, result: dict) -> None:
    if path:
        text = "".join(f"{key}={value}\n" for key, value in result.items())
        Path(path).write_text(text, encoding="utf-8")


def _interrupted(signum: int, _frame) -> None:
    raise KeyboardInterrupt(signum)


def run(directory: str, root: str, result_path: str) -> int:
    """Install and return the recipe's exit status."""
    display = Display()
    target = InstallRoot(Path(root))
    for signum in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(signum, _interrupted)
    try:
        result = _install(Repo(directory), target, display)
        _write_result(result_path, result)
        return 0 if result else COMPILE_HERE
    except KeyboardInterrupt as exc:
        display.clear()
        if os.environ.get("BOB_INSTALL_ALL_INTERRUPT_PARENT") != "1":
            display.row("31", "✗", "interrupted")
        signum = exc.args[0] if exc.args else signal.SIGINT
        signal.signal(signum, signal.SIG_DFL)
        os.kill(os.getpid(), signum)
        return 128 + signum
    except (
        Stop,
        RootError,
        RestoreError,
        net.NetError,
        ArchiveError,
        GitError,
        OSError,
    ) as exc:
        intact = not target.changed and not isinstance(exc, RestoreError)
        text = f"could not install a Mac build: {exc}"
        if intact:
            text += " · nothing was changed"
        display.row("31", "✗", text, stream=sys.stderr)
        blocked = isinstance(exc, RootError) or not getattr(exc, "compile_helps", True)
        if intact and not blocked:
            display.row(
                "2", "–", f"to compile here instead: {_FALLBACK}", stream=sys.stderr
            )
        return 1
    finally:
        live._write_rows_file(live._rows_file_path(None, "bob-cli"), display.rows)
