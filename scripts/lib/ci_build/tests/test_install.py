from __future__ import annotations

"""The real `just install` recipe against fake curl, cargo, uname, and binaries."""

import os
import pty
import signal
import subprocess
import time
import unittest

from pathlib import Path

from ci_build.contract import BINARIES
from ci_build.root import RECEIPT
from ci_build.tests.support import InstallCase, crates_toml, make_archive

FALLBACK = "BOB_INSTALL_FROM=source just install"
METADATA = "metadata --no-deps --offline --format-version 1"
NOTE = "  – can't confirm the last build finished; compiling bob from scratch\n"
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"


class ModeTests(InstallCase):
    def test_every_mode(self) -> None:
        self.publish(self.first)
        for label, overrides, status, compiled in (
            ("linux", {"FAKE_OS": "Linux"}, 0, True),
            ("intel mac", {"FAKE_ARCH": "x86_64"}, 0, True),
            ("source", {"BOB_INSTALL_FROM": "source"}, 0, True),
            ("profile", {"BOB_INSTALL_PROFILE": "release"}, 0, True),
            ("ci on linux", {"BOB_INSTALL_FROM": "ci", "FAKE_OS": "Linux"}, 2, False),
            ("unknown", {"BOB_INSTALL_FROM": "auto"}, 2, False),
            ("unknown on linux", {"BOB_INSTALL_FROM": "x", "FAKE_OS": "Linux"}, 2, False),
        ):
            with self.subTest(label=label):
                before = len(self.compiles())
                self.install(expect=status, **overrides)
                self.assertEqual(len(self.compiles()) - before, int(compiled))
                self.assertEqual(self.log("curl"), [])

    def test_explicit_ci(self) -> None:
        self.publish(self.first)
        self.install(BOB_INSTALL_FROM="ci")
        self.assertEqual((self.downloads(), self.compiles()), (1, []))

    def test_no_python_compiles_with_a_reason(self) -> None:
        self.publish(self.first)
        for name in ("python3", "python"):
            path = self.fake / "bin" / name
            path.write_text("#!/bin/sh\nexit 1\n", encoding="utf-8")
            path.chmod(0o755)
        proc = self.install()
        self.assertIn("needs Python 3.9", proc.stderr)
        self.assertEqual((len(self.compiles()), self.log("curl")), (1, []))

    def test_local_changes_compile_with_a_reason(self) -> None:
        self.publish(self.first)
        self.write({"src/new.rs": "new\n"})
        proc = self.install()
        self.assertIn("compiling here: files that go into bob", proc.stderr)
        self.assertEqual((len(self.compiles()), self.log("curl")), (1, []))

    def test_linux_compiles_exactly_as_before(self) -> None:
        self.install(FAKE_OS="Linux")
        self.assertEqual(
            self.log("cargo"),
            [
                f"install --list --root {self.root}",
                METADATA,
                f"install --path . --locked --profile local-install --root {self.root}",
            ],
        )


