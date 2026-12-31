#!/usr/bin/env python3
"""Offline tests for the merge-back bump integration step."""

from __future__ import annotations

import contextlib
import io
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import integrate_bump
from integrate_bump import IntegrateError, integrate


def git(repo: Path, *args: str) -> str:
    """Run git in `repo` and return stripped stdout."""
    proc = subprocess.run(
        ["git", *args],
        cwd=str(repo),
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=True,
    )
    return (proc.stdout or "").strip()


def make_origin() -> tuple[Path, tempfile.TemporaryDirectory[str]]:
    """Create a bare origin repo plus a scratch holder for its lifetime."""
    holder = tempfile.TemporaryDirectory(prefix="integrate-origin-")
    origin = Path(holder.name) / "origin.git"
    subprocess.run(
        ["git", "init", "--bare", "--initial-branch=master", str(origin)],
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    return origin, holder


def clone_repo(origin: Path, workdir: Path, name: str) -> Path:
    """Clone `origin` into `workdir/name` with a test identity."""
    repo = workdir / name
    subprocess.run(
        ["git", "clone", str(origin), str(repo)],
        check=True,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    git(repo, "config", "user.name", "Test Bot")
    git(repo, "config", "user.email", "test@example.com")
    git(repo, "config", "commit.gpgsign", "false")
    return repo


def commit_file(
    repo: Path, filename: str, content: str, message: str
) -> str:
    """Write `filename`, commit it, and return the new SHA."""
    (repo / filename).write_text(content, encoding="utf-8")
    git(repo, "add", filename)
    git(repo, "commit", "-m", message)
    return git(repo, "rev-parse", "HEAD")


class IntegrateBumpTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory(prefix="integrate-bump-test-")
        self.workdir = Path(self.tmp.name)
        self.origin, self.origin_holder = make_origin()
        self.repo = clone_repo(self.origin, self.workdir, "work")
        commit_file(self.repo, "app.txt", "v1\n", "feat: initial")
        git(self.repo, "push", "origin", "HEAD:refs/heads/master")
        self.planned = git(self.repo, "rev-parse", "HEAD")

    def tearDown(self) -> None:
        self.tmp.cleanup()
        self.origin_holder.cleanup()

    def head_sha(self) -> str:
        return git(self.repo, "rev-parse", "HEAD")

    def remote_tip(self) -> str:
        git(self.repo, "fetch", "origin", "master")
        return git(self.repo, "rev-parse", "FETCH_HEAD")

    def make_bump(self) -> str:
        return commit_file(
            self.repo, "CHANGELOG.md", "## vX\n", "chore(release): v9.9.9"
        )

    def race_commit(self, name: str) -> str:
        other = clone_repo(self.origin, self.workdir, name)
        sha = commit_file(other, f"{name}.txt", f"{name}\n", f"feat: {name}")
        git(other, "push", "origin", "HEAD:refs/heads/master")
        return sha

    def test_fast_forward_pushes_bump(self) -> None:
        bump = self.make_bump()
        report = integrate(
            repo=self.repo,
            planned_sha=self.planned,
            bump_commit=bump,
            remote="origin",
            branch="master",
            attempts=5,
            dry_run=False,
        )
        self.assertEqual(report["mode"], "ff")
        self.assertEqual(report["raced_commits"], 0)
        self.assertEqual(report["merge_sha"], "")
        self.assertEqual(self.remote_tip(), bump)
        self.assertEqual(self.head_sha(), bump)

    def test_noop_when_no_bump(self) -> None:
        report = integrate(
            repo=self.repo,
            planned_sha=self.planned,
            bump_commit=self.planned,
            remote="origin",
            branch="master",
            attempts=5,
            dry_run=False,
        )
        self.assertEqual(report["mode"], "noop")
        self.assertEqual(self.remote_tip(), self.planned)
        self.assertEqual(self.head_sha(), self.planned)

    def test_merge_over_one_raced_commit(self) -> None:
        bump = self.make_bump()
        self.race_commit("racer1")
        report = integrate(
            repo=self.repo,
            planned_sha=self.planned,
            bump_commit=bump,
            remote="origin",
            branch="master",
            attempts=5,
            dry_run=False,
        )
        self.assertEqual(report["mode"], "merge")
        self.assertEqual(report["raced_commits"], 1)
        merge_sha = str(report["merge_sha"])
        self.assertTrue(merge_sha)
        self.assertEqual(self.remote_tip(), merge_sha)
        # First parent is the moved tip, second parent is the bump.
        parents = git(self.repo, "rev-list", "--parents", "-1", merge_sha).split()
        self.assertEqual(len(parents), 3)
        self.assertEqual(parents[2], bump)
        self.assertEqual(
            git(self.repo, "rev-list", "--count", f"{self.planned}..{parents[1]}"),
            "1",
        )
        # Merge subject never matches release_commits and does not repeat
        # the bump's own `chore(release): ` prefix.
        subject = git(self.repo, "log", "-1", "--format=%s", merge_sha)
        self.assertEqual(subject, "chore(release): merge v9.9.9 into master")
        # Checkout left detached at B for release-plz to tag.
        self.assertEqual(self.head_sha(), bump)

    def test_merge_over_several_raced_commits(self) -> None:
        bump = self.make_bump()
        self.race_commit("racer1")
        self.race_commit("racer2")
        self.race_commit("racer3")
        report = integrate(
            repo=self.repo,
            planned_sha=self.planned,
            bump_commit=bump,
            remote="origin",
            branch="master",
            attempts=5,
            dry_run=False,
        )
        self.assertEqual(report["mode"], "merge")
        self.assertEqual(report["raced_commits"], 3)
        self.assertEqual(self.remote_tip(), str(report["merge_sha"]))
        self.assertEqual(self.head_sha(), bump)

    def test_rerace_then_success(self) -> None:
        bump = self.make_bump()
        self.race_commit("racer1")
        calls: list[str] = []
        real_push = integrate_bump.try_push

        def flaky_push(repo, sha, remote, branch):  # type: ignore[no-untyped-def]
            calls.append(sha)
            if len(calls) == 1:
                # Simulate master moving again between merge and push.
                self.race_commit("racer2")
                return False, "rejected: stale tip"
            return real_push(repo, sha, remote, branch)

        integrate_bump.try_push = flaky_push  # type: ignore[method-assign]
        try:
            report = integrate(
                repo=self.repo,
                planned_sha=self.planned,
                bump_commit=bump,
                remote="origin",
                branch="master",
                attempts=5,
                dry_run=False,
            )
        finally:
            integrate_bump.try_push = real_push  # type: ignore[method-assign]
        self.assertEqual(report["mode"], "merge")
        self.assertEqual(report["raced_commits"], 2)
        self.assertEqual(self.remote_tip(), str(report["merge_sha"]))
        self.assertEqual(self.head_sha(), bump)

    def test_attempts_exhausted_fails_closed(self) -> None:
        bump = self.make_bump()
        self.race_commit("racer1")
        real_push = integrate_bump.try_push
        integrate_bump.try_push = lambda *a, **k: (False, "rejected")  # type: ignore[method-assign]
        try:
            with self.assertRaises(IntegrateError):
                integrate(
                    repo=self.repo,
                    planned_sha=self.planned,
                    bump_commit=bump,
                    remote="origin",
                    branch="master",
                    attempts=2,
                    dry_run=False,
                )
        finally:
            integrate_bump.try_push = real_push  # type: ignore[method-assign]
        # Nothing landed: the tip is still the raced commit, not a merge.
        tip = self.remote_tip()
        parents = git(self.repo, "rev-list", "--parents", "-1", tip).split()
        self.assertEqual(len(parents), 2)  # tip itself, one parent: no merge
        self.assertEqual(self.head_sha(), bump)

    def test_conflict_fails_closed(self) -> None:
        bump = self.make_bump()
        # Racer touches the same changelog line the bump touched.
        other = clone_repo(self.origin, self.workdir, "conflicter")
        (other / "CHANGELOG.md").write_text("## conflict\n", encoding="utf-8")
        git(other, "add", "CHANGELOG.md")
        git(other, "commit", "-m", "feat: conflicting change")
        git(other, "push", "origin", "HEAD:refs/heads/master")
        tip_before = self.remote_tip()
        with self.assertRaises(IntegrateError) as ctx:
            integrate(
                repo=self.repo,
                planned_sha=self.planned,
                bump_commit=bump,
                remote="origin",
                branch="master",
                attempts=5,
                dry_run=False,
            )
        self.assertIn("CHANGELOG.md", str(ctx.exception))
        self.assertEqual(self.remote_tip(), tip_before)
        self.assertEqual(self.head_sha(), bump)

    def race_workflow_change(self) -> str:
        other = clone_repo(self.origin, self.workdir, "workflow-racer")
        (other / ".github" / "workflows").mkdir(parents=True)
        sha = commit_file(
            other, ".github/workflows/ci.yml", "on: push\n", "ci: change a workflow"
        )
        git(other, "push", "origin", "HEAD:refs/heads/master")
        return sha

    def test_a_raced_workflow_change_stops_before_the_push(self) -> None:
        bump = self.make_bump()
        tip = self.race_workflow_change()
        for dry_run in (False, True):
            with self.subTest(dry_run=dry_run):
                with self.assertRaises(IntegrateError) as ctx:
                    integrate(
                        repo=self.repo,
                        planned_sha=self.planned,
                        bump_commit=bump,
                        remote="origin",
                        branch="master",
                        attempts=5,
                        dry_run=dry_run,
                    )
                self.assertIn(".github/workflows/ci.yml", str(ctx.exception))
                self.assertEqual(self.remote_tip(), tip)

    def test_a_workflow_change_between_push_attempts_stops_too(self) -> None:
        bump = self.make_bump()
        self.race_commit("racer1")
        tips: list[str] = []

        def lose_the_race(*_: object) -> tuple[bool, str]:
            tips.append(self.race_workflow_change())
            return False, "rejected: stale tip"

        with (
            mock.patch.object(integrate_bump, "try_push", lose_the_race),
            self.assertRaises(IntegrateError) as ctx,
        ):
            integrate(
                repo=self.repo,
                planned_sha=self.planned,
                bump_commit=bump,
                remote="origin",
                branch="master",
                attempts=5,
                dry_run=False,
            )
        self.assertIn(".github/workflows/ci.yml", str(ctx.exception))
        self.assertEqual([self.remote_tip()], tips)

    def test_rewritten_history_fails_closed(self) -> None:
        bump = self.make_bump()
        other = clone_repo(self.origin, self.workdir, "rewriter")
        git(other, "checkout", "--orphan", "rewritten")
        git(other, "rm", "-rf", ".")
        commit_file(other, "rewritten.txt", "other history\n", "feat: rewrite")
        git(other, "push", "--force", "origin", "HEAD:refs/heads/master")
        with self.assertRaises(IntegrateError) as ctx:
            integrate(
                repo=self.repo,
                planned_sha=self.planned,
                bump_commit=bump,
                remote="origin",
                branch="master",
                attempts=5,
                dry_run=False,
            )
        self.assertIn("rewritten", str(ctx.exception))

    def test_dry_run_makes_no_remote_change(self) -> None:
        bump = self.make_bump()
        self.race_commit("racer1")
        tip_before = self.remote_tip()
        report = integrate(
            repo=self.repo,
            planned_sha=self.planned,
            bump_commit=bump,
            remote="origin",
            branch="master",
            attempts=5,
            dry_run=True,
        )
        self.assertEqual(report["mode"], "merge")
        self.assertEqual(report["raced_commits"], 1)
        self.assertTrue(str(report["merge_sha"]))
        self.assertEqual(self.remote_tip(), tip_before)
        self.assertEqual(self.head_sha(), bump)

    def test_dry_run_fast_forward_makes_no_remote_change(self) -> None:
        bump = self.make_bump()
        report = integrate(
            repo=self.repo,
            planned_sha=self.planned,
            bump_commit=bump,
            remote="origin",
            branch="master",
            attempts=5,
            dry_run=True,
        )
        self.assertEqual(report["mode"], "ff")
        self.assertEqual(self.remote_tip(), self.planned)
        self.assertEqual(self.head_sha(), bump)

    def run_main(self, *extra: str) -> tuple[int, str, str]:
        """Run `main()` with step files; return (code, stdout, GITHUB_OUTPUT)."""
        output_file = self.workdir / "github_output"
        summary_file = self.workdir / "step_summary"
        stdout = io.StringIO()
        env = {
            "GITHUB_OUTPUT": str(output_file),
            "GITHUB_STEP_SUMMARY": str(summary_file),
        }
        with mock.patch.dict(os.environ, env), contextlib.redirect_stdout(stdout):
            code = integrate_bump.main(
                ["--repo", str(self.repo), "--planned-sha", self.planned, *extra]
            )
        return code, stdout.getvalue(), output_file.read_text(encoding="utf-8")

    def test_dry_run_stdout_never_claims_a_push(self) -> None:
        bump = self.make_bump()
        self.race_commit("racer1")
        tip_before = self.remote_tip()
        code, stdout, outputs = self.run_main("--bump-commit", bump, "--dry-run")
        self.assertEqual(code, 0)
        self.assertIn("merge-back: dry run, would push ", stdout)
        self.assertIn("over 1 raced commits", stdout)
        self.assertNotIn("pushed", stdout)
        self.assertIn("mode=merge\n", outputs)
        self.assertEqual(self.remote_tip(), tip_before)

    def test_dry_run_fast_forward_stdout_never_claims_a_push(self) -> None:
        bump = self.make_bump()
        code, stdout, _ = self.run_main("--bump-commit", bump, "--dry-run")
        self.assertEqual(code, 0)
        self.assertIn(f"fast-forward: dry run, would push {bump}", stdout)
        self.assertNotIn("pushed", stdout)
        self.assertEqual(self.remote_tip(), self.planned)

    def test_real_push_stdout_reports_the_push(self) -> None:
        bump = self.make_bump()
        self.race_commit("racer1")
        code, stdout, outputs = self.run_main("--bump-commit", bump)
        self.assertEqual(code, 0)
        merge_sha = self.remote_tip()
        self.assertIn(f"merge-back: pushed {merge_sha} over 1 raced commits", stdout)
        self.assertIn(f"merge_sha={merge_sha}\n", outputs)


class MergeSubjectTests(unittest.TestCase):
    def test_strips_the_bump_prefix(self) -> None:
        self.assertEqual(
            integrate_bump.merge_subject("chore(release): v0.7.0", "master"),
            "chore(release): merge v0.7.0 into master",
        )
        self.assertEqual(
            integrate_bump.merge_subject(
                "chore(release): v0.4.1, bob-obsidian-assets-v0.1.1", "master"
            ),
            "chore(release): merge v0.4.1, bob-obsidian-assets-v0.1.1 into master",
        )

    def test_keeps_an_unprefixed_subject(self) -> None:
        self.assertEqual(
            integrate_bump.merge_subject("bump", "main"),
            "chore(release): merge bump into main",
        )


class ReleaseWorkflowWiringTests(unittest.TestCase):
    def test_release_yml_integrates_the_bump_and_dry_runs_the_preview(self) -> None:
        root = Path(__file__).resolve().parents[2]
        workflow = (root / ".github" / "workflows" / "release.yml").read_text(
            encoding="utf-8"
        )
        # The release job integrates the real bump (no --dry-run there).
        self.assertIn("tools/release/integrate_bump.py", workflow)
        self.assertIn("--planned-sha", workflow)
        self.assertIn("--attempts 5", workflow)
        # The preview job reports the integration plan without pushing.
        self.assertIn("--dry-run", workflow)
        # No fast-forward-only push of the bump remains.
        self.assertNotIn("git push origin HEAD:refs/heads/master", workflow)


if __name__ == "__main__":
    unittest.main()
