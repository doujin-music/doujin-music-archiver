"""Fetch and validate VocaDB-family lyric pages and individual songs."""

import http.client
import json
import math
import os
import re
import time
from contextlib import closing
from dataclasses import dataclass, field
from datetime import UTC
from email.utils import parsedate_to_datetime
from types import MappingProxyType
from typing import Final
from urllib.parse import urlencode

_HOSTS: Final = MappingProxyType(
    {"vocadb": "vocadb.net", "touhoudb": "touhoudb.com", "utaitedb": "utaitedb.net"}
)
PROVIDERS: Final[tuple[str, ...]] = tuple(_HOSTS)
PAGE_SIZE: Final = 100
_TIMEOUT: Final = 20
_MAX_PAGE_BYTES: Final = 16 * 1024 * 1024
_MAX_RECORD_BYTES: Final = 1024 * 1024
_MAX_ID: Final = (1 << 64) - 1
_SONG_ID: Final = re.compile(r"[1-9][0-9]{0,19}")
_LANGUAGE: Final = re.compile(
    r"([a-zA-Z]{2,3})(?:-([a-zA-Z]{4}))?(?:-([a-zA-Z]{2}|[0-9]{3}))?"
)
_USER_AGENT: Final = "doujin-music-archiver/0.1.0 (+https://github.com/doujin-music/doujin-music-archiver)"


@dataclass(frozen=True, slots=True)
class Version:
    """One attributed version with verbatim text."""

    entry_id: int
    language: str
    kind: str
    source: str
    body: str = field(repr=False)


@dataclass(frozen=True, slots=True)
class Song:
    """A song may have no visible text on the requested page."""

    song_id: str
    versions: tuple[Version, ...]


@dataclass(frozen=True, slots=True)
class SongFailure:
    """A recoverable song ID and its diagnostic without lyric content."""

    song_id: str
    reason: str


@dataclass(frozen=True, slots=True)
class Page:
    """Filtered song count and the returned slice in upstream order."""

    total: int
    songs: tuple[Song, ...]
    failures: tuple[SongFailure, ...] = ()

    @property
    def item_count(self) -> int:
        """Count all upstream positions, including songs due for retry."""
        return len(self.songs) + len(self.failures)


class FetchError(RuntimeError):
    """Report an unusable song or page and the requested delay in seconds."""

    status: int | None
    retry_after: float

    def __init__(
        self, message: str, *, status: int | None = None, retry_after: float = 0.0
    ) -> None:
        super().__init__(message)
        self.status = status
        self.retry_after = retry_after


def _language_tag(code: str) -> str:
    match = _LANGUAGE.fullmatch(code)
    if match is None:
        raise FetchError("歌词语言标签无效")
    language, script, region = match.groups()
    tag = language.lower()
    if script:
        tag += "-" + script.title()
    if region:
        tag += "-" + region.upper()
    return tag


def _identifier(value: object) -> int:
    if type(value) is not int or not 0 < value <= _MAX_ID:
        raise FetchError("歌曲或歌词编号无效")
    return value


def _optional_text(value: object) -> str | None:
    if value is None:
        return None
    if not isinstance(value, str):
        raise FetchError("歌词或来源字段应为字符串")
    # JSON escapes may contain unpaired surrogates that SQLite rejects.
    try:
        value.encode("utf-8")
    except UnicodeEncodeError as exc:
        raise FetchError("歌词或来源字段包含无效的 Unicode 字符") from exc
    return value


