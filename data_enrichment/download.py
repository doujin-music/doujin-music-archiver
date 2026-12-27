"""Rate-limited HTTPS requests for VocaDB-family album details."""

import gzip
import http.client
import io
import json
import math
import os
import ssl
import time
import zlib
from collections.abc import Mapping
from email.utils import parsedate_to_datetime
from threading import Event
from types import MappingProxyType, TracebackType
from typing import Final, Self

HOSTS: Final[Mapping[str, str]] = MappingProxyType(
    {"touhoudb": "touhoudb.com", "utaitedb": "utaitedb.net", "vocadb": "vocadb.net"}
)
_HEADERS: Final[Mapping[str, str]] = {
    "Accept": "application/json",
    "Accept-Encoding": "gzip",
    "User-Agent": "doujin-music-archiver/0.1.0 (local metadata refresh)",
}
_TIMEOUT: Final = 20
_MAX_BYTES: Final = 16 * 1024 * 1024
_ATTEMPTS: Final = 3
_MAX_WAIT: Final = 300
_TRANSIENT: Final = frozenset({408, 429, 500, 502, 503, 504})


class DownloadError(RuntimeError):
    """Classify an album failure for the resumable download queue."""

    stop_provider: bool
    unavailable: bool
    retry_after: float

    def __init__(
        self,
        message: str,
        *,
        stop_provider: bool = False,
        unavailable: bool = False,
        retry_after: float = 0.0,
    ) -> None:
        super().__init__(message)
        self.stop_provider = stop_provider
        self.unavailable = unavailable
        self.retry_after = retry_after


def _retry_after(header: str | None) -> float:
    if not header:
        return 0.0
    value = header.strip()
    try:
        if value.isascii() and value.isdecimal():
            return float(value)
        return parsedate_to_datetime(value).timestamp() - time.time()
    except (ValueError, OverflowError, OSError) as exc:
        raise DownloadError("Retry-After 无效，请稍后重试", stop_provider=True) from exc


def _read_album(response: http.client.HTTPResponse, album_id: str) -> dict[str, object]:
    if response.headers.get_content_type() != "application/json":
        raise DownloadError("专辑接口未返回 JSON，请检查站点访问状态")
    raw = response.read(_MAX_BYTES + 1)
    if len(raw) > _MAX_BYTES:
        raise DownloadError("专辑响应超过大小上限")
    encoding = response.getheader("Content-Encoding", "identity").lower()
    if encoding == "gzip":
        with gzip.GzipFile(fileobj=io.BytesIO(raw)) as body:
            raw = body.read(_MAX_BYTES + 1)
        if len(raw) > _MAX_BYTES:
            raise DownloadError("解压后的专辑响应超过大小上限")
    elif encoding != "identity":
        raise DownloadError("不支持该响应的压缩方式")
    try:
        album: object = json.loads(raw)
    except (ValueError, RecursionError) as exc:
        raise DownloadError("无法解析专辑 JSON") from exc
    if not isinstance(album, dict) or type(album.get("id")) is not int:
        raise DownloadError("专辑详情缺少有效编号")
    if str(album["id"]) != album_id:
        raise DownloadError("返回的专辑编号不匹配，可能已合并", unavailable=True)
    return album


class AlbumClient:
    """Reuse one TLS connection for serial requests to a single site."""

    def __init__(
        self, provider: str, delay: float, *, stop: Event | None = None
    ) -> None:
        if not math.isfinite(delay) or delay < 0:
            raise ValueError("请求间隔应为非负有限秒数")
        host = HOSTS[provider]
        proxy = os.environ.get("CATALOG_PROXY")
        self._connection = http.client.HTTPSConnection(
            proxy if proxy is not None else host, timeout=_TIMEOUT
        )
        if proxy is not None:
            self._connection.set_tunnel(host, 443)
        self._stop = stop if stop is not None else Event()
        self._delay = delay
        self._next_start = 0.0

    def __enter__(self) -> Self:
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc_value: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        self._connection.close()

    def _retry_http(self, response: http.client.HTTPResponse, attempt: int) -> None:
        status = response.status
        delay = 0.0
        if status in _TRANSIENT or status in (401, 403):
            delay = max(0.0, _retry_after(response.getheader("Retry-After")))
        if delay > _MAX_WAIT:
            raise DownloadError(
                f"HTTP {status} 要求长时间等待，请稍后继续",
                stop_provider=True,
                retry_after=delay,
            )
        if status in _TRANSIENT:
            self._next_start = max(self._next_start, time.monotonic() + delay)
            if attempt < _ATTEMPTS:
                return
        raise DownloadError(
            f"HTTP {status}",
            unavailable=status in (404, 410) or 300 <= status < 400,
            stop_provider=status in (401, 403, 429),
            retry_after=delay,
        )

    def fetch(self, album_id: str) -> dict[str, object]:
        """Fetch one album and verify its identity."""
        if (
            not album_id.isascii()
            or not album_id.isdecimal()
            or album_id.startswith("0")
        ):
            raise DownloadError("专辑编号必须为正整数")
        path = (
            f"/api/albums/{album_id}?fields=Artists,Tracks,Discs,WebLinks,Identifiers"
            "&songFields=Artists"
        )
        attempt = 1
        while True:
            if self._stop.wait(max(0.0, self._next_start - time.monotonic())):
                raise InterruptedError("已取消专辑下载")
            self._next_start = time.monotonic() + self._delay
            try:
                self._connection.request("GET", path, headers=_HEADERS)
                with self._connection.getresponse() as response:
                    if response.status == 200:
                        return _read_album(response, album_id)
                    self._retry_http(response, attempt)
            except DownloadError:
                self._connection.close()
                raise
            except ssl.SSLCertVerificationError as exc:
                self._connection.close()
                raise DownloadError("TLS 证书校验失败", stop_provider=True) from exc
            except (OSError, EOFError, zlib.error, http.client.HTTPException) as exc:
                if attempt == _ATTEMPTS:
                    self._connection.close()
                    raise DownloadError(
                        f"读取专辑失败（{type(exc).__name__}）"
                    ) from exc
            # Failed responses may have unread bytes on the connection.
            self._connection.close()
            backoff = 2 ** (attempt - 1)
            self._next_start = max(self._next_start, time.monotonic() + backoff)
            attempt += 1
