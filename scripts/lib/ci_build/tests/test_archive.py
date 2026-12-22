from __future__ import annotations

import io
import lzma
import os
import stat
import tarfile
import tempfile
import unittest
from pathlib import Path

from ci_build.archive import ArchiveError, file_sha256, pack, unpack
from ci_build.contract import BINARIES
from ci_build.tests.support import make_archive


class ArchiveTests(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.dest = self.tmp / "dest"
        self.dest.mkdir()

    def unpack(self, body: bytes) -> dict:
        path = self.tmp / "archive"
        path.write_bytes(body)
        return unpack(path, self.dest)

    def test_round_trip(self) -> None:
        source = self.tmp / "bin"
        source.mkdir()
        shared = os.urandom(200_000)
        for name in BINARIES:
            (source / name).write_bytes(shared + name.encode())
        archive = self.tmp / "out.tar.xz"
        pack(source, archive)
        self.assertLess(archive.stat().st_size, 250_000)
        hashes = unpack(archive, self.dest)
        self.assertEqual(set(hashes), set(BINARIES))
        for name in BINARIES:
            self.assertEqual(hashes[name], file_sha256(source / name))
            self.assertEqual((self.dest / name).read_bytes(), shared + name.encode())
            mode = stat.S_IMODE((self.dest / name).stat().st_mode)
            self.assertEqual(mode, 0o755)

    def test_unexpected_entries_are_refused(self) -> None:
        good = [(name, b"x") for name in BINARIES]
        for label, files in (
            ("twice", good + [("bob", b"y")]),
            ("unexpected entry", good + [("extra", b"y")]),
            ("unexpected entry", [("../bob", b"y")] + good),
            ("unexpected entry", [("/tmp/bob", b"y")] + good),
            ("unexpected entry", [("./bob", b"y")] + good[1:]),
            ("has no tmux_bob_pomodoro", good[:-1]),
            ("unexpected size", [("bob", b"")] + good[1:]),
        ):
            with self.subTest(label=label), self.assertRaisesRegex(ArchiveError, label):
                for path in self.dest.iterdir():
                    path.unlink()
                self.unpack(make_archive(files))
        self.assertFalse((self.tmp / "bob").exists())

    def test_links_and_directories_are_refused(self) -> None:
        for kind in (tarfile.SYMTYPE, tarfile.LNKTYPE, tarfile.DIRTYPE):
            buffer = io.BytesIO()
            with tarfile.open(fileobj=buffer, mode="w") as tar:
                info = tarfile.TarInfo("bob")
                info.type = kind
                info.linkname = "/bin/sh"
                tar.addfile(info)
            with self.subTest(kind=kind):
                with self.assertRaisesRegex(ArchiveError, "not a regular file"):
                    self.unpack(lzma.compress(buffer.getvalue()))
                self.assertEqual(list(self.dest.iterdir()), [])

    def test_damaged_archives_are_refused(self) -> None:
        body = make_archive([(name, os.urandom(50_000)) for name in BINARIES])
        for damaged in (b"", b"not xz", body[: len(body) // 2]):
            with self.subTest(size=len(damaged)), self.assertRaises(ArchiveError):
                for path in self.dest.iterdir():
                    path.unlink()
                self.unpack(damaged)


if __name__ == "__main__":
    unittest.main()