class UnfinishedBuildTests(InstallCase):
    """A compile that did not finish is cleaned up before the next one."""

    def compile(self, *, expect: int = 0, cleans: str = "", **overrides: str) -> None:
        """Install from source, cleaning the `cleans` profile first or nothing."""
        before = len(self.log("cargo"))
        proc = self.install(expect=expect, BOB_INSTALL_FROM="source", **overrides)
        commands = [
            line
            for line in self.log("cargo")[before:]
            if line.startswith(("clean", "install --path"))
        ]
        profile = overrides.get("BOB_INSTALL_PROFILE", "local-install")
        install = f"install --path . --locked --profile {profile} --root {self.root}"
        clean = (
            "clean --quiet --locked -p bob-obsidian -p bob-obsidian-assets"
            f" --profile {cleans}"
        )
        self.assertEqual(commands, [clean, install] if cleans else [install])
        self.assertEqual(proc.stderr.count(NOTE), int(bool(cleans)), proc.stderr)
        self.assertNotIn("clean output", proc.stdout)

    def finished(self, profile: str = "local-install") -> Path:
        return self.build / profile / ".bob-install-finished"

    def stamps(self) -> list[Path]:
        return [
            path
            for top in (self.fake, self.tmp)
            for path in top.rglob(".bob-install-finished")
        ]

    def start_compile(self, profile: str = "local-install") -> None:
        """Leave what a compile that never finished leaves behind."""
        crate = self.build / profile / ".fingerprint" / "bob-obsidian-x"
        crate.mkdir(parents=True)
        (crate / "invoked.timestamp").touch()

    def age(self) -> int:
        """Move the finished build into the past; returns the stamp's new mtime."""
        now = time.time_ns()
        fingerprints = self.finished().parent / ".fingerprint"
        for path in (fingerprints, *fingerprints.rglob("*")):
            os.utime(path, ns=(now - 120 * 10**9,) * 2)
        os.utime(self.finished(), ns=(now - 60 * 10**9,) * 2)
        return self.finished().stat().st_mtime_ns

    def test_finished_builds_are_kept(self) -> None:
        self.compile()
        self.assertEqual(self.stamps(), [self.finished()])
        self.compile()

    def test_a_failure_before_compiling_keeps_the_build(self) -> None:
        self.compile()
        self.age()
        self.put("resolve.exit", "101")
        self.compile(expect=101)
        (self.fake / "resolve.exit").unlink()
        self.compile()

    def test_an_interrupted_compile_is_cleaned_once(self) -> None:
        self.compile()
        stamped = self.age()
        self.put("compile.exit", "143")
        self.compile(expect=143)
        self.assertEqual(self.finished().stat().st_mtime_ns, stamped)
        (self.fake / "compile.exit").unlink()
        self.compile(cleans="local-install", RUSTC_WRAPPER="/bin/false")
        self.assertGreater(self.finished().stat().st_mtime_ns, stamped)
        self.compile()

    def test_an_unstamped_build_is_cleaned_per_profile(self) -> None:
        self.start_compile()
        self.start_compile("release")
        self.compile(cleans="release", BOB_INSTALL_PROFILE="release")
        self.assertEqual(self.stamps(), [self.finished("release")])
        self.compile(cleans="local-install")
        self.compile(BOB_INSTALL_PROFILE="release")

    def test_build_files_without_fingerprints_are_cleaned(self) -> None:
        (self.build / "local-install" / "incremental" / "bob_cli-x").mkdir(parents=True)
        self.compile(cleans="local-install")
        self.compile()

    def test_an_unreadable_build_is_cleaned(self) -> None:
        if os.geteuid() == 0:
            self.skipTest("root ignores permissions")
        self.compile()
        locked = self.finished().parent / ".fingerprint" / "locked"
        locked.mkdir()
        self.age()
        locked.chmod(0)
        self.addCleanup(locked.chmod, 0o755)
        self.compile(cleans="local-install")

    def test_an_unknown_build_directory_is_cleaned_without_a_stamp(self) -> None:
        self.set_build_directory(f'{self.build}/a "quoted" name')
        self.compile(cleans="local-install")
        self.put("metadata.exit", "101")
        self.compile(cleans="local-install")
        self.assertEqual(self.stamps(), [])

    def test_a_failed_clean_stops_the_install(self) -> None:
        self.start_compile()
        self.put("clean.exit", "101")
        proc = self.install(expect=101, BOB_INSTALL_FROM="source")
        self.assertIn(f"{NOTE}clean output\nerror: clean failed\n", proc.stderr)
        self.assertEqual((self.compiles(), self.stamps()), ([], []))


