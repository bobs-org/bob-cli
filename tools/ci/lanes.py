#!/usr/bin/env python3
"""Split the Rust test suite into CI lanes that never overlap the big compiles.

`bob_cli` is one crate of over a million lines. Compiling it takes about 8 GB as
the library and 11 GB as the library's own test build, and one
`cargo test --workspace` can run both at the same time. Each lane here runs its
groups one after another, and no single cargo call builds both forms.

`check` proves from `cargo metadata` that every test target is in exactly one
lane per platform. A new `tests/*.rs` file joins the integration group by
itself. `run` checks that too before it starts.
"""

from __future__ import annotations

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import time
from typing import Any, NamedTuple

from resources import Result, duration, exit_code, say, watch


ROOT = Path(__file__).resolve().parents[2]
MAIN = "bob-obsidian"
ASSETS = "bob-obsidian-assets"
# Its 5,300 tests take longer than every other integration target together.
CLI = "cli"

# Groups run in this order. macOS has two lanes because the account shares five
# macOS runners.
LANES = {
    "linux": {
        "unit": ("unit",),
        "cli": ("cli",),
        "integration": ("integration", "doc", "assets"),
    },
    "macos": {
        "unit": ("unit",),
        "integration": ("cli", "integration", "doc", "assets"),
    },
}


class Target(NamedTuple):
    package: str
    kind: str
    name: str


def load_metadata() -> dict[str, Any]:
    result = subprocess.run(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
        check=True,
        stdout=subprocess.PIPE,
        text=True,
    )
    return json.loads(result.stdout)


def inventory(metadata: dict[str, Any]) -> list[Target]:
    """Everything a plain `cargo test --workspace` runs."""
    targets = []
    for package in metadata["packages"]:
        for target in package["targets"]:
            kind = target["kind"][0]
            if target["test"]:
                # rlib, proc-macro and friends are all selected by --lib.
                kind = kind if kind in ("bin", "test", "example", "bench") else "lib"
                targets.append(Target(package["name"], kind, target["name"]))
            if target["doctest"]:
                targets.append(Target(package["name"], "doc", target["name"]))
    return targets


def selections(targets: list[Target]) -> dict[str, list[str]]:
    """The `cargo test` arguments that select each group."""
    rest = sorted(
        target.name
        for target in targets
        if target.package == MAIN and target.kind == "test" and target.name != CLI
    )
    main = ["--package", MAIN]
    # Not `--tests`: that would select the library's test build as well.
    integration = [*main, "--bins"]
    for name in rest:
        integration += ["--test", name]
    return {
        "unit": [*main, "--lib"],
        "cli": [*main, "--test", CLI],
        "integration": integration,
        "doc": [*main, "--doc"],
        "assets": ["--package", ASSETS],
    }


def selected(arguments: list[str], targets: list[Target]) -> list[Target]:
    """The targets cargo runs for `arguments`; unknown arguments are an error."""
    package = None
    chosen: list[tuple[str, str | None]] = []
    rest = iter(arguments)
    for argument in rest:
        if argument == "--package":
            package = next(rest)
        elif argument == "--test":
            chosen.append(("test", next(rest)))
        elif argument in ("--lib", "--bins", "--doc"):
            chosen.append((argument.removeprefix("--").removesuffix("s"), None))
        else:
            raise ValueError(f"cannot tell what {argument!r} selects")
    found = []
    for target in targets:
        if target.package != package:
            continue
        if not chosen:
            # No target flags: cargo skips only benches, which need --benches.
            times = int(target.kind != "bench")
        else:
            times = sum(
                target.kind == kind and name in (None, target.name)
                for kind, name in chosen
            )
        found += [target] * times
    return found


def coverage_errors(
    targets: list[Target],
    groups: dict[str, list[str]],
    lanes: dict[str, dict[str, tuple[str, ...]]],
) -> list[str]:
    errors = []
    for platform, platform_lanes in lanes.items():
        runs = Counter(
            target
            for names in platform_lanes.values()
            for name in names
            for target in selected(groups[name], targets)
        )
        for target in targets:
            if runs[target] != 1:
                errors.append(
                    f"{platform}: {target.package} {target.kind} {target.name} "
                    f"runs in {runs[target]} groups, expected 1"
                )
    return errors


def phases(group: str, arguments: list[str]) -> list[tuple[str, list[str]]]:
    """One group's commands. Building apart from running gives each its own time."""
    test = ["cargo", "test", "--locked", "--no-fail-fast", *arguments]
    commands = [(f"{group}: test", test)]
    if group != "doc":  # cargo builds doctests only as it runs them
        commands.insert(0, (f"{group}: build", [*test, "--no-run"]))
    if group == "unit":
        # `native::ref_jobs::kick` runs this same build from inside a test.
        # Doing it first keeps an 8 GB compile from sharing the runner with the
        # rest of the tests.
        bob = ["cargo", "build", "--locked", "--package", MAIN, "--bin", "bob"]
        commands.insert(0, (f"{group}: build bob", bob))
    return commands


def run_lane(
    groups: list[tuple[str, list[str]]], limit: float | None = None
) -> int:
    """Run every group, even after a failure, until `limit` seconds pass."""
    began = time.monotonic()
    results: list[Result] = []
    failed = []
    for group, arguments in groups:
        for label, command in phases(group, arguments):
            left = None if limit is None else limit - (time.monotonic() - began)
            if left is not None and left <= 0:
                failed.append(f"{label} (not run: the lane's time limit passed)")
                break
            result = watch(command, label, left)
            results.append(result)
            if result.code != 0:
                failed.append(f"{label} (exit {exit_code(result.code)})")
                break
    say("lane finished in " + duration(time.monotonic() - began))
    for result in results:
        say(f"  {duration(result.seconds):>7}  {result.label}")
    for failure in failed:
        print(f"FAILED {failure}", file=sys.stderr, flush=True)
    return 1 if failed else 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    actions.add_parser("check", help="verify that each target is in one lane")
    run = actions.add_parser("run", help="run one lane's tests")
    run.add_argument("platform", choices=sorted(LANES))
    run.add_argument("lane")
    run.add_argument("--limit", type=float, help="minutes before it is stopped")
    args = parser.parse_args(argv)
    os.chdir(ROOT)

    targets = inventory(load_metadata())
    groups = selections(targets)
    errors = coverage_errors(targets, groups, LANES)
    for error in errors:
        print(f"ERROR: {error}", file=sys.stderr)
    if errors:
        return 1
    if args.action == "check":
        print(f"{len(targets)} test targets, each in one lane per platform")
        return 0
    lanes = LANES[args.platform]
    if args.lane not in lanes:
        parser.error(f"{args.platform} lanes: {', '.join(lanes)}")
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(128 + signal.SIGTERM))
    limit = None if args.limit is None else args.limit * 60
    return run_lane([(name, groups[name]) for name in lanes[args.lane]], limit)


if __name__ == "__main__":
    raise SystemExit(main())
