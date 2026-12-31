#!/usr/bin/env python3
"""Tests for rerunning jobs that never got a runner."""

from __future__ import annotations

import contextlib
import io
import json
import os
import re
import unittest
from pathlib import Path
from unittest import mock

import rerun_missed

ROOT = Path(__file__).resolve().parents[2]
REPO = "bobs-org/bob-cli"
MISS = "The job was not acquired by Runner of type hosted even after multiple attempts"


def job(number: int, name: str, conclusion: str = "success", *, ran: bool = True) -> dict:
    return {
        "id": number,
        "name": name,
        "conclusion": conclusion,
        "steps": [{"name": "Run tests"}] if ran else [],
        "runner_id": 7 if ran else 0,
    }


class FakeGitHub:
    """One finished macOS run on master whose unit job never got a runner."""

    def __init__(self) -> None:
        self.run = {
            "id": 42,
            "path": ".github/workflows/macos.yml",
            "event": "push",
            "head_branch": "master",
            "head_sha": "a" * 40,
            "status": "completed",
            "conclusion": "failure",
            "run_attempt": 1,
            "workflow_id": 9,
        }
        self.jobs = [job(1, "unit", "cancelled", ran=False), job(2, "integration")]
        self.total = None
        self.notes = {1: [MISS], 2: [MISS]}
        self.newest = 42
        self.tip = "a" * 40
        self.workflow_trees = {"a" * 40: "same", "master": "same"}
        self.reruns: list[tuple[str, ...]] = []

    def __call__(self, *args: str) -> str:
        if args[0] == "run":
            self.reruns.append(args)
            return ""
        path = args[1].removeprefix(f"repos/{REPO}/")
        if path == "actions/runs/42":
            reply = self.run
        elif path.startswith("actions/runs/42/jobs"):
            total = len(self.jobs) if self.total is None else self.total
            reply = {"total_count": total, "jobs": self.jobs}
        elif path.startswith("check-runs/"):
            number = int(path.split("/")[1])
            reply = [{"message": text} for text in self.notes.get(number, [])]
        elif path.startswith("actions/workflows/9/runs?branch=master"):
            reply = {"workflow_runs": [{"id": self.newest}]}
        elif path == "commits/master":
            reply = {"sha": self.tip}
        elif path.startswith("contents/.github?ref="):
            tree = self.workflow_trees[path.partition("=")[2]]
            reply = [{"name": "ci-gate.json", "sha": "x"}]
            if tree:
                reply.append({"name": "workflows", "sha": tree})
        else:
            raise AssertionError(f"unexpected request: {path}")
        return json.dumps(reply)


class RerunTests(unittest.TestCase):
    def setUp(self) -> None:
        self.github = FakeGitHub()
        patch = mock.patch.object(rerun_missed, "gh", self.github)
        patch.start()
        self.addCleanup(patch.stop)

    def assert_left_alone(self, why: str) -> None:
        self.assertIn(why, rerun_missed.rerun(REPO, 42))
        self.assertEqual(self.github.reruns, [])

    def test_a_missed_job_is_rerun_on_the_same_run(self) -> None:
        self.assertIn("started rerun 1 of 4", rerun_missed.rerun(REPO, 42))
        self.assertEqual(
            self.github.reruns, [("run", "rerun", "42", "--failed", "--repo", REPO)]
        )

    def test_both_jobs_can_be_missed(self) -> None:
        self.github.jobs[1] = job(2, "integration", "cancelled", ran=False)
        rerun_missed.rerun(REPO, 42)
        self.assertEqual(len(self.github.reruns), 1)

    def test_a_dry_run_only_decides(self) -> None:
        self.assertIn("Would start", rerun_missed.rerun(REPO, 42, dry_run=True))
        self.assertEqual(self.github.reruns, [])

    def test_a_real_failure_is_never_rerun(self) -> None:
        for conclusion in ("failure", "timed_out", "cancelled"):
            with self.subTest(conclusion=conclusion):
                self.github.jobs[1] = job(2, "integration", conclusion)
                self.assert_left_alone("needs a fix, not a rerun: integration")

    def test_a_job_cancelled_by_a_person_is_not_a_miss(self) -> None:
        self.github.notes = {1: ["The run was canceled by @someone."]}
        self.assert_left_alone("did not report a missing runner for unit")

    def test_every_missed_job_needs_its_own_confirmation(self) -> None:
        self.github.jobs[1] = job(2, "integration", "cancelled", ran=False)
        self.github.notes = {1: [MISS]}
        self.assert_left_alone("did not report a missing runner for integration")

    def test_an_incomplete_job_list_is_not_trusted(self) -> None:
        self.github.total = len(self.github.jobs) + 1
        self.assert_left_alone("did not list every job")

    def test_a_replaced_waiting_run_has_nothing_to_rerun(self) -> None:
        self.github.run["conclusion"] = "cancelled"
        self.github.jobs = []
        self.assert_left_alone("no job is missing a result")

    def test_passed_and_unfinished_runs_are_left_alone(self) -> None:
        self.github.run["conclusion"] = "success"
        self.assert_left_alone("the run passed")
        self.github.run.update(status="queued", conclusion=None)
        self.assert_left_alone("no result yet")

    def test_newer_work_replaces_the_run(self) -> None:
        self.github.newest = 43
        self.assert_left_alone("a newer run replaces it")
        self.github.newest = 42
        self.github.tip = "b" * 40
        self.assert_left_alone("master has moved on")

    def test_reruns_stop_after_the_limit(self) -> None:
        self.github.run["run_attempt"] = 4
        self.assertIn("rerun 4 of 4", rerun_missed.rerun(REPO, 42))
        self.github.reruns.clear()
        self.github.run["run_attempt"] = 5
        self.assert_left_alone("no runner after 4 reruns")

    def test_only_covered_runs_are_considered(self) -> None:
        for change in (
            {"event": "workflow_dispatch"},
            {"head_branch": "ci/scratch"},
            {"path": ".github/workflows/ci.yml"},
            {"path": rerun_missed.RELEASE},
        ):
            with self.subTest(**change):
                self.github.run = {**FakeGitHub().run, **change}
                self.assert_left_alone("is not covered")

    def test_a_refusal_fails_the_job(self) -> None:
        refusal = mock.Mock(side_effect=rerun_missed.GitHubError("HTTP 403"))
        with (
            mock.patch.object(rerun_missed, "gh", refusal),
            contextlib.redirect_stderr(io.StringIO()) as err,
        ):
            self.assertEqual(rerun_missed.main(["42"]), 1)
        self.assertIn("HTTP 403", err.getvalue())