class DownloadTests(InstallCase):
    def test_first_install(self) -> None:
        self.publish(self.first)
        proc = self.install("zsh", "bash")
        self.assertIn(f"✓ CI build {self.stamp(self.first)} · 1 MB · ", proc.stdout)
        self.assertNotIn("missing", proc.stdout)
        for name in BINARIES:
            self.assertEqual(self.installed(name), self.stamp(self.first))
        self.assertEqual(self.watermark(), self.first)
        self.assertEqual(self.log("completion"), ["completion install zsh bash"])
        self.assertEqual(self.compiles(), [])
        self.assertNotRegex("\n".join(self.log("cargo")), "(?m)^(metadata|clean)")
        rows = [(r["step"], r["phase"], r["outcome"]) for r in self.history()]
        self.assertEqual(rows, [("bob-cli-ci", "bob-cli-ci", "ok")])

    def test_works_without_cargo_and_with_the_ui_off(self) -> None:
        self.publish(self.first)
        cargo = self.fake / "bin" / "cargo"
        cargo.unlink()
        path = os.pathsep.join(
            entry
            for entry in self.environment()["PATH"].split(os.pathsep)
            if not os.path.exists(os.path.join(entry, "cargo"))
        )
        tools = self.fake / "bin"
        just = subprocess.run(
            ["sh", "-c", "command -v just"], capture_output=True, text=True
        ).stdout.strip()
        if not (tools / "just").exists():
            (tools / "just").symlink_to(just)
        self.install(BOB_INSTALL_UI="0", BOB_INSTALL_ALL="1", PATH=path)
        self.assertEqual(self.installed(), self.stamp(self.first))
        self.assertEqual(self.log("completion"), ["completion install -q"])
        self.assertEqual(self.history(), [])

    def test_tagged_release_build(self) -> None:
        self.git("tag", "v0.10.0", self.first)
        self.publish(self.first, version="0.10.0")
        self.assertIn("✓ CI build 0.10.0 ·", self.install().stdout)

    def test_docs_commits_need_no_newer_build(self) -> None:
        self.publish(self.first)
        self.docs("later")
        proc = self.install()
        self.assertNotIn("missing", proc.stdout)
        self.assertEqual(sum("/runs" in url for url in self.log("curl")), 0)
        self.assertEqual(self.watermark(), self.first)

    def test_no_build_compiles_with_a_reason(self) -> None:
        self.put("release.status", "404")
        self.put("release.json", {"message": "Not Found"})
        self.assertIn("no Mac build covers", self.install().stdout)
        (self.fake / "release.status").unlink()
        head = self.code("two")
        self.publish(head)
        self.publish(self.first, state="starter")
        self.git("checkout", "--detach", self.first)
        self.assertIn("no Mac build covers", self.install().stdout)
        self.assertEqual((len(self.compiles()), self.downloads()), (2, 0))
        self.assertEqual(self.watermark(), self.first)


class GapTests(InstallCase):
    def setUp(self) -> None:
        super().setUp()
        self.publish(self.first)
        self.code("two")

    def test_running_build(self) -> None:
        started = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() - 545))
        self.set_run("in_progress", run_started_at=started)
        self.docs("later")
        out = self.install().stdout
        self.assertIn(
            "– 2 newer commits are missing · Mac build running (started 9m ago)", out
        )
        self.assertEqual(self.watermark(), self.first)

    def test_queued_build(self) -> None:
        self.set_run("pending")
        self.assertIn("– 1 newer commit is missing · Mac build queued", self.install().stdout)

    def test_nothing_coming_warns_with_a_link(self) -> None:
        self.assertIn("⚠ 1 newer commit is missing · no Mac build is running", self.install().stdout)
        self.set_run("completed", conclusion="failure")
        out = self.install().stdout
        self.assertIn("the last Mac build failed", out)
        self.assertIn("/actions/workflows/mac-build.yml", out)

    def test_a_failed_status_lookup_is_not_fatal(self) -> None:
        self.put("runs.exit", "28")
        self.assertIn("could not check the Mac build", self.install().stdout)
        self.assertEqual(self.installed(), self.stamp(self.first))


class ReuseTests(InstallCase):
    def test_same_build_is_not_downloaded_again(self) -> None:
        self.publish(self.first)
        self.install()
        proc = self.install()
        self.assertIn(f"✓ CI build {self.stamp(self.first)} · already installed", proc.stdout)
        self.assertEqual(self.downloads(), 1)
        self.assertEqual(len(self.log("completion")), 2)
        self.assertEqual(self.watermark(), self.first)

    def test_a_newer_local_compile_is_kept(self) -> None:
        self.publish(self.first)
        middle = self.code("two")
        self.install(BOB_INSTALL_FROM="source")
        head = self.code("three")
        proc = self.install()
        self.assertIn(f"✓ bob {self.stamp(middle)} · already installed", proc.stdout)
        self.assertIn("1 newer commit is missing", proc.stdout)
        self.assertEqual((self.downloads(), self.watermark()), (0, middle))
        self.publish(head)
        self.install()
        self.assertEqual(self.installed(), self.stamp(head))

    def test_an_older_checkout_gets_its_own_build(self) -> None:
        self.publish(self.first)
        self.publish(self.code("two"))
        self.install()
        self.git("checkout", "--detach", self.first)
        self.install()
        self.assertEqual(self.installed(), self.stamp(self.first))

    def test_dirty_and_unstamped_installs_are_replaced(self) -> None:
        self.publish(self.first)
        for version in (f"{self.stamp(self.first)}.dirty", "0.10.0+unstamped"):
            self.bin.mkdir(parents=True, exist_ok=True)
            for name, body in self.binaries(version):
                (self.bin / name).write_bytes(body)
                (self.bin / name).chmod(0o755)
            (self.root / ".crates.toml").write_text(crates_toml(), encoding="utf-8")
            self.install()
            self.assertEqual(self.installed(), self.stamp(self.first))
        self.assertEqual(self.downloads(), 2)

    def test_a_missing_shim_is_repaired_but_never_by_a_downgrade(self) -> None:
        self.publish(self.first)
        self.install()
        (self.bin / "bob_notify").unlink()
        self.install()
        self.assertEqual(self.installed("bob_notify"), self.stamp(self.first))
        head = self.code("two")
        self.install(BOB_INSTALL_FROM="source")
        (self.bin / "bob_notify").unlink()
        proc = self.install()
        self.assertIn("⚠ bob_notify missing until a newer Mac build", proc.stdout)
        self.assertEqual(self.installed(), self.stamp(head))
        self.assertFalse((self.bin / "bob_notify").exists())


