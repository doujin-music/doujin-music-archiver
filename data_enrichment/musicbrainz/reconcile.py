"""Reconcile one explicitly requested full snapshot before resuming the feed."""

import argparse
import fcntl
import hashlib
import logging
import re
import sqlite3
import time
from contextlib import closing
from dataclasses import dataclass
from pathlib import Path
from typing import Final, NamedTuple

from .feed import KINDS
from .match import load_existing
from .merge import _run_sql
from .snapshot_diff import build_diff
from .sync import _CHANGE, _SCHEMA, _STAGE, _refresh, cursor
from .sync import _record as record_batch

_LOG: Final = logging.getLogger(__name__)
_POLL_SECONDS: Final = 60
_DB_TIMEOUT: Final = 60
_REQUEST: Final = re.compile(r"([0-9]{8}-[0-9]{6}) ([1-9][0-9]*) ([0-9a-f]{64})")


class _Counts(NamedTuple):
    selected: int
    written: int
    reviewed: int


@dataclass(frozen=True, slots=True)
class _Snapshot:
    folder: Path
    sequence: int
    manifest_hash: str


def _read_request(request: Path) -> _Snapshot:
    match = _REQUEST.fullmatch(request.read_text(encoding="ascii").strip())
    if not match:
        raise ValueError("对账请求需要快照名、复制序号和清单 SHA-256")
    name, sequence, digest = match.groups()
    folder = request.parent / "snapshots" / name
    if folder.resolve(strict=True) != folder:
        raise ValueError(f"快照目录不能是符号链接 {folder}")
    return _Snapshot(folder, int(sequence), digest)


def _verify(snapshot: _Snapshot) -> None:
    folder = snapshot.folder
    manifest = (folder / "SHA256SUMS").read_bytes()
    if hashlib.sha256(manifest).hexdigest() != snapshot.manifest_hash:
        raise ValueError("快照校验清单与对账请求不一致")
    hashes: dict[str, str] = {}
    for line in manifest.decode("ascii").splitlines():
        match = re.fullmatch(r"([0-9a-f]{64}) [ *]([a-z-]+)\.tar\.xz", line)
        if not match or match[2] in hashes:
            raise ValueError("快照清单包含无效或重复的记录")
        hashes[match[2]] = match[1]
    if set(hashes) != set(KINDS):
        raise ValueError("快照清单必须包含且仅包含四类实体")
    for kind, digest in hashes.items():
        path = folder / f"{kind}.tar.xz"
        if path.is_symlink() or not path.is_file():
            raise ValueError(f"快照文件无效 {path}")
        with path.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != digest:
                raise ValueError(f"快照文件校验失败 {kind}")
        _LOG.info("%s SHA-256 校验通过", kind)


def _save_database(db: sqlite3.Connection, destination: Path) -> None:
    pending = destination.with_suffix(".pending")
    if pending.is_symlink() or destination.exists():
        raise ValueError(f"拒绝覆盖已有备份 {destination}")
    with closing(sqlite3.connect(pending)) as target:
        db.backup(target, pages=4096)
        if target.execute("PRAGMA quick_check").fetchone() != ("ok",):
            raise ValueError(f"备份完整性检查失败 {pending}")
    pending.replace(destination)


def _readonly(path: Path) -> sqlite3.Connection:
    return sqlite3.connect(path.as_uri() + "?mode=ro", uri=True, timeout=_DB_TIMEOUT)


def _stage(source: sqlite3.Connection, changes: Path, snapshot: _Snapshot) -> None:
    if changes.is_file():
        return
    # A private file-backed database disappears on failure. Only a fully
    # scanned, validated change set can become a restart checkpoint.
    with closing(sqlite3.connect("")) as stage:
        build_diff(source, stage, snapshot.folder, snapshot.sequence)
        with stage:
            stage.execute(
                "CREATE TABLE finished(previous INTEGER, sequence INTEGER, digest TEXT)"
            )
            stage.execute(
                "INSERT INTO finished VALUES (?,?,?)",
                (cursor(source), snapshot.sequence, snapshot.manifest_hash),
            )
        _save_database(stage, changes)


