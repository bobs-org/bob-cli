#!/usr/bin/env python3
"""Run one CI command while recording memory, swap, disk and compiler use.

A runner that dies mid-compile leaves only what was already in the log, so the
samples are printed as the command runs. When `--limit` minutes pass, the
running processes are listed before they are stopped: set it below the step's
`timeout-minutes`, because GitHub's own timeout can lose the log.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass, field
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import time
from typing import NamedTuple


GIB = 1024**3
COMPILERS = frozenset({"rustc", "clippy-driver"})
# The one crate big enough that two compiles at once can exhaust a runner.
BIG_CRATE = "bob_cli"
TIMED_OUT = 124
SUMMARY_HEADER = (
    "| Step | Exit | Time | Peak memory | Peak swap | Least free disk "
    "| Compilers at once | Largest compiler | bob_cli compiles at once |\n"
    "| --- | --- | --- | --- | --- | --- | --- | --- | --- |\n"
)


class Process(NamedTuple):
    pid: int
    parent: int
    rss: int
    elapsed: str
    args: str


class Memory(NamedTuple):
    used: int
    total: int
    swap: int


@dataclass
class Usage:
    """The highest figures seen while one command ran."""

    samples: int = 0
    memory: int = 0
    total: int = 0
    swap: int = 0
    disk_free: int | None = None
    compilers: int = 0
    largest: int = 0
    big_crate: int = 0

    def add(self, memory: Memory, disk_free: int, compilers: list[Process]) -> None:
        self.samples += 1
        self.memory = max(self.memory, memory.used)
        self.total = memory.total
        self.swap = max(self.swap, memory.swap)
        if self.disk_free is None or disk_free < self.disk_free:
            self.disk_free = disk_free
        self.compilers = max(self.compilers, len(compilers))
        self.largest = max([self.largest, *(process.rss for process in compilers)])
        self.big_crate = max(self.big_crate, big_crate_count(compilers))


@dataclass
class Result:
    label: str
    code: int
    seconds: float
    usage: Usage = field(default_factory=Usage)


def parse_processes(text: str) -> list[Process]:
    processes = []
    for line in text.splitlines():
        parts = line.split(None, 4)
        if len(parts) == 5 and all(part.isdigit() for part in parts[:3]):
            pid, parent, rss = (int(part) for part in parts[:3])
            processes.append(Process(pid, parent, rss * 1024, parts[3], parts[4]))
    return processes


def descendants(processes: list[Process], root: int) -> list[Process]:
    """`root` and everything below it, parents first."""
    children: dict[int, list[Process]] = {}
    for process in processes:
        children.setdefault(process.parent, []).append(process)
    found = [process for process in processes if process.pid == root]
    for process in found:
        found.extend(children.get(process.pid, []))
    return found


def compilers_in(processes: list[Process]) -> list[Process]:
    return [
        process
        for process in processes
        if os.path.basename(process.args.split(None, 1)[0]) in COMPILERS
    ]


def big_crate_count(compilers: list[Process]) -> int:
    wanted = re.compile(rf"--crate-name {BIG_CRATE}(\s|$)")
    return sum(1 for process in compilers if wanted.search(process.args))


def parse_meminfo(text: str) -> Memory:
    """Linux /proc/meminfo, in kB."""
    values = {
        name: int(rest.split()[0]) * 1024
        for name, _, rest in (line.partition(":") for line in text.splitlines())
        if rest.split()
    }
    return Memory(
        used=values["MemTotal"] - values["MemAvailable"],
        total=values["MemTotal"],
        swap=values["SwapTotal"] - values["SwapFree"],
    )


def parse_vm_stat(vm_stat: str, memsize: str, swapusage: str) -> Memory:
    """macOS vm_stat, `hw.memsize` and `vm.swapusage`."""
    page = re.search(r"page size of (\d+) bytes", vm_stat)
    swap = re.search(r"used = ([\d.]+)M", swapusage)
    if not page or not swap:
        raise ValueError("unrecognized vm_stat or vm.swapusage output")
    pages = {
        name.strip().strip('"'): int(value.strip().rstrip("."))
        for name, _, value in (line.partition(":") for line in vm_stat.splitlines()[1:])
        if value.strip().rstrip(".").isdigit()
    }
    idle = sum(
        pages.get(f"Pages {kind}", 0) for kind in ("free", "inactive", "speculative")
    )
    total = int(memsize)
    return Memory(
        used=total - idle * int(page[1]),
        total=total,
        swap=int(float(swap[1]) * 1024**2),
    )


def output(*argv: str) -> str:
    return subprocess.run(
        argv, check=True, capture_output=True, text=True, errors="replace", timeout=20
    ).stdout


def read_memory() -> Memory:
    if sys.platform == "darwin":
        return parse_vm_stat(
            output("vm_stat"),
            output("sysctl", "-n", "hw.memsize"),
            output("sysctl", "-n", "vm.swapusage"),
        )
    return parse_meminfo(Path("/proc/meminfo").read_text(encoding="utf-8"))


def read_processes(root: int) -> list[Process]:
    listing = output("ps", "-axww", "-o", "pid=,ppid=,rss=,etime=,args=")
    return descendants(parse_processes(listing), root)


def gib(value: int | None) -> str:
    return "?" if value is None else f"{value / GIB:.1f}"


def duration(seconds: float) -> str:
    minutes, rest = divmod(int(seconds), 60)
    return f"{minutes}m{rest:02d}s"


def say(message: str) -> None:
    print(f"[resources] {message}", flush=True)


def stop_tree(root: int) -> None:
    """Kill the command and its descendants, parents first so none respawn."""
    for _ in range(3):
        try:
            processes = read_processes(root)
        except (OSError, subprocess.SubprocessError):
            processes = []
        for pid in [process.pid for process in processes] or [root]:
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass
        if not processes:
            return


def report_stuck(label: str, root: int) -> None:
    say(f"{label}: time limit reached; processes still running:")
    try:
        for process in read_processes(root):
            say(
                f"  {process.pid} (parent {process.parent}) {process.elapsed} "
                f"{gib(process.rss)} GiB {process.args[:300]}"
            )
    except (OSError, subprocess.SubprocessError) as error:
        say(f"  could not list processes: {error}")


def summarize(result: Result) -> None:
    usage = result.usage
    say(
        f"{result.label}: exit {result.code} after {duration(result.seconds)}; "
        f"peak memory {gib(usage.memory)} of {gib(usage.total)} GiB, "
        f"peak swap {gib(usage.swap)} GiB, least free disk {gib(usage.disk_free)} GiB, "
        f"{usage.compilers} compilers at once (largest {gib(usage.largest)} GiB), "
        f"{usage.big_crate} {BIG_CRATE} compiles at once"
    )
    path = os.environ.get("GITHUB_STEP_SUMMARY")
    if not path:
        return
    try:
        with open(path, "a", encoding="utf-8") as summary:
            if summary.tell() == 0:
                summary.write(SUMMARY_HEADER)
            summary.write(
                f"| {result.label} | {result.code} | {duration(result.seconds)} "
                f"| {gib(usage.memory)} of {gib(usage.total)} GiB "
                f"| {gib(usage.swap)} GiB | {gib(usage.disk_free)} GiB "
                f"| {usage.compilers} | {gib(usage.largest)} GiB "
                f"| {usage.big_crate} |\n"
            )
    except OSError as error:
        say(f"could not write the job summary: {error}")


def watch(
    command: list[str],
    label: str,
    limit: float | None = None,
    interval: float = 2.0,
    heartbeat: float = 30.0,
) -> Result:
    """Run `command`, killing it after `limit` seconds, and report its peaks."""
    say(f"{label}: {' '.join(command)}")
    began = time.monotonic()
    usage = Usage()
    try:
        child = subprocess.Popen(command)
    except OSError as error:
        say(f"{label}: could not start: {error}")
        return Result(label, 127, 0.0, usage)
    spoke = began
    broken = False
    try:
        while True:
            try:
                code = child.wait(timeout=interval)
                break
            except subprocess.TimeoutExpired:
                pass
            now = time.monotonic()
            if limit is not None and now - began >= limit:
                report_stuck(label, child.pid)
                code = TIMED_OUT
                break
            try:
                memory = read_memory()
                disk_free = shutil.disk_usage(".").free
                compilers = compilers_in(read_processes(child.pid))
            except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
                # Sampling is evidence, not a check: never fail the command for it.
                if not broken:
                    say(f"{label}: could not sample: {error}")
                broken = True
                continue
            usage.add(memory, disk_free, compilers)
            if now - spoke >= heartbeat:
                spoke = now
                largest = max((process.rss for process in compilers), default=0)
                say(
                    f"+{duration(now - began)} memory {gib(memory.used)} of "
                    f"{gib(memory.total)} GiB, swap {gib(memory.swap)} GiB, "
                    f"disk free {gib(disk_free)} GiB, {len(compilers)} compilers "
                    f"(largest {gib(largest)} GiB, "
                    f"{big_crate_count(compilers)} {BIG_CRATE})"
                )
    finally:
        if child.poll() is None:
            stop_tree(child.pid)
            child.wait()
    result = Result(label, code, time.monotonic() - began, usage)
    summarize(result)
    return result


def exit_code(code: int) -> int:
    """A child killed by signal N reports -N; shells call that 128 + N."""
    return code if code >= 0 else 128 - code


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--label", required=True, help="name shown in the report")
    parser.add_argument("--limit", type=float, help="minutes before it is stopped")
    parser.add_argument("command", nargs="+", help="command to run, after --")
    args = parser.parse_args(argv)
    # Turn a polite stop into an exception so the child tree is cleaned up.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(128 + signal.SIGTERM))
    limit = None if args.limit is None else args.limit * 60
    return exit_code(watch(args.command, args.label, limit).code)


if __name__ == "__main__":
    raise SystemExit(main())
