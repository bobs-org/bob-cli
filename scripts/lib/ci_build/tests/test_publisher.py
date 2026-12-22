from __future__ import annotations

import json
import subprocess
import unittest
from pathlib import Path
from unittest import mock

from ci_build import publisher
from ci_build.archive import file_sha256
from ci_build.contract import KEEP_BUILDS, RELEASE_TAG, asset_name
from ci_build.tests.support import CheckoutCase


class FakeGitHub:
    """Enough of `gh` to publish: one release and its assets."""

    def __init__(self) -> None:
        self.release = None
        self.calls: list[str] = []
        self.corrupt = False

    def add(self, name: str, *, state: str = "uploaded", digest: str = "") -> dict:
        number = len(self.calls) + len(self.release["assets"]) + 1
        asset = {
            "id": 1000 + number, "name": name, "state": state, "size": 1,
            "digest": digest, "created_at": f"2026-01-01T{number // 60:02d}:{number % 60:02d}:00Z",
        }  # fmt: skip
        self.release["assets"].append(asset)
        return asset

    def __call__(self, *args: str) -> subprocess.CompletedProcess:
        self.calls.append(" ".join(args[:3]))
        out, err, status = "", "", 0
        if args[:2] == ("release", "create"):
            assert "--prerelease" in args and "--latest=false" in args
            self.release = {"tag_name": RELEASE_TAG, "assets": []}
        elif args[:2] == ("release", "upload"):
            path = Path(args[3])
            if any(a["name"] == path.name for a in self.release["assets"]):
                status, err = 1, "asset under the same name already exists"
            else:
                digest = "0" * 64 if self.corrupt else file_sha256(path)
                self.add(path.name, digest=f"sha256:{digest}")
        elif args[1] == "--method":
            wanted = int(args[3].rsplit("/", 1)[1])
            self.release["assets"] = [a for a in self.release["assets"] if a["id"] != wanted]
        elif self.release is None:
            status, err = 1, "gh: Not Found (HTTP 404)"
        else:
            out = json.dumps(self.release)
        return subprocess.CompletedProcess(args, status, out, err)


class PublisherCase(CheckoutCase):
    def setUp(self) -> None:
        super().setUp()
        self.github = FakeGitHub()
        patch = mock.patch.object(publisher, "_gh", self.github)
        patch.start()
        self.addCleanup(patch.stop)

    def publish(self, sha: str) -> list[str]:
        path = self.tmp / asset_name(sha)
        path.write_bytes(sha.encode())
        return publisher.publish(path, sha)

    def names(self) -> list[str]:
        return [asset["name"] for asset in self.github.release["assets"]]


class PublishTests(PublisherCase):
    def test_first_publish_creates_the_prerelease(self) -> None:
        self.assertIn("created", self.publish(self.first)[0])
        self.assertEqual(self.names(), [asset_name(self.first)])
        self.assertNotIn("created", " ".join(self.publish(self.code("two"))))

    def test_retry_replaces_an_incomplete_upload(self) -> None:
        self.publish(self.code("two"))
        self.github.add(asset_name(self.first), state="starter")
        log = self.publish(self.first)
        self.assertIn("incomplete", log[0])
        states = [a["state"] for a in self.github.release["assets"]]
        self.assertEqual(states, ["uploaded", "uploaded"])

    def test_retry_never_overwrites_a_completed_asset(self) -> None:
        self.publish(self.first)
        before = dict(self.github.release["assets"][0])
        self.github.calls.clear()
        self.assertIn("already published", self.publish(self.first)[0])
        self.assertEqual(self.github.release["assets"], [before])
        self.assertNotIn("release upload", " ".join(self.github.calls))

    def test_a_corrupt_upload_fails(self) -> None:
        self.github.corrupt = True
        with self.assertRaisesRegex(publisher.PublishError, "does not match"):
            self.publish(self.first)

    def test_prunes_to_the_newest_builds(self) -> None:
        self.publish(self.first)
        for number in range(KEEP_BUILDS + 1):
            self.github.add(asset_name(f"{number:040x}"))
        self.github.add("notes.txt")
        head = self.code("two")
        self.publish(head)
        names = self.names()
        self.assertEqual(len(names), KEEP_BUILDS + 1)
        self.assertIn(asset_name(head), names)
        self.assertIn("notes.txt", names)
        for gone in (self.first, f"{0:040x}", f"{1:040x}"):
            self.assertNotIn(asset_name(gone), names)


class NeededTests(PublisherCase):
    def needed(self) -> bool:
        return publisher.needed(self.repo, self.repo.head())[0]

    def test_missing_release_and_code_changes_build(self) -> None:
        self.assertTrue(self.needed())
        self.publish(self.first)
        self.assertFalse(self.needed())
        self.code("two")
        self.assertTrue(self.needed())

    def test_docs_only_commits_skip(self) -> None:
        self.publish(self.first)
        self.docs("later")
        self.assertFalse(self.needed())

    def test_an_incomplete_upload_does_not_count(self) -> None:
        self.publish(self.first)
        self.github.release["assets"][0]["state"] = "starter"
        self.assertTrue(self.needed())

    def test_other_api_failures_are_errors(self) -> None:
        failure = subprocess.CompletedProcess([], 1, "", "gh: Server Error (HTTP 502)")
        with mock.patch.object(publisher, "_gh", return_value=failure):
            with self.assertRaisesRegex(publisher.PublishError, "502"):
                self.needed()


class RetryTests(unittest.TestCase):
    def retry(self, runner_id: int, retries: int = 0) -> tuple[str, list[tuple]]:
        calls = []
        jobs = {"jobs": [
            {"name": "needed", "runner_id": 7},
            {"name": "build", "runner_id": runner_id},
        ]}  # fmt: skip

        def gh(*args: str) -> subprocess.CompletedProcess:
            calls.append(args)
            return subprocess.CompletedProcess(args, 0, json.dumps(jobs), "")

        with mock.patch.object(publisher, "_gh", gh):
            try:
                return publisher.retry(42, retries), calls
            except publisher.PublishError as exc:
                return f"error: {exc}", calls

    def test_a_dropped_build_starts_a_counted_run(self) -> None:
        message, calls = self.retry(0, 1)
        self.assertIn("retry 2 of 4", message)
        self.assertIn("/actions/runs/42/jobs", calls[0][1])
        self.assertEqual(calls[1][:3], ("workflow", "run", "mac-build.yml"))
        self.assertIn("retry=2", calls[1])

    def test_a_build_that_ran_is_not_retried(self) -> None:
        message, calls = self.retry(9)
        self.assertIn("needs a fix", message)
        self.assertEqual(len(calls), 1)

    def test_retries_stop(self) -> None:
        message, calls = self.retry(0, 4)
        self.assertIn("error: no macOS runner after 4 retries", message)
        self.assertEqual(len(calls), 1)


if __name__ == "__main__":
    unittest.main()
