#!/usr/bin/env python3
"""Tests for the CI lane split."""

from __future__ import annotations

import contextlib
import io
import re
import sys
from pathlib import Path
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import lanes
from lanes import Target
from resources import Result


WORKFLOWS = lanes.ROOT / ".github" / "workflows"


def package(name: str, *targets: tuple[str, str, bool, bool]) -> dict:
    return {
        "name": name,
        "targets": [
            {"kind": [kind], "name": target, "test": test, "doctest": doctest}
            for kind, target, test, doctest in targets
        ],
    }


SMALL = {
    "packages": [
        package(
            lanes.MAIN,
            ("lib", "bob_cli", True, True),
            ("bin", "bob", True, False),
            ("test", "cli", True, False),
            ("test", "agents", True, False),
            ("custom-build", "build-script-build", False, False),
        ),
        package(lanes.ASSETS, ("lib", "bob_obsidian_assets", True, True)),
    ]
}


class CoverageTests(unittest.TestCase):
    def setUp(self) -> None:
        self.targets = lanes.inventory(SMALL)
        self.groups = lanes.selections(self.targets)

    def errors(self, targets=None, groups=None, split=None) -> list[str]:
        return lanes.coverage_errors(
            targets or self.targets, groups or self.groups, split or lanes.LANES
        )

    def test_this_workspace_is_covered_once_per_platform(self) -> None:
        targets = lanes.inventory(lanes.load_metadata())
        self.assertEqual(self.errors(targets, lanes.selections(targets)), [])
        tests = lanes.ROOT / "tests"
        files = {path.stem for path in tests.glob("*.rs")}
        files |= {path.parent.name for path in tests.glob("*/main.rs")}
        self.assertEqual(
            {target.name for target in targets if target.kind == "test"}, files
        )

    def test_inventory_lists_doctests_and_skips_build_scripts(self) -> None:
        self.assertEqual(
            self.targets,
            [
                Target(lanes.MAIN, "lib", "bob_cli"),
                Target(lanes.MAIN, "doc", "bob_cli"),
                Target(lanes.MAIN, "bin", "bob"),
                Target(lanes.MAIN, "test", "cli"),
                Target(lanes.MAIN, "test", "agents"),
                Target(lanes.ASSETS, "lib", "bob_obsidian_assets"),
                Target(lanes.ASSETS, "doc", "bob_obsidian_assets"),
            ],
        )

    def test_a_new_integration_test_joins_the_integration_group(self) -> None:
        targets = [*self.targets, Target(lanes.MAIN, "test", "brand_new")]
        groups = lanes.selections(targets)
        self.assertIn("brand_new", groups["integration"])
        self.assertEqual(self.errors(targets, groups), [])

    def test_uncovered_targets_are_errors(self) -> None:
        for target in (
            Target("new-package", "lib", "new_package"),
            Target(lanes.MAIN, "example", "demo"),
            Target(lanes.MAIN, "bench", "speed"),
        ):
            with self.subTest(target=target):
                found = self.errors([*self.targets, target])
                self.assertEqual(len(found), len(lanes.LANES), found)
                self.assertTrue(all("runs in 0 groups" in error for error in found))

    def test_a_target_in_two_lanes_is_an_error(self) -> None:
        split = {"linux": {**lanes.LANES["linux"], "extra": ("cli",)}}
        self.assertEqual(
            self.errors(split=split),
            ["linux: bob-obsidian test cli runs in 2 groups, expected 1"],
        )

    def test_unknown_cargo_arguments_are_refused(self) -> None:
        with self.assertRaises(ValueError):
            lanes.selected(["--package", lanes.MAIN, "--tests"], self.targets)

    def test_no_cargo_call_builds_both_forms_of_the_library(self) -> None:
        for name, arguments in self.groups.items():
            if arguments[1] != lanes.MAIN:
                continue
            for _, command in lanes.phases(name, arguments):
                # Anything besides --lib alone also needs the plain library.
                with self.subTest(command=command):
                    self.assertNotIn("--workspace", command)
                    self.assertNotIn("--tests", command)
                    if "--lib" in command:
                        extra = {"--bins", "--test", "--doc", "--bin"}
                        self.assertFalse(extra & set(command))


class WorkflowTests(unittest.TestCase):
    def test_every_lane_has_a_job_on_its_platform(self) -> None:
        for platform, file in (("linux", "ci.yml"), ("macos", "macos.yml")):
            with self.subTest(platform=platform):
                text = (WORKFLOWS / file).read_text(encoding="utf-8")
                matrix = re.findall(r"^\s+lane: \[(.+)\]$", text, re.MULTILINE)
                self.assertEqual(len(matrix), 1)
                self.assertEqual(matrix[0].split(", "), list(lanes.LANES[platform]))
                runs = re.findall(r"lanes\.py run (\S+) (\$\{\{ .+? \}\})", text)
                self.assertEqual(runs, [(platform, "${{ matrix.lane }}")])


class RunTests(unittest.TestCase):
    def run_lane(self, codes: dict[str, int], limit=None, seconds: float = 0):
        """Run a pretend lane; returns its exit code, the steps run and stderr."""
        clock = [0.0]
        ran = []

        def watch(command, label, left):
            ran.append(label)
            clock[0] += seconds
            return Result(label, codes.get(label, 0), seconds)

        groups = [(name, ["--package", name]) for name in ("cli", "doc", "assets")]
        errors = io.StringIO()
        with (
            mock.patch.object(lanes, "watch", watch),
            mock.patch.object(lanes.time, "monotonic", lambda: clock[0]),
            contextlib.redirect_stdout(io.StringIO()),
            contextlib.redirect_stderr(errors),
        ):
            code = lanes.run_lane(groups, limit)
        return code, ran, errors.getvalue()

    def test_all_groups_pass(self) -> None:
        code, ran, errors = self.run_lane({})
        self.assertEqual(
            ran,
            ["cli: build", "cli: test", "doc: test", "assets: build", "assets: test"],
        )
        self.assertEqual((code, errors), (0, ""))

    def test_later_groups_run_after_a_failure(self) -> None:
        code, ran, errors = self.run_lane({"cli: build": 101, "doc: test": -9})
        self.assertEqual(
            ran, ["cli: build", "doc: test", "assets: build", "assets: test"]
        )
        self.assertEqual(code, 1)
        self.assertIn("FAILED cli: build (exit 101)", errors)
        self.assertIn("FAILED doc: test (exit 137)", errors)

    def test_groups_left_out_by_the_time_limit_fail_the_lane(self) -> None:
        code, ran, errors = self.run_lane({}, limit=25, seconds=10)
        self.assertEqual(ran, ["cli: build", "cli: test", "doc: test"])
        self.assertEqual(code, 1)
        self.assertIn("assets: build (not run", errors)

    def test_the_unit_group_builds_bob_before_its_tests(self) -> None:
        labels = [label for label, _ in lanes.phases("unit", ["--lib"])]
        self.assertEqual(labels, ["unit: build bob", "unit: build", "unit: test"])


if __name__ == "__main__":
    unittest.main()
