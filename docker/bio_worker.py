"""Collect native artist biographies and linked Wikipedia introductions."""

import argparse
import fcntl
import json
import logging
import signal
import sqlite3
from contextlib import closing
from pathlib import Path
from threading import Event
from time import time
from typing import Final

from bio_http import Biography, FetchError
from bio_native import fetch_native
from bio_wiki import fetch_musicbrainz

_LOG: Final = logging.getLogger(__name__)
_DATA: Final = Path(__file__).resolve().parents[1] / "data"
_MB: Final = "musicbrainz"
_SOURCES: Final = ("vocadb", "touhoudb", "utaitedb", "bangumi", _MB)
_DAY: Final = 86400
_EMPTY_REFRESH: Final = 30 * _DAY
_TEXT_REFRESH: Final = 90 * _DAY
_INTERVAL: Final = 6
_WIKI_INTERVAL: Final = 60
_WIKI_BATCH: Final = 20
_BACKOFF: Final = (60, 300, 1800, 3600)
_IDLE: Final = 60
_HEALTH_WINDOW: Final = 240


def open_state(data: Path) -> sqlite3.Connection:
    """Open the separate archive and attach the existing catalog read-only.

    The caller closes the connection. Unknown schema versions are rejected.
    """
    root = data.resolve(strict=True)
    folder = root / "biographies"
    catalog = root / "cache.db"
    path = folder / "progress.db"
    if folder.is_symlink() or catalog.is_symlink() or path.is_symlink():
        raise ValueError("曲库和简介归档必须使用数据目录内的实际路径")
    folder.mkdir(exist_ok=True)
    db = sqlite3.connect(path.as_uri(), uri=True, timeout=15)
    try:
        db.execute("PRAGMA foreign_keys=ON")
        db.execute("PRAGMA journal_mode=WAL")
        version = db.execute("PRAGMA user_version").fetchone()[0]
        if version == 0:
            db.executescript(
                Path(__file__).with_name("bio_v1.sql").read_text(encoding="utf-8")
            )
        elif version != 1:
            raise ValueError(f"无法识别简介归档版本 {version}")
        db.execute("ATTACH DATABASE ? AS catalog", (catalog.as_uri() + "?mode=ro",))
        db.execute("SELECT description FROM catalog.catalog_artists LIMIT 0")
        with db:
            db.executemany(
                "INSERT INTO providers(provider) VALUES (?) ON CONFLICT DO NOTHING",
                ((source,) for source in _SOURCES),
            )
        return db
    except (sqlite3.Error, OSError, ValueError):
        db.close()
        raise


def _scan(db: sqlite3.Connection, provider: str, now: int) -> None:
    # MusicBrainz uses description for disambiguation, not a biography.
    with db:
        db.execute(
            """INSERT INTO queue(provider,artist_id,credits)
               WITH candidates AS MATERIALIZED (
                   SELECT a.artist_id,
                          (SELECT count(*) FROM catalog.catalog_album_credits c
                           WHERE c.provider=a.provider AND c.artist_id=a.artist_id)
                        + (SELECT count(*) FROM catalog.catalog_track_credits c
                           WHERE c.provider=a.provider AND c.artist_id=a.artist_id)
                          AS credits
                   FROM catalog.catalog_artists a
                   WHERE a.provider=?1 AND
                       (a.provider='musicbrainz' OR NULLIF(trim(a.description),'') IS NULL)
                       AND NOT EXISTS (SELECT 1 FROM queue q WHERE q.provider=a.provider
                                       AND q.artist_id=a.artist_id)
               )
               SELECT ?1,artist_id,credits FROM candidates WHERE credits>0""",
            (provider,),
        )
        added = db.execute("SELECT changes()").fetchone()[0]
        db.execute(
            "UPDATE providers SET next_scan=? WHERE provider=?", (now + _DAY, provider)
        )
    _LOG.info("%s 发现 %d 份待补资料", provider, added)


def _due(db: sqlite3.Connection, provider: str, now: int) -> list[str]:
    limit = _WIKI_BATCH if provider == _MB else 1
    # Check scheduled retries before the initial backlog, even while it grows.
    rows = db.execute(
        """SELECT artist_id FROM queue WHERE provider=? AND due>0 AND due<=?
           ORDER BY due,credits DESC,artist_id LIMIT ?""",
        (provider, now, limit),
    ).fetchall()
    if not rows:
        rows = db.execute(
            """SELECT artist_id FROM queue WHERE provider=? AND due=0
               ORDER BY credits DESC,artist_id LIMIT ?""",
            (provider, limit),
        ).fetchall()
    return [row[0] for row in rows]


