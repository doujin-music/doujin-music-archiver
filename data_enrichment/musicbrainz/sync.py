"""Apply contiguous MusicBrainz JSON packets to the existing Japanese catalog."""

import argparse
import fcntl
import http.client
import json
import logging
import sqlite3
import subprocess
from contextlib import closing
from dataclasses import dataclass
from pathlib import Path
from typing import Final

from .archive import rows
from .feed import KINDS, AccessDenied, Feed, Gaps, fetch
from .japan import prepare_japan
from .match import Existing, load_existing
from .merge import _run_sql
from .project import project_releases
from .stage import _RELEASES

_LOG: Final = logging.getLogger(__name__)
_SCHEMA: Final = Path(__file__).with_name("delta.sql")
_BATCH_HOURS: Final = 6
_DB_TIMEOUT: Final = 30
_STAGE: Final = """
CREATE TEMP TABLE changes(
    kind TEXT NOT NULL, id TEXT NOT NULL, body TEXT NOT NULL,
    PRIMARY KEY(kind,id)
) WITHOUT ROWID;
CREATE TEMP TABLE batch(sequence INTEGER NOT NULL);
""" + _RELEASES.replace("CREATE TABLE incoming", "CREATE TEMP TABLE incoming")
_CHANGE: Final = """
INSERT INTO temp.changes(kind,id,body) VALUES (?,?,?)
ON CONFLICT(kind,id) DO UPDATE SET body=excluded.body
"""


@dataclass(frozen=True, slots=True)
class Settings:
    """Local catalog and feed paths. The token itself never enters arguments."""

    catalog: Path
    cache: Path
    token_file: Path
    interface: str
    indexer: Path | None
    through: int | None


def cursor(db: sqlite3.Connection) -> int:
    """Read the last committed batch or the initial snapshot sequence."""
    initial = db.execute(
        "SELECT sequence FROM mb_import WHERE schema_version=1"
    ).fetchall()
    if len(initial) != 1:
        raise ValueError("缺少唯一的全量导入记录")
    last: int = initial[0][0]
    if db.execute("SELECT 1 FROM sqlite_schema WHERE name='mb_delta'").fetchone():
        for first, end in db.execute(
            "SELECT first_sequence,sequence FROM mb_delta ORDER BY sequence"
        ):
            if first != last + 1:
                raise ValueError(f"同步历史存在断档 {last} → {first}")
            last = end
    return last


def _stage(db: sqlite3.Connection, cache: Path, numbers: range, gaps: Gaps) -> int:
    # Use a file-backed TEMP database. A failed download or a bad archive
    # cannot start a write transaction against the catalog.
    with db:
        db.execute("DELETE FROM temp.changes")
        db.execute("DELETE FROM temp.batch")
        db.execute("DELETE FROM temp.incoming")
        db.execute("INSERT INTO temp.batch(sequence) VALUES (?)", (numbers[-1],))
        for seq in numbers:
            for kind in KINDS:
                if (seq, kind) in gaps:
                    continue
                archive = cache / str(seq) / f"{kind}.tar.xz"
                contents = rows(archive, seq, kind)
                db.executemany(_CHANGE, ((kind, mbid, line) for mbid, line in contents))
        count: int = db.execute("SELECT count(*) FROM temp.changes").fetchone()[0]
    return count


def _record(
    db: sqlite3.Connection,
    numbers: range,
    gaps: Gaps,
    entities: int,
    existing: Existing,
) -> None:
    end = numbers[-1]
    selected = prepare_japan(db, existing)
    written = project_releases(db)
    db.execute(
        """UPDATE mb_review AS r SET body=(
               SELECT c.body FROM temp.changes AS c WHERE c.kind=r.kind AND c.id=r.id
           ) WHERE sequence=? AND body IS NULL""",
        (end,),
    )
    reviewed, missing = db.execute(
        "SELECT count(*),count(*)-count(body) FROM mb_review WHERE sequence=?", (end,)
    ).fetchone()
    if missing:
        raise ValueError("待复核记录缺少原始数据")
    empty = sorted(item for item in gaps if item[0] in numbers)
    db.execute(
        """INSERT INTO mb_delta(
               sequence,first_sequence,applied_at,empty_packets,entities,selected,written,reviewed
           ) VALUES (?,?,unixepoch(),?,?,?,?,?)""",
        (end, numbers.start, json.dumps(empty), entities, selected, written, reviewed),
    )