@dataclass(frozen=True, slots=True)
class _Entry:
    entry_id: int
    translation_type: str
    codes: tuple[str, ...]
    source: str | None
    url: str | None
    body: str | None = field(repr=False)

    def version(self, provider: str, song_id: str, romanized: str) -> Version | None:
        """Convert a text entry, ignoring link-only records."""
        if self.body is None or not self.body.strip():
            return None
        if len(self.body.encode("utf-8")) > _MAX_RECORD_BYTES:
            raise FetchError(f"歌词 {self.entry_id} 的正文超过大小上限")
        source = [f"{provider} song {song_id}", f"lyrics {self.entry_id}"]
        kind = "translation" if self.translation_type == "Translation" else "original"
        if self.translation_type == "Romanized":
            source.append("Romanized")
            language = _language_tag(romanized)
        elif len(self.codes) > 1:
            for code in self.codes:
                _language_tag(code)
            source.append(", ".join(self.codes))
            language = "mul"
        else:
            language = _language_tag(self.codes[0]) if self.codes else "und"
        for detail in (self.source, self.url):
            if detail and detail.strip():
                source.append(detail.strip())
        return Version(self.entry_id, language, kind, " · ".join(source), self.body)


def _entry(raw: object) -> _Entry:
    if not isinstance(raw, dict):
        raise FetchError("歌词条目应为对象")
    entry_id = _identifier(raw.get("id"))
    translation_type = raw.get("translationType")
    if not isinstance(translation_type, str) or translation_type not in (
        "Original",
        "Translation",
        "Romanized",
    ):
        raise FetchError(f"歌词 {entry_id} 的 translationType 缺失或无效")
    codes = raw.get("cultureCodes")
    if codes is None:
        codes = []
    if not isinstance(codes, list) or not all(isinstance(code, str) for code in codes):
        raise FetchError(f"歌词 {entry_id} 的 cultureCodes 无效")
    return _Entry(
        entry_id,
        translation_type,
        tuple(code for code in codes if code.strip()),
        _optional_text(raw.get("source")),
        _optional_text(raw.get("url")),
        _optional_text(raw.get("value")),
    )


def _song_fields(raw: object) -> tuple[str, list[object] | None]:
    if not isinstance(raw, dict):
        raise FetchError("歌曲条目应为对象")
    song_id = str(_identifier(raw.get("id")))
    lyrics = raw.get("lyrics")
    return song_id, lyrics if isinstance(lyrics, list) else None


def _song(provider: str, song_id: str, lyrics: list[object] | None) -> Song:
    if not lyrics:
        raise FetchError(f"歌曲 {song_id} 无歌词条目，请检查歌词筛选和访问权限")
    entries = [_entry(item) for item in lyrics]
    # Romanizations may use placeholder codes or precede the original.
    languages: set[str] = set()
    for entry in entries:
        if entry.translation_type == "Original":
            languages.update(code.partition("-")[0].lower() for code in entry.codes)
    base = next(iter(languages)) if len(languages) == 1 else "und"
    versions: list[Version] = []
    seen: set[int] = set()
    for entry in entries:
        version = entry.version(provider, song_id, f"{base}-Latn")
        if version is None:
            continue
        if version.entry_id in seen:
            raise FetchError(f"歌曲 {song_id} 的歌词编号重复")
        seen.add(version.entry_id)
        versions.append(version)
    return Song(song_id, tuple(versions))


def _page(provider: str, start: int, raw: object) -> Page:
    if not isinstance(raw, dict):
        raise FetchError("歌曲页应为对象")
    total = raw.get("totalCount")
    if type(total) is not int or not 0 <= total <= _MAX_ID:
        raise FetchError("歌曲页的 totalCount 缺失或无效")
    items = raw.get("items")
    if not isinstance(items, list):
        raise FetchError("歌曲页的 items 缺失或无效")
    if not items and start < total:
        raise FetchError("尚未到达歌曲列表末尾却收到空页")
    if len(items) > PAGE_SIZE or (items and start + len(items) > total):
        raise FetchError("歌曲页条目数超出范围")
    songs: list[Song] = []
    failures: list[SongFailure] = []
    seen: set[str] = set()
    has_entries = False
    for item in items:
        # An invalid or duplicate ID cannot be retried independently.
        song_id, lyrics = _song_fields(item)
        if song_id in seen:
            raise FetchError("歌曲页包含重复编号")
        seen.add(song_id)
        has_entries = has_entries or bool(lyrics)
        try:
            songs.append(_song(provider, song_id, lyrics))
        except FetchError as exc:
            failures.append(SongFailure(song_id, str(exc)))
    if items and not has_entries:
        raise FetchError("整页缺少歌词条目，请检查歌词筛选和访问权限")
    return Page(total, tuple(songs), tuple(failures))


