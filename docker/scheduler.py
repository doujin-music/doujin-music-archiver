"""Run daily catalog maintenance and resume release imports between cycles."""

import fcntl
import json
import logging
import os
import re
import signal
import sqlite3
import subprocess
import sys
import tempfile
from contextlib import closing
from datetime import date, datetime, time, timedelta, timezone
from pathlib import Path
from threading import Event
from time import monotonic
from typing import Final

_LOG: Final = logging.getLogger(__name__)
_ROOT: Final = Path(__file__).resolve().parents[1]
_BEIJING: Final = timezone(timedelta(hours=8))
_NOON: Final = time(hour=12, tzinfo=_BEIJING)
_SYNC_SECONDS: Final = 4 * 3600
_MAINTENANCE_SECONDS: Final = 3600
_RELEASE_SECONDS_PER_BATCH: Final = 5 * 60
_RELEASE_PAGES_PER_BATCH: Final = 5
_RELEASE_PAUSE: Final = 1
_RELEASE_RETRIES: Final = (10 * 60, 30 * 60, 60 * 60)
_STOP_GRACE_SECONDS: Final = 5
_POLL_SECONDS: Final = 1
_CLOCK_CHECK_SECONDS: Final = 60
_ACTIVITY_PAGES: Final = 240
_BANGUMI_PAGES: Final = 100
_PAGE_DELAY_MS: Final = 350
_DETAIL_PROVIDERS: Final = ("touhoudb", "utaitedb", "vocadb")
_PROVIDERS: Final = (*_DETAIL_PROVIDERS, "bangumi")
_ALBUM_ID: Final = re.compile(r"[1-9][0-9]*")


def _latest_slot(now: datetime) -> date:
    """Return the date of the most recent Beijing noon."""
    return (now.astimezone(_BEIJING) - timedelta(hours=_NOON.hour)).date()


def _publish(path: Path, text: str) -> None:
    with tempfile.NamedTemporaryFile(
        mode="w", encoding="ascii", dir=path.parent, delete_on_close=False
    ) as stream:
        stream.write(text + "\n")
        stream.close()
        Path(stream.name).replace(path)


def _publish_ids(directory: Path) -> None:
    """Snapshot one read transaction so workers need no live WAL access."""
    target = directory / "enrichment" / "ids"
    if not target.resolve().is_relative_to(directory.resolve()):
        raise ValueError(f"专辑快照路径超出数据目录 {target}")
    uri = (directory / "cache.db").as_uri() + "?mode=ro"
    with closing(sqlite3.connect(uri, uri=True)) as db:
        db.execute("BEGIN")
        rows = db.execute(
            """SELECT provider, album_id FROM catalog_albums
               WHERE provider IN (?, ?, ?)
               ORDER BY provider, length(album_id), album_id""",
            _DETAIL_PROVIDERS,
        ).fetchall()

    # Validate every provider before replacing any of their last good files.
    albums: dict[str, list[str]] = {name: [] for name in _DETAIL_PROVIDERS}
    for provider, album_id in rows:
        if not isinstance(album_id, str) or not _ALBUM_ID.fullmatch(album_id):
            raise ValueError(f"{provider} 专辑编号无效 {album_id!r}")
        albums[provider].append(album_id)
    target.mkdir(parents=True, exist_ok=True)
    for provider, ids in albums.items():
        _publish(target / f"{provider}.json", json.dumps(ids, separators=(",", ":")))
        _LOG.info("%s 已发布 %d 个专辑编号", provider, len(ids))


def _last_slot(state: Path, now: datetime) -> date:
    try:
        return date.fromisoformat(state.read_text(encoding="ascii").strip())
    except FileNotFoundError:
        # The previous scheduler already owned all slots before cutover.
        slot = _latest_slot(now)
        _publish(state, slot.isoformat())
        return slot


def _stop_group(child: subprocess.Popen[bytes]) -> None:
    # The Rust sync also runs curl and unzip. Stop the whole job together.
    os.killpg(child.pid, signal.SIGTERM)
    try:
        child.communicate(timeout=_STOP_GRACE_SECONDS)
    except subprocess.TimeoutExpired:
        os.killpg(child.pid, signal.SIGKILL)
        child.communicate()


def _run_step(name: str, command: list[str], deadline: float, stop: Event) -> bool:
    _LOG.info("开始 %s", name)
    try:
        child = subprocess.Popen(
            command,
            start_new_session=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
        )
    except OSError:
        _LOG.exception("无法启动 %s", name)
        return False
    with child:
        while not stop.is_set() and (remaining := deadline - monotonic()) > 0:
            try:
                output, _ = child.communicate(timeout=min(_POLL_SECONDS, remaining))
            except subprocess.TimeoutExpired:
                continue
            # A provider may report errors on stderr and still exit zero.
            success = child.returncode == 0 and b"[WARN]" not in output
            _LOG.log(
                logging.INFO if success else logging.ERROR,
                "%s 退出码 %d\n%s",
                name,
                child.returncode,
                output.decode(errors="replace").strip(),
            )
            return success
        _stop_group(child)
        if not stop.is_set():
            _LOG.error("%s 超时，已终止", name)
        return False


