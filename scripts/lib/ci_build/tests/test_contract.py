from __future__ import annotations

import ast
import hashlib
import re
import unittest
from pathlib import Path

from ci_build.contract import (
    BINARIES,
    BUILD_INPUTS,
    RELEASE_TAG,
    Build,
    InvalidRelease,
    asset_name,
    choose,
    parse_builds,
)
from ci_build.gitrepo import compile_reason
from ci_build.tests.support import REPO_ROOT, CheckoutCase
from install_ui.tests.test_portability import FORBIDDEN, _bash_code_line

PACKAGE = Path(__file__).resolve().parents[1]
NOT_COMPILED = {"README.md", "CHANGELOG.md", "LICENSE*"}


def build(sha: str) -> Build:
    return Build(sha, asset_name(sha), 1, "", "", 1)


def asset(sha: str, **fields: object) -> dict:
    return {"id": 1, "name": asset_name(sha), "state": "uploaded", "size": 1, **fields}


class RepositoryContractTests(unittest.TestCase):
    """The real Cargo.toml, workflow, and scripts agree with the package."""

    @classmethod
    def setUpClass(cls) -> None:
        cls.cargo = (REPO_ROOT / "Cargo.toml").read_text(encoding="utf-8")
        path = REPO_ROOT / ".github" / "workflows" / "mac-build.yml"
        cls.workflow = path.read_text(encoding="utf-8")

    def test_build_inputs_cover_every_packaged_file(self) -> None:
        include = re.search(r"^include = \[(.*?)^\]", self.cargo, re.S | re.M)
        assert include is not None
        entries = re.findall(r'^\s*"/([^"]+)"', include.group(1), re.M)
        self.assertIn("scripts/lib/bob_shell.sh", entries)
        for entry in entries:
            if entry in NOT_COMPILED:
                continue
            path = entry[: -len("/**")] if entry.endswith("/**") else entry
            self.assertIn(path, BUILD_INPUTS)

    def test_build_inputs_exist(self) -> None:
        for path in BUILD_INPUTS:
            self.assertTrue((REPO_ROOT / path).exists(), path)

    def test_binaries_match_cargo(self) -> None:
        bins = re.findall(r'^\[\[bin\]\]\nname = "([^"]+)"', self.cargo, re.M)
        self.assertEqual(sorted(BINARIES), sorted(bins))

    def test_workflow_triggers_and_gates(self) -> None:
        self.assertIn("workflows: [Release]", self.workflow)
        self.assertIn("types: [completed]", self.workflow)
        self.assertEqual(self.workflow.count("branches: [master]"), 2)
        self.assertIn("group: mac-build", self.workflow)
        self.assertIn("cancel-in-progress: false", self.workflow)
        jobs = self.workflow.split("\njobs:\n", 1)[1]
        self.assertEqual(jobs.count("runs-on:"), 4)
        self.assertEqual(jobs.count("github.ref == 'refs/heads/master'"), 4)
        self.assertEqual(self.workflow.count("contents: write"), 1)

    def test_workflow_retries_only_after_the_build(self) -> None:
        self.assertIn("\n    name: build\n", self.workflow)
        retry = self.workflow.split("\n  retry:\n", 1)[1]
        self.assertIn("needs: [build]", retry)
        self.assertIn("!cancelled()", retry)
        self.assertEqual(self.workflow.count("actions: write"), 1)
        self.assertIn("actions: write", retry)

    def test_workflow_pins_every_action(self) -> None:
        uses = re.findall(r"uses: (\S+)", self.workflow)
        self.assertTrue(uses)
        for action in uses:
            self.assertRegex(action, r"@[0-9a-f]{40}$")


class PortabilityTests(unittest.TestCase):
    def test_python_39_syntax(self) -> None:
        for path in sorted(PACKAGE.rglob("*.py")):
            source = path.read_text(encoding="utf-8")
            ast.parse(source, filename=str(path), feature_version=(3, 9))
            self.assertTrue(
                source.startswith("from __future__ import annotations\n"), path
            )

    def test_bash_32(self) -> None:
        loader = (REPO_ROOT / "scripts/lib/ci_build.sh").read_text(encoding="utf-8")
        justfile = (REPO_ROOT / "justfile").read_text(encoding="utf-8")
        recipe = justfile.split("\ninstall *shells:\n", 1)[1].split("\n[", 1)[0]
        self.assertIn("ci_build install", recipe)
        for text in (loader, recipe):
            for line in text.splitlines():
                for pattern, label in FORBIDDEN:
                    self.assertIsNone(pattern.search(_bash_code_line(line)), label)


