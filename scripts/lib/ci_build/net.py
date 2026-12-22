from __future__ import annotations

"""HTTPS through curl, which every Mac has and which honors its proxy setup."""

import json
import subprocess
import tempfile
import time
from pathlib import Path
from typing import Callable, Optional

from ci_build.contract import (
    RELEASE_API,
    RUNS_API,
    Build,
    InvalidRelease,
    parse_builds,
)

# -q ignores ~/.curlrc, whose options could change what these calls return.
_CURL = ("curl", "-q", "-sS", "--proto", "=https", "--connect-timeout", "10")


class NetError(RuntimeError):
    """A request failed, timed out, or was refused."""


def _curl_error(stderr: str, status: int) -> str:
    lines = [line.strip() for line in stderr.splitlines() if line.strip()]
    return lines[-1] if lines else f"curl exited {status}"


def _refusal(status: str, headers: str) -> str:
    fields = {}
    for line in headers.splitlines():
        name, sep, value = line.partition(":")
        if sep:
            fields[name.strip().lower()] = value.strip()
    if status in ("403", "429") and fields.get("x-ratelimit-remaining") == "0":
        try:
            reset = time.strftime(
                "%H:%M", time.localtime(int(fields.get("x-ratelimit-reset", "")))
            )
        except (ValueError, OverflowError, OSError):
            return "GitHub's hourly request limit for this network is used up"
        return f"GitHub's hourly request limit for this network resets at {reset}"
    return f"GitHub answered HTTP {status}"


def get_json(url: str, *, attempts: int = 3) -> Optional[object]:
    """GET *url* from the GitHub API. Return None for a 404."""
    with tempfile.TemporaryDirectory(prefix="bob-ci-build.") as tmp:
        body = Path(tmp) / "body"
        headers = Path(tmp) / "headers"
        command = [
            *_CURL,
            "--max-time", "30",
            "--retry", str(attempts - 1),
            "--retry-max-time", "60",
            "-H", "Accept: application/vnd.github+json",
            "-H", "X-GitHub-Api-Version: 2022-11-28",
            "-D", str(headers),
            "-o", str(body),
            "-w", "%{http_code}",
            url,
        ]  # fmt: skip
        try:
            proc = subprocess.run(
                command,
                check=False,
                capture_output=True,
                text=True,
                errors="replace",
                stdin=subprocess.DEVNULL,
                timeout=120,
            )
        except FileNotFoundError as exc:
            raise NetError("curl is not on PATH") from exc
        except (OSError, subprocess.TimeoutExpired) as exc:
            raise NetError(f"curl did not finish: {exc}") from exc
        if proc.returncode != 0:
            raise NetError(_curl_error(proc.stderr, proc.returncode))
        status = proc.stdout.strip()
        if status == "404":
            return None
        if status != "200":
            raw = headers.read_text("utf-8", "replace") if headers.exists() else ""
            raise NetError(_refusal(status, raw))
        try:
            return json.loads(body.read_text("utf-8"))
        except (OSError, ValueError) as exc:
            raise NetError("GitHub's response is not JSON") from exc


def fetch_builds() -> Optional[list[Build]]:
    """Return the uploaded builds, or None when the release does not exist."""
    release = get_json(RELEASE_API)
    if release is None:
        return None
    try:
        return parse_builds(release)
    except InvalidRelease as exc:
        raise NetError(str(exc)) from exc


def latest_run() -> Optional[dict]:
    """Return the newest master run of the Mac build workflow, if any."""
    payload = get_json(RUNS_API, attempts=1)
    runs = payload.get("workflow_runs") if isinstance(payload, dict) else None
    if not isinstance(runs, list):
        raise NetError("the workflow status is unreadable")
    return runs[0] if runs and isinstance(runs[0], dict) else None


def download(url: str, dest: Path, progress: Callable[[int], None]) -> None:
    """Save *url* to *dest*, reporting the bytes on disk while it runs."""
    command = [
        *_CURL,
        "-f", "-L",
        "--proto-redir", "=https",
        "--max-time", "900",
        "--speed-limit", "1000",
        "--speed-time", "30",
        "--retry", "3",
        "--retry-max-time", "900",
        "-o", str(dest),
        url,
    ]  # fmt: skip
    try:
        proc = subprocess.Popen(
            command,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
            errors="replace",
        )
    except FileNotFoundError as exc:
        raise NetError("curl is not on PATH") from exc
    try:
        while True:
            try:
                _, stderr = proc.communicate(timeout=0.1)
                break
            except subprocess.TimeoutExpired:
                progress(dest.stat().st_size if dest.exists() else 0)
    except BaseException:
        proc.kill()
        proc.wait()
        raise
    if proc.returncode != 0:
        raise NetError(_curl_error(stderr, proc.returncode))
