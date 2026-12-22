"""Collect song pages into a durable archive and update linked tracks."""

import argparse
import fcntl
import json
import logging
import math
import signal
import sqlite3
from contextlib import closing
from dataclasses import dataclass
from pathlib import Path
from threading import Event
from time import time
from typing import Final

from lyric_catalog import archive_page, initialize_archive, publish_page, replay_missing
from lyric_page import PAGE_SIZE, PROVIDERS, FetchError, Page, fetch_page, fetch_song

_LOG: Final = logging.getLogger(__name__)
_DATA: Final = Path(__file__).resolve().parents[1] / "data"
_DAY: Final = 86400
_RESCAN: Final = 30 * _DAY
_INTERVAL: Final = 120
_REPAIR_INTERVAL: Final = 10 * 60
_HEARTBEAT: Final = 60
_DB_TIMEOUT: Final = 15
_BACKOFF: Final = (600, 1800, 3600, 6 * 3600, _DAY)


@dataclass(frozen=True, slots=True)
class _Job:
    provider: str
    start: int
    failures: int
    # A timestamp marks the cutoff between this catch-up and older imports.
    head_due: int | None


@dataclass(frozen=True, slots=True)
class _Repair:
    provider: str
    song_id: str
    failures: int


def _initialize(state: sqlite3.Connection, now: int) -> None:
    state.execute("PRAGMA foreign_keys=ON")
    initialize_archive(state)
    with state:
        state.executemany(
            "INSERT INTO progress(provider) VALUES (?) ON CONFLICT DO NOTHING",
            ((provider,) for provider in PROVIDERS),
        )
        state.execute(
            "INSERT INTO replay(id, due) VALUES (1, ?) ON CONFLICT DO NOTHING",
            (now + _DAY,),
        )


def _next_job(state: sqlite3.Connection, now: int) -> tuple[_Job | _Repair | None, int]:
    last, repaired = state.execute(
        "SELECT max(last_attempt), max(last_repair) FROM progress"
    ).fetchone()
    if last and last + _INTERVAL > now:
        return None, last + _INTERVAL - now
    # Limit repairs to one slot in five so a backlog cannot stall the scan.
    if not repaired or repaired + _REPAIR_INTERVAL <= now:
        pending = state.execute(
            """SELECT r.provider,r.song_id,r.failures FROM song_retries AS r
               INNER JOIN progress AS p ON p.provider=r.provider
               WHERE r.retry_at<=? AND p.retry_at<=?
               ORDER BY r.retry_at,r.provider,r.song_id LIMIT 1""",
            (now, now),
        ).fetchone()
        if pending is not None:
            return _Repair(*pending), 0
    rows = state.execute(
        """SELECT provider, next_start, scan_due, head_start, head_due, failures
           FROM progress WHERE retry_at <= ? ORDER BY last_attempt, rowid""",
        (now,),
    )
    for provider, start, scan_due, head, head_due, failures in rows:
        if 0 < head_due <= now and (start or scan_due > now):
            return _Job(provider, head, failures, head_due), 0
        if scan_due <= now:
            return _Job(provider, start, failures, None), 0
    return None, _HEARTBEAT


def _delay(
    state: sqlite3.Connection, job: _Job | _Repair, error: FetchError, now: int
) -> None:
    delay = _BACKOFF[min(job.failures, len(_BACKOFF) - 1)]
    if error.status == 403:
        delay = max(delay, 6 * 3600)
    elif error.status == 429:
        delay = max(delay, 3600)
    delay = max(delay, math.ceil(error.retry_after))
    with state:
        if isinstance(job, _Repair):
            state.execute(
                """UPDATE song_retries SET failures=failures+1,retry_at=?,last_error=?
                   WHERE provider=? AND song_id=?""",
                (now + delay, str(error), job.provider, job.song_id),
            )
        if isinstance(job, _Job) or error.status in (403, 429) or error.retry_after:
            state.execute(
                """UPDATE progress SET failures=failures+1, retry_at=?, last_error=?
                   WHERE provider=?""",
                (now + delay, str(error), job.provider),
            )
    target = f"song={job.song_id}" if isinstance(job, _Repair) else f"start={job.start}"
    _LOG.warning("%s %s %s，%d 秒后再试", job.provider, target, error, delay)