class ParseTests(unittest.TestCase):
    SHA = "a" * 40

    def parse(self, *assets: object) -> list[Build]:
        return parse_builds({"tag_name": RELEASE_TAG, "assets": list(assets)})

    def test_reads_uploaded_builds_only(self) -> None:
        other = {"name": "notes.txt", "state": "uploaded", "size": 1}
        builds = self.parse(
            asset(self.SHA, digest="sha256:x"), asset("b" * 40, state="starter"), other
        )
        self.assertEqual([b.sha for b in builds], [self.SHA])
        self.assertEqual(builds[0].digest, "sha256:x")

    def test_rejects_unusable_payloads(self) -> None:
        for payload in (
            None,
            [],
            {"message": "Bad credentials"},
            {"tag_name": "v0.10.0", "assets": []},
            {"tag_name": RELEASE_TAG},
            {"tag_name": RELEASE_TAG, "assets": ["x"]},
            {"tag_name": RELEASE_TAG, "assets": [asset(self.SHA, size=None)]},
        ):
            with self.subTest(payload=payload), self.assertRaises(InvalidRelease):
                parse_builds(payload)


class ChooseTests(CheckoutCase):
    def pick(self, target: str, *shas: str):
        choice = choose(self.repo, [build(sha) for sha in shas], target)
        return choice and (choice.build.sha, choice.missing, choice.same_inputs)

    def test_exact_build(self) -> None:
        head = self.code("two")
        self.assertEqual(self.pick(head, self.first, head), (head, 0, True))

    def test_newest_ancestor_when_code_changed(self) -> None:
        second = self.code("two")
        self.code("three")
        head = self.docs("later")
        self.assertEqual(self.pick(head, self.first, second), (second, 2, False))

    def test_equal_inputs_beat_a_closer_commit(self) -> None:
        self.code("two")
        self.code("one")  # back to the first commit's code
        middle = self.git("rev-parse", "HEAD~1")
        head = self.docs("later")
        self.assertEqual(self.pick(head, self.first, middle), (self.first, 3, True))

    def test_docs_only_commits_keep_the_build(self) -> None:
        self.docs("a")
        head = self.docs("b")
        self.assertEqual(self.pick(head, self.first), (self.first, 2, True))

    def test_descendants_and_strangers_are_not_eligible(self) -> None:
        later = self.code("two")
        self.assertIsNone(self.pick(self.first, later, "f" * 40))

    def test_merge_back_keeps_the_mainline_build(self) -> None:
        raced = self.code("raced")
        self.git("checkout", "-b", "bump", self.first)
        bump = self.commit("chore(release): v0.10.1", {"Cargo.lock": "bump\n"}, push=False)
        self.git("checkout", "master")
        self.git("merge", "--no-ff", "-m", "chore(release): v0.10.1", "bump")
        head = self.git("rev-parse", "HEAD")
        self.assertEqual(self.pick(head, self.first, raced), (raced, 2, False))
        self.assertEqual(self.pick(head, raced, head), (head, 0, True))
        self.assertEqual(self.pick(head, bump)[0], bump)


class VersionTests(CheckoutCase):
    def test_stamps_resolve_to_their_commit(self) -> None:
        self.git("tag", "v0.10.0", self.first)
        head = self.code("two")
        short = head[:7]
        for version, expected in (
            ("0.10.0", self.first),
            (f"0.10.0+1.g{short}", head),
            (f"0.10.0+g{short}", head),
            ("0.9.9", None),
            (f"0.10.0+1.g{short}.dirty", None),
            ("0.10.0+unstamped", None),
            ("0.10.0+1.g0000000", None),
            ("nonsense", None),
        ):
            with self.subTest(version=version):
                self.assertEqual(self.repo.resolve_version(version), expected)

    def test_a_prefix_shared_by_two_commits_proves_nothing(self) -> None:
        tree = self.git("rev-parse", "HEAD^{tree}")
        seen: dict[str, str] = {}
        number = 0
        while True:
            body = (
                f"tree {tree}\nauthor t <t@t> 0 +0000\n"
                f"committer t <t@t> 0 +0000\n\n{number}\n"
            )
            raw = f"commit {len(body)}\0{body}".encode()
            prefix = hashlib.sha1(raw).hexdigest()[:7]
            if prefix in seen:
                break
            seen[prefix] = body
            number += 1
        for text in (seen[prefix], body):
            self.git("hash-object", "-t", "commit", "-w", "--stdin", stdin=text)
        self.assertIsNone(self.repo.resolve_version(f"0.10.0+3.g{prefix}"))


class CompileReasonTests(CheckoutCase):
    def test_clean_and_unrelated_changes_use_ci(self) -> None:
        self.assertEqual(compile_reason(self.repo), "")
        self.write({"README.md": "edited\n", "notes.txt": "new\n"})
        self.assertEqual(compile_reason(self.repo), "")
        self.commit("docs: local", {"README.md": "local\n"}, push=False)
        self.assertEqual(compile_reason(self.repo), "")

    def test_local_inputs_compile(self) -> None:
        self.write({"src/new.rs": "untracked\n"})
        self.assertIn("local changes", compile_reason(self.repo))
        self.git("add", "-A")
        self.assertIn("local changes", compile_reason(self.repo))
        self.commit("feat: local", {}, push=False)
        self.assertIn("1 commit that changes bob is not", compile_reason(self.repo))

    def test_missing_origin_master_compiles(self) -> None:
        self.git("update-ref", "-d", "refs/remotes/origin/master")
        self.assertIn("no origin/master", compile_reason(self.repo))


if __name__ == "__main__":
    unittest.main()