class SwitchTests(InstallCase):
    def test_cargo_takes_over_with_force_only_when_needed(self) -> None:
        self.publish(self.first)
        self.install()
        self.assertTrue((self.root / RECEIPT).exists())
        self.install(BOB_INSTALL_FROM="source")
        self.assertTrue(self.compiles()[-1].endswith("--force"))
        self.assertFalse((self.root / RECEIPT).exists())
        self.install(BOB_INSTALL_FROM="source")
        self.assertNotIn("--force", self.compiles()[-1])

    def test_cargo_never_forces_over_foreign_files(self) -> None:
        self.publish(self.first)
        self.install()
        (self.bin / "bob").write_text("foreign", encoding="utf-8")
        before = self.snapshot()
        self.install(expect=101, BOB_INSTALL_FROM="source")
        self.assertNotIn("--force", self.compiles()[-1])
        self.assertEqual(self.snapshot(), before)

    def test_ci_replaces_a_cargo_install_and_back(self) -> None:
        self.install(BOB_INSTALL_FROM="source")
        head = self.code("two")
        self.publish(head)
        self.install()
        self.assertEqual(self.installed(), self.stamp(head))
        self.install(BOB_INSTALL_FROM="source")
        self.assertNotIn("--force", self.compiles()[-1])

    def test_legacy_package_is_migrated_after_verification(self) -> None:
        self.publish(self.first, digest="sha256:" + "0" * 64)
        self.bin.mkdir(parents=True)
        for name in BINARIES:
            (self.bin / name).write_text("#!/bin/sh\necho bob 0.1.0\n", encoding="utf-8")
            (self.bin / name).chmod(0o755)
        (self.root / ".crates.toml").write_text(crates_toml("bob-cli"), encoding="utf-8")
        self.put("cargo-list", "bob-cli v0.1.0 (/src):\n    bob\n")
        before = self.snapshot()
        self.install(expect=1)
        self.assertEqual(self.snapshot(), before)
        self.assertNotIn("uninstall", " ".join(self.log("cargo")))
        self.assets.clear()
        self.publish(self.first)
        proc = self.install()
        self.assertIn(f"uninstall --root {self.root} bob-cli", self.log("cargo"))
        self.assertIn("Removing the existing bob-cli install", proc.stderr)
        self.assertEqual(self.installed(), self.stamp(self.first))


