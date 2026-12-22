#!/usr/bin/env python3
"""Stdlib contract between release.yml, the CI workflows it calls and the gate."""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
WORKFLOWS = ROOT / ".github" / "workflows"
CALLED = ("ci.yml", "macos.yml")
GUARD_SHA = "${{ needs.plan.outputs.sha }}"
GO_OR_DRY_RUN = (
    "needs.plan.outputs.go == 'true' || needs.plan.outputs.dry_run == 'true'"
)


def read(name: str) -> str:
    return (WORKFLOWS / name).read_text(encoding="utf-8")


def top_level(text: str, key: str) -> str:
    """The indented body under a top-level key, or an empty string."""
    match = re.search(rf"^{key}:.*\n((?:[ #].*\n|\n)*)", text, re.MULTILINE)
    return match[1] if match else ""


def jobs(text: str) -> dict[str, str]:
    parts = re.split(r"^  ([a-z][\w-]*):\n", top_level(text, "jobs"), flags=re.MULTILINE)
    return dict(zip(parts[1::2], parts[2::2]))


def field(job: str, name: str) -> str | None:
    """A job's own single-line field, not one belonging to a step."""
    match = re.search(rf"^    {name}: (.+)$", job, re.MULTILINE)
    return match[1] if match else None


def steps(job: str) -> dict[str, str]:
    parts = re.split(r"^      - name: (.+)\n", job, flags=re.MULTILINE)
    return dict(zip(parts[1::2], parts[2::2]))


def displayed_jobs(text: str) -> dict[str, str]:
    """Jobs by the name GitHub shows, one entry per matrix lane."""
    shown = {}
    for job in jobs(text).values():
        name = field(job, "name") or ""
        lanes = re.search(r"^        lane: \[(.+)\]$", job, re.MULTILINE)
        for lane in lanes[1].split(", ") if lanes else [""]:
            shown[name.replace("${{ matrix.lane }}", lane)] = job
    return shown


class ReleaseTrainTests(unittest.TestCase):
    def setUp(self) -> None:
        self.release = jobs(read("release.yml"))

    def test_both_calls_test_the_planned_sha_when_the_guard_allows(self) -> None:
        for job, file in (("ci", "ci.yml"), ("macos", "macos.yml")):
            with self.subTest(job=job):
                body = self.release[job]
                self.assertEqual(field(body, "uses"), f"./.github/workflows/{file}")
                self.assertEqual(field(body, "needs"), "[plan]")
                self.assertEqual(field(body, "if"), GO_OR_DRY_RUN)
                self.assertIn(f"\n      sha: {GUARD_SHA}\n", body)
        self.assertIn("\n      full: true\n", self.release["ci"])

    def test_nothing_ships_or_previews_before_both_platforms_pass(self) -> None:
        for name in ("release", "preview"):
            with self.subTest(job=name):
                body = self.release[name]
                self.assertEqual(field(body, "needs"), "[plan, ci, macos]")
                # A status function would drop the implied success().
                self.assertNotRegex(
                    field(body, "if") or "", r"always|cancelled|failure|success"
                )

    def test_binaries_retry_waits_for_no_ci(self) -> None:
        self.assertIsNone(field(self.release["binaries-retry"], "needs"))


class CalledWorkflowTests(unittest.TestCase):
    def test_every_checkout_uses_the_supplied_sha(self) -> None:
        for name in CALLED:
            with self.subTest(workflow=name):
                text = read(name)
                self.assertRegex(text, r"  workflow_call:\n    inputs:\n      sha:\n")
                checkouts = text.count("uses: actions/checkout@")
                self.assertEqual(checkouts, len(jobs(text)))
                self.assertEqual(
                    text.count("ref: ${{ inputs.sha || github.sha }}"), checkouts
                )

    def test_no_run_can_displace_another(self) -> None:
        # Linux never cancels or queues. macOS coalesces direct master pushes
        # only; the train's calls and scratch branches use their own run ID.
        self.assertEqual(top_level(read("ci.yml"), "concurrency"), "")
        self.assertEqual(
            top_level(read("macos.yml"), "concurrency").strip().splitlines(),
            [
                "group: macos-${{ github.event_name == 'push' && "
                "github.ref == 'refs/heads/master' && 'master' || github.run_id }}",
                "  cancel-in-progress: false",
            ],
        )
        self.assertIn(
            "group: release\n", top_level(read("release.yml"), "concurrency")
        )

    def test_every_linux_test_lane_can_install_the_full_tools(self) -> None:
        install = steps(jobs(read("ci.yml"))["test"])["Install full-test tools"]
        self.assertIn(
            "if: inputs.full == true || startsWith(github.ref_name, 'ci/full')\n",
            install,
        )

    def test_debug_info_is_off_on_both_platforms(self) -> None:
        for name in CALLED:
            with self.subTest(workflow=name):
                env = top_level(read(name), "env")
                self.assertIn('CARGO_PROFILE_DEV_DEBUG: "0"\n', env)
                self.assertIn('CARGO_PROFILE_TEST_DEBUG: "0"\n', env)

    def test_step_limits_fit_inside_their_job_limit(self) -> None:
        for name in CALLED:
            for job_name, job in jobs(read(name)).items():
                with self.subTest(workflow=name, job=job_name):
                    limits = [
                        int(value)
                        for value in re.findall(r"^        timeout-minutes: (\d+)$", job, re.M)
                    ]
                    self.assertTrue(limits)
                    self.assertLess(sum(limits), int(field(job, "timeout-minutes") or 0))
                    for step in steps(job).values():
                        inner = re.search(r"--limit (\d+)", step)
                        outer = re.search(r"^        timeout-minutes: (\d+)$", step, re.M)
                        if inner:
                            assert outer is not None
                            self.assertLess(int(inner[1]), int(outer[1]))


class GateFileTests(unittest.TestCase):
    def test_gate_names_every_job_and_only_real_steps(self) -> None:
        gate = json.loads((ROOT / ".github" / "ci-gate.json").read_text("utf-8"))
        required = {Path(item["path"]).name: item["jobs"] for item in gate["workflows"]}
        self.assertEqual(tuple(required), CALLED)
        for name, wanted in required.items():
            shown = displayed_jobs(read(name))
            self.assertEqual([job["name"] for job in wanted], list(shown))
            for job in wanted:
                with self.subTest(workflow=name, job=job["name"]):
                    self.assertLessEqual(set(job["steps"]), set(steps(shown[job["name"]])))


if __name__ == "__main__":
    unittest.main()
