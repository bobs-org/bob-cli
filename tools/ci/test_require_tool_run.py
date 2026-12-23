#!/usr/bin/env python3
"""Tests for the guard that sends SASE agents to `sase tool run check`."""

from __future__ import annotations

import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]
GUARD = ROOT / "tools" / "require_tool_run"


class RequireToolRunTests(unittest.TestCase):
    def setUp(self) -> None:
        scratch = tempfile.TemporaryDirectory(prefix="bob-cli-require-tool-run-")
        self.addCleanup(scratch.cleanup)
        self.scratch = Path(scratch.name).resolve()
        # The guard allows a raw run when `sase` is missing, so the tests need
        # one on PATH. It records any call: the guard must never start it.
        self.sase_calls = self.scratch / "sase-calls"
        self.bin = self.scratch / "bin"
        self.bin.mkdir()
        stub = self.bin / "sase"
        stub.write_text(f"#!/bin/sh\necho called >>'{self.sase_calls}'\nexit 97\n")
        stub.chmod(0o755)
        self.root = self.scratch / "root"
        self.root.mkdir()

    def run_guard(
        self, *args: str, path: str | None = None, **env: str
    ) -> subprocess.CompletedProcess[str]:
        """Run the guard in the fixture root with only the given environment."""
        base = {"PATH": path or f"{self.bin}{os.pathsep}/usr/bin{os.pathsep}/bin"}
        return subprocess.run(
            [str(GUARD), *(args or ("check",))],
            cwd=self.root,
            env={**base, **env},
            capture_output=True,
            text=True,
            check=False,
        )

    def test_agent_raw_run_is_refused_with_the_right_command(self) -> None:
        result = self.run_guard(SASE_AGENT="1")

        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, "")
        refusal, wrapped, bypass = result.stderr.splitlines()
        self.assertIn("refusing raw `just check`", refusal)
        self.assertIn("`sase tool run check`", wrapped)
        self.assertIn("SASE_TOOL_BYPASS='<reason>' just check", bypass)
        self.assertFalse(self.sase_calls.exists())

    def test_agent_run_through_the_tool_is_allowed(self) -> None:
        result = self.run_guard(
            SASE_AGENT="1",
            SASE_TOOL_NAME="check",
            SASE_TOOL_PROJECT_ROOT=str(self.root),
        )

        self.assertEqual((result.returncode, result.stderr), (0, ""))
        self.assertFalse(self.sase_calls.exists())

    def test_another_tool_or_checkout_does_not_count(self) -> None:
        for name, root in (
            ("test", str(self.root)),
            ("ad-hoc", ""),
            ("check", str(self.scratch)),
        ):
            with self.subTest(name=name, root=root):
                result = self.run_guard(
                    SASE_AGENT="1",
                    SASE_TOOL_NAME=name,
                    SASE_TOOL_PROJECT_ROOT=root,
                )
                self.assertEqual(result.returncode, 2)

    def test_bypass_needs_a_reason_and_prints_it(self) -> None:
        result = self.run_guard(SASE_AGENT="1", SASE_TOOL_BYPASS="stale install")

        self.assertEqual(result.returncode, 0)
        self.assertEqual(len(result.stderr.splitlines()), 1)
        self.assertIn("stale install", result.stderr)
        self.assertFalse(self.sase_calls.exists())
        self.assertEqual(
            self.run_guard(SASE_AGENT="1", SASE_TOOL_BYPASS="").returncode, 2
        )

    def test_people_ci_and_monitors_run_raw(self) -> None:
        for env in ({}, {"CI": "true"}, {"SASE_MONITOR_ID": "m1"}, {"SASE_AGENT": ""}):
            with self.subTest(env=env):
                result = self.run_guard(**env)
                self.assertEqual((result.returncode, result.stderr), (0, ""))

    def test_missing_sase_allows_the_raw_run(self) -> None:
        result = self.run_guard(SASE_AGENT="1", path=str(self.root))

        self.assertEqual(result.returncode, 0)
        self.assertIn("`sase` is not on PATH", result.stderr)

    def test_missing_tool_name_is_a_usage_error(self) -> None:
        result = self.run_guard("")

        self.assertEqual(result.returncode, 2)
        self.assertIn("usage", result.stderr)

    def test_check_recipe_runs_the_guard_first(self) -> None:
        justfile = (ROOT / "justfile").read_text(encoding="utf-8")

        self.assertRegex(
            justfile, re.compile(r'^check: \(_require-tool-run "check"\)', re.M)
        )
        self.assertIn(
            "\n_require-tool-run name:\n    @tools/require_tool_run {{name}}\n",
            justfile,
        )


if __name__ == "__main__":
    unittest.main()
