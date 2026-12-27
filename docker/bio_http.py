"""HTTPS transport and attributed text for the biography worker."""

import http.client
import json
import math
import os
import time
from contextlib import closing
from dataclasses import dataclass, field
from email.utils import parsedate_to_datetime
from typing import Final
from urllib.parse import urlsplit

_HOSTS: Final = frozenset(
    (
        "api.bgm.tv",
        "vocadb.net",
        "touhoudb.com",
        "utaitedb.net",
        "query.wikidata.org",
        "zh.wikipedia.org",
        "ja.wikipedia.org",
        "en.wikipedia.org",
    )
)
_TIMEOUT: Final = 18
_MAX_BYTES: Final = 4 * 1024 * 1024
_AGENT: Final = "doujin-music-archiver/0.1.0 (+https://github.com/doujin-music/doujin-music-archiver)"


@dataclass(frozen=True, slots=True)
class Biography:
    """A source's text and its permalink, with language for wiki excerpts."""

    text: str = field(repr=False)
    url: str
    language: str | None = None


class FetchError(RuntimeError):
    """An upstream failure with an optional minimum retry delay in seconds."""

    status: int
    retry_after: int

    def __init__(self, message: str, status: int = 0, retry_after: int = 0) -> None:
        super().__init__(message)
        self.status = status
        self.retry_after = retry_after


def _retry_seconds(header: str | None, status: int) -> int:
    if not header:
        return 0
    value = header.strip()
    try:
        if value.isascii() and value.isdecimal():
            seconds = int(value)
            if seconds > 2**63 - 1 - math.ceil(time.time()):
                raise OverflowError
            return seconds
        when = parsedate_to_datetime(value)
        return max(0, math.ceil(when.timestamp() - time.time()))
    except (ValueError, OverflowError, OSError) as exc:
        raise FetchError(f"HTTP {status} 的 Retry-After 无效", status) from exc


def _read(response: http.client.HTTPResponse) -> bytes:
    if response.status != 200:
        delay = _retry_seconds(response.getheader("Retry-After"), response.status)
        raise FetchError(f"HTTP {response.status}", response.status, delay)
    if response.headers.get_content_type() not in (
        "application/json",
        "application/sparql-results+json",
    ):
        raise FetchError("简介接口未返回 JSON")
    raw = response.read(_MAX_BYTES + 1)
    if len(raw) > _MAX_BYTES:
        raise FetchError("简介接口响应过大")
    return raw


def get_json(url: str) -> dict[str, object]:
    """Fetch one allowed API object, without following external redirects.

    Raise ValueError for an untrusted URL or FetchError on upstream failure.
    """
    target = urlsplit(url)
    host = target.netloc
    if target.scheme != "https" or host not in _HOSTS or target.fragment:
        raise ValueError("简介接口必须使用受支持的 HTTPS 地址")
    proxy = os.environ.get("CATALOG_PROXY")
    path = target.path + ("?" + target.query if target.query else "")
    headers = {"User-Agent": _AGENT, "Accept": "application/json"}
    try:
        with closing(
            http.client.HTTPSConnection(
                proxy if proxy is not None else host, timeout=_TIMEOUT
            )
        ) as conn:
            if proxy is not None:
                conn.set_tunnel(host, 443)
            conn.request("GET", path, headers=headers)
            with conn.getresponse() as response:
                raw = _read(response)
    except (OSError, http.client.HTTPException) as exc:
        raise FetchError(f"{host} 请求失败 ({type(exc).__name__})") from exc
    try:
        result: object = json.loads(raw.decode("utf-8"))
    except (ValueError, RecursionError) as exc:
        raise FetchError(f"{host} 返回的 JSON 无效") from exc
    if not isinstance(result, dict):
        raise FetchError(f"{host} 未返回 JSON 对象")
    return result