def _store_songs(
    state: sqlite3.Connection, provider: str, page: Page, now: int
) -> None:
    """Keep retry records, valid songs and the cursor in one transaction."""
    archive_page(state, provider, page, now)
    # A normal page may have repaired the song before its retry becomes due.
    state.executemany(
        "DELETE FROM song_retries WHERE provider=? AND song_id=?",
        ((provider, song.song_id) for song in page.songs),
    )
    state.executemany(
        """INSERT INTO song_retries(provider,song_id,retry_at,last_error)
           VALUES (?,?,?,?) ON CONFLICT DO UPDATE SET last_error=excluded.last_error""",
        (
            (provider, failure.song_id, now + _REPAIR_INTERVAL, failure.reason)
            for failure in page.failures
        ),
    )


def _save(state: sqlite3.Connection, job: _Job, page: Page, now: int) -> None:
    # A queued song still occupied a position in the upstream list.
    end = job.start + page.item_count
    finished = end >= page.total
    if job.head_due is not None:
        known = state.execute(
            """SELECT 1 FROM songs WHERE provider=? AND filtered=1 AND checked_at < ?
               AND song_id IN (SELECT value FROM json_each(?)) LIMIT 1""",
            (job.provider, job.head_due, json.dumps([s.song_id for s in page.songs])),
        ).fetchone()
        caught_up = finished or known is not None
        state.execute(
            "UPDATE progress SET head_start=?, head_due=? WHERE provider=?",
            (
                0 if caught_up else end,
                now + _DAY if caught_up else job.head_due,
                job.provider,
            ),
        )
    else:
        # AdditionDate is a moving list. Overlap adjacent pages by one
        # song and revisit the entire list periodically for edits/deletions.
        following = max(job.start + 1, end - 1)
        state.execute(
            """UPDATE progress SET next_start=?, scan_due=?, rounds=rounds+?,
                   head_due=CASE WHEN ?=0 THEN ? ELSE head_due END, head_start=0
               WHERE provider=?""",
            (
                0 if finished else following,
                now + _RESCAN if finished else 0,
                finished,
                job.start,
                now + _DAY,
                job.provider,
            ),
        )
    _store_songs(state, job.provider, page, now)
    state.execute(
        """UPDATE progress SET total=?, pages=pages+1, last_success=?,
               failures=0, retry_at=0, last_error=NULL WHERE provider=?""",
        (page.total, now, job.provider),
    )


def _collect(
    state: sqlite3.Connection, catalog: sqlite3.Connection, job: _Job | _Repair
) -> None:
    # Charge the request before network I/O, even on abrupt termination.
    started = int(time())
    with state:
        state.execute(
            """UPDATE progress SET last_attempt=?,
                   last_repair=CASE WHEN ? THEN ? ELSE last_repair END
               WHERE provider=?""",
            (started, isinstance(job, _Repair), started, job.provider),
        )
    try:
        if isinstance(job, _Repair):
            page = Page(1, (fetch_song(job.provider, job.song_id),))
        else:
            page = fetch_page(job.provider, job.start)
    except FetchError as exc:
        _delay(state, job, exc, int(time()))
        return
    now = int(time())
    # Repeating a committed catalog page is safe if the archive commit fails.
    changed = publish_page(catalog, job.provider, page, now)
    if isinstance(job, _Repair):
        with state:
            _store_songs(state, job.provider, page, now)
        _LOG.info(
            "%s 已补抓歌曲 %s，分轨版本变更=%d", job.provider, job.song_id, changed
        )
        return
    with state:
        _save(state, job, page, now)
    for failure in page.failures:
        _LOG.warning(
            "%s 歌曲 %s 已排队补抓，%s", job.provider, failure.song_id, failure.reason
        )
    _LOG.info(
        "%s %s start=%d total=%d 本页歌曲=%d 有词=%d 歌词版本=%d 分轨版本变更=%d",
        job.provider,
        "增量" if job.head_due is not None else "全量",
        job.start,
        page.total,
        page.item_count,
        sum(bool(song.versions) for song in page.songs),
        sum(len(song.versions) for song in page.songs),
        changed,
    )


