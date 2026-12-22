#!/usr/bin/env python3
"""Tests for the CI resource recorder."""

from __future__ import annotations

import contextlib
import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import resources
from resources import GIB, Memory, Process, Usage


PS = """\
    1     0   1000 05:00 /sbin/init
  100     1  20000 01:00 cargo test --lib
  101   100 9000000 00:50 /toolchains/1.95.0/bin/rustc --crate-name bob_cli --edition=2024 src/lib.rs --test
  102   100 8000000 00:50 /toolchains/1.95.0/bin/clippy-driver /bin/rustc --crate-name bob_cli src/lib.rs
  103   100  300000 00:10 rustc --crate-name bob_cli_extra lib.rs
  104   101   5000 00:01 cc -o out
  200     1 7000000 00:50 rustc --crate-name bob_cli src/lib.rs
"""
MEMINFO = """\
MemTotal:       16000000 kB
MemFree:         1000000 kB
MemAvailable:    4000000 kB
SwapTotal:       3000000 kB
SwapFree:        2000000 kB
"""
VM_STAT = """\
Mach Virtual Memory Statistics: (page size of 16384 bytes)
Pages free:                                1000.
Pages active:                            100000.
Pages inactive:                           50000.
Pages speculative:                          500.
Pages occupied by compressor:            200000.
"Translation faults":                  12345678.
"""


def quiet(call, *args, **kwargs):
    """Run `call` and return its result and what it printed."""
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        value = call(*args, **kwargs)
    return value, out.getvalue()


class ParseTests(unittest.TestCase):
    def test_only_the_commands_own_compilers_count(self) -> None:
        tree = resources.descendants(resources.parse_processes(PS), 100)
        self.assertEqual([process.pid for process in tree], [100, 101, 102, 103, 104])
        compilers = resources.compilers_in(tree)
        self.assertEqual([process.pid for process in compilers], [101, 102, 103])
        self.assertEqual(resources.big_crate_count(compilers), 2)
        self.assertEqual(compilers[0].rss, 9000000 * 1024)

    def test_linux_memory(self) -> None:
        self.assertEqual(
            resources.parse_meminfo(MEMINFO),
            Memory(used=12000000 * 1024, total=16000000 * 1024, swap=1000000 * 1024),
        )

    def test_macos_memory(self) -> None:
        swap = "total = 4096.00M  used = 2048.50M  free = 2047.50M  (encrypted)\n"
        memory = resources.parse_vm_stat(VM_STAT, f"{7 * GIB}\n", swap)
        self.assertEqual(memory.total, 7 * GIB)
        self.assertEqual(memory.used, 7 * GIB - 51500 * 16384)
        self.assertEqual(memory.swap, int(2048.5 * 1024**2))
        with self.assertRaises(ValueError):
            resources.parse_vm_stat("nothing", "1", swap)

    def test_usage_keeps_the_worst_of_each_figure(self) -> None:
        compiler = Process(1, 0, 5, "00:01", "rustc --crate-name bob_cli")
        usage = Usage()
        usage.add(Memory(10, 100, 1), 50, [compiler, compiler])
        usage.add(Memory(30, 100, 0), 70, [compiler._replace(rss=9)])
        self.assertEqual(
            usage,
            Usage(
                samples=2, memory=30, total=100, swap=1, disk_free=50,
                compilers=2, largest=9, big_crate=2,
            ),
        )


class WatchTests(unittest.TestCase):
    def test_exit_code_and_samples(self) -> None:
        code = "import time, sys; time.sleep(0.6); sys.exit(3)"
        result, out = quiet(
            resources.watch,
            [sys.executable, "-c", code],
            "demo",
            interval=0.1,
            heartbeat=0.1,
        )
        self.assertEqual(result.code, 3)
        self.assertGreater(result.usage.samples, 0)
        self.assertGreater(result.usage.memory, 0)
        self.assertIn("[resources] +0m00s memory", out)
        self.assertIn("demo: exit 3", out)

    def test_the_limit_lists_and_kills_the_whole_tree(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            pid_file = Path(temp) / "pid"
            script = f"sleep 60 & echo $! > {pid_file}; wait"
            began = time.monotonic()
            result, out = quiet(
                resources.watch, ["sh", "-c", script], "stuck", limit=0.5, interval=0.1
            )
            grandchild = int(pid_file.read_text())
        self.assertLess(time.monotonic() - began, 30)
        self.assertEqual(result.code, resources.TIMED_OUT)
        self.assertRegex(out, rf"{grandchild} \(parent \d+\).* sleep 60")
        for _ in range(50):
            state = subprocess.run(
                ["ps", "-o", "stat=", "-p", str(grandchild)],
                capture_output=True,
                text=True,
            ).stdout.strip()
            if not state or state.startswith("Z"):
                break
            time.sleep(0.1)
        else:
            self.fail(f"grandchild {grandchild} survived: {state}")

    def test_failed_sampling_does_not_fail_the_command(self) -> None:
        with mock.patch.object(resources, "read_memory", side_effect=OSError("no")):
            result, out = quiet(
                resources.watch, ["sleep", "0.5"], "blind", interval=0.1
            )
        self.assertEqual((result.code, result.usage.samples), (0, 0))
        self.assertEqual(out.count("could not sample"), 1)

    def test_missing_command(self) -> None:
        result, _ = quiet(resources.watch, ["/nonexistent/tool"], "missing")
        self.assertEqual(result.code, 127)

    def test_job_summary_has_one_header(self) -> None:
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "summary.md"
            with mock.patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": str(path)}):
                for label in ("one", "two"):
                    quiet(resources.watch, ["true"], label)
            lines = path.read_text(encoding="utf-8").splitlines()
        self.assertEqual(len(lines), 4)
        self.assertEqual({line.count("|") for line in lines}, {10})

    def test_signal_deaths_use_the_shell_convention(self) -> None:
        self.assertEqual(resources.exit_code(-15), 143)
        self.assertEqual(resources.exit_code(101), 101)


if __name__ == "__main__":
    unittest.main()
