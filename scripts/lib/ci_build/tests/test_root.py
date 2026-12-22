from __future__ import annotations

import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from ci_build import root as root_module
from ci_build.archive import file_sha256
from ci_build.contract import BINARIES
from ci_build.root import RECEIPT, InstallRoot, RestoreError, RootError
from ci_build.tests.support import crates_toml

SHA = "a" * 40
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"


class RootCase(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.root = InstallRoot(self.tmp / "root")
        self.root.bin.mkdir(parents=True)

    def fill(self, text: str, names: tuple = BINARIES) -> dict:
        for name in names:
            (self.root.bin / name).write_text(f"{text} {name}", encoding="utf-8")
        return {name: file_sha256(self.root.bin / name) for name in names}

    def receipt(self, hashes: dict) -> None:
        self.root.receipt_path.write_text(json.dumps({"v": 1, "sha": SHA, "files": hashes}))

    def track(self, package: str = "bob-obsidian", source: str = "path+file:///x") -> None:
        (self.root.path / ".crates.toml").write_text(crates_toml(package, source))


class OwnershipTests(RootCase):
    def test_empty_root_is_ours(self) -> None:
        found = self.root.owned()
        self.assertEqual((found.present, found.missing), ((), BINARIES))

    def test_cargo_and_receipt_files_are_ours(self) -> None:
        hashes = self.fill("ci")
        self.receipt(hashes)
        self.assertEqual(self.root.owned().receipt, frozenset(BINARIES))
        self.fill("cargo")
        self.track()
        found = self.root.owned()
        self.assertEqual(found.cargo, frozenset(BINARIES))
        self.assertEqual(found.receipt, frozenset())

    def test_foreign_files_are_refused_despite_a_stale_receipt(self) -> None:
        self.receipt(self.fill("ci"))
        (self.root.bin / "bob").write_text("someone else's bob")
        with self.assertRaisesRegex(RootError, "bin/bob there"):
            self.root.owned()
        self.assertFalse(self.root.needs_force())

    def test_links_and_directories_are_not_receipt_files(self) -> None:
        self.receipt(self.fill("ci"))
        real = self.tmp / "elsewhere"
        os.replace(self.root.bin / "bob", real)
        (self.root.bin / "bob").symlink_to(real)
        with self.assertRaises(RootError):
            self.root.owned()
        (self.root.bin / "bob").unlink()
        (self.root.bin / "bob").mkdir()
        self.track()
        with self.assertRaises(RootError):
            self.root.owned()

    def test_malformed_receipts_prove_nothing(self) -> None:
        hashes = self.fill("ci")
        for body in (
            "not json",
            "[]",
            json.dumps({"v": 2, "sha": SHA, "files": hashes}),
            json.dumps({"v": 1, "sha": "abc", "files": hashes}),
            json.dumps({"v": 1, "sha": SHA, "files": {"bob": hashes["bob"]}}),
        ):
            with self.subTest(body=body), self.assertRaises(RootError):
                self.root.receipt_path.write_text(body)
                self.root.owned()

    def test_legacy_package_sources(self) -> None:
        self.fill("old")
        for source in ("path+file:///old", "git+https://github.com/bobs-org/bob-cli#1"):
            self.track("bob-cli", source)
            self.assertEqual(self.root.owned().foreign, ())
        self.track("bob-cli", REGISTRY)
        with self.assertRaisesRegex(RootError, "different project"):
            self.root.owned()

    def test_force_only_for_untracked_ci_files(self) -> None:
        self.assertFalse(self.root.needs_force())
        self.receipt(self.fill("ci"))
        self.assertTrue(self.root.needs_force())
        (self.root.bin / "bob_notify").unlink()
        self.assertTrue(self.root.needs_force())
        self.track()
        self.assertFalse(self.root.needs_force())


class ReplaceTests(RootCase):
    def replace(self, prepare=lambda: None) -> None:
        staging = Path(tempfile.mkdtemp(dir=self.root.bin))
        staged = staging / "new"
        staged.mkdir()
        hashes = {}
        for name in BINARIES:
            (staged / name).write_text(f"new {name}")
            hashes[name] = file_sha256(staged / name)
        self.root.replace(staged, SHA, hashes, prepare, staging / "previous")

    def state(self) -> dict:
        paths = [self.root.bin / name for name in BINARIES]
        paths += [self.root.path / n for n in (RECEIPT, ".crates.toml", ".crates2.json")]
        return {p.name: p.read_bytes() for p in paths if p.exists()}

    def test_bob_moves_last_and_the_receipt_follows(self) -> None:
        moved = []
        real = os.replace

        def record(source, target):
            moved.append(Path(target).name)
            real(source, target)

        with mock.patch.object(root_module.os, "replace", record):
            self.replace()
        self.assertEqual(moved[-2:], ["bob", RECEIPT])
        self.assertEqual(self.root.owned().receipt, frozenset(BINARIES))
        self.assertTrue(self.root.changed)

    def test_any_failed_rename_restores_everything(self) -> None:
        real = os.replace
        for failing in (*BINARIES, RECEIPT):
            for before in ((), ("bob", "bob_notify"), BINARIES):
                with self.subTest(failing=failing, before=before):
                    for path in self.root.bin.iterdir():
                        if path.is_file():
                            path.unlink()
                    self.root.receipt_path.unlink(missing_ok=True)
                    if before:
                        self.receipt(self.fill("old", before))
                    old = self.state()

                    def fail(source, target):
                        if Path(target).name == failing and "previous" not in str(source):
                            raise OSError("disk trouble")
                        real(source, target)

                    with mock.patch.object(root_module.os, "replace", fail):
                        with self.assertRaisesRegex(OSError, "disk trouble"):
                            self.replace()
                    self.assertEqual(self.state(), old)
                    self.assertFalse(self.root.changed)

    def test_a_legacy_uninstall_is_undone_with_cargos_records(self) -> None:
        self.fill("legacy")
        self.track("bob-cli")
        (self.root.path / ".crates2.json").write_text("{}")
        old = self.state()

        def uninstall_then_fail() -> None:
            for name in BINARIES:
                (self.root.bin / name).unlink()
            (self.root.path / ".crates.toml").write_text("[v1]\n")
            raise KeyboardInterrupt

        with self.assertRaises(KeyboardInterrupt):
            self.replace(uninstall_then_fail)
        self.assertEqual(self.state(), old)

    def test_a_failed_restore_says_where_the_old_files_are(self) -> None:
        self.fill("old")

        def fail(source, target):
            raise OSError("read-only")

        with mock.patch.object(root_module.os, "replace", fail):
            with self.assertRaisesRegex(RestoreError, "previous"):
                self.replace()


if __name__ == "__main__":
    unittest.main()