def _retry(
    db: sqlite3.Connection, provider: str, ids: list[str], error: FetchError
) -> None:
    now = int(time())
    count = db.execute(
        "SELECT failures FROM providers WHERE provider=?", (provider,)
    ).fetchone()[0]
    delay = max(_BACKOFF[min(count, len(_BACKOFF) - 1)], error.retry_after)
    if error.status == 403:
        delay = max(delay, 6 * 3600)
    if error.status == 429:
        delay = max(delay, 3600)
    with db:
        db.execute(
            """UPDATE providers SET failures=failures+1,next_request=?,last_error=?
               WHERE provider=?""",
            (now + delay, str(error), provider),
        )
        # A malformed item must not permanently block the rest of the source.
        if count >= 2 and error.status not in (403, 429):
            db.executemany(
                "UPDATE queue SET due=?,failed=1 WHERE provider=? AND artist_id=?",
                ((now + _DAY, provider, artist_id) for artist_id in ids),
            )
    _LOG.warning("%s 请求失败，%s，%d 秒后重试", provider, error, delay)


def _save(
    db: sqlite3.Connection, provider: str, results: dict[str, Biography | None]
) -> None:
    now = int(time())
    written = 0
    with db:
        for artist_id, entry in results.items():
            if entry is not None:
                db.execute(
                    """INSERT INTO biographies(provider,artist_id,body,source_url,language,fetched_at)
                       VALUES (?,?,?,?,?,?) ON CONFLICT(provider,artist_id) DO UPDATE SET
                           body=excluded.body,source_url=excluded.source_url,
                           language=excluded.language,fetched_at=excluded.fetched_at""",
                    (provider, artist_id, entry.text, entry.url, entry.language, now),
                )
                written += 1
            refresh = _EMPTY_REFRESH if entry is None else _TEXT_REFRESH
            db.execute(
                """UPDATE queue SET checked_at=?,due=?,failed=0
                   WHERE provider=? AND artist_id=?""",
                (now, now + refresh, provider, artist_id),
            )
        db.execute(
            "UPDATE providers SET failures=0,last_error=NULL WHERE provider=?",
            (provider,),
        )
    _LOG.info("%s 核对 %d 份，取得简介 %d 份", provider, len(results), written)


def collect(db: sqlite3.Connection, provider: str) -> None:
    """Check a due batch and commit successful texts with their checkpoint."""
    now = int(time())
    scan, due = db.execute(
        "SELECT next_scan,next_request FROM providers WHERE provider=?", (provider,)
    ).fetchone()
    if due > now:
        return
    if scan <= now:
        _scan(db, provider, now)
    ids = _due(db, provider, now)
    interval = _WIKI_INTERVAL if provider == _MB else _INTERVAL
    with db:
        db.execute(
            "UPDATE providers SET last_attempt=?,next_request=? WHERE provider=?",
            (now, now + (interval if ids else _IDLE), provider),
        )
    if not ids:
        return
    try:
        if provider == _MB:
            results = fetch_musicbrainz(ids)
        else:
            results = {ids[0]: fetch_native(provider, ids[0])}
    except FetchError as error:
        if provider != _MB and error.status == 404:
            _save(db, provider, {ids[0]: None})
        else:
            _retry(db, provider, ids, error)
        return
    _save(db, provider, results)


def _status(folder: Path) -> None:
    uri = (folder / "progress.db").as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        db.row_factory = sqlite3.Row
        for row in db.execute(
            """SELECT p.provider,p.last_attempt,p.next_request,p.failures,p.last_error,
                      (SELECT count(*) FROM queue q WHERE q.provider=p.provider) AS total,
                      (SELECT count(checked_at) FROM queue q WHERE q.provider=p.provider) AS checked,
                      (SELECT count(*) FROM queue q WHERE q.provider=p.provider AND failed=1) AS deferred,
                      (SELECT count(*) FROM biographies b WHERE b.provider=p.provider) AS collected
               FROM providers p ORDER BY p.provider"""
        ):
            print(json.dumps(dict(row), ensure_ascii=False))


def _run(folder: Path, stop: Event, *, once: bool) -> None:
    heartbeat = folder / "worker.lock"
    if heartbeat.is_symlink():
        raise ValueError("简介进度锁不能是符号链接")
    with heartbeat.open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        with closing(open_state(folder.parent)) as db:
            while not stop.is_set():
                for provider in _SOURCES:
                    if stop.is_set():
                        return
                    heartbeat.touch()
                    collect(db, provider)
                if once:
                    return
                due = db.execute("SELECT min(next_request) FROM providers").fetchone()[
                    0
                ]
                stop.wait(min(_IDLE, max(0, due - int(time()))))


def main() -> None:
    """Start a single worker or inspect its persisted state."""
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--once", action="store_true", help="每站最多执行一批")
    modes.add_argument("--health", action="store_true", help="检查心跳")
    modes.add_argument("--status", action="store_true", help="显示分站进度")
    args = parser.parse_args()
    folder = _DATA / "biographies"
    if folder.is_symlink():
        raise ValueError("简介目录不能是符号链接")
    if args.health:
        raise SystemExit(
            0
            if time() - (folder / "worker.lock").stat().st_mtime <= _HEALTH_WINDOW
            else 1
        )
    if args.status:
        _status(folder)
        return
    folder.mkdir(exist_ok=True)
    logging.basicConfig(
        level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s"
    )
    stop = Event()
    signal.signal(signal.SIGTERM, lambda signum, frame: stop.set())
    signal.signal(signal.SIGINT, lambda signum, frame: stop.set())
    _run(folder, stop, once=args.once)


if __name__ == "__main__":
    main()
