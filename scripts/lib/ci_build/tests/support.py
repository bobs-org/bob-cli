from __future__ import annotations

"""A throwaway checkout, install root, and GitHub for the ci_build tests."""

import hashlib
import io
import json
import lzma
import os
import shutil
import subprocess
import tarfile
import tempfile
import unittest
from pathlib import Path
from typing import Optional

from ci_build.contract import BINARIES, RELEASE_TAG, asset_name
from ci_build.gitrepo import Repo

REPO_ROOT = Path(__file__).resolve().parents[4]
DATE = "2026-01-01T00:00:00+00:00"

BINARY = """#!/bin/sh
# {name}
case "$1" in
  --version) echo "bob {version}" ;;
  completion) echo "$*" >> "$FAKE/completion.log" ;;
esac
"""

FAKE_UNAME = """#!/bin/sh
if [ "$1" = -m ]; then echo "${FAKE_ARCH:-arm64}"; else echo "${FAKE_OS:-Darwin}"; fi
"""

# Serves $FAKE/<kind>.json, .status, .headers, and .exit; logs every URL.
FAKE_CURL = """#!/bin/sh
out= headers=
while [ $# -gt 1 ]; do
  case "$1" in
    -o) out=$2; shift ;;
    -D) headers=$2; shift ;;
  esac
  shift
done
echo "$1" >> "$FAKE/curl.log"
case "$1" in
  */releases/tags/*) kind=release ;;
  */releases/download/*) kind=download ;;
  *) kind=runs ;;
esac
if [ -f "$FAKE/$kind.exit" ]; then
  echo "curl: (28) Operation timed out" >&2
  exit "$(cat "$FAKE/$kind.exit")"
fi
if [ "$kind" = download ]; then
  cp "$FAKE/assets/${1##*/}" "$out"
  exit
fi
cp "$FAKE/$kind.json" "$out"
[ ! -f "$FAKE/$kind.headers" ] || cp "$FAKE/$kind.headers" "$headers"
if [ -f "$FAKE/$kind.status" ]; then cat "$FAKE/$kind.status"; else printf 200; fi
"""

# Enforces Cargo's rule that untracked binaries need --force. Serves
# $FAKE/metadata.json. $FAKE/<step>.exit makes a step fail: metadata, clean,
# resolve (before anything compiles), or compile (after it starts). Like Cargo,
# clean runs any configured rustc wrapper, so it must be told to use none.
FAKE_CARGO = """#!/bin/sh
echo "$*" >> "$FAKE/cargo.log"
fail() {
  [ ! -f "$FAKE/$1.exit" ] || { echo "error: $1 failed" >&2; exit "$(cat "$FAKE/$1.exit")"; }
}
root= force= profile=
command=$1
[ "$2" != --list ] || command=list
while [ $# -gt 0 ]; do
  case "$1" in
    --root) root=$2; shift ;;
    --force) force=1 ;;
    --profile) profile=$2; shift ;;
  esac
  shift
done
case "$command" in
  list) cat "$FAKE/cargo-list" 2>/dev/null; exit 0 ;;
  uninstall)
    rm -f "$root/bin/bob" "$root/.crates.toml" "$FAKE/cargo-list"
    exit 0
    ;;
  metadata) fail metadata; cat "$FAKE/metadata.json"; exit 0 ;;
  clean)
    echo "clean output"
    if [ "${RUSTC_WRAPPER-unset}" != "" ]; then
      echo "error: clean ran with RUSTC_WRAPPER=${RUSTC_WRAPPER-unset}" >&2
      exit 101
    fi
    fail clean
    exit 0
    ;;
esac
if [ -e "$root/bin/bob" ] && [ -z "$force" ] \\
    && ! grep -q '^"bob-obsidian ' "$root/.crates.toml" 2>/dev/null; then
  echo "error: binary bob already exists in destination" >&2
  exit 101
fi
fail resolve
mkdir -p "$FAKE/build/$profile/.fingerprint/bob-obsidian-x"
echo > "$FAKE/build/$profile/.fingerprint/bob-obsidian-x/invoked.timestamp"
fail compile
mkdir -p "$root/bin"
for name in bob bob_pomodoro bob_notify tmux_bob_pomodoro; do
  sed -e "s/{name}/$name/" -e "s/{version}/$BOB_BUILD_VERSION/" \\
    "$FAKE/binary" > "$root/bin/$name"
  chmod 755 "$root/bin/$name"
done
cp "$FAKE/crates.toml" "$root/.crates.toml"
"""

