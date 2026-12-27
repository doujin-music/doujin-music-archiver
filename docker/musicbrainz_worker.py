"""Schedule the existing MusicBrainz incremental sync in a Docker container."""

import fcntl
import logging
import signal
import stat
import subprocess
import sys
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from threading import Event
from time import monotonic
from typing import Final

_LOG: Final = logging.getLogger(__name__)
_ROOT: Final = Path(__file__).resolve().parents[1]
_TOKEN: Final = Path("/run/secrets/metabrainz.token")
_BEIJING: Final = timezone(timedelta(hours=8))
_DAILY_OFFSET: Final = timedelta(hours=4, minutes=35)
_RECHECK_SECONDS: Final = 60
_ATTEMPTS: Final = 3
_RETRY_SECONDS: Final = 15 * 60
_SYNC_SECONDS: Final = 2 * 3600
_STOP_GRACE_SECONDS: Final = 10
_ACCESS_DENIED: Final = 78


def _latest_slot(now: datetime) -> date:
    """Coalesce missed 04:35 Beijing runs into one catch-up."""
    return (now.astimezone(_BEIJING) - _DAILY_OFFSET).date()


def _credential_version(token: Path) -> int | None:
    # Leave ownership, access mode and content checks to the feed client.
    try:
        metadata = token.lstat()
    except FileNotFoundError:
        return None
    if not stat.S_ISREG(metadata.st_mode) or not metadata.st_size:
        return None
    return metadata.st_ctime_ns


def _sync(root: Path, token: Path, stop: Event) -> int:
    data = root / "data"
    command = [
        sys.executable,
        "-B",
        "-u",
        "-m",
        "data_enrichment.musicbrainz.sync",
        "--catalog",
        str(data / "cache.db"),
        "--cache",
        str(data / "musicbrainz" / "packets"),
        "--token-file",
        str(token),
        "--interface",
        "default",
    ]
    return _execute(root, command, stop, _SYNC_SECONDS)


def _execute(root: Path, command: list[str], stop: Event, timeout: int | None) -> int:
    deadline = monotonic() + timeout if timeout is not None else None
    with subprocess.Popen(command, cwd=root) as child:
        while child.poll() is None:
            if stop.wait(1) or (deadline is not None and monotonic() >= deadline):
                if not stop.is_set():
                    _LOG.error("MusicBrainz 同步超时，保留已提交的断点")
                child.terminate()
                try:
                    return child.wait(timeout=_STOP_GRACE_SECONDS)
                except subprocess.TimeoutExpired:
                    child.kill()
                    return child.wait()
        return child.returncode


def _schedule(
    root: Path, token: Path, state: Path, stop: Event, *, immediate: bool
) -> None:
    try:
        last = (
            date.min
            if immediate
            else date.fromisoformat(state.read_text(encoding="ascii").strip())
        )
    except FileNotFoundError:
        last = date.min
    rejected = None
    waiting = False
    attempts = 0
    while not stop.is_set():
        due = _latest_slot(datetime.now(_BEIJING))
        if last >= due:
            stop.wait(_RECHECK_SECONDS)
            continue
        version = _credential_version(token)
        if version is None or version == rejected:
            if not waiting:
                _LOG.warning("等待有效的 MetaBrainz 令牌文件 %s，暂不启动同步", token)
                waiting = True
            stop.wait(_RECHECK_SECONDS)
            continue
        waiting = False
        _LOG.info("开始 MusicBrainz 同步，调度日期 %s", due)
        result = _sync(root, token, stop)
        if stop.is_set():
            return
        if result == _ACCESS_DENIED:
            rejected = version
            attempts = 0
            _LOG.error("MetaBrainz 访问被拒绝，请更新令牌或授权后重启容器")
            continue
        attempts += 1
        if result and attempts < _ATTEMPTS:
            _LOG.warning("MusicBrainz 退出码 %d，15 分钟后重试", result)
            stop.wait(_RETRY_SECONDS)
            continue
        if result:
            _LOG.error("MusicBrainz 已连续失败 %d 次，保留断点至下一轮", attempts)
        else:
            _LOG.info("MusicBrainz 同步完成，下次同步为北京时间 04:35")
        # This marks a completed schedule slot, not a packet cursor.
        pending = state.with_suffix(".pending")
        pending.write_text(due.isoformat() + "\n", encoding="ascii")
        pending.replace(state)
        last = due
        attempts = 0


def run(root: Path, token: Path, stop: Event) -> None:
    """Run one worker per catalog, leaving interrupted slots due on restart."""
    directory = root / "data" / "musicbrainz"
    directory.mkdir(parents=True, exist_ok=True)
    with (directory / "worker.lock").open("a", encoding="ascii") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        requested = (directory / "reconcile.request").is_file()
        if requested:
            # A full archive scan takes longer than an hourly catch-up.
            command = [
                sys.executable,
                "-B",
                "-u",
                "-m",
                "data_enrichment.musicbrainz.reconcile",
                str(root / "data"),
            ]
            result = _execute(root, command, stop, None)
            if stop.is_set():
                return
            if result:
                _LOG.error("快照对账失败，保留断点和现场，请检查后重启容器")
                stop.wait()
                return
        _schedule(root, token, directory / "worker.last", stop, immediate=requested)


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s")
    shutdown = Event()
    signal.signal(signal.SIGTERM, lambda signum, frame: shutdown.set())
    signal.signal(signal.SIGINT, lambda signum, frame: shutdown.set())
    run(_ROOT, _TOKEN, shutdown)