def _run_cycle(root: Path, stop: Event) -> bool:
    database = root / "data" / "cache.db"
    if not database.is_file() or database.stat().st_size == 0:
        raise RuntimeError(f"曲库缺失或为空，请检查挂载 {database}")
    deadline = monotonic() + _SYNC_SECONDS
    success = True
    for provider in _PROVIDERS:
        if stop.is_set():
            return False
        if monotonic() >= deadline:
            _LOG.error("同步总时限已到，剩余站点留待下轮同步")
            success = False
            break
        pages = _BANGUMI_PAGES if provider == "bangumi" else _ACTIVITY_PAGES
        command = [
            str(root / "doujin-music-archiver"),
            "--cache-db",
            str(database),
            "sync",
            "--providers",
            provider,
            "--incremental",
            "--max-pages",
            str(pages),
            "--page-delay-ms",
            str(_PAGE_DELAY_MS),
            "--bangumi-mirror=",
        ]
        if not _run_step(provider, command, deadline, stop):
            success = False
    if stop.is_set():
        return False
    # Maintain successfully ingested rows even after a partial sync.
    maintenance = [
        sys.executable,
        "-B",
        "-u",
        str(root / "maintenance" / "maintain.py"),
    ]
    if not _run_step(
        "maintenance", maintenance, monotonic() + _MAINTENANCE_SECONDS, stop
    ):
        success = False
    return success


def _release_offset(database: Path, provider: str) -> int:
    """Read the last committed Rust page without keeping a WAL snapshot."""
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        row = db.execute(
            "SELECT next_offset FROM catalog_backfill_progress WHERE task_key=?",
            (f"{provider}:releases:v1",),
        ).fetchone()
    if row is None:
        return 0
    offset = row[0]
    if not isinstance(offset, int) or offset < 0:
        raise ValueError(f"{provider} 发行补录断点无效 {offset!r}")
    return offset


def _release_batch(root: Path, provider: str, stop: Event) -> bool:
    """Run one bounded batch using the existing per-page transactions."""
    command = [
        str(root / "doujin-music-archiver"),
        "--cache-db",
        str(root / "data" / "cache.db"),
        "sync-releases",
        "--provider",
        provider,
        "--pages",
        str(_RELEASE_PAGES_PER_BATCH),
    ]
    deadline = monotonic() + _RELEASE_SECONDS_PER_BATCH
    return _run_step(f"releases-{provider}", command, deadline, stop)


def _backfill_releases(root: Path, stop: Event, scheduled: datetime) -> None:
    """Drain pending sites fairly, leaving enough time for the noon cycle."""
    database = root / "data" / "cache.db"
    ready = dict.fromkeys(_DETAIL_PROVIDERS, 0.0)
    failures = dict.fromkeys(_DETAIL_PROVIDERS, 0)
    while ready and not stop.is_set():
        remaining = (scheduled - datetime.now(_BEIJING)).total_seconds()
        if remaining <= _RELEASE_SECONDS_PER_BATCH:
            return
        provider = min(ready, key=ready.__getitem__)
        delay = ready[provider] - monotonic()
        if delay > 0:
            if stop.wait(min(delay, _CLOCK_CHECK_SECONDS)):
                return
            continue
        before = _release_offset(database, provider)
        success = _release_batch(root, provider, stop)
        if stop.is_set():
            return
        if not success:
            attempt = failures[provider]
            if attempt == len(_RELEASE_RETRIES):
                _LOG.error("%s 发行补录连续失败，保留断点至下一轮", provider)
                del ready[provider]
                continue
            pause = _RELEASE_RETRIES[attempt]
            failures[provider] += 1
            ready[provider] = monotonic() + pause
            _LOG.warning("%s 发行补录将在 %d 秒后重试", provider, pause)
            continue
        # Providers can return short pages before the end. Only a
        # successful request with no cursor movement confirms completion.
        after = _release_offset(database, provider)
        if after == before:
            _LOG.info("%s 发行补录已到末尾，断点 %d", provider, after)
            del ready[provider]
        else:
            failures[provider] = 0
            ready[provider] = monotonic() + _RELEASE_PAUSE


def run(root: Path, stop: Event) -> None:
    """Run one scheduler per shared catalog until stopped.

    The state file records the latest completed attempt, including partial
    failures. Interrupted attempts remain due. I/O or lock failures propagate
    so Docker can restart the scheduler.
    """
    directory = root / "data"
    state = directory / "scheduler.last"
    with (directory / "scheduler.lock").open("a", encoding="ascii") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        _publish_ids(directory)
        last = _last_slot(state, datetime.now(_BEIJING))
        while not stop.is_set():
            due = _latest_slot(datetime.now(_BEIJING))
            if last < due:
                # Pause the lyric worker during catalog changes and maintenance.
                with (directory / "catalog-sync.lock").open("a") as sync_lock:
                    fcntl.flock(sync_lock, fcntl.LOCK_EX)
                    if stop.is_set():
                        return
                    success = _run_cycle(root, stop)
                if stop.is_set():
                    return
                _publish(state, due.isoformat())
                _publish_ids(directory)
                last = due
                _LOG.info("%s 调度结束，全部成功 %s", due, success)
            scheduled = datetime.combine(last + timedelta(days=1), _NOON)
            _LOG.info("下一次同步 %s", scheduled.isoformat())
            # Only the daily catalog changes need to pause lyric imports.
            # Release batches write separate tables in short transactions.
            _backfill_releases(root, stop, scheduled)
            # Periodic checks handle host sleep and wall-clock changes.
            while (wait := (scheduled - datetime.now(_BEIJING)).total_seconds()) > 0:
                if stop.wait(min(wait, _CLOCK_CHECK_SECONDS)):
                    return


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO, format="%(levelname)s %(message)s")
    shutdown = Event()
    signal.signal(signal.SIGTERM, lambda signum, frame: shutdown.set())
    signal.signal(signal.SIGINT, lambda signum, frame: shutdown.set())
    run(_ROOT, shutdown)
