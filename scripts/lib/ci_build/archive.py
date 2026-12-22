from __future__ import annotations

"""Pack and unpack the one-stream xz archive that holds all four binaries."""

import hashlib
import lzma
import os
import tarfile
from pathlib import Path

from ci_build.contract import BINARIES

# The four binaries share nearly all of their code. A window longer than two of
# them lets xz store that code once.
DICT_SIZE = 192 * 1024 * 1024
_FILTERS = [{"id": lzma.FILTER_LZMA2, "preset": 6, "dict_size": DICT_SIZE}]
_MAX_BINARY = 1024 * 1024 * 1024
_CHUNK = 1024 * 1024


class ArchiveError(ValueError):
    """The archive does not hold exactly the four binaries."""


def file_sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(_CHUNK), b""):
            digest.update(chunk)
    return digest.hexdigest()


def pack(bin_dir: Path, output: Path) -> None:
    with lzma.open(output, "wb", format=lzma.FORMAT_XZ, filters=_FILTERS) as stream:
        with tarfile.open(
            fileobj=stream, mode="w", format=tarfile.USTAR_FORMAT
        ) as tar:
            for name in BINARIES:
                source = bin_dir / name
                info = tarfile.TarInfo(name)
                info.size = source.stat().st_size
                info.mode = 0o755
                with open(source, "rb") as handle:
                    tar.addfile(info, handle)


def _extract(tar: tarfile.TarFile, member: tarfile.TarInfo, target: Path) -> str:
    source = tar.extractfile(member)
    if source is None:
        raise ArchiveError(f"{member.name} has no content")
    digest = hashlib.sha256()
    written = 0
    descriptor = os.open(str(target), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o755)
    with open(descriptor, "wb") as handle:
        for chunk in iter(lambda: source.read(_CHUNK), b""):
            handle.write(chunk)
            digest.update(chunk)
            written += len(chunk)
    if written != member.size:
        raise ArchiveError(f"{member.name} is truncated")
    os.chmod(target, 0o755)
    return digest.hexdigest()


def unpack(archive: Path, dest: Path) -> dict[str, str]:
    """Extract the four binaries into *dest* and return their SHA-256 digests."""
    hashes: dict[str, str] = {}
    try:
        with tarfile.open(archive, "r:xz") as tar:
            for member in tar:
                if member.name not in BINARIES:
                    raise ArchiveError(f"unexpected entry {member.name!r}")
                if member.name in hashes:
                    raise ArchiveError(f"{member.name} appears twice")
                if member.type not in (tarfile.REGTYPE, tarfile.AREGTYPE):
                    raise ArchiveError(f"{member.name} is not a regular file")
                if not 0 < member.size <= _MAX_BINARY:
                    raise ArchiveError(f"{member.name} has an unexpected size")
                hashes[member.name] = _extract(tar, member, dest / member.name)
    except (tarfile.TarError, lzma.LZMAError, EOFError) as exc:
        raise ArchiveError(f"cannot read the archive: {exc}") from exc
    absent = [name for name in BINARIES if name not in hashes]
    if absent:
        raise ArchiveError(f"the archive has no {', '.join(absent)}")
    return hashes
