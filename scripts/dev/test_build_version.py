#!/usr/bin/env python3
"""Offline tests for scripts/build-version; isolated from the user's git config."""

from __future__ import annotations

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


HERE = Path(__file__).resolve().parent
SCRIPT = HERE.parent / "build-version"


def cargo_toml(version: str) -> str:
    return (
        "[package]\n"
        f'name = "bob-obsidian"\n'
        f'version = "{version}"\n'
        'edition = "2024"\n'
    )


class BuildVersionTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="build-version-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.home = self.tmp / "home"
        self.home.mkdir()
        self.repo = self.tmp / "repo"
        self.repo.mkdir()
        self.git("init", "-b", "main")
        self.write_cargo("0.8.0")
        (self.repo / "src").mkdir()
        (self.repo / "src" / "lib.rs").write_text("// src\n", encoding="utf-8")
        (self.repo / "crates").mkdir()
        (self.repo / "crates" / "keep.txt").write_text("keep\n", encoding="utf-8")
        self.git("add", "Cargo.toml", "src", "crates")
        self.git("commit", "-m", "base")
        self.tag_sha = self.rev_parse("HEAD")
        self.git("tag", "v0.8.0")

    def env(self) -> dict[str, str]:
        env = os.environ.copy()
        env["HOME"] = str(self.home)
        env["XDG_CONFIG_HOME"] = str(self.home / "xdg")
        env["GIT_CONFIG_NOSYSTEM"] = "1"
        env["GIT_CONFIG_GLOBAL"] = os.devnull
        env["GIT_CONFIG_SYSTEM"] = os.devnull
        env["GIT_TERMINAL_PROMPT"] = "0"
        env["GIT_AUTHOR_NAME"] = "build-version-test"
        env["GIT_AUTHOR_EMAIL"] = "build-version-test@example.com"
        env["GIT_COMMITTER_NAME"] = "build-version-test"
        env["GIT_COMMITTER_EMAIL"] = "build-version-test@example.com"
        return env

    def git(self, *args: str, cwd: Path | None = None) -> str:
        proc = subprocess.run(
            [
                "git",
                "-c", "user.name=build-version-test",
                "-c", "user.email=build-version-test@example.com",
                "-c", "commit.gpgsign=false",
                "-c", "init.defaultBranch=main",
                *args,
            ],
            cwd=cwd or self.repo,
            env=self.env(),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        if proc.returncode != 0:
            raise AssertionError(
                f"git {args} failed ({proc.returncode}): {proc.stderr}"
            )
        return proc.stdout.strip()

    def write_cargo(self, version: str, cwd: Path | None = None) -> None:
        (cwd or self.repo).joinpath("Cargo.toml").write_text(
            cargo_toml(version), encoding="utf-8"
        )

    def rev_parse(self, rev: str, cwd: Path | None = None) -> str:
        return self.git("rev-parse", f"{rev}^{{commit}}", cwd=cwd)

    def sha7(self, sha: str) -> str:
        return sha[:7]

    def run_script(self, cwd: Path | None = None) -> subprocess.CompletedProcess:
        return subprocess.run(
            ["bash", str(SCRIPT)],
            cwd=cwd or self.repo,
            env=self.env(),
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )

    def stamp(self, cwd: Path | None = None) -> str:
        proc = self.run_script(cwd=cwd)
        self.assertEqual(
            proc.returncode, 0, proc.stdout + proc.stderr
        )
        self.assertEqual(proc.stderr, "")
        lines = proc.stdout.splitlines()
        self.assertEqual(len(lines), 1, proc.stdout)
        return lines[0]

    def commit_file(self, rel: str, body: str, message: str) -> str:
        path = self.repo / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body, encoding="utf-8")
        self.git("add", rel)
        self.git("commit", "-m", message)
        return self.rev_parse("HEAD")

    def test_script_slices_full_sha_and_locks_git(self) -> None:
        text = SCRIPT.read_text(encoding="utf-8")
        self.assertNotIn("--short=", text)
        self.assertNotRegex(text, r"rev-parse\s+--short")
        self.assertIn("--no-optional-locks", text)
        self.assertIn("SHA_LEN=7", text)
        self.assertIn("--is-shallow-repository", text)
        self.assertIn("--show-prefix", text)

    def test_clean_at_lightweight_tag_is_bare_version(self) -> None:
        self.assertEqual(self.stamp(), "0.8.0")

    def test_clean_at_annotated_tag_is_bare_version(self) -> None:
        self.git("tag", "-d", "v0.8.0")
        self.git("tag", "-a", "v0.8.0", "-m", "annotated")
        self.assertEqual(self.stamp(), "0.8.0")

    def test_clean_commit_past_tag_includes_count_and_sha(self) -> None:
        sha = self.commit_file("extra.txt", "x\n", "one past")
        self.assertEqual(self.stamp(), f"0.8.0+1.g{self.sha7(sha)}")

    def test_count_is_commits_after_the_tag(self) -> None:
        self.commit_file("a.txt", "a\n", "a")
        sha = self.commit_file("b.txt", "b\n", "b")
        self.assertEqual(self.stamp(), f"0.8.0+2.g{self.sha7(sha)}")

    def test_dirty_at_tag_includes_zero_count(self) -> None:
        (self.repo / "src" / "extra.rs").write_text("x\n", encoding="utf-8")
        self.assertEqual(
            self.stamp(), f"0.8.0+0.g{self.sha7(self.tag_sha)}.dirty"
        )

    def test_dirty_past_tag(self) -> None:
        sha = self.commit_file("extra.txt", "x\n", "one")
        (self.repo / "src" / "extra.rs").write_text("x\n", encoding="utf-8")
        self.assertEqual(self.stamp(), f"0.8.0+1.g{self.sha7(sha)}.dirty")

    def test_untracked_file_outside_build_inputs_stays_clean(self) -> None:
        (self.repo / "notes.txt").write_text("n\n", encoding="utf-8")
        self.assertEqual(self.stamp(), "0.8.0")

    def test_untracked_file_under_src_is_dirty(self) -> None:
        (self.repo / "src" / "extra.rs").write_text("x\n", encoding="utf-8")
        self.assertEqual(
            self.stamp(), f"0.8.0+0.g{self.sha7(self.tag_sha)}.dirty"
        )

    def test_untracked_nested_file_under_crates_is_dirty(self) -> None:
        nested = self.repo / "crates" / "foo" / "src"
        nested.mkdir(parents=True)
        (nested / "lib.rs").write_text("x\n", encoding="utf-8")
        self.assertEqual(
            self.stamp(), f"0.8.0+0.g{self.sha7(self.tag_sha)}.dirty"
        )

    def test_tracked_change_outside_build_inputs_is_dirty(self) -> None:
        cargo = self.repo / "Cargo.toml"
        cargo.write_text(cargo.read_text(encoding="utf-8") + "# dirty\n", encoding="utf-8")
        self.assertEqual(
            self.stamp(), f"0.8.0+0.g{self.sha7(self.tag_sha)}.dirty"
        )

    def test_tag_that_is_not_an_ancestor_omits_count(self) -> None:
        main_sha = self.commit_file("extra.txt", "x\n", "on main")
        self.git("checkout", "-b", "side", "v0.8.0")
        self.commit_file("side.txt", "s\n", "on side")
        self.git("tag", "-d", "v0.8.0")
        self.git("tag", "v0.8.0")
        self.git("checkout", "main")
        self.assertEqual(self.stamp(), f"0.8.0+g{self.sha7(main_sha)}")

    def test_missing_tag_omits_count(self) -> None:
        self.git("tag", "-d", "v0.8.0")
        self.assertEqual(self.stamp(), f"0.8.0+g{self.sha7(self.tag_sha)}")

    def test_no_git_is_unstamped(self) -> None:
        plain = self.tmp / "plain"
        plain.mkdir()
        self.write_cargo("0.8.0", cwd=plain)
        self.assertEqual(self.stamp(cwd=plain), "0.8.0+unstamped")

    def test_git_repo_without_commit_is_unstamped(self) -> None:
        empty = self.tmp / "empty"
        empty.mkdir()
        self.git("init", "-b", "main", cwd=empty)
        self.write_cargo("0.8.0", cwd=empty)
        self.assertEqual(self.stamp(cwd=empty), "0.8.0+unstamped")

    def test_nested_copy_inside_another_checkout_is_unstamped(self) -> None:
        outer = self.tmp / "outer"
        outer.mkdir()
        self.git("init", "-b", "main", cwd=outer)
        (outer / "root.txt").write_text("outer\n", encoding="utf-8")
        self.git("add", "root.txt", cwd=outer)
        self.git("commit", "-m", "outer", cwd=outer)
        nested = outer / "vendor" / "bob"
        nested.mkdir(parents=True)
        self.write_cargo("0.8.0", cwd=nested)
        self.assertEqual(self.stamp(cwd=nested), "0.8.0+unstamped")

    def test_linked_worktree_matches_the_checked_out_commit(self) -> None:
        sha = self.commit_file("extra.txt", "x\n", "past tag")
        wt = self.tmp / "wt"
        self.git("worktree", "add", str(wt), sha)
        expected = f"0.8.0+1.g{self.sha7(sha)}"
        self.assertEqual(self.stamp(), expected)
        self.assertEqual(self.stamp(cwd=wt), expected)

    def test_linked_worktree_has_its_own_dirtiness(self) -> None:
        sha = self.commit_file("extra.txt", "x\n", "past tag")
        wt = self.tmp / "wt"
        self.git("worktree", "add", str(wt), sha)
        (self.repo / "src" / "dirty.rs").write_text("x\n", encoding="utf-8")
        self.assertEqual(self.stamp(), f"0.8.0+1.g{self.sha7(sha)}.dirty")
        self.assertEqual(self.stamp(cwd=wt), f"0.8.0+1.g{self.sha7(sha)}")

    def test_shallow_repository_omits_nonzero_count(self) -> None:
        sha = self.tag_sha
        for i in range(3):
            sha = self.commit_file("n.txt", f"{i}\n", f"c{i}")
        (self.repo / ".git" / "shallow").write_text(
            f"{self.tag_sha}\n", encoding="utf-8"
        )
        self.assertEqual(self.git("rev-parse", "--is-shallow-repository"), "true")
        counted = self.git("rev-list", "--count", "v0.8.0..HEAD")
        self.assertNotEqual(counted, "0")
        self.assertEqual(self.stamp(), f"0.8.0+g{self.sha7(sha)}")

    def test_always_exits_zero(self) -> None:
        proc = self.run_script()
        self.assertEqual(proc.returncode, 0)


if __name__ == "__main__":
    unittest.main()