CRATES_TOML = """[v1]
"bat 0.27.0 (registry+https://github.com/rust-lang/crates.io-index)" = ["bat"]
"{package} 0.10.0 ({source})" = [
    "bob",
    "bob_notify",
    "bob_pomodoro",
    "tmux_bob_pomodoro",
]
"""


def crates_toml(package: str = "bob-obsidian", source: str = "path+file:///src") -> str:
    return CRATES_TOML.format(package=package, source=source)


def make_archive(files: list[tuple[str, bytes]]) -> bytes:
    """Build an archive from raw entries, including ones `pack` would refuse."""
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w") as tar:
        for name, body in files:
            info = tarfile.TarInfo(name)
            info.size = len(body)
            tar.addfile(info, io.BytesIO(body))
    return lzma.compress(buffer.getvalue(), preset=0)


class CheckoutCase(unittest.TestCase):
    """A small bob-cli checkout whose origin/master is its first commit."""

    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name).resolve()
        self.checkout = self.tmp / "checkout"
        self.checkout.mkdir()
        self.repo = Repo(str(self.checkout))
        self.git("init", "-b", "master")
        self.seed()
        self.first = self.commit("chore: seed", {
            "Cargo.toml": '[package]\nname = "bob-obsidian"\nversion = "0.10.0"\n',
            "Cargo.lock": "lock\n",
            "README.md": "readme\n",
            "src/lib.rs": "one\n",
        })

    def seed(self) -> None:
        """Add files to the first commit."""

    def git(self, *args: str, stdin: Optional[str] = None) -> str:
        env = dict(
            os.environ,
            GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@t", GIT_AUTHOR_DATE=DATE,
            GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@t", GIT_COMMITTER_DATE=DATE,
            GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1",
        )  # fmt: skip
        return subprocess.run(
            ["git", "-C", str(self.checkout), *args],
            check=True, capture_output=True, text=True, env=env, input=stdin,
        ).stdout.strip()  # fmt: skip

    def write(self, files: dict[str, str]) -> None:
        for name, body in files.items():
            path = self.checkout / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(body, encoding="utf-8")

    def commit(self, message: str, files: dict[str, str], *, push: bool = True) -> str:
        self.write(files)
        self.git("add", "-A")
        self.git("commit", "-m", message)
        sha = self.git("rev-parse", "HEAD")
        if push:
            self.git("update-ref", "refs/remotes/origin/master", sha)
        return sha

    def code(self, body: str, **kwargs: bool) -> str:
        return self.commit(f"feat: {body}", {"src/lib.rs": f"{body}\n"}, **kwargs)

    def docs(self, body: str) -> str:
        return self.commit(f"docs: {body}", {"README.md": f"{body}\n"})


