#!/usr/bin/env python3
"""Offline behavior tests for macos-ci-check; never invoke the live gate."""

from __future__ import annotations

import contextlib
import hashlib
import importlib.machinery
import importlib.util
import io
import json
import os
from pathlib import Path
import random
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from typing import Any, Callable
import unittest
from unittest import mock


HERE = Path(__file__).resolve().parent
SCRIPT_SRC = HERE / "macos-ci-check"
LOADER = importlib.machinery.SourceFileLoader("macos_ci_check", str(SCRIPT_SRC))
SPEC = importlib.util.spec_from_loader("macos_ci_check", LOADER)
GATE = importlib.util.module_from_spec(SPEC)
LOADER.exec_module(GATE)

if HERE.name == "Scripts":
    REPO = "bobs-org/bob-mac-capture"
    REL_SCRIPT = Path("Scripts/macos-ci-check")
else:
    REPO = "bobs-org/bob-cli"
    REL_SCRIPT = Path("scripts/dev/macos-ci-check")

# The checked-in gate file changes with the workflows; these tests supply their own.
FAILURE_KIND = GATE.REPOS[REPO]["failure_kind"]
JOB = "macOS tests"
STEPS = ("Lint", "Build", "Test", "Bundle")
GATE_JSON = {
    "workflows": [
        {
            "path": ".github/workflows/ci.yml",
            "jobs": [{"name": JOB, "steps": list(STEPS)}],
        }
    ]
}
NEED = GATE.parse_gate(json.dumps(GATE_JSON))[0]
ORIGIN = f"https://github.com/{REPO}.git"
HEAD = "a" * 40
SNAP = "b" * 40
TREE = "c" * 40
RUN_ID = "40485333363"

GIT_STUB = r'''
import json, os, pathlib, sys, time
root = pathlib.Path(os.environ["TEST_ROOT"])
args = sys.argv[1:]
cwd = None
if args[:1] == ["-C"]:
    cwd = args[1]
    args = args[2:]
with (root / "git.log").open("a") as log:
    log.write(json.dumps({"cwd": cwd, "args": args, "index": os.environ.get("GIT_INDEX_FILE")}) + "\n")
mode = os.environ.get("GIT_MODE", "")
state_path = root / "git-state.json"
state = json.loads(state_path.read_text()) if state_path.exists() else {}
forbidden = {"checkout", "switch", "stash", "reset", "update-ref", "branch", "commit"}
if args and args[0] in forbidden:
    sys.stderr.write("forbidden git command " + args[0])
    sys.exit(99)
if mode == "stall" or (mode == "stall-push" and args[:1] == ["push"] and not any(a.startswith(":") for a in args)):
    time.sleep(float(os.environ.get("STALL_SECONDS", "8")))
if args[:2] == ["rev-parse", "--show-toplevel"]:
    print(os.environ["GATE_ROOT"])
elif args[:1] == ["show"] and args[-1].endswith(":.github/ci-gate.json"):
    print(os.environ["GATE_JSON"])
elif args[:1] == ["rev-parse"] and "HEAD" in args and "MERGE_HEAD" not in args:
    print(os.environ.get("HEAD_SHA", "a" * 40))
elif "MERGE_HEAD" in args:
    sys.exit(0 if mode == "merge" else 1)
elif args[:1] == ["config"] and "--get-all" in args:
    key = args[-1]
    if key == "remote.origin.pushurl":
        sys.exit(1)
    if key == "remote.origin.url":
        print(os.environ.get("ORIGIN_URL", ""), end="" if str(os.environ.get("ORIGIN_URL", "")).endswith("\n") else "\n")
        sys.exit(0)
    sys.exit(1)
elif args[:1] == ["status"]:
    print(os.environ.get("GIT_STATUS", ""), end="" if os.environ.get("GIT_STATUS", "").endswith("\n") or not os.environ.get("GIT_STATUS") else "\n")
elif args[:1] == ["read-tree"]:
    pathlib.Path(os.environ["GIT_INDEX_FILE"]).write_text("index")
elif args[:1] == ["add"]:
    pass
elif args[:1] == ["write-tree"]:
    print(os.environ.get("TREE_SHA", "c" * 40))
elif args[:1] == ["commit-tree"]:
    print(os.environ.get("SNAP_SHA", "b" * 40))
elif args[:1] == ["push"]:
    dests = [a for a in args if ":" in a and not a.startswith("--")]
    if any(d.endswith("master") or d.endswith("refs/heads/master") for d in dests if not d.startswith(":")):
        sys.stderr.write("refusing master push")
        sys.exit(99)
    deleting = any(a.startswith(":") or a.startswith("refs/heads/") and False for a in args)
    deleting = any(a.startswith(":") for a in args)
    if deleting:
        state["delete_attempts"] = state.get("delete_attempts", 0) + 1
        state_path.write_text(json.dumps(state))
        if mode == "delete-fail":
            sys.stderr.write("failed to delete ref")
            sys.exit(1)
        if mode == "delete-retry" and state["delete_attempts"] == 1:
            sys.stderr.write("HTTP 502 temporary")
            sys.exit(1)
        state["deleted"] = True
        state_path.write_text(json.dumps(state))
        sys.exit(0)
    if mode == "push-fail":
        sys.stderr.write("unable to push")
        sys.exit(1)
    (root / "pushed.json").write_text(json.dumps(args))
    sys.exit(0)
elif args[:1] == ["ls-remote"]:
    if mode == "ls-remote-fail":
        sys.stderr.write("could not read remote")
        sys.exit(128)
    if mode == "delete-absent" or state.get("deleted"):
        sys.exit(0)
    sha = "d" * 40 if mode == "delete-other-sha" else os.environ.get("SNAP_SHA", "b" * 40)
    print(sha + "\t" + args[-1])
else:
    sys.stderr.write("unhandled git " + " ".join(args))
    sys.exit(99)
'''

GH_STUB = r'''
import json, os, pathlib, subprocess, sys, time
root = pathlib.Path(os.environ["TEST_ROOT"])
args = sys.argv[1:]
with (root / "gh.log").open("a") as log:
    log.write(json.dumps(args) + "\n")
mode = os.environ.get("GH_MODE", "success")
state_path = root / "gh-state.json"
state = json.loads(state_path.read_text()) if state_path.exists() else {}
params = dict(
    args[index + 1].split("=", 1) for index, arg in enumerate(args) if arg == "-f"
)
endpoint = args[args.index("--method") + 2] if "--method" in args else ""
# Only discovery names a branch; the green-tree lookup lists every run.
discovering = endpoint.endswith("/runs") and "branch" in params
if mode == "stall" and discovering and not state.get("stalled"):
    state["stalled"] = True
    state_path.write_text(json.dumps(state))
    time.sleep(float(os.environ.get("STALL_SECONDS", "8")))
repo = os.environ["GATE_REPO"]
if endpoint == "repos/" + repo:
    if mode == "auth":
        sys.stderr.write("authentication required\n")
        sys.exit(4)
    print("HTTP/2.0 200 OK\r\n\r\n{}")
    sys.exit(0)

profile_job = os.environ["GATE_JOB"]
required = json.loads(os.environ["GATE_REQUIRED"])
sha = os.environ.get("SNAP_SHA", "b" * 40)
branch_prefix = "ci/precommit/"

def emit_json(value):
    text = value if isinstance(value, str) else json.dumps(value)
    if os.environ.get("GH_COLOR_JSON") == "1":
        text = "".join(
            ("\x1b[1;37m" + ch + "\x1b[m") if ch in "[]{}" else ch for ch in text
        )
    print("HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n\r\n" + text)

if discovering:
    state["branch"] = params["branch"]
    if os.environ.get("GATE_BARE"):
        state["sha"] = subprocess.run(
            ["git", "--git-dir", os.environ["GATE_BARE"], "rev-parse",
             "refs/heads/" + params["branch"]],
            check=True, capture_output=True, text=True,
        ).stdout.strip()
if state.get("sha"):
    sha = state["sha"]
state_path.write_text(json.dumps(state))

def step(name, conclusion="success", status="completed"):
    return {"name": name, "conclusion": conclusion, "status": status, "number": 1}

def required_steps(conclusion_map=None, extra=None):
    conclusion_map = conclusion_map or {}
    steps = [step("Set up job")]
    for name in required:
        steps.append(step(name, conclusion_map.get(name, "success")))
    steps.extend(extra or [])
    steps.append(step("Complete job"))
    return steps

def macos_job(conclusion="success", steps=None, status="completed"):
    return {
        "name": profile_job,
        "conclusion": conclusion,
        "status": status,
        "databaseId": 11,
        "steps": steps if steps is not None else required_steps(),
    }

def run_payload(head_sha=None, head_branch=None, event="push", status="completed",
                conclusion="success", jobs=None):
    return {
        "databaseId": int(os.environ.get("RUN_ID", "40485333363")),
        "headSha": head_sha or sha,
        "headBranch": head_branch or state.get("branch", ""),
        "event": event,
        "status": status,
        "conclusion": conclusion,
        "url": "https://github.com/" + repo + "/actions/runs/" + os.environ.get("RUN_ID", "40485333363"),
        "name": "CI",
        "workflowName": "CI",
        "jobs": jobs if jobs is not None else [
            {"name": "lint", "conclusion": "success", "status": "completed", "steps": []},
            macos_job(),
        ],
    }

def listed(payload):
    return {
        "id": payload["databaseId"],
        "path": ".github/workflows/ci.yml",
        "head_sha": payload["headSha"],
        "head_branch": payload["headBranch"],
        "event": payload["event"],
        "status": payload["status"],
        "conclusion": payload["conclusion"],
        "html_url": payload["url"],
    }

def renamed(record, **names):
    return {new: record.get(old) for new, old in names.items()}

def rest_run(payload):
    return renamed(
        payload, id="databaseId", head_sha="headSha", head_branch="headBranch",
        event="event", status="status", conclusion="conclusion", html_url="url",
    )

def rest_jobs(payload):
    return {"jobs": [
        renamed(job, id="databaseId", name="name", status="status",
                conclusion="conclusion", steps="steps")
        for job in payload["jobs"]
    ]}

if endpoint.endswith("/runs"):
    if discovering and "/workflows/" in endpoint:
        state["list_count"] = state.get("list_count", 0) + 1
        state_path.write_text(json.dumps(state))
    branch = params.get("branch", "")
    if mode == "malformed":
        print("{not json")
        sys.exit(0)
    if mode == "api-error":
        sys.stderr.write("HTTP 502 Bad Gateway")
        sys.exit(1)
    if mode == "empty" or not discovering:
        emit_json({"workflow_runs": []})
        sys.exit(0)
    if mode == "delayed" and state["list_count"] < int(os.environ.get("DELAY_COUNT", "3")):
        emit_json({"workflow_runs": []})
        sys.exit(0)
    wrong = run_payload(head_sha="f" * 40, head_branch="master", event="pull_request")
    right = run_payload(head_branch=branch)
    if mode == "wrong-identity":
        found = [wrong]
    elif mode == "mixed-identity":
        found = [wrong, right]
    else:
        found = [right]
    emit_json({"workflow_runs": [listed(run) for run in found]})
    sys.exit(0)

if args[:2] == ["run", "view"] or "/actions/runs/" in endpoint:
    branch = state["branch"]
    wants_jobs = endpoint.endswith("/jobs")
    if "--log-failed" in args:
        if mode == "log-unavailable":
            sys.stderr.write("HTTP 500")
            sys.exit(1)
        if mode == "fail-rust":
            lines = [
                "^[[1mtest native::foo::bar ... FAILED^[[0m",
                "",
                "failures:",
                "    native::foo::bar",
                "    native::foo::baz",
                "",
            ]
        elif mode == "fail-swift":
            lines = [
                "Test Case '-[BobMacCaptureTests.FooTests testBar]' failed (0.012 seconds).",
                '✘ Test "launch smoke" failed after 1 retry',
                "Test hangWatchdog() failed",
            ]
        elif mode == "fail-lint-skip":
            lines = ["error: cannot compile sample.swift"]
        else:
            lines = ["test example ... FAILED"]
        # The prefix real gh puts on every line, with a byte-order mark on the first.
        for index, line in enumerate(lines):
            mark = "\ufeff" if index == 0 else ""
            print(f"test (macos-latest)\tRun tests\t{mark}2026-12-22T03:29:01.3050690Z {line}")
        sys.exit(0)
    if mode in ("queued", "stall"):
        payload = run_payload(head_branch=branch, status="in_progress", conclusion="", jobs=[
            macos_job(conclusion="", status="in_progress", steps=[step("Set up job", "", "in_progress")]),
        ])
    elif mode in ("job-lag", "job-stuck"):
        state["view_count"] = state.get("view_count", 0) + wants_jobs
        state_path.write_text(json.dumps(state))
        if mode == "job-stuck" or state["view_count"] <= int(os.environ.get("JOB_LAG_COUNT", "2")):
            payload = run_payload(head_branch=branch, jobs=[
                {"name": "lint", "conclusion": "success", "status": "completed", "steps": []},
                macos_job(conclusion="", status="in_progress"),
            ])
        else:
            payload = run_payload(head_branch=branch)
    elif mode == "cancelled":
        payload = run_payload(head_branch=branch, conclusion="cancelled", jobs=[
            macos_job("cancelled", required_steps({name: "cancelled" for name in required})),
        ])
    elif mode == "missing-job":
        payload = run_payload(head_branch=branch, jobs=[
            {"name": "lint", "conclusion": "success", "status": "completed", "steps": []},
        ])
    elif mode == "missing-step":
        steps = [step("Set up job")] + [step(name) for name in required[:-1]]
        payload = run_payload(head_branch=branch, jobs=[macos_job(steps=steps)])
    elif mode == "skip-optional":
        extra = [step("Upload render fixtures", "skipped"), step("Install full-test tools", "skipped")]
        payload = run_payload(head_branch=branch, jobs=[macos_job(steps=required_steps(extra=extra))])
    elif mode == "fail-rust" or mode == "fail-swift":
        failed = "Test"
        cmap = {failed: "failure"}
        later = False
        steps = [step("Set up job")]
        for name in required:
            if name == failed:
                steps.append(step(name, "failure"))
                later = True
            elif later:
                steps.append(step(name, "skipped"))
            else:
                steps.append(step(name))
        payload = run_payload(head_branch=branch, conclusion="failure", jobs=[macos_job("failure", steps)])
    elif mode == "fail-lint-skip":
        first = required[0]
        cmap = {first: "failure"}
        steps = []
        seen = False
        for name in ["Set up job", *required]:
            if name == first:
                steps.append(step(name, "failure"))
                seen = True
            elif seen and name in required:
                steps.append(step(name, "skipped"))
            else:
                steps.append(step(name))
        payload = run_payload(head_branch=branch, conclusion="failure", jobs=[macos_job("failure", steps)])
    elif mode == "fail-other-job":
        payload = run_payload(head_branch=branch, conclusion="failure", jobs=[
            {"name": "lint", "conclusion": "failure", "status": "completed", "steps": [step("Format", "failure")]},
            macos_job(),
        ])
    else:
        payload = run_payload(head_branch=branch)
    emit_json(rest_jobs(payload) if wants_jobs else rest_run(payload))
    sys.exit(0)

if args[:2] == ["run", "cancel"]:
    (root / "cancelled.json").write_text(json.dumps(args))
    sys.exit(0)

sys.stderr.write("unhandled gh " + " ".join(args))
sys.exit(99)
'''


def endpoint_of(args: list[str]) -> str:
    """The API path of one logged gh call, or nothing for another gh command."""
    return args[args.index("--method") + 2] if "--method" in args else ""


def json_lines(path: Path) -> list:
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]


