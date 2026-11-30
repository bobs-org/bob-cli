#!/usr/bin/env python3
"""Offline tests for the stdlib scan benchmark harness."""

import importlib.machinery
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPT = Path(__file__).with_name("bench_scans")
LOADER = importlib.machinery.SourceFileLoader("bench_scans", str(SCRIPT))
SPEC = importlib.util.spec_from_loader(LOADER.name, LOADER)
bench_scans = importlib.util.module_from_spec(SPEC)
sys.modules[LOADER.name] = bench_scans
LOADER.exec_module(bench_scans)


class BenchScansTests(unittest.TestCase):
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
        self.assertIn("uses nearest-rank percentiles", result.stdout.replace("\n", " "))


if __name__ == "__main__":
    unittest.main()