class FailureTests(InstallCase):
    """Every failure keeps the previous install and names the way to compile."""

    def setUp(self) -> None:
        super().setUp()
        self.publish(self.first)
        self.install()
        self.head = self.code("two")
        self.before = self.snapshot()

    def fails(self, reason: str, *, fallback: bool = True) -> None:
        proc = self.install(expect=1)
        self.assertIn(reason, proc.stderr)
        self.assertIn("nothing was changed", proc.stderr)
        (self.assertIn if fallback else self.assertNotIn)(FALLBACK, proc.stderr)
        self.assertEqual(self.snapshot(), self.before)
        self.assertEqual(self.installed(), self.stamp(self.first))
        self.assertEqual(self.watermark(), self.first)
        self.assertEqual(self.compiles(), [])
        self.assertEqual(len(self.log("completion")), 1)

    def test_lookup_failures(self) -> None:
        self.put("release.exit", "28")
        self.fails("Operation timed out")
        (self.fake / "release.exit").unlink()
        self.put("release.status", "500")
        self.fails("GitHub answered HTTP 500")
        self.put("release.status", "403")
        self.put("release.headers", "HTTP/2 403\nX-RateLimit-Remaining: 0\nX-RateLimit-Reset: 1767225600\n")
        self.fails("hourly request limit for this network resets at")
        (self.fake / "release.status").unlink()
        self.put("release.json", "<html>")
        self.fails("not JSON")
        self.put("release.json", {"tag_name": "mac-builds"})
        self.fails("no asset list")

    def test_download_failure(self) -> None:
        self.publish(self.head)
        self.put("download.exit", "28")
        self.fails("Operation timed out")

    def test_bad_downloads(self) -> None:
        stamp = self.stamp(self.head)
        good = self.binaries(stamp)
        for reason, options in (
            ("bytes, not", {"size": 5}),
            ("does not match its SHA-256", {"digest": "sha256:" + "0" * 64}),
            ("lists no SHA-256", {"digest": None}),
            ("cannot read the archive", {"body": b"not an archive"}),
            ("appears twice", {"body": make_archive(good + [good[0]])}),
            ("unexpected entry", {"body": make_archive([("../x", b"x")] + good)}),
            ("cannot match", {"version": self.stamp(self.first)}),
            ("cannot match", {"version": f"{stamp}.dirty"}),
            ("does not run here", {"body": make_archive([(n, b"\0") for n in BINARIES])}),
        ):
            with self.subTest(reason=reason, options=sorted(options)):
                self.assets.pop()
                self.publish(self.head, **options)
                self.fails(reason)

    def test_foreign_binaries_are_refused_before_the_download(self) -> None:
        self.publish(self.head)
        downloads = self.downloads()
        (self.bin / "bob_notify").write_text("foreign", encoding="utf-8")
        self.before = self.snapshot()
        self.fails("just install did not put", fallback=False)
        self.assertEqual(self.downloads(), downloads)

    def test_registry_bob_cli_is_refused(self) -> None:
        self.publish(self.head)
        path = self.root / ".crates.toml"
        path.write_text(crates_toml("bob-cli", REGISTRY), encoding="utf-8")
        self.before = self.snapshot()
        self.fails("different project", fallback=False)

    def test_an_unwritable_root_changes_nothing(self) -> None:
        if os.geteuid() == 0:
            self.skipTest("root ignores permissions")
        self.publish(self.head)
        self.bin.chmod(0o555)
        self.addCleanup(self.bin.chmod, 0o755)
        self.fails("Permission denied")


class TerminalTests(InstallCase):
    def run_on_terminal(self, *, interrupt: bool = False) -> tuple[int, str]:
        curl = self.fake / "bin" / "curl"
        slow = curl.read_text(encoding="utf-8").replace(
            '  cp "$FAKE/assets', '  : > "$FAKE/downloading"; sleep "$FAKE_SLEEP"\n  cp "$FAKE/assets'
        )
        curl.write_text(slow, encoding="utf-8")
        master, slave = pty.openpty()
        proc = subprocess.Popen(
            ["just", "--justfile", str(self.checkout / "justfile"), "install"],
            stdin=slave, stdout=slave, stderr=slave, start_new_session=True,
            env=self.environment(FAKE_SLEEP="20" if interrupt else "0.5"),
        )  # fmt: skip
        os.close(slave)
        if interrupt:
            deadline = time.monotonic() + 30
            while not (self.fake / "downloading").exists():
                self.assertLess(time.monotonic(), deadline)
                time.sleep(0.05)
            os.killpg(proc.pid, signal.SIGINT)
        chunks = []
        while True:
            try:
                chunk = os.read(master, 65536)
            except OSError:
                break
            if not chunk:
                break
            chunks.append(chunk)
        os.close(master)
        return proc.wait(timeout=30), b"".join(chunks).decode("utf-8", "replace")

    def test_progress_row_is_replaced_by_the_result(self) -> None:
        self.publish(self.first)
        status, out = self.run_on_terminal()
        self.assertEqual(status, 0, out)
        self.assertIn(f"downloading Mac build {self.first[:7]} · 0 of 1 MB", out)
        self.assertNotIn("⇣", out)
        self.assertRegex(out, r"\r\033\[K  \033\[32m✓\033\[0m CI build")

    def test_ctrl_c_keeps_the_previous_install(self) -> None:
        self.install(BOB_INSTALL_FROM="source")
        before = self.snapshot()
        self.publish(self.code("two"))
        status, out = self.run_on_terminal(interrupt=True)
        self.assertEqual(status, 130, out)
        self.assertEqual(out.count("interrupted"), 1, out)
        self.assertEqual(self.snapshot(), before)
        self.assertEqual(list(self.bin.glob(".bob-ci-*")), [])


if __name__ == "__main__":
    unittest.main()