def _apply(
    db: sqlite3.Connection,
    changes: Path,
    snapshot: _Snapshot,
    expected: _Counts | None,
) -> _Counts:
    previous = cursor(db)
    end = snapshot.sequence
    if previous >= end:
        raise ValueError("对账目标必须晚于当前断点")
    db.execute("PRAGMA foreign_keys=ON")
    db.execute("PRAGMA temp_store=FILE")
    db.executescript(_STAGE)
    with closing(_readonly(changes)) as stage, db:
        markers = stage.execute(
            "SELECT previous,sequence,digest FROM finished"
        ).fetchall()
        if markers != [(previous, end, snapshot.manifest_hash)]:
            raise ValueError("对账起点或快照已变化，拒绝套用旧差异")
        db.execute("INSERT INTO temp.batch(sequence) VALUES (?)", (end,))
        records = stage.execute("SELECT kind,id,body FROM changes")
        entities = db.executemany(_CHANGE, records).rowcount
    existing = load_existing(db)
    with db:
        db.execute("BEGIN IMMEDIATE")
        if cursor(db) != previous:
            raise ValueError("对账期间断点已变化")
        _run_sql(db, _SCHEMA)
        record_batch(db, range(previous + 1, end + 1), frozenset(), entities, existing)
        counts = _Counts(
            *db.execute(
                "SELECT selected,written,reviewed FROM mb_delta WHERE sequence=?",
                (end,),
            ).fetchone()
        )
        if expected is not None and counts != expected:
            raise ValueError("正式写入与副本复核数量不一致，已回滚")
    return counts


def _reconcile(db: sqlite3.Connection, data: Path, snapshot: _Snapshot) -> None:
    previous = cursor(db)
    if previous >= snapshot.sequence:
        _LOG.info("断点已达到 %d，无需重复应用快照", previous)
        return
    _verify(snapshot)
    name = f"musicbrainz-{snapshot.folder.name}-from-{previous}"
    directory = data / "backups" / name
    directory.mkdir(parents=True, exist_ok=True)
    if directory.resolve() != directory:
        raise ValueError("备份目录不能是符号链接")
    before = directory / "before.db"
    changes = directory / "changes.db"
    if not before.exists():
        _save_database(db, before)
    with closing(_readonly(before)) as source, closing(sqlite3.connect("")) as preview:
        if cursor(source) != previous:
            raise ValueError("备份序号与当前断点不一致")
        _stage(source, changes, snapshot)
        source.backup(preview)
        counts = _apply(preview, changes, snapshot, None)
        if preview.execute("PRAGMA foreign_key_check").fetchone() is not None:
            raise ValueError("对账副本外键检查失败")
        if preview.execute("PRAGMA quick_check").fetchone() != ("ok",):
            raise ValueError("对账副本完整性检查失败")
        _LOG.info("对账副本检查通过 %s", counts)
    with (data / "catalog-sync.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        _apply(db, changes, snapshot, counts)
    _LOG.info("已通过快照 %s 对账至 %d", snapshot.folder.name, snapshot.sequence)


def run(data: Path) -> None:
    """Wait for the pinned download, reconcile once and refresh the index.

    Leave the request pending if any verification or publication fails.
    """
    data = data.resolve(strict=True)
    directory = data / "musicbrainz"
    request = directory / "reconcile.request"
    snapshot = _read_request(request)
    ready = snapshot.folder / "verified"
    _LOG.info("等待下载器完成四类快照校验，目标序号 %d", snapshot.sequence)
    while not ready.is_file():
        time.sleep(_POLL_SECONDS)
    if ready.read_text(encoding="ascii").strip() != str(snapshot.sequence):
        raise ValueError("下载器确认的序号与对账请求不一致")
    catalog = data / "cache.db"
    with (
        (directory / "sync.lock").open("a") as lock,
        closing(
            sqlite3.connect(
                catalog.as_uri() + "?mode=rw", uri=True, timeout=_DB_TIMEOUT
            )
        ) as db,
    ):
        fcntl.flock(lock, fcntl.LOCK_EX)
        _reconcile(db, data, snapshot)
        _refresh(db, catalog, None)
    if _read_request(request) != snapshot:
        raise ValueError("对账期间请求已变化，请检查新请求")
    request.rename(directory / f"reconciled-{snapshot.folder.name}-{time.time_ns()}")


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s")
    logging.getLogger("data_enrichment.musicbrainz.merge").setLevel(logging.WARNING)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("data", type=Path)
    run(parser.parse_args().data)