class ReleaseTests(RerunTests):
    """Every rule above also holds for a scheduled release."""

    def setUp(self) -> None:
        super().setUp()
        self.github.run.update(path=rerun_missed.RELEASE, event="schedule")
        self.github.jobs.append(job(3, "release", "skipped", ran=False))
        self.arm("false")

    def arm(self, value: str) -> None:
        patch = mock.patch.dict(os.environ, {"RELEASES_PAUSED": value})
        patch.start()
        self.addCleanup(patch.stop)

    def test_newer_work_replaces_the_run(self) -> None:
        self.github.newest = 43
        self.assert_left_alone("a newer run replaces it")

    def test_only_covered_runs_are_considered(self) -> None:
        for change in (
            {"event": "workflow_dispatch"},
            {"event": "push"},
            {"head_branch": "ci/release/scratch"},
        ):
            with self.subTest(**change):
                self.github.run = {**self.github.run, "event": "schedule", **change}
                self.assert_left_alone("is not covered")

    def test_a_release_survives_a_master_that_moved(self) -> None:
        self.github.tip = "b" * 40
        rerun_missed.rerun(REPO, 42)
        self.assertEqual(len(self.github.reruns), 1)

    def test_a_failed_publish_is_never_rerun(self) -> None:
        self.github.jobs[2] = job(3, "release", "failure")
        self.assert_left_alone("needs a fix, not a rerun: release")

    def test_releases_must_be_armed(self) -> None:
        for value in ("true", "", "False"):
            with self.subTest(value=value):
                self.arm(value)
                self.assert_left_alone("RELEASES_PAUSED is not false")
        del os.environ["RELEASES_PAUSED"]
        self.assert_left_alone("RELEASES_PAUSED is not false")

    def test_a_release_that_cannot_be_tagged_is_left_alone(self) -> None:
        self.github.workflow_trees["master"] = "changed"
        self.assert_left_alone("GitHub would refuse the tag")

    def test_missing_workflow_files_are_an_error(self) -> None:
        self.github.workflow_trees = dict.fromkeys(self.github.workflow_trees, "")
        with self.assertRaises(rerun_missed.GitHubError):
            rerun_missed.rerun(REPO, 42)
        self.assertEqual(self.github.reruns, [])


class WorkflowTests(unittest.TestCase):
    def test_the_workflow_listens_to_exactly_the_covered_workflows(self) -> None:
        workflows = ROOT / ".github" / "workflows"
        text = (workflows / "rerun-missed.yml").read_text("utf-8")
        listed = re.search(r"^    workflows: \[(.+)\]$", text, re.M)
        assert listed is not None
        covered = [
            re.search(r"^name: (.+)$", (ROOT / path).read_text("utf-8"), re.M)[1]
            for path in rerun_missed.EVENTS
        ]
        self.assertEqual(listed[1].split(", "), covered)
        self.assertIn(f"    branches: [{rerun_missed.BRANCH}]\n", text)
        self.assertIn("RELEASES_PAUSED: ${{ vars.RELEASES_PAUSED }}\n", text)


if __name__ == "__main__":
    unittest.main()