def _tick(
    state: sqlite3.Connection, catalog: sqlite3.Connection, directory: Path
) -> int:
    now = int(time())
    job, wait = _next_job(state, now)
    due = state.execute("SELECT due FROM replay WHERE id=1").fetchone()[0]
    if job is None and due > now:
        return min(wait, _HEARTBEAT)
    with (directory / "catalog-sync.lock").open("a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return _HEARTBEAT
        if due <= now:
            changed = replay_missing(state, catalog)
            with state:
                state.execute("UPDATE replay SET due=? WHERE id=1", (now + _DAY,))
            _LOG.info("归档回填分轨版本=%d", changed)
        if job is not None:
            _collect(state, catalog, job)
    return 0


def run(directory: Path, stop: Event) -> None:
    """Run a single worker against an existing catalog until signalled."""
    folder = (directory / "lyrics").resolve()
    if not folder.is_relative_to(directory.resolve()):
        raise ValueError(f"歌词目录超出数据目录 {folder}")
    folder.mkdir(exist_ok=True)
    heartbeat = folder / "worker.lock"
    uri = (directory / "cache.db").as_uri() + "?mode=rw"
    with (
        heartbeat.open("a") as lock,
        closing(sqlite3.connect(uri, uri=True, timeout=_DB_TIMEOUT)) as catalog,
        closing(sqlite3.connect(folder / "progress.db", timeout=_DB_TIMEOUT)) as state,
    ):
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        catalog.execute("PRAGMA foreign_keys=ON")
        catalog.execute("SELECT song_id FROM catalog_lyric_sync LIMIT 0")
        catalog.execute("SELECT body FROM catalog_lyrics LIMIT 0")
        _initialize(state, int(time()))
        _LOG.info(
            "采集有歌词条目的歌曲，每页最多 %d 首，三站共享请求间隔 %d 秒",
            PAGE_SIZE,
            _INTERVAL,
        )
        while not stop.is_set():
            heartbeat.touch()
            stop.wait(_tick(state, catalog, directory))


def _status(path: Path) -> None:
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as state:
        state.row_factory = sqlite3.Row
        rows = state.execute(
            """SELECT provider, next_start, head_start, total, pages, rounds,
                      last_attempt, last_success, retry_at, last_error,
                      (SELECT count(*) FROM song_retries
                       WHERE provider=p.provider) AS pending_repairs,
                      (SELECT count(*) FROM songs
                       WHERE provider=p.provider AND filtered=1) AS filtered_songs,
                      (SELECT count(*) FROM songs WHERE provider=p.provider) AS songs,
                      (SELECT count(DISTINCT song_id) FROM versions
                       WHERE provider=p.provider) AS with_lyrics,
                      (SELECT count(*) FROM versions WHERE provider=p.provider) AS versions
               FROM progress AS p ORDER BY provider"""
        )
        for row in rows:
            print(json.dumps(dict(row), ensure_ascii=False))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--health", action="store_true", help="检查工作进程心跳")
    modes.add_argument("--status", action="store_true", help="显示分站归档进度")
    args = parser.parse_args()
    if args.health:
        age = time() - (_DATA / "lyrics" / "worker.lock").stat().st_mtime
        raise SystemExit(0 if age <= 3 * _HEARTBEAT else 1)
    if args.status:
        _status(_DATA / "lyrics" / "progress.db")
        raise SystemExit(0)
    logging.basicConfig(
        level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s"
    )
    shutdown = Event()
    signal.signal(signal.SIGTERM, lambda signum, frame: shutdown.set())
    signal.signal(signal.SIGINT, lambda signum, frame: shutdown.set())
    run(_DATA, shutdown)
