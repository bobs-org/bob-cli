#!/usr/bin/env python3
"""Offline tests for scripts/dev/bob-host-currency; never reach a real host.

Every test runs the tool with a fake `ssh` (and fake `timeout`) first on PATH,
so athena/apollo/hypnos are never contacted, and with cwd set to a temporary git
repository, so local verdicts exercise ancestry in a controlled clone.
"""

from __future__ import annotations

import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import unittest


HERE = Path(__file__).resolve().parent
SCRIPT = HERE / "bob-host-currency"

FAKE_TIMEOUT = """#!/bin/sh
shift
exec "$@"
"""

FAKE_SSH = """#!/bin/sh
host=""
for arg in "$@"; do
    case "$arg" in
        athena|apollo|hypnos) host=$arg ;;
    esac
done
case "$host" in
    athena) version=$FAKE_VERSION_athena ;;
    apollo) version=$FAKE_VERSION_apollo ;;
    hypnos) version=$FAKE_VERSION_hypnos ;;
esac
: "${version:=$FAKE_VERSION}"
printf 'VERSION=%s\\n' "$version"
script=$(cat)
# Report every requested plugin marker as present; stdin is the remote script.
printf '%s\\n' "$script" | grep -o 'PLUGIN_OK=[A-Za-z0-9._-]*' | sort -u || true
for row in $(printf '%s\\n' "$script" | grep -o 'PROBE_OK=[A-Za-z0-9._-]*' | sort -u || true); do
    probe=${row#PROBE_OK=}
    if [ "$probe" = "${FAKE_PROBE_FAIL:-}" ]; then
        printf 'PROBE_FAILED=%s\\n' "$probe"
    else
        printf '%s\\n' "$row"
    fi
done
"""


def git(repo: Path, *args: str, env: dict | None = None) -> str:
    base = {
        "HOME": os.environ.get("TEST_HOME", ""),
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_TERMINAL_PROMPT": "0",
    }
    if env:
        base.update(env)
    return subprocess.run(
        [
            "git",
            "-c", "user.name=host-currency-test",
            "-c", "user.email=host-currency-test@example.com",
            "-c", "commit.gpgsign=false",
            "-c", "init.defaultBranch=main",
            *args,
        ],
        cwd=repo,
        env=base,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        check=True,
    ).stdout.strip()


class HostCurrencyTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="host-currency-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)

        home = self.tmp / "home"
        home.mkdir()
        previous_home = os.environ.get("TEST_HOME")
        os.environ["TEST_HOME"] = str(home)
        if previous_home is None:
            self.addCleanup(os.environ.pop, "TEST_HOME", None)
        else:
            self.addCleanup(os.environ.__setitem__, "TEST_HOME", previous_home)

        self.bindir = self.tmp / "bin"
        self.bindir.mkdir()
        for name, body in (("timeout", FAKE_TIMEOUT), ("ssh", FAKE_SSH)):
            path = self.bindir / name
            path.write_text(body, encoding="utf-8")
            path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)

        # Linear history A -> B -> C with v0.8.0 tagging A.
        self.repo = self.tmp / "repo"
        self.repo.mkdir()
        git(self.repo, "init")
        (self.repo / "file.txt").write_text("A\n", encoding="utf-8")
        git(self.repo, "add", "file.txt")
        git(self.repo, "commit", "-m", "A")
        self.sha_a = git(self.repo, "rev-parse", "HEAD")
        git(self.repo, "tag", "v0.8.0")
        (self.repo / "file.txt").write_text("B\n", encoding="utf-8")
        git(self.repo, "commit", "-am", "B")
        self.sha_b = git(self.repo, "rev-parse", "HEAD")
        (self.repo / "file.txt").write_text("C\n", encoding="utf-8")
        git(self.repo, "commit", "-am", "C")
        self.sha_c = git(self.repo, "rev-parse", "HEAD")

    def short(self, sha: str) -> str:
        return git(self.repo, "rev-parse", "--short=7", sha)

    def run_tool(
        self, *args: str, version: str = "", failing_probe: str = ""
    ) -> subprocess.CompletedProcess:
        env = {
            "PATH": os.pathsep.join([str(self.bindir), os.environ.get("PATH", "")]),
            "HOME": os.environ["TEST_HOME"],
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_TERMINAL_PROMPT": "0",
            "FAKE_VERSION": version,
            "FAKE_PROBE_FAIL": failing_probe,
        }
        return subprocess.run(
            [str(SCRIPT), *args],
            cwd=self.repo,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )

    def currency(
        self, *args: str, version: str = "", failing_probe: str = ""
    ) -> subprocess.CompletedProcess:
        return self.run_tool(
            *args,
            "--plugin", "some-id=some-marker",
            version=version,
            failing_probe=failing_probe,
        )

    def release_rows(self, out: str) -> list[str]:
        return [line for line in out.splitlines() if " release " in f" {line} "]

    def test_stamped_current_before_any_release(self) -> None:
        """A stamped host past the tag is current even with no release yet."""
        proc = self.currency(
            "--commit", self.sha_b,
            version=f"bob 0.8.0+1.g{self.short(self.sha_b)}",
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("Required release: none yet", proc.stdout)
        rows = self.release_rows(proc.stdout)
        self.assertEqual(len(rows), 3)
        for row in rows:
            self.assertIn("current", row)
            self.assertIn("contains every requested commit", row)

    def test_stamped_current_for_released_commit(self) -> None:
        proc = self.currency(
            "--commit", self.sha_a,
            version=f"bob 0.8.0+2.g{self.short(self.sha_c)}",
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("Required release: 0.8.0", proc.stdout)
        for row in self.release_rows(proc.stdout):
            self.assertIn("current", row)

    def test_stamped_behind_names_missing_commit(self) -> None:
        proc = self.currency(
            "--commit", self.sha_b,
            version=f"bob 0.8.0+0.g{self.short(self.sha_a)}",
        )
        self.assertEqual(proc.returncode, 1)
        for row in self.release_rows(proc.stdout):
            self.assertIn("behind", row)
            self.assertIn(self.sha_b, row)

    def test_unknown_sha_suggests_fetch(self) -> None:
        missing = "deadbeef" * 5
        proc = self.currency(
            "--commit", self.sha_b,
            version=f"bob 0.8.0+1.g{missing}",
        )
        self.assertEqual(proc.returncode, 1)
        for row in self.release_rows(proc.stdout):
            self.assertIn("unknown", row)
            self.assertIn("git fetch", row)

    def test_dirty_mentioned_in_detail(self) -> None:
        proc = self.currency(
            "--commit", self.sha_b,
            version=f"bob 0.8.0+2.g{self.short(self.sha_c)}.dirty",
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        for row in self.release_rows(proc.stdout):
            self.assertIn("current", row)
            self.assertIn("dirty", row)

    def test_countless_stamped_row(self) -> None:
        """The +g<sha> row (count unknowable) still answers by ancestry."""
        proc = self.currency(
            "--commit", self.sha_b,
            version=f"bob 0.8.0+g{self.short(self.sha_c)}",
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        for row in self.release_rows(proc.stdout):
            self.assertIn("current", row)

    def test_old_plain_version_uses_release_comparison(self) -> None:
        proc = self.currency("--commit", self.sha_a, version="bob 0.8.0")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        for row in self.release_rows(proc.stdout):
            self.assertIn("current", row)
            self.assertIn("required>=0.8.0", row)

    def test_old_plain_version_behind_unreleased_commit(self) -> None:
        proc = self.currency("--commit", self.sha_b, version="bob 0.8.0")
        self.assertEqual(proc.returncode, 1)
        self.assertIn("Required release: none yet", proc.stdout)
        for row in self.release_rows(proc.stdout):
            self.assertIn("behind", row)

    def test_unstamped_uses_release_comparison(self) -> None:
        proc = self.currency("--commit", self.sha_a, version="bob 0.8.0+unstamped")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        for row in self.release_rows(proc.stdout):
            self.assertIn("current", row)
            self.assertIn("required>=0.8.0", row)

    def test_unrecognized_version_is_unknown(self) -> None:
        proc = self.currency("--commit", self.sha_a, version="bob dwelling")
        self.assertEqual(proc.returncode, 1)
        for row in self.release_rows(proc.stdout):
            self.assertIn("unknown", row)
            self.assertIn("unrecognized", row)

    def test_help_describes_stamp_first_probes(self) -> None:
        proc = self.run_tool("--help")
        self.assertEqual(proc.returncode, 0)
        self.assertIn("names its commit", proc.stdout)
        self.assertIn("without a stamp", proc.stdout)
        self.assertIn("choice-field-rules", proc.stdout)
        self.assertIn("root-albums", proc.stdout)
        self.assertIn("root-field", proc.stdout)
        self.assertIn("question-decline", proc.stdout)
        self.assertIn("question-draft-decline", proc.stdout)
        self.assertIn("question-root", proc.stdout)
        self.assertIn("task-templates", proc.stdout)
        self.assertIn("vault-root-file", proc.stdout)

    def test_choice_field_rules_and_root_albums_probes(self) -> None:
        proc = self.currency(
            "--probe", "choice-field-rules",
            "--probe", "root-albums",
            version="bob 0.8.0",
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("choice-field-rules", proc.stdout)
        self.assertIn("root-albums", proc.stdout)

        # Reject unknown probes cleanly with exit 2.
        unknown = self.currency("--probe", "no-such-probe", version="bob 0.8.0")
        self.assertEqual(unknown.returncode, 2)
        self.assertIn("choice-field-rules", unknown.stderr)
        self.assertIn("root-albums", unknown.stderr)

        # Failed probe exits 1 even when release version is stamped.
        env = {
            "PATH": os.pathsep.join([str(self.bindir), os.environ.get("PATH", "")]),
            "HOME": os.environ["TEST_HOME"],
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_TERMINAL_PROMPT": "0",
            "FAKE_VERSION": "bob 0.8.0",
            "FAKE_PROBE_FAIL": "root-albums",
        }
        failed = subprocess.run(
            [
                str(SCRIPT),
                "--probe", "choice-field-rules",
                "--probe", "root-albums",
                "--plugin", "some-id=some-marker",
            ],
            cwd=self.repo,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(failed.returncode, 1)
        self.assertIn("failed", failed.stdout)

    def test_root_field_probe(self) -> None:
        passed = self.currency("--probe", "root-field", version="bob 0.8.0")
        self.assertEqual(passed.returncode, 0, passed.stdout + passed.stderr)
        self.assertIn("values: root by root", passed.stdout)

        unknown = self.currency("--probe", "root-fields", version="bob 0.8.0")
        self.assertEqual(unknown.returncode, 2)
        self.assertIn("root-field ", unknown.stderr)

        failed = self.currency(
            "--probe", "root-field",
            version="bob 0.8.0",
            failing_probe="root-field",
        )
        self.assertEqual(failed.returncode, 1)
        self.assertIn("failed", failed.stdout)

    def test_question_root_probe(self) -> None:
        passed = self.currency("--probe", "question-root", version="bob 0.8.0")
        self.assertEqual(passed.returncode, 0, passed.stdout + passed.stderr)
        self.assertIn("returns form.root", passed.stdout)

        unknown = self.currency("--probe", "question", version="bob 0.8.0")
        self.assertEqual(unknown.returncode, 2)
        self.assertIn("question-root ", unknown.stderr)

        failed = self.currency(
            "--probe", "question-root",
            version="bob 0.8.0",
            failing_probe="question-root",
        )
        self.assertEqual(failed.returncode, 1)
        self.assertIn("failed", failed.stdout)

    def test_question_decline_probe(self) -> None:
        passed = self.currency("--probe", "question-decline", version="bob 0.8.0")
        self.assertEqual(passed.returncode, 0, passed.stdout + passed.stderr)
        self.assertIn("file -l -d return note_edit", passed.stdout)

        unknown = self.currency("--probe", "question", version="bob 0.8.0")
        self.assertEqual(unknown.returncode, 2)
        self.assertIn("question-decline ", unknown.stderr)

        failed = self.currency(
            "--probe", "question-decline",
            version="bob 0.8.0",
            failing_probe="question-decline",
        )
        self.assertEqual(failed.returncode, 1)
        self.assertIn("failed", failed.stdout)

    def test_question_draft_decline_probe(self) -> None:
        passed = self.currency(
            "--probe", "question-draft-decline", version="bob 0.8.0"
        )
        self.assertEqual(passed.returncode, 0, passed.stdout + passed.stderr)
        self.assertIn("offers decline_edit", passed.stdout)

        unknown = self.currency("--probe", "question", version="bob 0.8.0")
        self.assertEqual(unknown.returncode, 2)
        self.assertIn("question-draft-decline ", unknown.stderr)

        failed = self.currency(
            "--probe", "question-draft-decline",
            version="bob 0.8.0",
            failing_probe="question-draft-decline",
        )
        self.assertEqual(failed.returncode, 1)
        self.assertIn("failed", failed.stdout)

    def test_task_templates_probe(self) -> None:
        passed = self.currency("--probe", "task-templates", version="bob 0.8.0")
        self.assertEqual(passed.returncode, 0, passed.stdout + passed.stderr)
        self.assertIn("adds a dated task once", passed.stdout)

        unknown = self.currency("--probe", "templates", version="bob 0.8.0")
        self.assertEqual(unknown.returncode, 2)
        self.assertIn("task-templates ", unknown.stderr)

        failed = self.currency(
            "--probe", "task-templates",
            version="bob 0.8.0",
            failing_probe="task-templates",
        )
        self.assertEqual(failed.returncode, 1)
        self.assertIn("failed", failed.stdout)

    def test_vault_root_file_probe(self) -> None:
        passed = self.currency("--probe", "vault-root-file", version="bob 0.8.0")
        self.assertEqual(passed.returncode, 0, passed.stdout + passed.stderr)
        self.assertIn("configured life.md with top_level 1", passed.stdout)

        unknown = self.currency("--probe", "vault-root", version="bob 0.8.0")
        self.assertEqual(unknown.returncode, 2)
        self.assertIn("vault-root-file)", unknown.stderr)

        failed = self.currency(
            "--probe", "vault-root-file",
            version="bob 0.8.0",
            failing_probe="vault-root-file",
        )
        self.assertEqual(failed.returncode, 1)
        self.assertIn("failed", failed.stdout)


if __name__ == "__main__":
    unittest.main()