class ParserTests(unittest.TestCase):
    def test_github_urls_and_credential_stripping(self) -> None:
        urls = {
            "https://github.com/bobs-org/bob-cli.git": "bobs-org/bob-cli",
            "git@github.com:bobs-org/bob-mac-capture.git": "bobs-org/bob-mac-capture",
            "ssh://git@github.com/bobs-org/bob-cli": "bobs-org/bob-cli",
            "https://user:token@github.com/bobs-org/bob-cli.git": "bobs-org/bob-cli",
        }
        for url, repo in urls.items():
            self.assertEqual(GATE.github_repo_from_url(url), repo)
            self.assertNotIn("token", GATE.strip_credentials(url))
        self.assertIsNone(GATE.github_repo_from_url("https://github.com/other/repo.git"))
        self.assertIsNone(GATE.github_repo_from_url("https://gitlab.com/bobs-org/bob-cli.git"))

    def test_parse_json_strips_ansi_color(self) -> None:
        colored_empty = "\x1b[1;37m[\x1b[m\x1b[1;37m]\x1b[m\n"
        self.assertEqual(GATE.parse_json(colored_empty, "gh run list"), [])
        payload = [{"databaseId": 1, "headSha": "abc"}]
        colored = "".join(
            f"\x1b[1;37m{ch}\x1b[m" if ch in "[]{}" else ch for ch in json.dumps(payload)
        )
        self.assertEqual(GATE.parse_json(colored, "gh run list"), payload)
        with self.assertRaises(GATE.Unrun) as raised:
            GATE.parse_json("{not json", "gh run list")
        self.assertIn("invalid JSON", str(raised.exception))

    def test_a_spent_quota_is_not_a_login_failure(self) -> None:
        def kind(status: int, message: str, **headers: str) -> str:
            code, out, err = refused(status, message, **headers)
            shown = subprocess.CompletedProcess([], code, out, err)
            # `gh run` commands print the same refusal without any headers.
            bare = subprocess.CompletedProcess([], 1, "", f"HTTP {status}: {message}")
            kinds = GATE.classify_gh_error(shown), GATE.classify_gh_error(bare)
            return kinds[0] if kinds[0] == kinds[1] else " or ".join(kinds)

        primary = "API rate limit exceeded for user ID 1."
        secondary = "You have exceeded a secondary rate limit."
        self.assertEqual(kind(403, primary, x_ratelimit_remaining="0"), "limited")
        self.assertEqual(kind(403, secondary, retry_after="60"), "limited")
        self.assertEqual(kind(429, "Too many requests"), "limited")
        self.assertEqual(kind(403, "Forbidden", retry_after="60"), "limited or auth")
        plenty = {"x_ratelimit_remaining": "4000"}
        denied = "Resource not accessible by personal access token"
        self.assertEqual(kind(403, denied, **plenty), "auth")
        self.assertEqual(kind(403, "Must have admin rights", **plenty), "auth")
        self.assertEqual(kind(401, "Bad credentials", **plenty), "auth")
        self.assertEqual(kind(404, "Not Found", **plenty), "missing")
        # Numbers in the headers are not error codes.
        self.assertEqual(kind(422, "Nope", x_github_request_id="502:HTTP 504"), "error")
        # A failed log download can print a log that talks about rate limits.
        log = subprocess.CompletedProcess([], 1, "API rate limit exceeded", "HTTP 500")
        self.assertEqual(GATE.classify_gh_error(log), "transient")

    def test_the_wait_comes_from_the_refused_reply(self) -> None:
        now = time.time()
        spent = {"x-ratelimit-remaining": "0", "x-ratelimit-reset": str(now + 1200)}
        for headers, refusals, least in (
            (spent, 0, 1200),
            ({**spent, "x-ratelimit-reset": str(now - 30)}, 0, 0),
            ({**spent, "x-ratelimit-reset": str(now - 30)}, 2, 120),
            ({**spent, "x-ratelimit-reset": str(now + 90000)}, 0, 3600),
            ({**spent, "x-ratelimit-reset": "soon"}, 0, 60),
            ({**spent, "retry-after": "90"}, 0, 90),
            ({"x-ratelimit-remaining": "4000", "x-ratelimit-reset": "9"}, 0, 60),
            ({}, 0, 60),
            ({}, 3, 180),
        ):
            with self.subTest(headers=headers, refusals=refusals):
                wait = GATE.quota_wait(headers, refusals)
                self.assertGreater(wait, least)
                self.assertLessEqual(wait, least + 15)

    def test_command_timeout_refuses_tiny_leftover(self) -> None:
        deadlines = {"command": 60.0}
        with self.assertRaises(GATE.Unrun) as raised:
            GATE.command_timeout(deadlines, time.monotonic() + 0.05)
        self.assertIn("deadline reached", str(raised.exception))
        self.assertEqual(
            GATE.command_timeout({"command": 0.2}, time.monotonic() + 5),
            0.2,
        )
        leftover = GATE.command_timeout({"command": 60.0}, time.monotonic() + 2)
        self.assertGreater(leftover, 1.0)
        self.assertLessEqual(leftover, 2.0)

    def test_child_env_disables_forced_color(self) -> None:
        keys = ("CLICOLOR_FORCE", "FORCE_COLOR", "NO_COLOR", "GH_FORCE_TTY", "CLICOLOR")
        previous = {key: os.environ.get(key) for key in keys}
        try:
            os.environ["CLICOLOR_FORCE"] = "1"
            os.environ["FORCE_COLOR"] = "1"
            os.environ["GH_FORCE_TTY"] = "1"
            os.environ.pop("NO_COLOR", None)
            os.environ.pop("CLICOLOR", None)
            env = GATE.child_env()
            self.assertEqual(env.get("CLICOLOR_FORCE"), "0")
            self.assertEqual(env.get("FORCE_COLOR"), "0")
            self.assertEqual(env.get("CLICOLOR"), "0")
            self.assertEqual(env.get("NO_COLOR"), "1")
            self.assertNotIn("GH_FORCE_TTY", env)
        finally:
            for key, value in previous.items():
                if value is None:
                    os.environ.pop(key, None)
                else:
                    os.environ[key] = value

    def test_extracts_rust_and_swift_failure_names(self) -> None:
        rust = GATE.extract_rust_failures(
            "test native::foo::bar ... FAILED\n\nfailures:\n    native::foo::bar\n    native::foo::baz\n"
        )
        self.assertEqual(rust, ["native::foo::bar", "native::foo::baz"])
        swift = GATE.extract_swift_failures(
            "Test Case '-[BobMacCaptureTests.FooTests testBar]' failed (0.01 seconds).\n"
            '✘ Test "launch smoke" failed after 1 retry\n'
            "Test hangWatchdog() failed\n"
        )
        self.assertIn("BobMacCaptureTests.FooTests testBar", swift)
        self.assertIn("launch smoke", swift)
        self.assertIn("hangWatchdog", swift)

    def test_reads_names_from_real_gh_log_lines(self) -> None:
        def job(name: str, *lines: str) -> str:
            stamp = "2026-12-22T03:29:01.3050690Z"
            return "".join(f"{name}\tRun tests\t{stamp} {line}\n" for line in lines)

        failed = "test native::foo::bar ... FAILED"
        listed = ("failures:", "    native::foo::bar", "    native::foo::baz", "")
        rust = GATE.plain_log(
            "\ufeff"
            + job("test (ubuntu-latest)", failed, *listed)
            + job("test (macos-latest)", failed, *listed)
        )
        self.assertEqual(
            GATE.extract_rust_failures(rust), ["native::foo::bar", "native::foo::baz"]
        )
        swift = GATE.plain_log(job("macOS 26 SwiftPM", "Test hangWatchdog() failed"))
        self.assertEqual(GATE.extract_swift_failures(swift), ["hangWatchdog"])
        for escape in ("\x1b", "^["):
            colored = job("lint", f"{escape}[1m{escape}[31merror: no such module{escape}[0m")
            self.assertEqual(
                GATE.extract_diagnostics(GATE.plain_log(colored)),
                ["error: no such module"],
            )


class GateFileTests(unittest.TestCase):
    def test_checked_in_gate_names_real_workflow_steps(self) -> None:
        root = SCRIPT_SRC.parents[len(REL_SCRIPT.parts) - 1]
        for need in GATE.parse_gate((root / GATE.GATE_FILE).read_text()):
            workflow = (root / need.path).read_text()
            for job in need.jobs:
                for step in job.steps:
                    self.assertIn(f"- name: {step}\n", workflow)

    def test_malformed_gates_are_refused(self) -> None:
        job = {"name": JOB, "steps": ["Test"]}
        path = ".github/workflows/ci.yml"

        def one(**changes: Any) -> dict:
            return {"workflows": [{"path": path, "jobs": [job], **changes}]}

        malformed = {
            "not JSON": "{",
            "not an object": [],
            "no workflows": {},
            "empty workflows": {"workflows": []},
            "unknown key": {**one(), "extra": 1},
            "path outside workflows": one(path="ci.yml"),
            "path escape": one(path=".github/workflows/../ci.yml"),
            "no jobs": one(jobs=[]),
            "repeated job": one(jobs=[job, job]),
            "job without steps": one(jobs=[{"name": JOB}]),
            "empty steps": one(jobs=[{"name": JOB, "steps": []}]),
            "steps as text": one(jobs=[{"name": JOB, "steps": "Test"}]),
            "repeated step": one(jobs=[{"name": JOB, "steps": ["Test", "Test"]}]),
            "blank step": one(jobs=[{"name": JOB, "steps": [" "]}]),
            "numeric name": one(jobs=[{"name": 7, "steps": ["Test"]}]),
            "repeated workflow": {"workflows": one()["workflows"] * 2},
        }
        for label, value in malformed.items():
            with self.subTest(label), self.assertRaises(GATE.Unrun) as raised:
                GATE.parse_gate(value if isinstance(value, str) else json.dumps(value))
            self.assertIn("malformed", str(raised.exception))


def step_record(name: str, conclusion: str = "success") -> dict:
    return {"name": name, "status": "completed", "conclusion": conclusion}


def job_record(name: str, conclusion: str = "success", steps: Any = STEPS) -> dict:
    return {
        "name": name,
        "status": "completed",
        "conclusion": conclusion,
        "steps": [s if isinstance(s, dict) else step_record(s) for s in steps],
    }


def run_record(conclusion: str, *jobs: dict) -> dict:
    return {"status": "completed", "conclusion": conclusion, "jobs": list(jobs)}


class EvaluateTests(unittest.TestCase):
    def assert_code(self, code: int, conclusion: str, *jobs: dict) -> Any:
        verdict = GATE.evaluate_run(run_record(conclusion, *jobs), NEED)
        self.assertEqual(verdict.code, code, verdict.summary)
        return verdict

    def test_pass_fail_and_missing_coverage(self) -> None:
        good = job_record(JOB)
        lint = job_record("lint", steps=[])
        skipped_extra = job_record(JOB, steps=[*STEPS, step_record("Upload", "skipped")])
        failed = job_record(JOB, "failure", [step_record("Lint", "failure"), "Build"])
        self.assert_code(0, "success", lint, good)
        self.assert_code(0, "success", lint, skipped_extra)
        self.assert_code(1, "failure", failed)
        self.assert_code(1, "failure", job_record("lint", "failure", []), good)
        self.assert_code(1, "failure")
        self.assert_code(2, "success")
        self.assert_code(2, "cancelled", good)
        self.assert_code(2, "", good)
        self.assert_code(2, "success", job_record(JOB, steps=STEPS[:-1]))
        self.assert_code(2, "success", job_record(JOB, "skipped", []))
        self.assert_code(2, "success", good, good)
        for conclusion in ("skipped", "cancelled"):
            steps = [*STEPS[:-1], step_record(STEPS[-1], conclusion)]
            self.assert_code(2, "success", job_record(JOB, steps=steps))

    def test_a_job_without_steps_is_unverified_not_failed(self) -> None:
        # GitHub marks the whole run failed when no runner was found (bob-cli-wf).
        missed = job_record(JOB, "cancelled", [])
        verdict = self.assert_code(2, "failure", missed)
        self.assertEqual([job["name"] for job in verdict.misses], [JOB])
        dependent = job_record("check", "skipped", [])
        self.assertTrue(self.assert_code(2, "failure", missed, dependent).misses)

    def test_only_a_clean_miss_is_offered_for_retry(self) -> None:
        missed = job_record(JOB, "cancelled", [])
        broken = job_record("lint", "failure", [step_record("Format", "failure")])
        cut_off = job_record("lint", "cancelled", [step_record("Format", "cancelled")])
        cut_off_red = job_record("lint", "cancelled", [step_record("Test", "failure")])
        self.assertFalse(self.assert_code(1, "failure", missed, broken).misses)
        self.assertFalse(self.assert_code(1, "failure", missed, cut_off_red).misses)
        self.assertFalse(self.assert_code(2, "failure", missed, cut_off).misses)
        self.assertFalse(self.assert_code(2, "cancelled", cut_off).misses)


class GateTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory(prefix="macos-ci-check-test-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.checkout = self.root / "checkout"
        dest = self.checkout / REL_SCRIPT
        dest.parent.mkdir(parents=True)
        shutil.copyfile(SCRIPT_SRC, dest)
        dest.chmod(0o755)
        self.script = dest
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.stub("git", GIT_STUB)
        self.stub("gh", GH_STUB)
        (self.root / "git-state.json").write_text("{}")
        (self.root / "gh-state.json").write_text("{}")
        self.env = dict(os.environ)
        self.env.update(
            PATH=f"{self.bin}{os.pathsep}{self.env['PATH']}",
            TEST_ROOT=str(self.root),
            GATE_ROOT=str(self.checkout),
            GATE_JSON=json.dumps(GATE_JSON),
            GATE_REPO=REPO,
            GATE_JOB=JOB,
            GATE_REQUIRED=json.dumps(STEPS),
            ORIGIN_URL=ORIGIN,
            HEAD_SHA=HEAD,
            SNAP_SHA=SNAP,
            TREE_SHA=TREE,
            RUN_ID=RUN_ID,
            GIT_MODE="",
            GH_MODE="success",
            # Only tests about deadlines wait these out, and they set their own.
            BOB_MACOS_CI_DISCOVERY_SECONDS="30",
            BOB_MACOS_CI_TOTAL_SECONDS="60",
            BOB_MACOS_CI_COMMAND_SECONDS="20",
            BOB_MACOS_CI_CLEANUP_SECONDS="20",
            BOB_MACOS_CI_POLL_SECONDS="0.05",
            BOB_MACOS_CI_RETRY_SECONDS="0.05",
        )

    def stub(self, name: str, body: str) -> None:
        path = self.bin / name
        path.write_text("#!/usr/bin/env python3\n" + body)
        path.chmod(0o755)

    def run_gate(self, **env: str) -> subprocess.CompletedProcess[str]:
        merged = {**self.env, **env}
        return subprocess.run(
            [sys.executable, "-B", str(self.script)],
            cwd=self.root,
            env=merged,
            capture_output=True,
            text=True,
        )

    def git_calls(self) -> list[dict]:
        return json_lines(self.root / "git.log")

    def gh_calls(self) -> list[list[str]]:
        return json_lines(self.root / "gh.log")

    def discovery_calls(self) -> list[list[str]]:
        return [
            args
            for args in self.gh_calls()
            if "/workflows/" in endpoint_of(args)
            and any(arg.startswith("branch=") for arg in args)
        ]

    def git_args(self) -> list[list[str]]:
        return [item["args"] for item in self.git_calls()]

    def assert_identity_filters(self, result: subprocess.CompletedProcess[str]) -> None:
        lists = self.discovery_calls()
        self.assertTrue(lists, result.stderr)
        args = lists[0]
        self.assertEqual(
            endpoint_of(args), f"repos/{REPO}/actions/workflows/ci.yml/runs"
        )
        self.assertIn("event=push", args)
        self.assertTrue(any(a.startswith("branch=ci/precommit/") for a in args), args)
        # GitHub's SHA filter lags, so the SHA is matched locally (bob-cli-th).
        self.assertFalse(any(SNAP in a or "commit" in a.split("=")[0] for a in args))
        viewed = {path for path in map(endpoint_of, self.gh_calls()) if RUN_ID in path}
        run = f"repos/{REPO}/actions/runs/{RUN_ID}"
        self.assertEqual(viewed, {run, f"{run}/jobs"}, result.stderr)

    def assert_no_local_mutation(self) -> None:
        forbidden = {"checkout", "switch", "stash", "reset", "update-ref", "branch", "commit"}
        for args in self.git_args():
            self.assertFalse(args and args[0] in forbidden, args)
            joined = args
            self.assertNotIn("--force", joined)
            dests = [a.split(":", 1)[-1] for a in args if ":" in a and not a.startswith("--")]
            self.assertNotIn("refs/heads/master", dests)
            self.assertNotIn("master", dests)

    def assert_cleanup_delete(self) -> None:
        deletes = [
            args for args in self.git_args()
            if args[:1] == ["push"] and any(a.startswith(":") for a in args)
        ]
        self.assertTrue(deletes)
        self.assertTrue(any(f"refs/heads/ci/precommit/" in a for a in deletes[0] for a in [a]))

    def assert_branch_kept(self, output: str) -> None:
        self.assertIn("did not delete the remote branch", output)
        for args in self.git_args():
            self.assertFalse(args[0] == "push" and any(a.startswith(":") for a in args))

    def test_help(self) -> None:
        help_result = subprocess.run(
            [sys.executable, "-B", str(self.script), "--help"],
            cwd=self.root, env=self.env, capture_output=True, text=True,
        )
        self.assertEqual(help_result.returncode, 0, help_result.stderr)
        text = help_result.stdout
        for needle in (
            "What is uploaded", "Prerequisites", "Result codes", "Cleanup",
            "python3 -B", REL_SCRIPT.as_posix(), "ci/precommit",
            "BOB_MACOS_CI_", "never pushes master", "--fresh", "--landed",
            ".github/ci-gate.json",
        ):
            self.assertIn(needle, text)
        self.assertNotIn("token", text.lower())

    def test_help_short_flag(self) -> None:
        result = subprocess.run(
            [sys.executable, "-B", str(self.script), "-h"],
            cwd=self.root, env=self.env, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0)
        self.assertIn("exit codes" if False else "Result codes", result.stdout)

    def test_pass_and_cleanup(self) -> None:
        result = self.run_gate()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(SNAP, result.stdout)
        self.assertIn(REPO, result.stdout)
        self.assertIn(JOB, result.stdout)
        for name in STEPS:
            self.assertIn(name, result.stdout)
        self.assert_identity_filters(result)
        self.assert_no_local_mutation()
        self.assert_cleanup_delete()
        pushes = [args for args in self.git_args() if args[:1] == ["push"] and not any(a.startswith(":") for a in args)]
        self.assertTrue(any(a.startswith("--force-with-lease=") for a in pushes[0]))
        self.assertTrue(any(a.endswith(f":refs/heads/{a.split('ci/precommit/')[-1]}") or "ci/precommit/" in a for a in pushes[0]))

    def test_cwd_does_not_select_the_checkout(self) -> None:
        result = self.run_gate()
        self.assertEqual(result.returncode, 0, result.stderr)
        tops = [item for item in self.git_calls() if item["args"][:2] == ["rev-parse", "--show-toplevel"]]
        self.assertEqual(Path(tops[0]["cwd"]).resolve(), self.script.parent.resolve())

    def test_logical_checkout_path_is_resolved(self) -> None:
        logical = self.root / "logical-checkout"
        logical.symlink_to(self.checkout)
        result = self.run_gate(GATE_ROOT=str(logical))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertNotIn("is not inside git checkout", result.stderr)
        self.assert_cleanup_delete()

    def test_rust_or_swift_failure_prints_names(self) -> None:
        mode = f"fail-{FAILURE_KIND}"
        result = self.run_gate(GH_MODE=mode)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        if mode == "fail-rust":
            self.assertIn("\n  native::foo::bar\n  native::foo::baz\n", result.stdout)
        else:
            self.assertIn("\n  BobMacCaptureTests.FooTests testBar\n", result.stdout)
            self.assertIn("\n  launch smoke\n  hangWatchdog\n", result.stdout)
        self.assert_cleanup_delete()

    def test_lint_failure_keeps_later_skipped_steps_in_the_report(self) -> None:
        result = self.run_gate(GH_MODE="fail-lint-skip")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn(STEPS[0], result.stdout)
        self.assertIn("skipped", result.stdout)
        self.assertIn(STEPS[-1], result.stdout)
        self.assertIn("\n  error: cannot compile sample.swift\n", result.stdout)
        self.assert_cleanup_delete()

    def test_unrelated_job_failure(self) -> None:
        result = self.run_gate(GH_MODE="fail-other-job")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("lint", result.stdout)
        self.assert_cleanup_delete()

    def test_wrong_identity_is_ignored(self) -> None:
        result = self.run_gate(GH_MODE="wrong-identity", BOB_MACOS_CI_DISCOVERY_SECONDS="2")
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertIn("no matching", result.stderr)
        self.assertNotIn("timed out", result.stderr)
        self.assert_cleanup_delete()

    def test_mixed_identity_selects_the_matching_run(self) -> None:
        result = self.run_gate(GH_MODE="mixed-identity")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assert_identity_filters(result)

    def test_delayed_run_discovery(self) -> None:
        result = self.run_gate(GH_MODE="delayed", DELAY_COUNT="3")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertGreaterEqual(len(self.discovery_calls()), 3)

    def test_colored_json_empty_then_matching_run(self) -> None:
        result = self.run_gate(
            GH_MODE="delayed",
            DELAY_COUNT="2",
            GH_COLOR_JSON="1",
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assert_cleanup_delete()

    def test_no_run(self) -> None:
        result = self.run_gate(GH_MODE="empty", BOB_MACOS_CI_DISCOVERY_SECONDS="2")
        self.assertEqual(result.returncode, 2)
        self.assertIn("no matching", result.stderr)
        self.assert_cleanup_delete()

    def test_queued_run_deadline_cancels(self) -> None:
        result = self.run_gate(
            GH_MODE="queued",
            BOB_MACOS_CI_TOTAL_SECONDS="4",
            BOB_MACOS_CI_DISCOVERY_SECONDS="2",
            BOB_MACOS_CI_COMMAND_SECONDS="1",
        )
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertTrue((self.root / "cancelled.json").exists(), result.stderr)
        self.assert_cleanup_delete()

    def test_cancelled_run(self) -> None:
        result = self.run_gate(GH_MODE="cancelled")
        self.assertEqual(result.returncode, 2)
        self.assertIn("cancelled", result.stderr + result.stdout)
        self.assert_cleanup_delete()

    def test_completed_run_waits_for_lagging_job_status(self) -> None:
        # The settle time is real here, and a busy host needs seconds for two polls.
        result = self.run_gate(
            GH_MODE="job-lag", JOB_LAG_COUNT="2", BOB_MACOS_CI_RETRY_SECONDS="1"
        )
        output = result.stdout + result.stderr
        self.assertEqual(result.returncode, 0, output)
        self.assertIn("waiting for job status", output)
        views = [c for c in self.gh_calls() if endpoint_of(c).endswith("/jobs")]
        self.assertGreaterEqual(len(views), 3)
        self.assert_cleanup_delete()

    def test_job_status_that_never_settles_is_unrun(self) -> None:
        result = self.run_gate(GH_MODE="job-stuck")
        output = result.stdout + result.stderr
        self.assertEqual(result.returncode, 2, output)
        self.assertIn(f"jobs never finished: {JOB} (in_progress)", output)
        self.assert_cleanup_delete()

    def test_missing_required_job_and_step(self) -> None:
        missing_job = self.run_gate(GH_MODE="missing-job")
        self.assertEqual(missing_job.returncode, 2)
        missing_step = self.run_gate(GH_MODE="missing-step")
        self.assertEqual(missing_step.returncode, 2)

    def test_optional_skips_still_pass(self) -> None:
        result = self.run_gate(GH_MODE="skip-optional")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("skipped", result.stdout)

    def test_auth_error_does_not_push(self) -> None:
        result = self.run_gate(GH_MODE="auth")
        self.assertEqual(result.returncode, 2)
        self.assertFalse(any(args[:1] == ["push"] for args in self.git_args()))

    def test_push_error(self) -> None:
        result = self.run_gate(GIT_MODE="push-fail")
        self.assertEqual(result.returncode, 2)
        self.assert_cleanup_delete()

    def test_api_error_does_not_pass(self) -> None:
        result = self.run_gate(
            GH_MODE="api-error",
            BOB_MACOS_CI_DISCOVERY_SECONDS="2",
            BOB_MACOS_CI_CLEANUP_SECONDS="3",
        )
        self.assertEqual(result.returncode, 2)
        # No answer is not an empty answer: the pushed files may have a run.
        self.assert_branch_kept(result.stderr)

    def test_malformed_json_never_passes(self) -> None:
        result = self.run_gate(GH_MODE="malformed")
        self.assertEqual(result.returncode, 2)
        self.assertIn("invalid JSON", result.stderr)

    def test_stalled_subprocess(self) -> None:
        result = self.run_gate(GIT_MODE="stall", STALL_SECONDS="3", BOB_MACOS_CI_COMMAND_SECONDS="0.2")
        self.assertEqual(result.returncode, 2)
        self.assertIn("timed out", result.stderr)

    def test_known_failure_with_missing_logs(self) -> None:
        result = subprocess.run(
            [sys.executable, "-B", str(self.script)],
            cwd=self.root,
            env={**self.env, "GH_MODE": "fail-other-job"},
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 1)
        # Recreate stub behavior: fail-other-job still returns logs. Dedicated path:
        body = GH_STUB.replace(
            'if "--log-failed" in args:\n        if mode == "log-unavailable":',
            'if "--log-failed" in args:\n        if True or mode == "log-unavailable":',
        )
        self.stub("gh", body)
        result = self.run_gate(GH_MODE="fail-other-job")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("unavailable", result.stderr)

    def test_invalid_deadlines(self) -> None:
        for name in ("TOTAL", "QUEUE", "RUN", "RETRY"):
            for value in ("0", "-1", "inf", "nope"):
                with self.subTest(name=name, value=value):
                    variable = f"BOB_MACOS_CI_{name}_SECONDS"
                    with mock.patch.dict(os.environ, {variable: value}):
                        with self.assertRaises(GATE.Unrun):
                            GATE.load_deadlines()
        result = self.run_gate(BOB_MACOS_CI_TOTAL_SECONDS="nope")
        self.assertEqual(result.returncode, 2)

    def test_merge_and_dirty_submodule_refused(self) -> None:
        merged = self.run_gate(GIT_MODE="merge")
        self.assertEqual(merged.returncode, 2)
        self.assertIn("merge", merged.stderr)
        status = "1 .M S.M. 100644 100644 100644 " + "a" * 40 + " " + "b" * 40 + " vendor/lib\n"
        dirty = self.run_gate(GIT_STATUS=status)
        self.assertEqual(dirty.returncode, 2)
        self.assertIn("submodule", dirty.stderr)

    def test_ambiguous_origin_rejected(self) -> None:
        result = self.run_gate(
            ORIGIN_URL="https://github.com/bobs-org/bob-cli.git\nhttps://github.com/bobs-org/bob-mac-capture.git\n"
        )
        self.assertEqual(result.returncode, 2)
        self.assertIn("multiple", result.stderr)

    def test_delete_retry_and_already_absent(self) -> None:
        retry = self.run_gate(GIT_MODE="delete-retry")
        self.assertEqual(retry.returncode, 0, retry.stderr)
        deletes = [
            args for args in self.git_args()
            if args[:1] == ["push"] and any(a.startswith(":") for a in args)
        ]
        self.assertGreaterEqual(len(deletes), 2)
        absent = self.run_gate(GIT_MODE="delete-absent")
        self.assertEqual(absent.returncode, 0, absent.stderr)

    def test_delete_failure_is_exit_2_not_pass(self) -> None:
        result = self.run_gate(GIT_MODE="delete-fail")
        self.assertEqual(result.returncode, 2)
        self.assertIn("recover", result.stderr)
        self.assertIn("git push origin :refs/heads/ci/precommit/", result.stderr)

    def test_delete_failure_after_ci_failure_is_still_2(self) -> None:
        result = self.run_gate(GIT_MODE="delete-fail", GH_MODE="fail-other-job")
        self.assertEqual(result.returncode, 2)
        self.assertIn("CI failed", result.stderr)

    def test_refuses_to_delete_another_sha(self) -> None:
        result = self.run_gate(GIT_MODE="delete-other-sha")
        self.assertEqual(result.returncode, 2)
        self.assertIn("refusing to delete", result.stderr)
        deletes = [
            args for args in self.git_args()
            if args[:1] == ["push"] and any(a.startswith(":") for a in args)
        ]
        self.assertEqual(deletes, [])

    def _wait_for(self, proc: subprocess.Popen[str], needle: str, timeout: float) -> str:
        deadline = time.monotonic() + timeout
        buf = ""
        while time.monotonic() < deadline:
            if proc.stdout is not None:
                line = proc.stdout.readline()
                buf += line
                if needle in buf:
                    return buf
            if proc.poll() is not None:
                rest = proc.stdout.read() if proc.stdout else ""
                buf += rest
                raise AssertionError(f"process exited before {needle!r}: {buf}")
        raise AssertionError(f"timed out waiting for {needle!r}: {buf}")

    def test_sigint_after_push(self) -> None:
        env = {
            **self.env,
            "GH_MODE": "stall",
            "STALL_SECONDS": "6",
            "BOB_MACOS_CI_COMMAND_SECONDS": "5",
            "BOB_MACOS_CI_TOTAL_SECONDS": "20",
            "BOB_MACOS_CI_CLEANUP_SECONDS": "5",
        }
        proc = subprocess.Popen(
            [sys.executable, "-B", str(self.script)],
            cwd=self.root, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
        output = self._wait_for(proc, "remote branch", 4)
        time.sleep(0.2)
        os.kill(proc.pid, signal.SIGINT)
        # communicate() may run to the 5s command cap before the handler
        # returns; leave room for terminate grace plus cleanup.
        try:
            rest, _ = proc.communicate(timeout=15)
        except subprocess.TimeoutExpired:
            proc.kill()
            rest, _ = proc.communicate()
        output += rest
        self.assertEqual(proc.returncode, 2, output)
        # The signal came before the first sight of the run, which is still going.
        self.assertTrue((self.root / "cancelled.json").exists(), output)
        self.assert_cleanup_delete()

    def test_sigterm_during_push(self) -> None:
        env = {
            **self.env,
            "GIT_MODE": "stall-push",
            "STALL_SECONDS": "6",
            "BOB_MACOS_CI_COMMAND_SECONDS": "5",
            "BOB_MACOS_CI_TOTAL_SECONDS": "20",
            "BOB_MACOS_CI_CLEANUP_SECONDS": "5",
        }
        proc = subprocess.Popen(
            [sys.executable, "-B", str(self.script)],
            cwd=self.root, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        )
        output = self._wait_for(proc, "pushing", 4)
        os.kill(proc.pid, signal.SIGTERM)
        # Master CI on 991c877e SIGKILL'd this wait at 6s (-9) after the
        # stalled push hit the 5s command cap; cleanup had not finished.
        try:
            rest, _ = proc.communicate(timeout=15)
        except subprocess.TimeoutExpired:
            proc.kill()
            rest, _ = proc.communicate()
        output += rest
        self.assertEqual(proc.returncode, 2, output)
        self.assert_cleanup_delete()


class GitFixtureTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory(prefix="macos-ci-check-git-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.work = self.root / "work"
        self.bare = self.root / "remote.git"
        self.work.mkdir()
        self._git(self.work, ["init", "-b", "master"])
        self._git(self.work, ["config", "user.email", "test@example.com"])
        self._git(self.work, ["config", "user.name", "macos-ci-check"])
        self._git(self.work, ["config", "commit.gpgsign", "false"])
        (self.work / ".gitignore").write_text("ignored.txt\n")
        (self.work / "tracked.txt").write_text("head\n")
        (self.work / "delete me.txt").write_text("gone soon\n")
        (self.work / "file with spaces.txt").write_text("spaces-head\n")
        self._git(self.work, ["add", "-A"])
        self._git(self.work, ["commit", "-m", "init"])
        subprocess.run(["git", "init", "--bare", "-b", "master", str(self.bare)], check=True, capture_output=True)
        self._git(self.work, ["remote", "add", "origin", ORIGIN])
        self._git(self.work, ["config", f"url.{self.bare}.insteadOf", ORIGIN])
        self._git(self.work, ["push", "-u", "origin", "master"])
        dest = self.work / REL_SCRIPT
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(SCRIPT_SRC, dest)
        dest.chmod(0o755)
        self.script = dest
        gate_file = self.work / GATE.GATE_FILE
        gate_file.parent.mkdir(parents=True)
        gate_file.write_text(json.dumps(GATE_JSON))
        self.bin = self.root / "bin"
        self.bin.mkdir()
        path = self.bin / "gh"
        path.write_text("#!/usr/bin/env python3\n" + GH_STUB)
        path.chmod(0o755)
        (self.root / "gh-state.json").write_text("{}")
        self.env = dict(os.environ)
        self.env.update(
            PATH=f"{self.bin}{os.pathsep}{self.env['PATH']}",
            TEST_ROOT=str(self.root),
            GATE_ROOT=str(self.work),
            GATE_JSON=json.dumps(GATE_JSON),
            GATE_REPO=REPO,
            GATE_JOB=JOB,
            GATE_REQUIRED=json.dumps(STEPS),
            GATE_BARE=str(self.bare),
            GH_MODE="success",
            # Only tests about deadlines wait these out, and they set their own.
            BOB_MACOS_CI_DISCOVERY_SECONDS="30",
            BOB_MACOS_CI_TOTAL_SECONDS="60",
            BOB_MACOS_CI_COMMAND_SECONDS="20",
            BOB_MACOS_CI_CLEANUP_SECONDS="20",
            BOB_MACOS_CI_POLL_SECONDS="0.05",
            BOB_MACOS_CI_RETRY_SECONDS="0.05",
        )

    def _git(self, cwd: Path, args: list[str], **kwargs) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            ["git", "-C", str(cwd), *args], check=True, capture_output=True, text=True, **kwargs
        )

    def _snapshot_state(self) -> dict[str, object]:
        index = (self.work / ".git" / "index").read_bytes()
        head = self._git(self.work, ["rev-parse", "HEAD"]).stdout.strip()
        refs = self._git(self.work, ["show-ref"]).stdout
        files = {
            path.relative_to(self.work).as_posix(): path.read_bytes()
            for path in self.work.rglob("*")
            if path.is_file() and ".git" not in path.parts
        }
        return {"index": index, "head": head, "refs": refs, "files": files}

    def _prepare_dirty_tree(self) -> None:
        (self.work / "tracked.txt").write_text("staged\n")
        self._git(self.work, ["add", "tracked.txt"])
        (self.work / "tracked.txt").write_text("worktree\n")
        (self.work / "delete me.txt").unlink()
        (self.work / "file with spaces.txt").write_text("spaces-worktree\n")
        (self.work / "brand new.txt").write_text("untracked\n")
        (self.work / "ignored.txt").write_text("should not upload\n")

    def test_snapshot_uses_worktree_and_preserves_checkout(self) -> None:
        self._prepare_dirty_tree()
        before = self._snapshot_state()
        result = subprocess.run(
            [sys.executable, "-B", str(self.script)],
            cwd=self.root / "elsewhere" if False else self.root,
            env=self.env,
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        after = self._snapshot_state()
        self.assertEqual(after, before)
        snap_line = next(line for line in result.stdout.splitlines() if "snapshot SHA" in line)
        sha = snap_line.rsplit(" ", 1)[-1]
        names = self._git(self.work, ["ls-tree", "-r", "--name-only", sha]).stdout.splitlines()
        self.assertIn("tracked.txt", names)
        self.assertIn("brand new.txt", names)
        self.assertIn("file with spaces.txt", names)
        self.assertNotIn("delete me.txt", names)
        self.assertNotIn("ignored.txt", names)
        self.assertEqual(self._git(self.work, ["show", f"{sha}:tracked.txt"]).stdout, "worktree\n")
        self.assertEqual(self._git(self.work, ["show", f"{sha}:brand new.txt"]).stdout, "untracked\n")
        self.assertEqual(
            self._git(self.work, ["show", f"{sha}:file with spaces.txt"]).stdout, "spaces-worktree\n"
        )
        refs = self._git(self.work, ["for-each-ref", "--format=%(refname)", "refs/heads/ci"]).stdout.strip()
        self.assertEqual(refs, "")
        remote = subprocess.run(
            ["git", "--git-dir", str(self.bare), "for-each-ref", "refs/heads/ci"],
            capture_output=True, text=True, check=True,
        )
        self.assertEqual(remote.stdout.strip(), "")

    def test_landed_reads_the_commit_and_leaves_a_dirty_checkout_alone(self) -> None:
        self._git(self.work, ["add", "-A"])
        self._git(self.work, ["commit", "-m", "add the gate"])
        landed = self._git(self.work, ["rev-parse", "HEAD"]).stdout.strip()

        def check(revision: str) -> subprocess.CompletedProcess[str]:
            return subprocess.run(
                [sys.executable, "-B", str(self.script), "--landed", revision],
                cwd=self.root, env=self.env, capture_output=True, text=True,
            )

        self._prepare_dirty_tree()
        (self.work / GATE.GATE_FILE).write_text("{ not the landed gate")
        before = self._snapshot_state()
        unpushed = check("HEAD")
        self.assertEqual(unpushed.returncode, 2, unpushed.stdout + unpushed.stderr)
        self.assertIn("push it first", unpushed.stderr)

        self._git(self.work, ["push", "origin", "master"])
        before = self._snapshot_state()
        result = check("HEAD")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(f"landed SHA {landed}", result.stdout)
        self.assertEqual(self._snapshot_state(), before)
        missing = check("HEAD~1")
        self.assertEqual(missing.returncode, 2, missing.stdout + missing.stderr)
        self.assertIn("cannot read .github/ci-gate.json", missing.stderr)

    def test_failed_gate_still_preserves_checkout(self) -> None:
        self._prepare_dirty_tree()
        before = self._snapshot_state()
        result = subprocess.run(
            [sys.executable, "-B", str(self.script)],
            cwd=self.work,
            env={**self.env, "GH_MODE": "fail-other-job"},
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(self._snapshot_state(), before)


CI, MAC = "ci.yml", "macos.yml"
LINT_JOB, MAC_JOB = "lint", "macos"
TWO_WORKFLOWS = {
    "workflows": [
        {
            "path": f".github/workflows/{CI}",
            "jobs": [{"name": LINT_JOB, "steps": ["Format"]}],
        },
        {
            "path": f".github/workflows/{MAC}",
            "jobs": [{"name": MAC_JOB, "steps": ["Build", "Test"]}],
        },
    ]
}
# Job outcomes. A miss never got a runner; a cut job was cancelled mid-step.
OK, MISS, FAIL, CUT, SKIP = "ok", "miss", "fail", "cut", "skip"
CONCLUSIONS = {OK: "success", FAIL: "failure", SKIP: "skipped"}
LANDED, GREEN = "1" * 40, "2" * 40
PRECOMMIT = "ci/precommit/earlier"
START = 1_800_000_000.0
# How the check reads the quota headers when a refused command shows none.
PROBE = ["api", "-i", f"repos/{REPO}"]


def stamp(seconds: float) -> str:
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(seconds))


def reply(status: int, headers: dict[str, str], body: Any) -> str:
    """What `gh api -i` prints."""
    lines = [f"HTTP/2.0 {status} Whatever", *(f"{k}: {v}" for k, v in headers.items())]
    return "\r\n".join([*lines, "", ""]) + (json.dumps(body) if body is not None else "")


def refused(status: int, message: str, **headers: str) -> tuple[int, str, str]:
    named = {name.replace("_", "-").title(): text for name, text in headers.items()}
    return (
        1,
        reply(status, named, {"message": message}),
        f"gh: {message} (HTTP {status})",
    )


class Attempt:
    """Jobs that wait `queue` seconds for a runner and then run `seconds`."""

    def __init__(
        self, seconds: float = 600, lag: float = 0, queue: float = 0, **jobs: str
    ) -> None:
        self.seconds = seconds
        self.queue = queue
        # How long GitHub keeps showing the previous attempt.
        self.lag = lag
        self.outcomes = jobs
        self.jobs: list[dict] = []
        self.began = 0.0

    @property
    def ended(self) -> float:
        return self.began + self.queue + self.seconds


class Run:
    """One workflow run and the attempts GitHub will give it, in order."""

    def __init__(self, file: str, *attempts: Attempt, **identity: Any) -> None:
        self.file = file
        self.attempts = list(attempts)
        self.current = -1
        self.listed_after = identity.pop("listed_after", 0.0)
        self.identity = identity
        self.id = ""

    @property
    def attempt(self) -> Attempt:
        return self.attempts[self.current]


class World:
    """GitHub, origin, and the clock, with no process and no real waiting."""

    def __init__(self) -> None:
        self.elapsed = 0.0
        self.calls: list[list[str]] = []
        self.refs = {"master": LANDED}
        self.gate_text = json.dumps(TWO_WORKFLOWS)
        self.runs: list[Run] = []
        self.plan: list[Run] = []
        self.unregistered: set[str] = set()
        self.refused: tuple[str, ...] = ()
        self.lost_reply = False
        self.stale_copy = False
        self.annotations = {
            MISS: "The job was not acquired by Runner of type hosted even after "
            "multiple attempts",
            CUT: "The operation was canceled.",
        }
        self.outcome_of: dict[str, str] = {}
        self.ids = 100
        # Answers a gh call with refused(...), or lets it through with None.
        self.refuse: Callable[[list[str]], Any] = lambda _args: None
        # When each call that GitHub charges to the quota was made.
        self.spent: list[float] = []
        self.interrupt_after_push = False
        # Origin turns the snapshot away, so no workflow starts.
        self.push_fails = False
        self.stopped: set[str] = set()
        # Runs that were still going when this check deleted their branch.
        self.orphans: list[str] = []
        # What other checks do, as (elapsed, action) pairs in order of time.
        self.events: list[tuple[float, Callable[[Any], Any]]] = []
        self.deleted: dict[str, float] = {}

    def spend_quota(self, start: float, end: float, *words: str) -> None:
        """Refuse calls that start with these words until the quota resets."""

        def refuse(args: list[str]) -> Any:
            named = args[: len(words)] == list(words) or args == PROBE
            if not named or not start <= self.elapsed < end:
                return None
            return refused(
                403,
                "API rate limit exceeded for user ID 1.",
                x_ratelimit_remaining="0",
                x_ratelimit_reset=str(int(START + end)),
            )

        self.refuse = refuse

    # The clock, in place of the script's time module.
    strftime = staticmethod(time.strftime)
    gmtime = staticmethod(time.gmtime)

    def monotonic(self) -> float:
        return self.elapsed

    def time(self) -> float:
        return START + self.elapsed

    def sleep(self, seconds: float) -> None:
        self.elapsed += seconds

    def new_id(self) -> int:
        self.ids += 1
        return self.ids

    def seed(self, run: Run, began: float | None = None) -> Run:
        """Start a run's first attempt now, or at an offset from START."""
        run.id = str(self.new_id())
        self.runs.append(run)
        self.begin(run, None, self.elapsed if began is None else began)
        return run

    def begin(self, run: Run, only: set[str] | None, began: float) -> None:
        previous = run.attempts[run.current].jobs if run.current >= 0 else []
        run.current += 1
        attempt = run.attempt
        attempt.began = began
        for name, kind in attempt.outcomes.items():
            old = next((job for job in previous if job["name"] == name), None)
            job = {"name": name, "kind": kind, "id": self.new_id()}
            job["began"] = began if kind == MISS else began + attempt.queue
            if old and (
                self.stale_copy or (only and name not in only and old["kind"] == OK)
            ):
                # A partial rerun copies siblings: new ID, original start time.
                job.update(kind=old["kind"], began=old["began"])
            self.outcome_of[str(job["id"])] = job["kind"]
            attempt.jobs.append(job)

    def steps(self, run: Run, name: str, kind: str) -> list[dict]:
        need = next(
            (
                job["steps"]
                for workflow in json.loads(self.gate_text)["workflows"]
                for job in workflow["jobs"]
                if job["name"] == name and workflow["path"].endswith("/" + run.file)
            ),
            ["Work"],
        )
        if kind in (MISS, SKIP):
            return []
        last = {OK: "success", FAIL: "failure", CUT: "cancelled"}[kind]
        return [*map(step_record, need[:-1]), step_record(need[-1], last)]

    def visible(self, run: Run) -> int:
        """The attempt that GitHub shows now."""
        lagging = run.current and self.elapsed < run.attempt.began + run.attempt.lag
        return run.current - 1 if lagging else run.current

    def job_records(self, run: Run) -> list[dict[str, Any]]:
        attempt = run.attempts[self.visible(run)]
        records = []
        for job in attempt.jobs:
            kind, began = job["kind"], job["began"]
            ended = min(attempt.ended, began + 60) if kind == FAIL else attempt.ended
            finished = self.elapsed >= ended
            waiting = kind == MISS or self.elapsed < began
            status = "queued" if waiting else "in_progress"
            records.append(
                {
                    "id": job["id"],
                    "name": job["name"],
                    "status": "completed" if finished else status,
                    "conclusion": CONCLUSIONS.get(kind, "cancelled") if finished else None,
                    # A job in the queue shows when it joined; a copied job, its old start.
                    "started_at": stamp(
                        START + (attempt.began if self.elapsed < began else began)
                    ),
                    "completed_at": stamp(START + ended) if finished else None,
                    "steps": self.steps(run, job["name"], kind) if finished else [],
                }
            )
        return records

    def record(self, run: Run) -> dict[str, Any]:
        """The run as GitHub's API reports it now."""
        number = self.visible(run)
        attempt = run.attempts[number]
        done = self.elapsed >= attempt.ended
        kinds = {job["kind"] for job in attempt.jobs}
        conclusion = "success" if kinds <= {OK, SKIP} else "failure"
        if CUT in kinds and FAIL not in kinds:
            conclusion = "cancelled"
        going = any(job["status"] == "in_progress" for job in self.job_records(run))
        sha = run.identity["sha"]
        return {
            "id": int(run.id),
            "run_attempt": number + 1,
            "path": f".github/workflows/{run.file}",
            "event": "push",
            "head_branch": run.identity["branch"],
            "head_sha": sha,
            "status": "completed" if done else "in_progress" if going else "queued",
            "conclusion": conclusion if done else None,
            "html_url": f"https://github.com/{REPO}/actions/runs/{run.id}",
            "created_at": stamp(START + attempt.began),
            "run_started_at": stamp(START + attempt.began),
            "updated_at": stamp(START + (attempt.ended if done else attempt.began)),
            "head_commit": {"id": sha, "tree_id": run.identity.get("tree", TREE)},
            "repository": {"full_name": REPO},
            "head_repository": {"full_name": REPO},
        }

    def run_command(
        self, runner: Any, argv: list[str], **_options: Any
    ) -> subprocess.CompletedProcess[str]:
        self.elapsed += 1
        while self.events and self.elapsed >= self.events[0][0]:
            self.events.pop(0)[1](runner)
        self.calls.append(argv)
        args = argv[3:] if argv[0] == "git" else argv[1:]
        result = self.git(args) if argv[0] == "git" else self.gh(args)
        if self.interrupt_after_push and args[0] == "push":
            self.interrupt_after_push = False
            runner.handle_signal(signal.SIGTERM, None)
        if runner.stop.is_set() and not runner.cleaning:
            raise GATE.Unrun(GATE._interrupt_message(runner))
        code, out, err = result if isinstance(result, tuple) else (0, result, "")
        text = out if isinstance(out, str) else json.dumps(out)
        return subprocess.CompletedProcess(argv, code, text, err)

    def git(self, args: list[str]) -> Any:
        command = args[0]
        if args[:2] == ["rev-parse", "--show-toplevel"]:
            return str(SCRIPT_SRC.parents[len(REL_SCRIPT.parts) - 1])
        if "MERGE_HEAD" in args:
            return 1, "", ""
        if command == "rev-parse":
            if args[-1].endswith("^{tree}"):
                return TREE
            return LANDED if args[-1].endswith("^{commit}") else HEAD
        if command == "config":
            return (0, ORIGIN, "") if args[-1].endswith(".url") else (1, "", "")
        if command in ("status", "read-tree", "add"):
            return ""
        if command == "write-tree":
            return TREE
        if command == "commit-tree":
            return SNAP
        if command == "show":
            return self.gate_text if self.gate_text else (128, "", "no such path")
        if command == "ls-remote":
            sha = self.refs.get(args[-1].removeprefix("refs/heads/"))
            return f"{sha}\t{args[-1]}" if sha else ""
        if command == "merge-base":
            return 1, "", ""
        if command == "push":
            sha, _, ref = args[-1].partition(":")
            branch = ref.removeprefix("refs/heads/")
            if not sha:
                self.refs.pop(branch)
                self.deleted[branch] = self.elapsed
                self.orphans += [
                    run.id
                    for run in self.runs
                    if run.identity["branch"] == branch
                    and run.id not in self.stopped
                    and self.elapsed < run.attempt.ended
                ]
                return ""
            if self.push_fails:
                return 1, "", "! [remote rejected] (declined)"
            self.refs[branch] = sha
            for run in self.plan:
                run.identity.update(sha=sha, branch=branch)
                self.seed(run)
            return ""
        raise AssertionError(f"unhandled git {args}")

    def gh(self, args: list[str]) -> Any:
        denial = self.refuse(args)
        if args[0] != "api":
            if denial:
                # Only `gh api -i` shows headers.
                return 1, "", denial[2].removeprefix("gh: ")
            self.spent.append(self.elapsed)
            return self.run_subcommand(args)
        if denial:
            return denial
        answer = self.answer(args)
        if answer is None:
            return refused(404, "Not Found")
        tag = f'W/"{hashlib.sha256(json.dumps(answer).encode()).hexdigest()}"'
        if f"If-None-Match: {tag}" in args:
            return 1, reply(304, {"Etag": tag}, None), "gh: HTTP 304"
        self.spent.append(self.elapsed)
        return reply(200, {"Etag": tag, "X-Ratelimit-Remaining": "4000"}, answer)

    def answer(self, args: list[str]) -> Any:
        endpoint = endpoint_of(args) or args[-1]
        if endpoint == f"repos/{REPO}":
            return {"full_name": REPO}
        if endpoint.endswith("/annotations"):
            message = self.annotations.get(self.outcome_of[endpoint.split("/")[-2]])
            return [{"message": message}] if message else []
        run_id = endpoint.partition("/actions/runs/")[2]
        if run_id:
            run = self.run_by_id(run_id.partition("/")[0])
            if run_id.endswith("/jobs"):
                return {"jobs": self.job_records(run)}
            return self.record(run)
        params = dict(a.split("=", 1) for a in args if "=" in a)
        file = endpoint.split("/")[-2]
        named = "/workflows/" in endpoint
        if named and file in self.unregistered:
            return None
        found = [
            {**self.record(run), **run.identity.get("listing", {})}
            for run in reversed(self.runs)
            if (not named or run.file == file)
            and self.elapsed >= run.attempts[0].began + run.listed_after
            and params.get("branch", run.identity["branch"]) == run.identity["branch"]
        ]
        return {"workflow_runs": found if params["page"] == "1" else []}

    def run_by_id(self, run_id: str) -> Run:
        return next(run for run in self.runs if run.id == run_id)

    def run_subcommand(self, args: list[str]) -> Any:
        if args[:2] == ["run", "rerun"]:
            return self.rerun(args)
        run = self.run_by_id(args[2])
        if args[:2] == ["run", "cancel"]:
            if self.record(run)["status"] == "completed":
                return 1, "", "Cannot cancel a workflow run that is completed"
            self.stopped.add(run.id)
            return ""
        if "--log-failed" in args:
            return ""
        raise AssertionError(f"unhandled gh {args}")

    def rerun(self, args: list[str]) -> Any:
        by_job = args[2] == "--job"
        failed = "--failed" in args
        if ("job" if by_job else "failed" if failed else "run") in self.refused:
            return 1, "", "this workflow run cannot be retried"
        name = None
        for run in self.runs:
            if not by_job and run.id == args[2]:
                break
            name = next(
                (
                    job["name"]
                    for job in run.attempt.jobs
                    if by_job and str(job["id"]) == args[3]
                ),
                None,
            )
            if name:
                break
        if self.record(run)["status"] != "completed":
            return 1, "", "This workflow is already running"
        only = {name} if name else None
        if failed:
            jobs = run.attempt.jobs
            only = {job["name"] for job in jobs if job["kind"] not in (OK, SKIP)}
        self.begin(run, only, self.elapsed)
        return (1, "", "HTTP 502") if self.lost_reply else ""

    def said(self, *words: str) -> list[list[str]]:
        """Calls whose arguments start with these words, after git's -C ROOT."""
        found = []
        for argv in self.calls:
            args = argv[3:] if argv[0] == "git" else argv[1:]
            if [argv[0], *args][: len(words)] == list(words):
                found.append(args)
        return found

    def check(self, *argv: str, **limits: int) -> tuple[int, str]:
        output = io.StringIO()
        with (
            mock.patch.object(GATE, "run_command", self.run_command),
            mock.patch.object(GATE, "time", self),
            mock.patch.object(GATE, "random", random.Random(1)),
            mock.patch.object(GATE.Runner, "pause", lambda _, s: self.sleep(s)),
            mock.patch.object(GATE, "which_or_unrun", lambda name: name),
            mock.patch.object(GATE, "install_signal_handlers", lambda _: None),
            mock.patch.dict(os.environ),
            contextlib.redirect_stdout(output),
            contextlib.redirect_stderr(output),
        ):
            for name in list(os.environ):
                if name.startswith("BOB_MACOS_CI_"):
                    del os.environ[name]
            for name, seconds in limits.items():
                os.environ[f"BOB_MACOS_CI_{name.upper()}_SECONDS"] = str(seconds)
            code = GATE.main(list(argv))
        return code, output.getvalue()


class WorldTests(unittest.TestCase):
    """Whole checks against the simulated GitHub, on its controlled clock."""

    def setUp(self) -> None:
        self.world = World()
        self.world.plan = [
            Run(CI, Attempt(lint=OK)),
            Run(MAC, Attempt(seconds=1800, macos=OK)),
        ]

    def plan_mac(self, *attempts: Attempt, **options: Any) -> None:
        self.world.plan[1] = Run(MAC, *attempts, **options)

    def check(self, code: int, *argv: str, kept: bool = False, **limits: int) -> str:
        got, output = self.world.check(*argv, **limits)
        self.assertEqual(got, code, output)
        self.assertEqual(self.world.orphans, [], output)
        if "--landed" in argv:
            self.assertEqual(self.world.said("git", "push"), [])
            self.assertEqual(self.world.said("gh", "run", "cancel"), [])
        else:
            left = set(self.world.refs) - {"master"}
            self.assertEqual(len(left), 1 if kept else 0, output)
        return output

    def cancelled(self) -> list[str]:
        return [args[2] for args in self.world.said("gh", "run", "cancel")]

    def reruns(self) -> list[list[str]]:
        return self.world.said("gh", "run", "rerun")

    # Discovery and following

    def test_all_workflows_are_followed_together(self) -> None:
        output = self.check(0)
        self.assertIn("required job lint (success)", output)
        self.assertIn("required job macos (success)", output)
        self.assertLess(self.world.elapsed, 1900)
        self.assertEqual(self.world.said("gh", "run", "cancel"), [])

    def test_lookup_lag_does_not_hide_a_run(self) -> None:
        self.plan_mac(Attempt(macos=OK), listed_after=250)
        self.check(0)
        for args in self.world.said("gh", "api"):
            self.assertFalse(any("head_sha" in arg or SNAP in arg for arg in args))

    def test_an_unregistered_workflow_is_found_by_path(self) -> None:
        self.world.unregistered = {MAC}
        self.check(0)

    def test_a_missing_workflow_stops_at_the_discovery_deadline(self) -> None:
        self.world.plan = [Run(CI, Attempt(seconds=3000, lint=OK))]
        output = self.check(2)
        self.assertIn(f"no matching push run of {MAC}", output)
        self.assertLess(self.world.elapsed, 400)
        self.assertEqual(len(self.world.said("gh", "run", "cancel")), 1)

    def test_the_total_deadline_cancels_only_unfinished_runs(self) -> None:
        self.plan_mac(Attempt(seconds=9000, macos=OK))
        self.assertIn("the total deadline passed", self.check(2, total=3000))
        self.assertLess(self.world.elapsed, 3020)
        self.assertEqual(self.cancelled(), [self.world.plan[1].id])

    def test_a_real_failure_survives_every_limit(self) -> None:
        for limits in ({"total": 3000}, {}):
            with self.subTest(limits):
                self.setUp()
                self.world.plan[0] = Run(CI, Attempt(lint=FAIL))
                self.plan_mac(Attempt(seconds=9000, macos=OK))
                self.check(1, **limits)

    # Queueing and running

    def test_a_job_may_run_after_three_hours_in_the_queue(self) -> None:
        self.plan_mac(Attempt(queue=3 * 3600, seconds=5000, macos=OK))
        self.check(0)
        self.assertGreater(self.world.elapsed, 3 * 3600 + 5000)

    def test_the_queue_limit_counts_every_rerun(self) -> None:
        self.plan_mac(*(Attempt(seconds=5000, macos=MISS) for _ in range(4)))
        output = self.check(2)
        self.assertIn("the queue limit of 14400s passed while waiting for macos.yml", output)
        self.assertEqual(len(self.reruns()), 2)
        # The 600 seconds of the lint job are not queue time.
        self.assertGreater(self.world.elapsed, 15000)
        self.assertLess(self.world.elapsed, 15100)
        self.assertEqual(self.cancelled(), [self.world.plan[1].id])

    def test_the_run_limit_starts_with_the_newest_job(self) -> None:
        self.plan_mac(Attempt(queue=1000, seconds=9000, macos=OK))
        self.assertIn("the run limit of 5400s passed", self.check(2))
        self.assertGreater(self.world.elapsed, 1000 + 5400)
        self.assertLess(self.world.elapsed, 1000 + 5400 + 60)
        # A second job that starts later gets the full time for itself.
        self.setUp()
        self.world.plan = [
            Run(CI, Attempt(seconds=5000, lint=OK)),
            Run(MAC, Attempt(queue=4000, seconds=5000, macos=OK)),
        ]
        self.check(0)

    def test_an_hour_of_queueing_is_free(self) -> None:
        self.plan_mac(Attempt(queue=3600, seconds=1800, macos=OK))
        self.check(0)
        jobs = f"/actions/runs/{self.world.plan[1].id}/jobs"
        self.assertGreater(
            sum(endpoint_of(args).endswith(jobs) for args in self.world.said("gh")), 100
        )
        queued = [at for at in self.world.spent if 700 < at < 3600]
        self.assertEqual(queued, [])
        self.assertLess(len(self.world.spent), 25)

    def test_polls_are_slow_in_the_queue_and_fast_during_a_job(self) -> None:
        polls: list[float] = []
        original = self.world.answer

        def answer(args: list[str]) -> Any:
            if endpoint_of(args).endswith(f"/{self.world.plan[1].id}/jobs"):
                polls.append(self.world.elapsed)
            return original(args)

        def gaps(start: float, end: float) -> list[float]:
            seen = [at for at in polls if start < at < end]
            return [later - earlier for earlier, later in zip(seen, seen[1:])]

        for limits, waiting, working in (
            ({}, (36, 58), (12, 22)),
            ({"poll": 100}, (100, 104), (100, 104)),
        ):
            with self.subTest(limits):
                self.setUp()
                polls.clear()
                original = self.world.answer
                self.plan_mac(Attempt(queue=3600, seconds=1800, macos=OK))
                with mock.patch.object(self.world, "answer", answer):
                    self.check(0, **limits)
                for (low, high), found in (
                    (waiting, gaps(700, 3600)),
                    (working, gaps(3700, 5300)),
                ):
                    self.assertGreater(len(found), 10)
                    self.assertGreaterEqual(min(found), low)
                    self.assertLessEqual(max(found), high)

    # GitHub's rate limit

    def test_a_spent_quota_pauses_the_check(self) -> None:
        for label, start, end in (("startup", 0, 1500), ("polling", 900, 3300)):
            with self.subTest(label):
                self.setUp()
                self.world.spend_quota(start, end)
                output = self.check(0)
                self.assertIn("GitHub's API quota is spent; waiting", output)
                self.assertNotIn("gh auth login", output)
                self.assertGreater(self.world.elapsed, end)
                self.assertLess(self.world.elapsed, end + 1900)
                self.assertEqual(self.cancelled(), [])

    def test_a_secondary_limit_waits_as_long_as_github_asks(self) -> None:
        refusals: list[float] = []

        def refuse(args: list[str]) -> Any:
            if self.world.elapsed < 300 or refusals:
                return None
            refusals.append(self.world.elapsed)
            return refused(
                429, "You have exceeded a secondary rate limit.", retry_after="400"
            )

        self.world.refuse = refuse
        wait = re.search(r"quota is spent; waiting (\d+)s", self.check(0))
        self.assertTrue(wait and 400 < int(wait[1]) <= 415, wait)
        self.assertEqual(len(refusals), 1)

    def test_a_real_permission_error_stops_the_check(self) -> None:
        denied = refused(
            403, "Resource not accessible by personal access token",
            x_ratelimit_remaining="4000",
        )
        for label, start, pushes in (("startup", 0, 0), ("polling", 900, 2)):
            with self.subTest(label):
                self.setUp()
                self.world.refuse = lambda args: (
                    denied if args[0] == "api" and self.world.elapsed >= start else None
                )
                self.assertIn("run gh auth login", self.check(2))
                self.assertLess(self.world.elapsed, start + 80)
                self.assertEqual(len(self.world.said("git", "push")), pushes)

    def test_a_rerun_waits_out_the_quota(self) -> None:
        # The wait is longer than the time a rerun normally gets to appear.
        self.plan_mac(Attempt(seconds=900, macos=MISS), Attempt(lag=60, macos=OK))
        self.world.spend_quota(900, 2500, "run", "rerun")
        output = self.check(0)
        self.assertIn("GitHub's API quota is spent; waiting", output)
        self.assertEqual(self.world.said("gh", *PROBE), [PROBE])
        self.assertEqual(len(self.reruns()), 2)
        self.assertIn("waiting for attempt 2 to appear", output)

    def test_a_limit_is_judged_only_after_a_fresh_look(self) -> None:
        # The macOS job ends in time, while a rerun of the other run waits.
        self.world.plan = [
            Run(CI, Attempt(seconds=2100, lint=MISS), Attempt(lint=OK)),
            Run(MAC, Attempt(seconds=5000, macos=OK)),
        ]
        self.world.spend_quota(2000, 5600, "run", "rerun")
        self.check(0)
        self.assertGreater(self.world.elapsed, 5600)

    def test_a_job_that_starts_during_a_quota_wait_gets_its_full_time(self) -> None:
        self.plan_mac(Attempt(queue=13800, seconds=5000, macos=OK))
        self.world.spend_quota(13700, 17000)
        self.check(0)
        # The hour that the lint job ran unseen is not queue time either.
        self.setUp()
        self.world.plan = [
            Run(CI, Attempt(queue=400, seconds=3500, lint=OK)),
            Run(MAC, Attempt(queue=17600, macos=OK)),
        ]
        self.world.spend_quota(300, 3800)
        self.check(0)

    def test_a_quota_reset_after_the_total_deadline_is_not_awaited(self) -> None:
        self.world.spend_quota(900, 4000)
        output = self.check(2, total=2000, kept=True)
        self.assertIn("no time is left to wait for its reset", output)
        self.assertLess(self.world.elapsed, 1100)

    def test_a_quota_that_never_returns_stops_at_the_queue_limit(self) -> None:
        self.world.refuse = lambda args: refused(429, "Too many requests")
        self.check(2)
        self.assertLess(self.world.elapsed, 14400 + 3700)
        self.assertEqual(self.world.said("git", "push"), [])

    # Cancelling

    def stop_early(self, code: int = 2, **options: Any) -> str:
        """A check whose macOS run is still going when the total time ends."""
        self.plan_mac(Attempt(seconds=9000, macos=OK))
        return self.check(code, total=1000, **options)

    def test_cleanup_waits_for_a_quota_that_resets_in_time(self) -> None:
        self.world.spend_quota(995, 1060)
        self.stop_early()
        self.assertEqual(set(self.cancelled()), {self.world.plan[1].id})
        self.assertEqual(len(self.cancelled()), 2)

    def test_a_run_that_cannot_be_cancelled_keeps_its_branch(self) -> None:
        for label, refusal, tries in (
            ("late quota", None, 1),
            ("permission", refused(403, "Must have admin rights"), 1),
            ("outage", refused(502, "Server Error"), 5),
        ):
            with self.subTest(label):
                self.setUp()
                self.world.refuse = lambda args: (
                    refusal if args[:2] == ["run", "cancel"] else None
                )
                if refusal is None:
                    self.world.spend_quota(995, 3000)
                output = self.stop_early(kept=True)
                run_id = self.world.plan[1].id
                self.assertGreaterEqual(len(self.cancelled()), tries)
                self.assertIn(f"/actions/runs/{run_id}\n", output)
                self.assertIn(f"gh run cancel {run_id} --repo {REPO}\n", output)
                self.assertIn("git push origin :refs/heads/ci/precommit/", output)
                self.assertLess(self.world.elapsed, 1000 + 130)
                self.assertEqual(len(self.world.said("git", "push")), 1)

    def test_a_cancel_is_tried_again(self) -> None:
        self.world.refuse = lambda args: (
            refused(502, "Server Error")
            if args[:2] == ["run", "cancel"] and self.world.elapsed < 1030
            else None
        )
        self.stop_early()
        self.assertGreater(len(self.cancelled()), 1)

    def test_a_run_that_ends_before_its_cancel_is_no_problem(self) -> None:
        self.plan_mac(Attempt(macos=OK))
        record = self.world.record

        def late(run: Run) -> dict[str, Any]:
            """Hide the end of the macOS run until something tries to cancel it."""
            found = record(run)
            if run is self.world.plan[1] and not self.cancelled():
                found.update(status="in_progress", conclusion=None)
            return found

        with mock.patch.object(self.world, "record", late):
            self.check(2, total=1000)
        self.assertEqual(self.cancelled(), [self.world.plan[1].id])

    def test_an_interrupt_right_after_the_push_cancels_the_new_runs(self) -> None:
        self.world.interrupt_after_push = True
        self.assertIn("interrupted by SIGTERM", self.check(2))
        self.assertEqual(self.cancelled(), [run.id for run in self.world.plan])

    def interrupt(self, workflows: int = 2, code: int = 2, **options: Any) -> str:
        """A check that gets SIGTERM as soon as its push is done."""
        self.world.interrupt_after_push = True
        if workflows == 1:
            self.world.gate_text = json.dumps({"workflows": TWO_WORKFLOWS["workflows"][1:]})
            self.world.plan = self.world.plan[1:]
        return self.check(code, **options)

    def assert_recovery(self, output: str, unseen: tuple[str, ...], *stuck: Run) -> None:
        """The output says which runs may be left and how to end them safely."""
        ((branch, sha),) = set(self.world.refs.items()) - {("master", LANDED)}
        ref = f"refs/heads/{branch}"
        said = [line.removeprefix("macos-ci-check: ") for line in output.splitlines()]
        for run in stuck:
            self.assertIn(f"run https://github.com/{REPO}/actions/runs/{run.id}", said)
        (start,) = [n for n, line in enumerate(said) if line.startswith("did not delete")]
        said = said[start:]
        steps = [
            f"repository {REPO}",
            f"remote branch {branch}",
            f"snapshot SHA {SNAP}",
            *(f"gh run cancel {run.id} --repo {REPO}" for run in stuck),
        ]
        if unseen:
            steps += [
                f"gh run list --repo {REPO} --branch {branch} --event push "
                "--json databaseId,workflowName,headSha,status,url",
                f"gh run cancel <run-id> --repo {REPO}",
            ]
        steps.append(
            f"git ls-remote --heads origin {ref} && git push origin :{ref} "
            f"--force-with-lease={ref}:{SNAP} && git ls-remote --heads origin {ref}"
        )
        self.assertEqual([line for line in said if line in steps], steps, output)
        named = [line for line in said if line.startswith("no run was seen for ")]
        self.assertEqual(len(named), 1 if unseen else 0, output)
        for file in (CI, MAC) if unseen else ():
            self.assertEqual(file in named[0], file in unseen, output)

    def test_an_interrupt_before_a_run_is_listed_still_cancels_it(self) -> None:
        for workflows in (1, 2):
            for lag in (5, 60):
                with self.subTest(workflows=workflows, lag=lag):
                    self.setUp()
                    self.plan_mac(Attempt(seconds=1800, macos=OK), listed_after=lag)
                    self.interrupt(workflows)
                    self.assertEqual(
                        self.cancelled(), [run.id for run in self.world.plan]
                    )
                    self.assertEqual(len(self.world.deleted), 1)
                    self.assertLess(self.world.elapsed, lag + 45)

    def test_a_known_run_is_cancelled_before_the_search_goes_on(self) -> None:
        self.plan_mac(Attempt(seconds=1800, macos=OK), listed_after=60)
        cancels: list[float] = []
        self.world.refuse = lambda args: (
            cancels.append(self.world.elapsed) if args[:2] == ["run", "cancel"] else None
        )
        self.interrupt()
        self.assertLess(cancels[0], 30)
        self.assertGreater(cancels[1], 60)

    def test_an_interrupt_with_a_spent_quota_keeps_the_branch(self) -> None:
        for workflows in (1, 2):
            with self.subTest(workflows=workflows):
                self.setUp()
                # GitHub says that the quota returns long after the cleanup time.
                self.world.spend_quota(9, 1200)
                self.world.refuse = self.after_push(self.world.refuse)
                output = self.interrupt(workflows, kept=True)
                unseen = (CI, MAC)[-workflows:]
                self.assert_recovery(output, unseen)
                # Asking again before the reset would only be refused again.
                self.assertLess(self.world.elapsed, 40)
                refusals = [args for args in self.world.said("gh", "api") if "-f" in args]
                self.assertLessEqual(len(refusals) - workflows, workflows)

    def after_push(self, refuse: Callable[[list[str]], Any]) -> Callable[[list[str]], Any]:
        """The same refusals, but none before the snapshot is on origin."""
        return lambda args: refuse(args) if self.snapshots() else None

    def test_an_interrupt_waits_for_a_quota_that_resets_in_time(self) -> None:
        self.world.spend_quota(9, 60)
        self.world.refuse = self.after_push(self.world.refuse)
        self.interrupt()
        self.assertEqual(self.cancelled(), [run.id for run in self.world.plan])
        self.assertGreater(self.world.elapsed, 60)
        self.assertLess(self.world.elapsed, 130)

    def test_a_search_that_never_answers_ends_with_the_cleanup_time(self) -> None:
        def outage(args: list[str]) -> Any:
            lists_mac = endpoint_of(args).endswith("/runs") and MAC in endpoint_of(args)
            return refused(502, "Server Error") if lists_mac else None

        for label, refuse, lag in (
            ("outage", outage, 0),
            ("late listing", lambda _args: None, 9000),
        ):
            for total in (None, 100):
                with self.subTest(label, total=total):
                    self.setUp()
                    self.world.refuse = self.after_push(refuse)
                    self.world.plan[0] = Run(CI, Attempt(seconds=1800, lint=OK))
                    self.plan_mac(Attempt(seconds=9000, macos=OK), listed_after=lag)
                    if total:
                        output = self.check(2, kept=True, total=total)
                    else:
                        output = self.interrupt(kept=True)
                    # The run that GitHub did show is gone, whatever hides the other.
                    self.assertEqual(self.cancelled(), [self.world.plan[0].id])
                    self.assert_recovery(output, (MAC,))
                    self.assertLess(self.world.elapsed, (total or 20) + 125)
                    searches = [
                        args
                        for args in self.world.said("gh", "api")
                        if endpoint_of(args).endswith(f"/{MAC}/runs")
                    ]
                    self.assertGreater(len(searches), 5)

    def test_a_listed_run_without_readable_jobs_is_still_cancelled(self) -> None:
        spent = {"x_ratelimit_remaining": "0", "x_ratelimit_reset": str(int(START + 9000))}
        for label, refusal in (
            ("outage", refused(502, "Server Error")),
            ("quota", refused(403, "API rate limit exceeded", **spent)),
        ):
            for position in (0, 1):
                for cancel_works in (True, False):
                    with self.subTest(label, position=position, cancel=cancel_works):
                        self.setUp()
                        hidden, other = (
                            self.world.plan[position],
                            self.world.plan[1 - position],
                        )

                        def refuse(args: list[str]) -> Any:
                            jobs = endpoint_of(args).endswith(f"/{hidden.id}/jobs")
                            cancel = args[:3] == ["run", "cancel", hidden.id]
                            unwell = jobs or cancel and not cancel_works
                            return refusal if unwell and hidden.id else None

                        self.world.refuse = refuse
                        output = self.interrupt(kept=not cancel_works)
                        self.assertEqual(
                            set(self.cancelled()), {hidden.id, other.id}
                        )
                        self.assertIn(other.id, self.world.stopped)
                        self.assertLess(self.world.elapsed, 150)
                        if cancel_works:
                            self.assertEqual(len(self.world.deleted), 1)
                        else:
                            self.assert_recovery(output, (), hidden)

    def test_a_run_with_another_identity_is_never_cancelled(self) -> None:
        for listing in (
            {"head_sha": "9" * 40},
            {"head_branch": "ci/precommit/other"},
            {"event": "workflow_dispatch"},
            {"path": ".github/workflows/other.yml"},
        ):
            with self.subTest(listing):
                self.setUp()
                self.plan_mac(Attempt(seconds=1800, macos=OK), listing=listing)
                output = self.interrupt(kept=True)
                self.assertEqual(self.cancelled(), [self.world.plan[0].id])
                self.assertNotIn(f"cancel {self.world.plan[1].id}", output)
                self.assert_recovery(output, (MAC,))

    def test_a_run_that_changes_identity_is_never_cancelled(self) -> None:
        record = self.world.record

        def viewed(run: Run) -> dict[str, Any]:
            """The listing matches, but the run itself names another commit."""
            found = record(run)
            asked = endpoint_of(self.world.calls[-1][1:])
            if run is self.world.plan[1] and asked.endswith(f"/runs/{run.id}"):
                found["head_sha"] = "9" * 40
            return found

        with mock.patch.object(self.world, "record", viewed):
            output = self.interrupt(kept=True)
        self.assertEqual(self.cancelled(), [self.world.plan[0].id])
        self.assert_recovery(output, (MAC,))

    def test_only_a_full_search_with_clear_answers_rules_a_run_out(self) -> None:
        def interrupt(runner: Any) -> None:
            runner.handle_signal(signal.SIGTERM, None)

        def outage(start: float, end: float) -> Callable[[list[str]], Any]:
            return lambda args: (
                refused(502, "Server Error")
                if endpoint_of(args).endswith("/runs") and start < self.world.elapsed < end
                else None
            )

        for label, refuse, events, kept in (
            ("no run in the whole time", outage(0, 0), [], False),
            ("no answer at the end", outage(200, 9000), [], True),
            ("an answer during cleanup", outage(200, 350), [], False),
            ("an earlier outage", outage(100, 200), [], False),
            ("cut off early", outage(0, 0), [(100, interrupt)], True),
            ("cut off just before the end", outage(0, 0), [(290, interrupt)], False),
        ):
            with self.subTest(label):
                self.setUp()
                self.world.plan = [Run(CI, Attempt(seconds=3000, lint=OK))]
                self.world.refuse = self.after_push(refuse)
                self.world.events = events
                output = self.check(2, kept=kept)
                self.assertEqual(self.cancelled(), [self.world.plan[0].id])
                self.assertLess(self.world.elapsed, 330 + 125)
                if kept:
                    self.assert_recovery(output, (MAC,))
                else:
                    self.assertNotIn("recover with", output)

    def test_a_push_that_never_landed_leaves_nothing_to_look_for(self) -> None:
        for interrupted in (False, True):
            for quota in (False, True):
                with self.subTest(interrupted=interrupted, quota=quota):
                    self.setUp()
                    self.world.push_fails = True
                    self.world.interrupt_after_push = interrupted
                    if quota:
                        self.world.spend_quota(9, 1200)
                        self.world.refuse = self.after_push(self.world.refuse)
                    output = self.check(2)
                    self.assertNotIn("recover with", output)
                    self.assertLess(self.world.elapsed, 40)

    def test_a_moved_branch_is_never_deleted(self) -> None:
        for lag, unseen in ((0, ()), (9000, (MAC,))):
            with self.subTest(lag=lag):
                self.setUp()
                self.plan_mac(Attempt(seconds=1800, macos=OK), listed_after=lag)

                def move(_runner: Any) -> None:
                    (branch,) = set(self.world.refs) - {"master"}
                    self.world.refs[branch] = "7" * 40

                self.world.events = [(20, move)]
                self.interrupt(kept=True)
                self.assertEqual(self.world.deleted, {})
                self.assertIn("7" * 40, self.world.refs.values())

    def test_missing_jobs_and_steps_are_unverified(self) -> None:
        self.plan_mac(Attempt(other=OK))
        self.assertIn("job macos (not present)", self.check(2))
        renamed = json.loads(json.dumps(TWO_WORKFLOWS))
        renamed["workflows"][1]["jobs"][0]["steps"].append("Install")
        self.setUp()
        with mock.patch.object(self.world, "steps", lambda *_: [step_record("Build")]):
            self.assertIn("macos / Test (not present)", self.check(2))

    def test_a_missing_or_malformed_gate_file_pushes_nothing(self) -> None:
        for text, message in (("", "cannot read"), ("{}", "malformed")):
            with self.subTest(message):
                self.world.gate_text = text
                self.assertIn(message, self.check(2))
                self.assertEqual(self.world.said("git", "push"), [])

    # Runner misses

    def test_a_delayed_retry_keeps_finished_siblings(self) -> None:
        self.plan_mac(
            Attempt(seconds=900, macos=MISS, extra=OK),
            Attempt(lag=60, macos=OK, extra=OK),
        )
        output = self.check(0)
        first, second = self.world.plan[1].attempts
        self.assertEqual(
            [args[2:4] for args in self.reruns()],
            [["--job", str(first.jobs[0]["id"])]],
        )
        self.assertEqual(second.jobs[1]["began"], first.jobs[1]["began"])
        self.assertIn("retry 1 of 4", output)
        self.assertIn("waiting for attempt 2 to appear", output)

    def test_a_copied_old_result_is_never_accepted(self) -> None:
        self.plan_mac(
            Attempt(macos=MISS, extra=OK),
            Attempt(macos=OK, extra=OK),
        )
        self.world.stale_copy = True
        self.assertIn("no new result for rerun jobs: macos", self.check(2))
        self.assertEqual(len(self.reruns()), 1)

    def test_a_sibling_left_out_of_the_new_attempt_still_counts(self) -> None:
        gate = json.loads(self.world.gate_text)
        gate["workflows"][1]["jobs"].append({"name": "extra", "steps": ["Work"]})
        self.world.gate_text = json.dumps(gate)
        self.plan_mac(Attempt(macos=MISS, extra=OK), Attempt(macos=OK))
        self.check(0)

    def test_an_attempt_that_never_appears_is_unverified(self) -> None:
        self.plan_mac(Attempt(macos=MISS), Attempt(lag=9000, macos=OK))
        # GitHub took the rerun, so it may still start: keep the branch.
        output = self.check(2, kept=True)
        self.assertIn("attempt 2 never appeared", output)
        self.assertIn("gh run cancel", output)

    def test_retries_stop_after_four(self) -> None:
        self.plan_mac(*(Attempt(seconds=900, macos=MISS) for _ in range(6)))
        output = self.check(2)
        self.assertEqual(len(self.reruns()), 4)
        self.assertIn("not retried: already retried 4 times", output)

    def test_real_and_mixed_failures_are_never_retried(self) -> None:
        for label, lint, mac in (
            ("real", {"lint": OK}, {"macos": FAIL}),
            ("same workflow", {"lint": OK}, {"macos": MISS, "extra": FAIL}),
            ("other workflow", {"lint": FAIL}, {"macos": MISS}),
        ):
            with self.subTest(label):
                self.setUp()
                self.world.plan = [
                    Run(CI, Attempt(seconds=1800, **lint)),
                    Run(MAC, Attempt(seconds=900, **mac)),
                ]
                self.check(1)
                self.assertEqual(self.reruns(), [])

    def test_only_confirmed_misses_are_retried(self) -> None:
        self.plan_mac(Attempt(macos=MISS, extra=CUT))
        self.assertIn("also unverified: extra (cancelled)", self.check(2))
        self.assertEqual(self.reruns(), [])
        for message in ("The run was canceled by @someone.", ""):
            with self.subTest(message):
                self.setUp()
                self.world.annotations[MISS] = message
                self.plan_mac(Attempt(macos=MISS))
                self.assertIn("did not report a missing hosted runner", self.check(2))
                self.assertEqual(self.reruns(), [])

    def targets(self) -> list[list[str]]:
        """What each rerun asked for, without the command and the repository."""
        return [args[2 : args.index("--repo")] for args in self.reruns()]

    def test_several_misses_keep_the_finished_jobs(self) -> None:
        # With the green job repeated, the second attempt would miss its Mac.
        self.plan_mac(
            Attempt(seconds=900, macos=MISS, extra=MISS, done=OK, after=SKIP),
            Attempt(macos=OK, extra=OK, done=MISS, after=OK),
        )
        self.check(0)
        run = self.world.plan[1]
        self.assertEqual(self.targets(), [[run.id, "--failed"]])
        first, second = run.attempts
        self.assertEqual(
            [new["began"] == old["began"] for old, new in zip(first.jobs, second.jobs)],
            [False, False, True, False],
        )

    def test_a_copied_miss_is_never_accepted(self) -> None:
        self.plan_mac(Attempt(macos=MISS, extra=MISS), Attempt(macos=OK, extra=OK))
        self.world.stale_copy = True
        self.assertIn("no new result for rerun jobs: extra, macos", self.check(2))

    def test_a_refused_partial_rerun_falls_back_to_the_workflow(self) -> None:
        for refused_kind, missed in (("job", 1), ("failed", 2)):
            with self.subTest(refused_kind):
                self.setUp()
                names = ("macos", "extra")[:missed]
                self.plan_mac(
                    Attempt(**dict.fromkeys(names, MISS)),
                    Attempt(**dict.fromkeys(names, OK)),
                )
                self.world.refused = (refused_kind,)
                self.check(0)
                run = self.world.plan[1]
                job = str(run.attempts[0].jobs[0]["id"])
                partial = ["--job", job] if missed == 1 else [run.id, "--failed"]
                self.assertEqual(self.targets(), [partial, [run.id]])

    def test_a_refused_rerun_is_unverified(self) -> None:
        self.plan_mac(Attempt(macos=MISS), Attempt(macos=OK))
        self.world.refused = ("job", "run")
        self.assertIn("GitHub refused the rerun", self.check(2))

    def test_a_rerun_with_a_lost_reply_is_not_repeated(self) -> None:
        self.plan_mac(Attempt(macos=MISS), Attempt(macos=OK))
        self.world.lost_reply = True
        self.check(0)
        self.assertEqual(len(self.reruns()), 1)

    # Reusing a green tree

    def seed_green(self, *files: str, began: float = -3600, **options: Any) -> list[Run]:
        jobs = {CI: LINT_JOB, MAC: MAC_JOB}
        identity = {"sha": GREEN, "branch": PRECOMMIT, **options}
        return [
            self.world.seed(Run(file, Attempt(**{jobs[file]: OK}), **identity), began)
            for file in files or (CI, MAC)
        ]

    def test_a_green_tree_is_reused_without_a_push(self) -> None:
        for branch in (PRECOMMIT, "master"):
            with self.subTest(branch):
                self.setUp()
                runs = self.seed_green(branch=branch)
                output = self.check(0)
                self.assertIn(f"tested SHA {GREEN}", output)
                for run in runs:
                    self.assertIn(f"/actions/runs/{run.id}", output)
                self.assertEqual(self.world.said("git", "push"), [])
                self.assertEqual(self.world.said("git", "commit-tree"), [])

    def test_fresh_ignores_a_green_tree(self) -> None:
        self.seed_green()
        self.check(0, "--fresh")
        self.assertEqual(len(self.world.said("git", "push")), 2)

    def test_untrusted_greens_are_not_reused(self) -> None:
        for label, listing in (
            ("different files", {"head_commit": {"id": GREEN, "tree_id": "9" * 40}}),
            ("different commit", {"head_commit": {"id": HEAD, "tree_id": TREE}}),
            ("no commit", {"head_commit": None}),
            ("pull request", {"event": "pull_request"}),
            ("fork", {"head_repository": {"full_name": "someone/fork"}}),
            ("no repository", {"head_repository": None}),
            ("no start time", {"run_started_at": None}),
            ("other branch", {"head_branch": "ci/full/x"}),
            ("too old", {"created_at": stamp(START - GATE.REUSE_SECONDS - 60)}),
        ):
            with self.subTest(label):
                self.setUp()
                self.seed_green(listing=listing)
                self.assertIn("no reusable green run", self.check(0))
                self.assertEqual(len(self.world.said("git", "push")), 2)

    def test_partial_greens_are_not_reused(self) -> None:
        def one_workflow() -> None:
            self.seed_green(CI)

        def split_across_commits() -> None:
            self.seed_green(CI)
            self.seed_green(MAC, sha="3" * 40)

        def split_across_branches() -> None:
            self.seed_green(CI)
            self.seed_green(MAC, branch="master")

        def skipped_job() -> None:
            self.seed_green(CI)
            identity = {"sha": GREEN, "branch": PRECOMMIT}
            self.world.seed(Run(MAC, Attempt(macos=SKIP), **identity), -3600)

        for seed in (
            one_workflow,
            split_across_commits,
            split_across_branches,
            skipped_job,
        ):
            with self.subTest(seed.__name__):
                self.setUp()
                seed()
                self.check(0)
                self.assertEqual(len(self.world.said("git", "push")), 2)

    def test_only_a_later_real_failure_overrides_a_green(self) -> None:
        for kind, began, pushes in (
            (FAIL, -1200, 2),
            (FAIL, -100, 2),  # still running, with one job already red
            (FAIL, -9000, 0),
            (MISS, -1200, 0),
        ):
            with self.subTest(kind=kind, began=began):
                self.setUp()
                self.seed_green()
                later = Run(MAC, Attempt(macos=kind), sha="4" * 40, branch="master")
                self.world.seed(later, began)
                self.check(0)
                self.assertEqual(len(self.world.said("git", "push")), pushes)

    # Joining an unfinished run

    def seed_unfinished(
        self, *mac: Attempt, began: float = -300, branch: str = PRECOMMIT
    ) -> Run:
        """Another check's runs of these files; the macOS run is still going."""
        identity = {"sha": GREEN, "branch": branch}
        self.world.refs[branch] = GREEN
        self.world.seed(Run(CI, Attempt(seconds=100, lint=OK), **identity), began)
        attempts = mac or (Attempt(seconds=1800, macos=OK),)
        return self.world.seed(Run(MAC, *attempts, **identity), began)

    def owner_leaves(self, at: float) -> None:
        self.world.events.append((at, lambda _: self.world.refs.pop(PRECOMMIT)))

    def snapshots(self) -> list[list[str]]:
        return [args for args in self.world.said("git", "push") if SNAP in args[-1]]

    def test_an_unfinished_run_is_joined(self) -> None:
        for branch in (PRECOMMIT, "master"):
            with self.subTest(branch):
                self.setUp()
                run = self.seed_unfinished(branch=branch)
                output = self.check(0)
                self.assertIn(f"at SHA {GREEN} on {branch}", output)
                self.assertIn(f"/actions/runs/{run.id}", output)
                self.assertIn("required job macos (success)", output)
                self.assertEqual(self.snapshots() + self.cancelled(), [])
                self.assertLess(self.world.elapsed, 1600)
                # The branch goes only after the run ended, and master never does.
                gone = [PRECOMMIT] if branch == PRECOMMIT else []
                self.assertEqual(list(self.world.deleted), gone)
                self.assertTrue(all(at >= 1500 for at in self.world.deleted.values()))

    def test_the_owner_of_a_joined_run_may_delete_the_branch_first(self) -> None:
        self.seed_unfinished()
        self.owner_leaves(1500)
        self.check(0)
        self.assertEqual(self.world.said("git", "push"), [])

    def test_a_joined_run_that_fails_is_a_failure(self) -> None:
        self.seed_unfinished(Attempt(seconds=900, macos=FAIL), began=0)
        self.check(1)
        self.assertEqual(self.snapshots(), [])
        self.assertEqual(list(self.world.deleted), [PRECOMMIT])

    def test_a_joined_branch_stays_while_a_rerun_may_still_start(self) -> None:
        # The lint job fails after GitHub took a macOS rerun that never shows up.
        identity = {"sha": GREEN, "branch": PRECOMMIT}
        self.world.refs[PRECOMMIT] = GREEN
        lint = Attempt(queue=1100, seconds=200, lint=FAIL)
        self.world.seed(Run(CI, lint, **identity), -300)
        attempts = Attempt(seconds=900, macos=MISS), Attempt(lag=9000, macos=OK)
        self.world.seed(Run(MAC, *attempts, **identity), -300)
        self.assertIn("attempt 2 never appeared", self.check(1, kept=True))
        self.assertEqual(self.world.deleted, {})

    def test_a_joined_run_that_its_owner_cancels_is_replaced(self) -> None:
        for label, kind in (("queued", MISS), ("running", CUT)):
            with self.subTest(label):
                self.setUp()
                self.world.annotations[MISS] = "The run was canceled by @someone."
                self.seed_unfinished(Attempt(seconds=900, macos=kind))
                self.owner_leaves(605)
                output = self.check(0)
                self.assertIn("the joined run ended without a result", output)
                self.assertEqual(len(self.snapshots()), 1)
                self.assertEqual(self.reruns() + self.cancelled(), [])

    def test_the_owner_of_a_joined_run_reruns_a_miss_first(self) -> None:
        run = self.seed_unfinished(
            Attempt(seconds=900, macos=MISS),
            Attempt(seconds=900, macos=MISS),
            Attempt(lag=20, macos=OK),
        )
        request = ["run", "rerun", run.id, "--failed"]
        for at in (680, 680 + 900 + 80):
            self.world.events.append((at, lambda _: self.world.rerun(request)))
        self.assertIn("waiting for its own check to rerun it", self.check(0))
        self.assertEqual(self.reruns() + self.snapshots(), [])

    def test_a_joined_run_without_an_owner_is_rerun(self) -> None:
        run = self.seed_unfinished(
            Attempt(seconds=900, macos=MISS),
            Attempt(seconds=900, macos=MISS),
            Attempt(macos=OK),
        )
        self.check(0)
        jobs = [str(attempt.jobs[0]["id"]) for attempt in run.attempts]
        self.assertEqual(self.targets(), [["--job", jobs[0]], ["--job", jobs[1]]])
        # Each miss first left its owner two minutes.
        self.assertGreater(run.attempts[1].began, 600 + 120)
        self.assertGreater(run.attempts[2].began, run.attempts[1].ended + 120)
        self.assertEqual(self.snapshots(), [])

    def test_a_joined_miss_on_a_deleted_branch_is_replaced(self) -> None:
        self.seed_unfinished(Attempt(seconds=900, macos=MISS))
        self.owner_leaves(1)
        self.assertIn("no longer points at", self.check(0))
        self.assertEqual(len(self.snapshots()), 1)
        self.assertEqual(self.reruns(), [])

    def test_a_joined_run_is_left_as_soon_as_it_cannot_pass(self) -> None:
        identity = {"sha": GREEN, "branch": "master"}
        self.world.seed(Run(CI, Attempt(seconds=500, lint=CUT), **identity), -300)
        self.world.seed(Run(MAC, Attempt(queue=9000, macos=OK), **identity), -300)
        self.check(0)
        self.assertEqual(len(self.snapshots()), 1)
        self.assertLess(self.world.elapsed, 2300)

    def test_a_joined_run_is_never_cancelled(self) -> None:
        def interrupt(runner: Any) -> None:
            runner.handle_signal(signal.SIGTERM, None)

        for label, events, limits in (
            ("interrupt", [(500, interrupt)], {}),
            ("deadline", [], {"total": 500}),
            ("queue limit", [], {"queue": 500}),
        ):
            with self.subTest(label):
                self.setUp()
                self.world.events = events
                self.seed_unfinished(Attempt(queue=9000, macos=OK))
                self.check(2, kept=True, **limits)
                self.assertEqual(self.world.said("git", "push"), [])
                self.assertEqual(self.cancelled(), [])

    def test_an_interrupt_after_a_joined_run_cancels_only_the_new_runs(self) -> None:
        self.seed_unfinished(Attempt(seconds=900, macos=CUT))
        self.owner_leaves(605)
        self.world.interrupt_after_push = True
        self.check(2)
        self.assertEqual(self.cancelled(), [run.id for run in self.world.plan])

    def test_queue_time_in_a_joined_run_counts(self) -> None:
        self.world.annotations[MISS] = "The run was canceled by @someone."
        self.seed_unfinished(Attempt(seconds=3 * 3600, macos=MISS))
        self.owner_leaves(3 * 3600 - 300)
        self.plan_mac(Attempt(queue=2 * 3600, macos=OK))
        self.assertIn("the queue limit of 14400s passed", self.check(2))
        self.assertEqual(len(self.snapshots()), 1)
        self.assertLess(self.world.elapsed, 14400 + 900)

    def test_unusable_unfinished_runs_are_not_joined(self) -> None:
        def only_one_workflow() -> None:
            identity = {"sha": GREEN, "branch": "master"}
            self.world.seed(Run(MAC, Attempt(macos=OK), **identity), -300)

        def other_files() -> None:
            identity = {"sha": GREEN, "branch": "master", "tree": "9" * 40}
            for file, job in ((CI, LINT_JOB), (MAC, MAC_JOB)):
                self.world.seed(Run(file, Attempt(**{job: OK}), **identity), -300)

        def finished_part_not_green() -> None:
            identity = {"sha": GREEN, "branch": "master"}
            self.world.seed(Run(CI, Attempt(seconds=100, lint=MISS), **identity), -300)
            self.world.seed(Run(MAC, Attempt(macos=OK), **identity), -300)

        def already_red() -> None:
            self.seed_unfinished(Attempt(macos=FAIL, extra=OK), branch="master")

        for seed, argv in (
            (only_one_workflow, []),
            (other_files, []),
            (finished_part_not_green, []),
            (already_red, []),
            (lambda: self.seed_unfinished(branch="ci/full/x"), []),
            (lambda: self.seed_unfinished(branch="master"), ["--fresh"]),
        ):
            with self.subTest(getattr(seed, "__name__", seed), argv=argv):
                self.setUp()
                seed()
                self.world.refs = {"master": LANDED}
                self.assertNotIn("joining", self.check(0, *argv))
                self.assertEqual(len(self.snapshots()), 1)

    # Landed commits

    def seed_landed(self, *mac: Attempt, began: float = -30) -> Run:
        identity = {"sha": LANDED, "branch": "master"}
        self.world.seed(Run(CI, Attempt(lint=OK), **identity), began)
        attempts = mac or (Attempt(seconds=1800, macos=OK),)
        return self.world.seed(Run(MAC, *attempts, **identity), began)

    def test_landed_stops_on_a_file_match(self) -> None:
        self.seed_green()
        self.seed_landed()
        output = self.check(0, "--landed")
        self.assertIn(f"tested SHA {GREEN}", output)
        self.assertIn("only the files matched", output)
        self.assertLess(self.world.elapsed, 60)
        for command in ("status", "write-tree", "commit-tree"):
            self.assertEqual(self.world.said("git", command), [])

    def test_landed_does_not_join_a_run_of_the_same_files(self) -> None:
        other = self.seed_unfinished()
        self.seed_landed()
        self.assertNotIn(f"/actions/runs/{other.id}", self.check(0, "--landed"))
        self.assertEqual(self.world.refs[PRECOMMIT], GREEN)

    def test_landed_never_overrides_its_own_failure(self) -> None:
        # Finished, still running, and older than the green run it must outrank.
        for began in (-1200, -100, -5000):
            with self.subTest(began=began):
                self.setUp()
                self.seed_green()
                self.seed_landed(Attempt(macos=FAIL), began=began)
                self.assertNotIn("only the files matched", self.check(1, "--landed"))

    def test_landed_follows_the_exact_push_with_retries(self) -> None:
        self.seed_landed(Attempt(seconds=900, macos=MISS), Attempt(macos=OK))
        output = self.check(0, "--landed", "HEAD~2")
        self.assertIn("no reusable green run", output)
        self.assertEqual(len(self.reruns()), 1)
        self.assertEqual(self.world.said("git", "rev-parse", "--verify")[0][-1], "HEAD~2^{commit}")

    def test_landed_fresh_requires_the_exact_sha(self) -> None:
        self.seed_green()
        self.seed_landed()
        output = self.check(0, "--landed", "--fresh")
        self.assertNotIn(GREEN, output)
        self.assertGreater(self.world.elapsed, 1700)

    def test_landed_does_not_retry_a_superseded_run(self) -> None:
        self.seed_landed(Attempt(seconds=900, macos=MISS), Attempt(macos=OK))
        self.world.refs["master"] = "5" * 40
        self.assertIn("master no longer points at", self.check(2, "--landed"))
        self.assertEqual(self.reruns(), [])

    def test_landed_refuses_an_unpushed_commit_quickly(self) -> None:
        self.seed_green()
        self.world.refs["master"] = "5" * 40
        self.assertIn("push it first", self.check(2, "--landed"))
        self.assertLess(self.world.elapsed, 60)

    def test_landed_deadline_leaves_the_run_alone(self) -> None:
        self.seed_landed(Attempt(seconds=9000, macos=OK))
        self.check(2, "--landed")

    def test_bad_arguments_are_refused(self) -> None:
        for argv in (["--nope"], ["extra"], ["--landed", ""], ["--landed=-x"], ["--land"]):
            with self.subTest(argv=argv):
                self.assertIn("Usage:", self.check(2, *argv))
                self.assertEqual(self.world.calls, [])


class RealGitWorld(World):
    """The simulated GitHub, with a real checkout behind the local git commands."""

    LOCAL = {
        "rev-parse", "status", "read-tree", "add", "write-tree", "commit-tree",
        "show", "merge-base", "merge-tree",
    }

    def __init__(self, work: Path) -> None:
        super().__init__()
        self.work = work
        self.index: str | None = None
        self.old_git = False

    def run_command(
        self, runner: Any, argv: list[str], **options: Any
    ) -> subprocess.CompletedProcess[str]:
        self.index = options.get("index_file")
        return super().run_command(runner, argv, **options)

    def git(self, args: list[str]) -> Any:
        if args[0] == "push" and not args[-1].startswith(":"):
            sha = args[-1].partition(":")[0]
            for run in self.plan:
                run.identity["tree"] = self.local("rev-parse", f"{sha}^{{tree}}")
        if args[0] not in self.LOCAL or "--show-toplevel" in args:
            return super().git(args)
        if self.old_git and args[0] == "merge-tree":
            return 129, "", "error: unknown option `merge-base=...'"
        done = self.real(*args)
        return done.returncode, done.stdout, done.stderr

    def real(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            ["git", "-C", str(self.work), *args],
            env=GATE.child_env(self.index),
            capture_output=True,
            text=True,
        )

    def local(self, *args: str) -> str:
        """Run git as the person or agent who works in the checkout."""
        self.index = None
        done = self.real(*args)
        if done.returncode:
            raise AssertionError(f"git {args}: {done.stdout}{done.stderr}")
        return done.stdout.strip()


class CleanRebaseTests(unittest.TestCase):
    """A green snapshot, then a rebase: the merge itself is done by real git."""

    def setUp(self) -> None:
        temp = tempfile.TemporaryDirectory(prefix="macos-ci-check-rebase-")
        self.addCleanup(temp.cleanup)
        self.work = Path(temp.name)
        self.world = RealGitWorld(self.work)
        self.git = self.world.local
        self.git("init", "-b", "work")
        for key, value in (
            ("user.email", "test@example.com"),
            ("user.name", "macos-ci-check"),
            ("commit.gpgsign", "false"),
        ):
            self.git("config", key, value)
        gate_file = self.work / GATE.GATE_FILE
        gate_file.parent.mkdir(parents=True)
        gate_file.write_text(json.dumps(TWO_WORKFLOWS))
        self.write("shared.txt", *"abcdefghi")
        self.old_base = self.land()
        self.write("shared.txt", "mine", *"bcdefghi")
        self.write("new.txt", "mine")

    def write(self, name: str, *lines: str) -> None:
        (self.work / name).write_text("".join(f"{line}\n" for line in lines))

    def land(self) -> str:
        """Commit the files and make that commit the tip of origin's master."""
        self.git("add", "-A")
        self.git("commit", "-m", "landed")
        self.git("update-ref", "refs/remotes/origin/master", "HEAD")
        return self.git("rev-parse", "HEAD")

    def check(self, code: int, *argv: str, mac: str = OK) -> str:
        self.world.plan = [
            Run(CI, Attempt(lint=OK)),
            Run(MAC, Attempt(seconds=1800, macos=mac)),
        ]
        got, output = self.world.check(*argv)
        self.assertEqual(got, code, output)
        return output

    def pushes(self) -> int:
        return len(self.world.said("git", "commit-tree"))

    def move_master(self, *lines: str) -> str:
        """Land someone else's change and carry the unfinished work over to it."""
        self.git("stash", "--include-untracked")
        self.write("shared.txt", *(lines or [*"abcdefgh", "theirs"]))
        tip = self.land()
        popped = self.world.real("stash", "pop")
        self.assertEqual(popped.returncode, 1 if lines else 0, popped.stderr)
        return tip

    def assert_accepted(self, output: str, old_base: str, new_base: str) -> None:
        run = self.world.runs[-1]
        for text in (
            f"tested SHA {run.identity['sha']} on {run.identity['branch']}",
            f"/actions/runs/{run.id}",
            f"tested on base {old_base}",
            f"rebased onto   {new_base}",
            "nobody has tested the combined files",
            "--landed, which must pass",
            "nothing was pushed",
        ):
            self.assertIn(text, output)
        self.assertEqual(self.pushes(), 1)

    def test_a_clean_rebase_keeps_the_pass(self) -> None:
        self.check(0)
        new_base = self.move_master()
        before = self.git("show-ref"), self.git("status", "--porcelain")
        self.assert_accepted(self.check(0), self.old_base, new_base)
        self.assertEqual(
            (self.git("show-ref"), self.git("status", "--porcelain")), before
        )
        # A second rebase still starts from the snapshot that was tested.
        self.git("stash", "--include-untracked")
        self.write("other.txt", "theirs")
        newer_base = self.land()
        self.git("stash", "pop")
        self.assert_accepted(self.check(0), self.old_base, newer_base)

    def test_committed_work_may_be_rebased_too(self) -> None:
        self.git("add", "-A")
        self.git("commit", "-m", "work")
        self.check(0)
        self.git("checkout", "-b", "theirs", self.old_base)
        self.write("shared.txt", *"abcdefgh", "theirs")
        new_base = self.land()
        self.git("checkout", "work")
        self.git("rebase", new_base)
        self.assert_accepted(self.check(0), self.old_base, new_base)

    def test_each_missing_condition_runs_the_normal_check(self) -> None:
        def edit() -> None:
            self.move_master()
            self.write("new.txt", "mine", "and more")

        def conflict() -> None:
            self.move_master("theirs", *"bcdefghi")
            self.git("reset")
            self.write("shared.txt", "both", *"bcdefghi")

        def conflict_over_a_deleted_file() -> None:
            # Keeping the file gives the very tree that the failed merge leaves.
            self.git("stash", "--include-untracked")
            (self.work / "shared.txt").unlink()
            self.land()
            self.world.real("stash", "pop")
            self.git("reset")
            self.write("shared.txt", "mine", *"bcdefghi")
            self.write("new.txt", "mine")
            self.write("landed.txt", "theirs")
            self.git("add", "landed.txt")
            self.git("commit", "-m", "landed")
            self.git("update-ref", "refs/remotes/origin/master", "HEAD")

        def older_git() -> None:
            self.move_master()
            self.world.old_git = True

        def too_old() -> None:
            self.move_master()
            self.world.elapsed += GATE.REUSE_SECONDS

        def other_checkout() -> None:
            self.move_master()
            for run in self.world.runs:
                run.identity["sha"] = GREEN

        def other_branch() -> None:
            self.move_master()
            for run in self.world.runs:
                run.identity["branch"] = "ci/full/x"

        def unknown_master() -> None:
            self.move_master()
            self.git("update-ref", "-d", "refs/remotes/origin/master")

        def combined_files_failed() -> None:
            self.move_master()
            self.git("add", "-A")
            tree = self.git("write-tree")
            self.git("reset")
            identity = {"sha": "4" * 40, "branch": "master", "tree": tree}
            self.world.seed(Run(MAC, Attempt(macos=FAIL), **identity), -7200)

        def tested_files_failed_later() -> None:
            self.move_master()
            tested = self.world.runs[-1].identity["tree"]
            identity = {"sha": "4" * 40, "branch": "master", "tree": tested}
            failed = Run(MAC, Attempt(seconds=60, macos=FAIL), **identity)
            self.world.seed(failed)
            self.world.elapsed += 60

        def stricter_gate() -> None:
            gate = json.loads(json.dumps(TWO_WORKFLOWS))
            gate["workflows"][1]["jobs"][0]["steps"].insert(0, "Lint")
            self.git("stash", "--include-untracked")
            self.world.gate_text = json.dumps(gate)
            (self.work / GATE.GATE_FILE).write_text(self.world.gate_text)
            self.land()
            self.git("stash", "pop")
            # What the earlier run did does not change with the new gate file.
            steps = self.world.steps
            earlier = list(self.world.runs)
            self.world.steps = lambda run, *rest: (
                steps(run, *rest)[-2:] if run in earlier else steps(run, *rest)
            )

        for change in (
            edit,
            conflict,
            conflict_over_a_deleted_file,
            older_git,
            too_old,
            other_checkout,
            other_branch,
            unknown_master,
            combined_files_failed,
            tested_files_failed_later,
            stricter_gate,
        ):
            with self.subTest(change.__name__):
                self.setUp()
                self.check(0)
                change()
                self.assertNotIn("conflict-free rebase", self.check(0))
                self.assertEqual(self.pushes(), 2)

    def test_a_failed_snapshot_or_fresh_runs_the_normal_check(self) -> None:
        for argv, first in (([], FAIL), (["--fresh"], OK)):
            with self.subTest(argv=argv):
                self.setUp()
                self.check(1 if first == FAIL else 0, mac=first)
                self.move_master()
                self.check(0, *argv)
                self.assertEqual(self.pushes(), 2)

    def test_a_move_back_to_an_older_base_is_not_a_rebase(self) -> None:
        self.move_master()
        self.check(0)
        # Same work on the old base, so an unguarded merge would give these files.
        self.git("stash", "--include-untracked")
        self.git("reset", "--hard", self.old_base)
        self.git("stash", "pop")
        self.assertNotIn("conflict-free rebase", self.check(0))
        self.assertEqual(self.pushes(), 2)

    def test_landed_never_accepts_a_rebase(self) -> None:
        self.check(0)
        self.move_master()
        tip = self.land()
        self.world.refs["master"] = tip
        tree = self.git("rev-parse", "HEAD^{tree}")
        for file, job in ((CI, LINT_JOB), (MAC, MAC_JOB)):
            identity = {"sha": tip, "branch": "master", "tree": tree}
            self.world.seed(Run(file, Attempt(**{job: OK}), **identity))
        before = self.world.elapsed
        self.assertNotIn("conflict-free rebase", self.check(0, "--landed"))
        self.assertGreater(self.world.elapsed, before + 500)


if __name__ == "__main__":
    unittest.main()
