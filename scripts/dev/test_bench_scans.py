#!/usr/bin/env python3
"""Offline tests for the stdlib scan benchmark harness."""

import importlib.machinery
import importlib.util
from contextlib import redirect_stderr, redirect_stdout
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


SCRIPT = Path(__file__).with_name("bench_scans")
LOADER = importlib.machinery.SourceFileLoader("bench_scans", str(SCRIPT))
SPEC = importlib.util.spec_from_loader(LOADER.name, LOADER)
bench_scans = importlib.util.module_from_spec(SPEC)
sys.modules[LOADER.name] = bench_scans
LOADER.exec_module(bench_scans)


class BenchScansTests(unittest.TestCase):
    def make_vault(self, root: Path) -> Path:
        vault = root / "vault"
        vault.mkdir()
        subprocess.run(
            ["git", "init", "--quiet", str(vault)],
            check=True,
            capture_output=True,
        )
        return vault

    def make_fake_binary(self, path: Path) -> None:
        path.write_text(
            f"#!{sys.executable}\n"
            "import json, os, pathlib, sys\n"
            "with open(os.environ['CACHE_LOG'], 'a', encoding='utf-8') as log:\n"
            "    log.write(json.dumps({'binary': pathlib.Path(sys.argv[0]).name, "
            "'argv': sys.argv[1:], 'cache': os.environ['XDG_CACHE_HOME']}) + '\\n')\n"
            "if sys.argv[1:3] == ['projects', 'list']:\n"
            "    print(json.dumps({'projects': [{'kind': 'project', "
            "'path': 'projects/alpha.md'}]}))\n"
            "elif os.environ.get('FAIL_ON_PROPS') == '1' and sys.argv[1] == 'props':\n"
            "    print('intentional failure', file=sys.stderr)\n"
            "    raise SystemExit(7)\n"
            "else:\n"
            "    print('{}')\n",
            encoding="utf-8",
        )
        path.chmod(0o755)

    def test_commands_match_the_read_only_client_argv(self):
        commands = {command.name: command.argv for command in bench_scans.COMMANDS}
        self.assertEqual(commands["plan"], ("plan", "-f", "json"))
        self.assertEqual(commands["walks"], ("walks", "--format", "json"))
        self.assertEqual(
            commands["stats"],
            ("stats", "show", "-a", "-f", "json", "-r", "4w"),
        )
        self.assertEqual(commands["periods"], ("periods", "show", "-f", "json"))
        self.assertEqual(
            commands["refs"], ("ref", "list", "-A", "-R", "all", "-f", "json")
        )
        self.assertEqual(commands["projects"], ("projects", "list", "-f", "json"))
        self.assertEqual(commands["gmail"], ("gmail", "list", "-a", "-f", "json"))
        self.assertEqual(
            commands["capture-pomodoros"],
            ("capture-pomodoros", "--format", "json", "--tasks"),
        )
        self.assertEqual(
            commands["task-reconcile"],
            ("task", "reconcile", "--dry-run", "-f", "json"),
        )
        self.assertEqual(
            commands["logs"], ("logs", "list", "-f", "json", "-l", "cancel")
        )

    def test_percentile_uses_nearest_rank_and_median_is_standard(self):
        self.assertEqual(bench_scans.percentile([5, 1, 3, 4, 2], 0.95), 5)
        self.assertEqual(bench_scans.percentile([1, 2, 3, 4], 0.95), 4)
        self.assertEqual(bench_scans.statistics.median([1, 2, 3, 4]), 2.5)

    def test_only_selection_keeps_canonical_order(self):
        selected = bench_scans.selected_commands(["logs,plan", "gmail"])
        self.assertEqual([command.name for command in selected], ["plan", "gmail", "logs"])
        with self.assertRaises(bench_scans.BenchError):
            bench_scans.selected_commands(["not-a-command"])

    def test_cold_cache_clears_only_bob_cli_cache(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            vault = root / "vault"
            vault.mkdir()
            cache_home = root / "cache"
            cache = cache_home / "bob-cli"
            cache.mkdir(parents=True)
            (cache / "entry").write_text("cached", encoding="utf-8")
            unrelated = cache_home / "other"
            unrelated.mkdir()
            (unrelated / "entry").write_text("keep", encoding="utf-8")

            bench_scans.clear_cli_cache({"XDG_CACHE_HOME": str(cache_home)}, vault)

            self.assertFalse(cache.exists())
            self.assertEqual((unrelated / "entry").read_text(encoding="utf-8"), "keep")

    def test_cold_cache_refuses_a_cache_inside_the_vault(self):
        with tempfile.TemporaryDirectory() as temp:
            vault = Path(temp)
            cache = vault / ".cache" / "bob-cli"
            cache.mkdir(parents=True)
            with self.assertRaisesRegex(bench_scans.BenchError, "inside BOB_DIR"):
                bench_scans.clear_cli_cache(
                    {"XDG_CACHE_HOME": str(vault / ".cache")}, vault
                )

    def test_cold_runs_use_distinct_private_per_binary_caches(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            vault = self.make_vault(root)
            home = root / "home"
            home_cache = home / ".cache" / "bob-cli"
            home_cache.mkdir(parents=True)
            (home_cache / "sentinel").write_text("keep", encoding="utf-8")
            user_xdg = root / "user-xdg"
            user_cache = user_xdg / "bob-cli"
            user_cache.mkdir(parents=True)
            (user_cache / "sentinel").write_text("keep", encoding="utf-8")
            cache_log = root / "cache-log.jsonl"
            binaries = [root / "bob-a", root / "bob-b"]
            for binary in binaries:
                self.make_fake_binary(binary)

            stdout = io.StringIO()
            stderr = io.StringIO()
            with patch.dict(
                os.environ,
                {
                    "BOB_DIR": str(vault),
                    "HOME": str(home),
                    "XDG_CACHE_HOME": str(user_xdg),
                    "CACHE_LOG": str(cache_log),
                    "FAIL_ON_PROPS": "",
                },
            ), redirect_stdout(stdout), redirect_stderr(stderr):
                result = bench_scans.main(
                    [
                        "--cold",
                        "--only",
                        "props",
                        "--runs",
                        "1",
                        "--warmup",
                        "1",
                        "--bob",
                        str(binaries[0]),
                        "--bob",
                        str(binaries[1]),
                        "--json",
                    ]
                )

            self.assertEqual(result, 0, stderr.getvalue())
            self.assertEqual(
                (home_cache / "sentinel").read_text(encoding="utf-8"), "keep"
            )
            self.assertEqual(
                (user_cache / "sentinel").read_text(encoding="utf-8"), "keep"
            )
            records = [json.loads(line) for line in cache_log.read_text().splitlines()]
            self.assertEqual({row["binary"] for row in records}, {"bob-a", "bob-b"})
            caches = {
                binary: {row["cache"] for row in records if row["binary"] == binary}
                for binary in ("bob-a", "bob-b")
            }
            for binary in ("bob-a", "bob-b"):
                invocations = [row for row in records if row["binary"] == binary]
                self.assertEqual(len(invocations), 3)
                self.assertEqual(invocations[0]["argv"][:2], ["projects", "list"])
                self.assertTrue(
                    all(row["cache"] == next(iter(caches[binary])) for row in invocations)
                )
            self.assertEqual(len(caches["bob-a"]), 1)
            self.assertEqual(len(caches["bob-b"]), 1)
            self.assertNotEqual(
                next(iter(caches["bob-a"])), next(iter(caches["bob-b"]))
            )
            self.assertTrue(
                all(
                    not Path(path).exists()
                    for paths in caches.values()
                    for path in paths
                )
            )
            self.assertEqual(json.loads(stdout.getvalue())["cache"], "private-per-binary")

    def test_private_cache_is_removed_after_benchmark_failure(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            vault = self.make_vault(root)
            cache_log = root / "cache-log.jsonl"
            binary = root / "bob-failing"
            self.make_fake_binary(binary)
            stdout = io.StringIO()
            stderr = io.StringIO()
            with patch.dict(
                os.environ,
                {
                    "BOB_DIR": str(vault),
                    "CACHE_LOG": str(cache_log),
                    "FAIL_ON_PROPS": "1",
                },
            ), redirect_stdout(stdout), redirect_stderr(stderr):
                result = bench_scans.main(
                    [
                        "--only",
                        "props",
                        "--runs",
                        "1",
                        "--warmup",
                        "0",
                        "--bob",
                        str(binary),
                    ]
                )

            self.assertEqual(result, 1)
            self.assertIn("intentional failure", stderr.getvalue())
            records = [json.loads(line) for line in cache_log.read_text().splitlines()]
            cache = Path(records[0]["cache"])
            self.assertTrue(cache.is_absolute())
            self.assertFalse(cache.exists())

    def test_status_change_reports_the_command_that_caused_it(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            vault = root / "vault"
            vault.mkdir()
            subprocess.run(["git", "init", str(vault)], check=True, capture_output=True)
            subprocess.run(
                ["git", "-C", str(vault), "config", "user.email", "bench@example.test"],
                check=True,
            )
            subprocess.run(
                ["git", "-C", str(vault), "config", "user.name", "Benchmark Test"],
                check=True,
            )
            (vault / "tracked.md").write_text("tracked\n", encoding="utf-8")
            subprocess.run(["git", "-C", str(vault), "add", "tracked.md"], check=True)
            subprocess.run(
                ["git", "-C", str(vault), "commit", "-m", "seed"],
                check=True,
                capture_output=True,
            )

            binary = root / "bob"
            binary.write_text(
                "#!/usr/bin/env python3\n"
                "from pathlib import Path\n"
                "Path.cwd().joinpath('changed.md').write_text('changed\\n')\n",
                encoding="utf-8",
            )
            binary.chmod(0o755)
            with self.assertRaisesRegex(
                bench_scans.BenchError,
                r"status changed while running .*/bob plan",
            ):
                bench_scans.invoke(str(binary), ("plan",), vault, {})

    def test_help_is_available_without_a_vault(self):
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "--help"],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            check=False,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("--date-env", result.stdout)
        self.assertIn("--cold", result.stdout)
        self.assertIn("your own cache is never touched", result.stdout)
        self.assertIn("uses nearest-rank percentiles", result.stdout.replace("\n", " "))


if __name__ == "__main__":
    unittest.main()