def _retry_after(header: str | None, status: int) -> float:
    if not header:
        return 0.0
    value = header.strip()
    try:
        if value.isascii() and value.isdecimal():
            delay = float(value)
            if not math.isfinite(delay):
                raise ValueError("non-finite delay")
            return delay
        when = parsedate_to_datetime(value)
        if when.tzinfo is None:
            when = when.replace(tzinfo=UTC)
        return max(0.0, when.timestamp() - time.time())
    except (ValueError, OverflowError, OSError) as exc:
        raise FetchError(f"HTTP {status} 的 Retry-After 无效", status=status) from exc


def _read(response: http.client.HTTPResponse) -> bytes:
    if response.status != 200:
        raise FetchError(
            f"HTTP {response.status}",
            status=response.status,
            retry_after=_retry_after(
                response.getheader("Retry-After"), response.status
            ),
        )
    if response.headers.get_content_type() != "application/json":
        raise FetchError("歌曲接口未返回 JSON，请检查站点访问状态")
    raw = response.read(_MAX_PAGE_BYTES + 1)
    if len(raw) > _MAX_PAGE_BYTES:
        raise FetchError("歌曲页超过大小上限")
    return raw


def _fetch_json(provider: str, path: str) -> object:
    headers = {"Accept": "application/json", "User-Agent": _USER_AGENT}
    host = _HOSTS[provider]
    proxy = os.environ.get("CATALOG_PROXY")
    try:
        with closing(
            http.client.HTTPSConnection(
                proxy if proxy is not None else host, timeout=_TIMEOUT
            )
        ) as connection:
            if proxy is not None:
                connection.set_tunnel(host, 443)
            connection.request("GET", path, headers=headers)
            with connection.getresponse() as response:
                raw = _read(response)
    except (OSError, http.client.HTTPException) as exc:
        raise FetchError(f"{provider} 请求失败 ({type(exc).__name__})") from exc
    try:
        payload: object = json.loads(raw.decode("utf-8"))
        return payload
    except (ValueError, RecursionError) as exc:
        raise FetchError(f"{provider} 歌曲接口 JSON 无效") from exc


def fetch_song(provider: str, song_id: str) -> Song:
    """Retry one song by its decimal ID.

    Raise ValueError on bad arguments or FetchError on an invalid response.
    """
    if (
        provider not in PROVIDERS
        or not _SONG_ID.fullmatch(song_id)
        or int(song_id) > _MAX_ID
    ):
        raise ValueError("请指定支持的站点和有效的歌曲编号")
    raw = _fetch_json(provider, f"/api/songs/{song_id}?fields=Lyrics")
    returned_id, lyrics = _song_fields(raw)
    if returned_id != song_id:
        raise FetchError(f"请求歌曲 {song_id}，返回的歌曲编号为 {returned_id}")
    return _song(provider, song_id, lyrics)


def fetch_page(provider: str, start: int) -> Page:
    """Request songs with lyric entries at a zero-based filtered offset.

    Raise ValueError on bad arguments or FetchError on an unusable page.
    """
    if provider not in PROVIDERS or type(start) is not int or start < 0:
        raise ValueError("请指定支持的站点和非负整数偏移量")
    # Dot notation is silently ignored and returns the entire catalog.
    query = urlencode(
        {
            "start": start,
            "maxResults": PAGE_SIZE,
            "fields": "Lyrics",
            "sort": "AdditionDate",
            "getTotalCount": "true",
            "advancedFilters[0][filterType]": "Lyrics",
            "advancedFilters[0][param]": "*",
        }
    )
    return _page(provider, start, _fetch_json(provider, f"/api/songs?{query}"))
