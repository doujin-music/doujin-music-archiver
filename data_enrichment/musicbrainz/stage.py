"""Validate and reduce the filtered dumps before touching the catalog."""

import argparse
import gzip
import hashlib
import json
import logging
import sqlite3
from collections import Counter
from collections.abc import Iterator
from concurrent.futures import ProcessPoolExecutor
from contextlib import closing
from itertools import batched, chain
from pathlib import Path
from typing import Final, NamedTuple

from .entities import stage_entities
from .match import Existing, load_existing
from .records import Release, parse_release

_LOG: Final = logging.getLogger(__name__)
_WORKERS: Final = 6
_BATCH: Final = 64
_REPORT: Final = 10_000
_ENTITIES: Final = """
CREATE TABLE artist(id TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT, comment TEXT);
CREATE TABLE rg(id TEXT PRIMARY KEY, title TEXT NOT NULL, kind TEXT,
                secondary TEXT, first_date TEXT);
CREATE TABLE work(id TEXT PRIMARY KEY, title TEXT NOT NULL, languages TEXT, kind TEXT);
CREATE TABLE performance(recording TEXT NOT NULL, work TEXT NOT NULL,
                         PRIMARY KEY(recording,work)) WITHOUT ROWID;
CREATE TABLE writer(work TEXT NOT NULL, artist TEXT NOT NULL, role TEXT NOT NULL,
                    name TEXT NOT NULL, PRIMARY KEY(work,artist,role)) WITHOUT ROWID;
"""
_RELEASES: Final = """
CREATE TABLE incoming(
    id TEXT PRIMARY KEY, group_id TEXT NOT NULL, layout BLOB NOT NULL,
    title TEXT NOT NULL, artist TEXT NOT NULL, number TEXT, barcode TEXT,
    date TEXT, label TEXT, media TEXT, comment TEXT, status TEXT, front INTEGER NOT NULL,
    credits TEXT NOT NULL, tracks TEXT NOT NULL, artist_jp INTEGER NOT NULL,
    issued_jp INTEGER NOT NULL, target_provider TEXT, target_album TEXT, reason TEXT,
    fingerprint BLOB NOT NULL
);
"""
_INSERT: Final = """
INSERT INTO incoming(
    id,group_id,layout,title,artist,number,barcode,date,label,media,comment,status,
    front,credits,tracks,artist_jp,issued_jp,target_provider,target_album,reason,fingerprint
) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
"""


class _Package(NamedTuple):
    release: Release
    artist_jp: bool
    issued_jp: bool


def _parse(batch: tuple[tuple[bytes, bytes], ...]) -> list[_Package]:
    result = []
    for line, index in batch:
        flags = json.loads(index)
        release = parse_release(line)
        if release.id != flags["id"] or release.group_id != flags["release_group"]:
            raise ValueError(f"发行索引与记录不符 {release.id}")
        artist = flags["artist_jp"]
        issued = flags["issued_jp"]
        if (
            type(artist) is not bool
            or type(issued) is not bool
            or not (artist or issued)
        ):
            raise ValueError(f"缺少日本筛选依据 {release.id}")
        result.append(_Package(release, artist, issued))
    return result


def _stream(source: Path) -> Iterator[_Package]:
    with (
        gzip.open(source / "release.jsonl.gz", "rb") as releases,
        gzip.open(source / "index.jsonl.gz", "rb") as index,
        ProcessPoolExecutor(_WORKERS) as pool,
    ):
        batches = batched(zip(releases, index, strict=True), _BATCH)
        # Python 3.12 submits the entire iterable to map without a buffer limit.
        for window in batched(batches, _WORKERS * 2):
            yield from chain.from_iterable(pool.map(_parse, window))


def _json(value: object) -> str:
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def _row(item: _Package, existing: Existing) -> tuple[object, ...]:
    release = item.release
    # With no recording list there is no evidence for collapsing editions.
    sequence = [(t.disc, t.position, t.recording) for t in release.tracks]
    layout = hashlib.sha256(_json(sequence or release.id).encode()).digest()
    match = existing.match(release)
    target = (match.provider, match.album_id, match.reason) if match else (None,) * 3
    return (
        release.id,
        release.group_id,
        layout,
        release.title,
        release.artist,
        release.number,
        release.barcode,
        release.date,
        release.label,
        release.media,
        release.comment,
        release.status,
        release.front,
        _json(release.credits),
        _json(release.tracks),
        item.artist_jp,
        item.issued_jp,
        *target,
        hashlib.sha256(_json(item).encode()).digest(),
    )


def stage_releases(
    db: sqlite3.Connection, source: Path, counts: dict[str, int], catalog: Path
) -> None:
    """Match source IDs and exact track lists against a read-only baseline."""
    with closing(sqlite3.connect(catalog.as_uri() + "?mode=ro", uri=True)) as prior:
        existing = load_existing(prior)
    _LOG.info("已读取原曲库，开始核对发行记录")
    actual: Counter[str] = Counter()
    with db:
        for batch in batched(_stream(source), _BATCH):
            db.executemany(_INSERT, (_row(item, existing) for item in batch))
            actual["release"] += len(batch)
            actual["artist_jp"] += sum(item.artist_jp for item in batch)
            actual["issued_jp"] += sum(item.issued_jp for item in batch)
            if actual["release"] % _REPORT < len(batch):
                _LOG.info("已核对 %d 条发行", actual["release"])
        for key in ("release", "artist_jp", "issued_jp"):
            if counts[key] != actual[key]:
                raise ValueError(f"{key} 应有 {counts[key]} 条，实际 {actual[key]}")
        db.execute("CREATE INDEX incoming_layout ON incoming(group_id,layout)")
    _LOG.info("发行核对完成 %s", actual)


def stage(source: Path, output: Path, catalog: Path | None) -> None:
    """Build one new staging database. Incomplete dumps fail closed."""
    manifest = json.loads((source / "complete.json").read_bytes())
    if manifest["snapshot"] != source.name:
        raise ValueError(f"快照标识与目录不符 {source}")
    counts: dict[str, int] = manifest["counts"]
    for kind in ("release", "artist", "release-group", "work", "index"):
        path = (source / f"{kind}.jsonl.gz").resolve(strict=True)
        if not path.is_relative_to(source):
            raise ValueError(f"文件在快照目录之外 {path}")
        if kind != "index" and (type(counts[kind]) is not int or counts[kind] <= 0):
            raise ValueError(f"无效的实体计数 {kind}")
    output.touch(exist_ok=False)
    with closing(sqlite3.connect(output)) as db:
        db.execute("PRAGMA cache_size=-524288")
        db.executescript(_RELEASES if catalog else _ENTITIES)
        if catalog:
            stage_releases(db, source, counts, catalog)
        else:
            stage_entities(db, source, counts)
        with db:
            db.execute("CREATE TABLE finished(snapshot TEXT PRIMARY KEY)")
            db.execute("INSERT INTO finished(snapshot) VALUES (?)", (source.name,))


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--catalog", type=Path, help="传入只读基准库时处理发行记录")
    args = parser.parse_args()
    stage(
        args.source.resolve(),
        args.output.resolve(),
        args.catalog.resolve() if args.catalog else None,
    )
