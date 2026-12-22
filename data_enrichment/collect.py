"""Resume downloads and reuse local trial responses."""

import gzip
import json
import logging
import re
import tempfile
import zlib
from collections.abc import Iterator
from dataclasses import dataclass, field
from pathlib import Path
from threading import Event
from typing import Final

from .credits import AlbumDetails, parse_album
from .download import HOSTS, AlbumClient, DownloadError

_LOG: Final = logging.getLogger(__name__)
_MAX_ERRORS: Final = 3
_PROGRESS_STEP: Final = 50
_CACHED_ERRORS: Final = (gzip.BadGzipFile, EOFError, zlib.error, ValueError)


@dataclass(frozen=True)
class Source:
    """Local inputs and private cache for a single provider."""

    provider: str
    album_ids: tuple[str, ...]
    database: Path
    cache: Path

    def path(self, album_id: str) -> Path:
        """Return a sharded path restricted to the configured cache."""
        if self.provider not in HOSTS or not re.fullmatch(r"[1-9][0-9]*", album_id):
            raise ValueError(f"无效的来源或专辑编号 {self.provider}/{album_id!r}")
        target = self.cache / self.provider / album_id[-2:] / f"{album_id}.json.gz"
        if target.is_symlink() or not target.resolve().is_relative_to(self.cache):
            raise ValueError(f"缓存路径超出目录或是符号链接 {target}")
        return target

    def load(self, album_id: str) -> AlbumDetails:
        """Validate the cached response against its album ID."""
        with gzip.open(self.path(album_id), "rb") as stream:
            payload: object = json.load(stream)
        return parse_album(self.provider, album_id, payload)

    def save(self, album_id: str, payload: dict[str, object]) -> None:
        """Validate and publish one complete gzip file atomically."""
        parse_album(self.provider, album_id, payload)
        target = self.path(album_id)
        target.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.NamedTemporaryFile(
            dir=target.parent, delete_on_close=False, suffix=".part"
        ) as temp:
            temp.write(
                gzip.compress(
                    json.dumps(payload, ensure_ascii=False).encode(), compresslevel=3
                )
            )
            temp.close()
            Path(temp.name).replace(target)

    def defer(self, album_id: str) -> None:
        """Try unavailable IDs last on the next run."""
        marker = self.path(album_id).with_suffix(".unavailable")
        marker.parent.mkdir(parents=True, exist_ok=True)
        if not marker.exists():
            marker.touch(exist_ok=False)


@dataclass
class Progress:
    """Track cached, fetched and failed albums separately."""

    total: int
    cached: int = 0
    fetched: int = 0
    ready: set[str] = field(default_factory=set, repr=False)
    unavailable: dict[str, str] = field(default_factory=dict)
    errors: dict[str, str] = field(default_factory=dict)
    retry_after: float | None = None


def _seed(source: Source) -> Iterator[tuple[str, dict[str, object]]]:
    # Older exports contain album lists as well. Only the raw detail
    # responses under sources/ include per-song roles.
    base = source.database.parent
    matches = base.glob(f"metadata-*/sources/{source.provider}.jsonl.gz")
    for path in sorted(matches, reverse=True):
        if not path.resolve().is_relative_to(base):
            raise ValueError(f"试抓数据路径超出曲库目录 {path}")
        with gzip.open(path, "rb") as stream:
            for line in stream:
                row: object = json.loads(line)
                if not isinstance(row, dict) or type(row.get("id")) is not int:
                    raise ValueError(f"试抓数据缺少专辑编号 {path}")
                yield str(row["id"]), row


def _missing(source: Source, stop: Event, *, status: bool) -> list[str]:
    pending = dict.fromkeys(source.album_ids)
    for album_id in source.album_ids:
        if stop.is_set():
            raise InterruptedError("已停止读取缓存")
        try:
            source.load(album_id)
        except FileNotFoundError:
            continue
        except _CACHED_ERRORS as exc:
            _LOG.warning("%s/%s 缓存损坏，需重取。%s", source.provider, album_id, exc)
        else:
            del pending[album_id]
    for album_id, row in _seed(source):
        if album_id not in pending:
            continue
        if status:
            parse_album(source.provider, album_id, row)
        else:
            source.save(album_id, row)
        del pending[album_id]
    # A permanent 404 should not repeatedly consume a small batch limit.
    postponed = {
        path.name.split(".", 1)[0]
        for path in (source.cache / source.provider).glob("*/*.json.unavailable")
    }
    return sorted(pending, key=postponed.__contains__)


def collect(
    source: Source, delay: float, limit: int | None, stop: Event, *, status: bool
) -> Progress:
    """Fetch details. Zero is offline, None has no limit."""
    pending = _missing(source, stop, status=status)
    count = len(source.album_ids)
    progress = Progress(
        total=count,
        cached=count - len(pending),
        ready=set(source.album_ids).difference(pending),
    )
    _LOG.info(
        "%s 共 %d 张，可复用 %d 张，待补 %d 张",
        source.provider,
        count,
        progress.cached,
        len(pending),
    )
    if status or limit == 0 or not pending:
        return progress

    failures = 0
    targets = pending[:limit]
    with AlbumClient(source.provider, delay, stop=stop) as client:
        for index, album_id in enumerate(targets, 1):
            if stop.is_set():
                raise InterruptedError("已停止下载")
            try:
                source.save(album_id, client.fetch(album_id))
            except (DownloadError, ValueError) as exc:
                _LOG.warning("%s/%s 未写入缓存，%s", source.provider, album_id, exc)
                if isinstance(exc, DownloadError) and exc.unavailable:
                    source.defer(album_id)
                    progress.unavailable[album_id] = str(exc)
                    failures = 0
                    continue
                failures += 1
                progress.errors[album_id] = str(exc)
                if (
                    isinstance(exc, DownloadError) and exc.stop_provider
                ) or failures >= _MAX_ERRORS:
                    progress.retry_after = (
                        exc.retry_after if isinstance(exc, DownloadError) else 0.0
                    )
                    _LOG.error("%s 暂停下载，已完成的专辑可续用", source.provider)
                    break
            else:
                progress.fetched += 1
                progress.ready.add(album_id)
                failures = 0
            if index % _PROGRESS_STEP == 0 or index == len(targets):
                _LOG.info(
                    "%s 本轮已请求 %d/%d，成功 %d",
                    source.provider,
                    index,
                    len(targets),
                    progress.fetched,
                )
    return progress