def apply_packets(
    db: sqlite3.Connection, cache: Path, numbers: range, gaps: Gaps, existing: Existing
) -> None:
    """Commit verified packets and their cursor together in bounded batches.

    Raise on missing archives, a discontinuity or a concurrent update.
    Earlier completed batches remain safe to resume.
    """
    if db.in_transaction or numbers.step != 1:
        raise ValueError("增量写入需要空闲连接和连续序号")
    db.execute("PRAGMA foreign_keys=ON")
    db.executescript(_STAGE)
    for start in range(numbers.start, numbers.stop, _BATCH_HOURS):
        batch = range(start, min(start + _BATCH_HOURS, numbers.stop))
        entities = _stage(db, cache, batch, gaps)
        with db:
            db.execute("BEGIN IMMEDIATE")
            if cursor(db) != start - 1:
                raise ValueError(f"同步位置已变化，拒绝跳至 {start}")
            _run_sql(db, _SCHEMA)
            _record(db, batch, gaps, entities, existing)
        _LOG.info("已提交 %d–%d，共 %d 个变更实体", start, batch[-1], entities)
    db.executescript(
        "DROP TABLE temp.changes; DROP TABLE temp.batch; DROP TABLE temp.incoming;"
    )


def _refresh(db: sqlite3.Connection, catalog: Path, indexer: Path | None) -> None:
    if not db.execute("SELECT 1 FROM catalog_search_pending LIMIT 1").fetchone():
        return
    if indexer is None:
        # A normal keyword search runs the app's own indexer and leaves
        # other providers' metadata unchanged.
        with closing(
            http.client.HTTPConnection("127.0.0.1", 8787, timeout=180)
        ) as client:
            client.request(
                "GET", "/api/catalog?provider=musicbrainz&q=MusicBrainz&limit=1"
            )
            with client.getresponse() as response:
                if response.status != 200:
                    raise RuntimeError(f"搜索刷新失败 HTTP {response.status}")
                response.read()
    else:
        subprocess.run(
            [indexer, "--cache-db", catalog, "backfill", "--index"],
            check=True,
            timeout=600,
        )
    if db.execute(
        "SELECT 1 FROM catalog_search_pending WHERE provider='musicbrainz' LIMIT 1"
    ).fetchone():
        raise RuntimeError("MusicBrainz 搜索队列仍未清空")
    _LOG.info("搜索索引已更新")


def synchronize(settings: Settings) -> None:
    """Fetch and apply new hours, resuming the search queue on retry."""
    settings.cache.mkdir(parents=True, exist_ok=True)
    with (
        (settings.cache.parent / "sync.lock").open("a") as task,
        closing(
            sqlite3.connect(
                settings.catalog.as_uri() + "?mode=rw", uri=True, timeout=_DB_TIMEOUT
            )
        ) as db,
    ):
        fcntl.flock(task, fcntl.LOCK_EX | fcntl.LOCK_NB)
        db.execute("PRAGMA temp_store=FILE")
        db.execute("PRAGMA temp.cache_size=-131072")
        db.execute("PRAGMA cache_size=-262144")
        start = cursor(db) + 1
        _refresh(db, settings.catalog, settings.indexer)
        with closing(Feed(settings.token_file, settings.interface)) as client:
            latest = client.latest()
        stop = latest if settings.through is None else settings.through
        if stop > latest or stop < start - 1:
            raise ValueError(
                f"目标序号 {stop} 超出范围，已同步 {start - 1}，官方 {latest}"
            )
        _LOG.info(
            "当前 %d，目标 %d，官方 %d，网卡 %s",
            start - 1,
            stop,
            latest,
            settings.interface,
        )
        if stop < start:
            return
        numbers, gaps = fetch(
            settings.cache,
            range(start, stop + 1),
            settings.token_file,
            settings.interface,
        )
        if not numbers:
            _LOG.info("暂无完整的新时段，仍在 %d", start - 1)
            return
        with (settings.catalog.parent / "catalog-sync.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            existing = load_existing(db)
            apply_packets(db, settings.cache, numbers, gaps, existing)
            _refresh(db, settings.catalog, settings.indexer)
        _LOG.info("增量同步完成，已提交至 %d", cursor(db))


def main() -> None:
    """Run once. The calling scheduler handles bounded retries."""
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s")
    logging.getLogger("data_enrichment.musicbrainz.merge").setLevel(logging.WARNING)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--catalog", type=Path, required=True)
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--token-file", type=Path, required=True)
    parser.add_argument(
        "--interface", required=True, help="指定 Linux 网卡名，或用 default 走默认路由"
    )
    parser.add_argument("--through", type=int)
    parser.add_argument(
        "--indexer",
        type=Path,
        help="离线副本使用的 Rust 程序，线上默认触发本机 API 搜索",
    )
    args = parser.parse_args()
    settings = Settings(
        args.catalog.resolve(strict=True),
        args.cache.resolve(),
        args.token_file,
        args.interface,
        args.indexer,
        args.through,
    )
    try:
        synchronize(settings)
    except (AccessDenied, PermissionError) as exc:
        _LOG.error("%s", exc)
        raise SystemExit(78) from None


if __name__ == "__main__":
    main()
