"""Validate and stream a single hourly MusicBrainz JSON archive."""

import json
import lzma
import re
import tarfile
from collections.abc import Iterator
from pathlib import Path
from typing import Final

_SCHEMA: Final = {"SCHEMA_SEQUENCE": b"31", "JSON_DUMPS_SCHEMA_NUMBER": b"1"}
_MBID: Final = re.compile(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}")
_CHUNK: Final = 256 * 1024


def _parse(raw: bytes, member: str, number: int) -> tuple[str, str]:
    try:
        line = raw.decode("utf-8").rstrip("\r\n")
        row: object = json.loads(line)
    except (UnicodeDecodeError, json.JSONDecodeError):
        raise ValueError(f"{member} 第 {number} 行不是有效的 UTF-8 JSON") from None
    mbid = row.get("id") if isinstance(row, dict) else None
    if not isinstance(mbid, str) or not _MBID.fullmatch(mbid):
        raise ValueError(f"{member} 第 {number} 行缺少有效的 MBID")
    return mbid, line


def _members(
    archive: tarfile.TarFile, sequence: int, kind: str
) -> Iterator[tuple[str, str]]:
    metadata = {**_SCHEMA, "REPLICATION_SEQUENCE": str(sequence).encode("ascii")}
    payload = f"mbdump/{kind}"
    missing = {payload, *metadata}
    for member in archive:
        name = member.name
        if name != payload and name not in metadata:
            continue
        if name not in missing or not member.isfile():
            raise ValueError(f"{sequence} 增量包成员重复或无效 {name}")
        missing.remove(name)
        stream = archive.extractfile(member)
        if stream is None:
            raise ValueError(f"{sequence} 无法读取 {name}")
        with stream:
            if name in metadata:
                if (
                    member.size > tarfile.BLOCKSIZE
                    or stream.read().strip() != metadata[name]
                ):
                    raise ValueError(f"{sequence} 增量包 {name} 不匹配")
                continue
            for number, raw in enumerate(stream, 1):
                yield _parse(raw, name, number)
    if missing:
        raise ValueError(f"{sequence} 增量包缺少 {sorted(missing)}")


def rows(path: Path, sequence: int, kind: str) -> Iterator[tuple[str, str]]:
    """Yield MBIDs and their original JSON lines without extracting files.

    Consume the iterator before committing. Trailing metadata and the XZ
    footer are checked at the end. Invalid contents raise ValueError and
    damaged archives raise OSError.
    """
    try:
        with lzma.LZMAFile(path, format=lzma.FORMAT_XZ) as source:
            with tarfile.open(fileobj=source, mode="r|") as archive:
                yield from _members(archive, sequence, kind)
            # Tar ends before the XZ checksum and footer.
            while source.read(_CHUNK):
                pass
    except (tarfile.TarError, EOFError, lzma.LZMAError):
        raise OSError(f"{sequence} {kind} 增量包损坏或截断") from None


def verify(path: Path, sequence: int, kind: str) -> None:
    """Fully validate a download before publishing it to the packet cache."""
    for _ in rows(path, sequence, kind):
        pass
