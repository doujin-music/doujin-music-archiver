"""Continuously cache one provider's details for the server catalog."""

import argparse
import json
import logging
import re
import signal
from pathlib import Path
from threading import Event
from typing import Final

from .catalog import read_catalog
from .collect import Source, collect
from .download import HOSTS

_LOG: Final = logging.getLogger(__name__)
_ROOT: Final = Path(__file__).resolve().parents[1]
_DEFAULT_PROVIDER: Final = "vocadb"
_DELAY: Final = 1.2
_RESCAN_SECONDS: Final = 6 * 3600
_PAUSE_SECONDS: Final = 15 * 60
_ALBUM_ID: Final = re.compile(r"[1-9][0-9]*")


def _snapshot_ids(ids_dir: Path, provider: str) -> tuple[str, ...]:
    directory = ids_dir.resolve(strict=True)
    path = (directory / f"{provider}.json").resolve(strict=True)
    if not path.is_relative_to(directory):
        raise ValueError(f"专辑编号快照超出目录 {path}")
    try:
        entries: object = json.loads(path.read_bytes())
    except (json.JSONDecodeError, UnicodeDecodeError) as exc:
        raise ValueError(f"无法解析专辑编号快照 {path}，请检查 JSON 格式") from exc
    if not isinstance(entries, list):
        raise TypeError(f"专辑编号快照必须为 JSON 数组 {path}")
    ids: list[str] = []
    for index, key in enumerate(entries, 1):
        if not isinstance(key, str) or not _ALBUM_ID.fullmatch(key):
            raise ValueError(f"{path} 第 {index} 项必须为无前导零的正整数文本")
        if ids and (len(key), key) <= (len(ids[-1]), ids[-1]):
            raise ValueError(f"{path} 第 {index} 项不符合编号严格递增的要求")
        ids.append(key)
    return tuple(ids)


def _catalog_ids(database: Path, provider: str) -> tuple[str, ...]:
    # The Mac fetches newest IDs first. Start at the other end here.
    with read_catalog(database) as db:
        rows = db.execute(
            """SELECT album_id FROM catalog_albums WHERE provider=?
               ORDER BY length(album_id), album_id""",
            (provider,),
        )
        ids = tuple(row[0] for row in rows)
    if any(not isinstance(key, str) for key in ids):
        raise ValueError(f"{provider} 专辑编号必须为文本")
    return ids


def _source(
    root: Path, provider: str, after: str | None, ids_dir: Path | None
) -> Source:
    database = root / "data" / "cache.db"
    cache = root / "data" / "enrichment" / "cache"
    if not cache.resolve().is_relative_to(root):
        raise ValueError(f"缓存目录超出项目路径 {cache}")
    if ids_dir is None:
        ids = _catalog_ids(database, provider)
    else:
        ids = _snapshot_ids(ids_dir, provider)

    # Rotate after a pause so a few bad records cannot starve later IDs.
    if after is not None and after in ids:
        offset = ids.index(after) + 1
        ids = ids[offset:] + ids[:offset]
    return Source(provider, ids, database, cache)


def run(
    root: Path,
    stop: Event,
    *,
    provider: str = _DEFAULT_PROVIDER,
    ids_dir: Path | None = None,
) -> None:
    """Rescan the provider's snapshot or catalog until stopped.

    With ids_dir, reload its JSON file each pass without opening SQLite.
    Propagate invalid snapshots, catalog and I/O errors.
    """
    after = None
    pause = _PAUSE_SECONDS
    while not stop.is_set():
        source = _source(root, provider, after, ids_dir)
        try:
            result = collect(source, _DELAY, None, stop, status=False)
        except InterruptedError:
            if stop.is_set():
                return
            raise
        if result.retry_after is None:
            after = None
            pause = _PAUSE_SECONDS
            wait = float(_RESCAN_SECONDS)
        else:
            after = next(reversed(result.errors))
            if result.fetched:
                pause = _PAUSE_SECONDS
            wait = max(result.retry_after, pause)
            pause = min(pause * 2, _RESCAN_SECONDS)
        _LOG.info(
            "%s 已缓存 %d/%d，新增 %d，不可用 %d，错误 %d，%.0f 秒后复查",
            provider,
            len(result.ready),
            result.total,
            result.fetched,
            len(result.unavailable),
            len(result.errors),
            wait,
        )
        stop.wait(wait)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="持续缓存指定站点的专辑详情。")
    parser.add_argument("--provider", choices=tuple(HOSTS), default=_DEFAULT_PROVIDER)
    parser.add_argument(
        "--ids-dir", type=Path, help="从此目录读取站点编号快照，不连接曲库"
    )
    args = parser.parse_args()
    logging.basicConfig(level=logging.INFO, format="%(levelname)s %(message)s")
    shutdown = Event()
    signal.signal(signal.SIGTERM, lambda signum, frame: shutdown.set())
    run(_ROOT, shutdown, provider=args.provider, ids_dir=args.ids_dir)