class InstallCase(CheckoutCase):
    """Drives the real `just install` recipe against fake tools."""

    def setUp(self) -> None:
        self.fake = Path(tempfile.mkdtemp(prefix="ci-build-fake."))
        self.addCleanup(shutil.rmtree, self.fake)
        super().setUp()
        self.home = self.tmp / "home"
        self.root = self.home / ".cargo"
        self.bin = self.root / "bin"
        self.state = self.tmp / "state"
        self.home.mkdir()
        (self.fake / "assets").mkdir()
        tools = self.fake / "bin"
        tools.mkdir()
        for name, body in (
            ("uname", FAKE_UNAME), ("curl", FAKE_CURL), ("cargo", FAKE_CARGO),
        ):  # fmt: skip
            (tools / name).write_text(body, encoding="utf-8")
            (tools / name).chmod(0o755)
        (self.fake / "binary").write_text(BINARY, encoding="utf-8")
        (self.fake / "crates.toml").write_text(crates_toml(), encoding="utf-8")
        self.build = self.fake / "build"
        self.set_build_directory(str(self.build))
        self.assets: list[dict] = []
        self.save_release()
        self.set_run("completed", conclusion="success")

    def seed(self) -> None:
        shutil.copy(REPO_ROOT / "justfile", self.checkout)
        for name in ("build-version", "lib"):
            source, target = REPO_ROOT / "scripts" / name, self.checkout / "scripts" / name
            if source.is_dir():
                ignore = shutil.ignore_patterns("tests", "__pycache__")
                shutil.copytree(source, target, ignore=ignore)
            else:
                target.parent.mkdir(exist_ok=True)
                shutil.copy(source, target)

    # GitHub ------------------------------------------------------------------

    def put(self, name: str, body: object) -> None:
        text = body if isinstance(body, str) else json.dumps(body)
        (self.fake / name).write_text(text, encoding="utf-8")

    def save_release(self) -> None:
        self.put("release.json", {"tag_name": RELEASE_TAG, "assets": self.assets})

    def set_run(self, status: str, **fields: str) -> None:
        self.put("runs.json", {"workflow_runs": [{"status": status, **fields}]})

    def stamp(self, sha: str) -> str:
        return f"0.10.0+g{sha[:7]}"

    def binaries(self, version: str) -> list[tuple[str, bytes]]:
        return [
            (name, BINARY.format(name=name, version=version).encode())
            for name in BINARIES
        ]

    def publish(
        self, sha: str, *, body: Optional[bytes] = None, version: str = "", **fields: object
    ) -> dict:
        if body is None:
            body = make_archive(self.binaries(version or self.stamp(sha)))
        (self.fake / "assets" / asset_name(sha)).write_bytes(body)
        asset = {
            "id": len(self.assets) + 1,
            "name": asset_name(sha),
            "state": "uploaded",
            "size": len(body),
            "digest": f"sha256:{hashlib.sha256(body).hexdigest()}",
            "created_at": f"2026-01-01T00:00:{len(self.assets):02d}Z",
            **fields,
        }
        self.assets.append(asset)
        self.save_release()
        return asset

    # Cargo -------------------------------------------------------------------

    def set_build_directory(self, path: str) -> None:
        body = {
            "packages": [],
            "target_directory": str(self.fake / "target"),
            "build_directory": path,
            "version": 1,
        }
        self.put("metadata.json", json.dumps(body, separators=(",", ":")))

    # The recipe ---------------------------------------------------------------

    def environment(self, **overrides: str) -> dict:
        env = {
            key: value
            for key, value in os.environ.items()
            if not key.startswith(("BOB_", "CARGO_", "XDG_", "GIT_"))
        }
        env.update(
            HOME=str(self.home),
            PATH=f"{self.fake / 'bin'}{os.pathsep}{env['PATH']}",
            XDG_STATE_HOME=str(self.state),
            CARGO_INSTALL_ROOT=str(self.root),
            FAKE=str(self.fake),
            TERM="xterm-256color",
        )
        env.update(overrides)
        return env

    def install(
        self, *shells: str, expect: int = 0, **overrides: str
    ) -> subprocess.CompletedProcess:
        proc = subprocess.run(
            ["just", "--justfile", str(self.checkout / "justfile"), "install", *shells],
            stdin=subprocess.DEVNULL, capture_output=True, text=True,
            env=self.environment(**overrides), timeout=120,
        )  # fmt: skip
        self.assertEqual(proc.returncode, expect, proc.stdout + proc.stderr)
        leftovers = list(self.bin.glob(".bob-ci-*")) if self.bin.exists() else []
        self.assertEqual(leftovers, [], "staging was left behind")
        return proc

    def log(self, name: str) -> list[str]:
        path = self.fake / f"{name}.log"
        return path.read_text(encoding="utf-8").splitlines() if path.exists() else []

    def downloads(self) -> int:
        return sum("/releases/download/" in url for url in self.log("curl"))

    def compiles(self) -> list[str]:
        return [line for line in self.log("cargo") if line.startswith("install --path")]

    def installed(self, name: str = "bob") -> str:
        proc = subprocess.run(
            [str(self.bin / name), "--version"], check=True, capture_output=True, text=True
        )
        return proc.stdout.strip().split(" ", 1)[1]

    def snapshot(self) -> dict[str, bytes]:
        """Everything in the install root, for before-and-after comparisons."""
        return {
            str(path.relative_to(self.root)): path.read_bytes()
            for path in sorted(self.root.rglob("*"))
            if path.is_file()
        }

    def watermark(self) -> str:
        path = self.state / "bob-cli" / "install-all" / "installed.json"
        return json.loads(path.read_text(encoding="utf-8"))["repos"]["bob-cli"]["sha"]

    def history(self) -> list[dict]:
        path = self.state / "bob-cli" / "install-all" / "runs.jsonl"
        if not path.exists():
            return []
        return [json.loads(line) for line in path.read_text("utf-8").splitlines()]
