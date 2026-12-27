"""Read the MetaBrainz JSON feed over the default route or a Linux interface."""

import http.client
import ipaddress
import json
import logging
import os
import re
import socket
import ssl
import stat
import subprocess
import tempfile
import time
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from dataclasses import dataclass
from email.utils import format_datetime, parsedate_to_datetime
from pathlib import Path
from typing import Final
from urllib.parse import urlencode

from .archive import verify

KINDS: Final = ("artist", "release-group", "release", "work")
_HOST: Final = "metabrainz.org"
_DEFAULT_ROUTE: Final = "default"
_AGENT: Final = (
    "DoujinMusicArchiver/1.0 (https://github.com/doujin-music/doujin-music-archiver)"
)
_LOG: Final = logging.getLogger(__name__)
_TIMEOUT: Final = 90
_ATTEMPTS: Final = 4
_CHUNK: Final = 192 * 1024
_DNS: Final = ("192.168.0.1", "223.5.5.5")
_INFO_LIMIT: Final = 4096
_RETRYABLE: Final = frozenset({408, 429, 500, 502, 503, 504})
_PROGRESS_INTERVAL: Final = 12
type Gaps = frozenset[tuple[int, str]]


class AccessDenied(RuntimeError):
    """The official service denied the credential or subscription."""


def _token(path: Path) -> str:
    metadata = path.lstat()
    if (
        not stat.S_ISREG(metadata.st_mode)
        or metadata.st_uid != os.getuid()
        or metadata.st_mode & 0o077
    ):
        raise PermissionError("请使用当前用户独有的令牌文件，权限需为 0600")
    token = path.read_text(encoding="utf-8").strip()
    if not token or not token.isascii() or not token.isprintable() or " " in token:
        raise ValueError("令牌文件为空或格式无效")
    return token


def _address(interface: str) -> str:
    # The system resolver may return a virtual address from the TUN.
    socket.if_nametoindex(interface)
    result = subprocess.run(
        ["ip", "-4", "-o", "addr", "show", "dev", interface, "scope", "global"],
        capture_output=True,
        text=True,
        timeout=5,
        check=True,
    )
    match = re.search(r"\binet ([\d.]+)/", result.stdout)
    if match is None:
        raise OSError(f"{interface} 没有可用的 IPv4 地址")
    return str(ipaddress.IPv4Address(match[1]))


def _resolve(source: str) -> str:
    for dns in _DNS:
        result = subprocess.run(
            [
                "dig",
                "-b",
                source,
                "+short",
                "+time=4",
                "+tries=1",
                f"@{dns}",
                _HOST,
                "A",
            ],
            capture_output=True,
            text=True,
            timeout=8,
            check=False,
        )
        if result.returncode == 0:
            for line in result.stdout.splitlines():
                if (
                    re.fullmatch(r"[\d.]+", line)
                    and ipaddress.IPv4Address(line).is_global
                ):
                    return line
        _LOG.warning("直连 DNS %s 未返回可用地址", dns)
    raise OSError("未解析到 MetaBrainz 的公网地址，未尝试代理")


def _connect(interface: str) -> http.client.HTTPSConnection:
    if interface == _DEFAULT_ROUTE:
        proxy = os.environ.get("CATALOG_PROXY")
        connection = http.client.HTTPSConnection(
            proxy if proxy is not None else _HOST, timeout=_TIMEOUT
        )
        if proxy is not None:
            connection.set_tunnel(_HOST, 443)
        return connection
    if not hasattr(socket, "SO_BINDTODEVICE"):
        raise OSError("此任务需要支持 SO_BINDTODEVICE 的 Linux 服务器")
    source = _address(interface)
    address = _resolve(source)
    context = ssl.create_default_context()
    conn = http.client.HTTPSConnection(_HOST, timeout=_TIMEOUT, context=context)
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as raw:
        raw.settimeout(_TIMEOUT)
        raw.setsockopt(socket.SOL_SOCKET, socket.SO_BINDTODEVICE, interface.encode())
        raw.bind((source, 0))
        raw.connect((address, 443))
        conn.sock = context.wrap_socket(raw, server_hostname=_HOST)
    return conn


def _sequence(body: bytes) -> int:
    payload: object = json.loads(body)
    packet = payload.get("last_packet") if isinstance(payload, dict) else None
    if isinstance(packet, str):
        match = re.fullmatch(r"replication-([0-9]+)(?:-v2)?\.tar\.bz2", packet)
        if match:
            return int(match[1])
    raise ValueError("官方序号响应缺少有效 last_packet")


@dataclass(frozen=True, slots=True)
class _Progress:
    offset: int = 0
    total: int | None = None
    validator: str | None = None

    @property
    def end(self) -> int:
        end = self.offset + _CHUNK
        return (end if self.total is None else min(end, self.total)) - 1


def _validator(response: http.client.HTTPResponse) -> str:
    etag = response.getheader("ETag")
    if etag and re.fullmatch(r'"[!#-~\x80-\xff]*"', etag):
        return etag
    modified = response.getheader("Last-Modified")
    if modified:
        try:
            return format_datetime(parsedate_to_datetime(modified), usegmt=True)
        except ValueError:
            raise RuntimeError("增量包 Last-Modified 无效") from None
    raise RuntimeError("分段下载缺少强 ETag 或 Last-Modified")


def _save_block(
    response: http.client.HTTPResponse, path: Path, current: _Progress
) -> _Progress:
    if response.status == 200 and current.offset == 0:
        expected = response.length
        with path.open("wb") as stream:
            while block := response.read(_CHUNK):
                stream.write(block)
            size = stream.tell()
        if expected is not None and size != expected:
            raise OSError("增量包长度不符")
        return _Progress(size, size)
    if response.status != 206:
        raise RuntimeError(f"增量包续传 HTTP {response.status}")

    match = re.fullmatch(
        r"bytes ([0-9]+)-([0-9]+)/([0-9]+)", response.getheader("Content-Range", "")
    )
    if not match:
        raise RuntimeError("增量包 Content-Range 无效")
    start, end, total = map(int, match.groups())
    if start != current.offset or start >= total or end != min(current.end, total - 1):
        raise RuntimeError("增量包分段位置不符")
    if current.total is not None and total != current.total:
        raise RuntimeError("增量包总长度已变化")
    validator = None
    if start or end + 1 < total:
        validator = _validator(response)
        if current.validator is not None and validator != current.validator:
            raise RuntimeError("增量包版本已变化")
    length = end - start + 1
    if response.length is not None and response.length != length:
        raise OSError("增量包分段长度不符")
    # Never append a truncated response. A retry starts at this same offset.
    payload = response.read(length + 1)
    if len(payload) != length:
        raise OSError("增量包分段传输不完整")
    with path.open("r+b" if start else "wb") as stream:
        stream.seek(start)
        stream.write(payload)
    return _Progress(end + 1, total, validator)


class Feed:
    """Fetch authenticated archives over verified TLS without redirects."""

    def __init__(self, token_file: Path, interface: str) -> None:
        self._token = _token(token_file)
        self._interface = interface
        self._conn: http.client.HTTPSConnection | None = None

    def close(self) -> None:
        """Close the persistent HTTPS connection."""
        if self._conn is not None:
            self._conn.close()
            self._conn = None

    def _get(
        self, suffix: str, progress: _Progress | None = None
    ) -> http.client.HTTPResponse:
        if self._conn is None or self._conn.sock is None:
            self._conn = _connect(self._interface)
        query = urlencode({"token": self._token})
        headers = {"User-Agent": _AGENT}
        if progress is not None:
            headers["Range"] = f"bytes={progress.offset}-{progress.end}"
            if progress.validator:
                headers["If-Range"] = progress.validator
        self._conn.request("GET", f"/api/musicbrainz/{suffix}?{query}", headers=headers)
        response = self._conn.getresponse()
        if response.status in (401, 403):
            response.close()
            raise AccessDenied(f"MetaBrainz 拒绝访问 HTTP {response.status}")
        if response.status in _RETRYABLE:
            response.close()
            raise OSError(f"MetaBrainz 暂时不可用 HTTP {response.status}")
        return response

    def _request[T](
        self,
        suffix: str,
        read: Callable[[http.client.HTTPResponse], T],
        progress: _Progress | None = None,
    ) -> T | None:
        for attempt in range(_ATTEMPTS):
            try:
                with self._get(suffix, progress) as response:
                    if (
                        response.status == 404
                        and progress is not None
                        and progress.offset == 0
                    ):
                        self.close()
                        return None
                    if progress is None and response.status != 200:
                        raise RuntimeError(f"{suffix} HTTP {response.status}")
                    return read(response)
            except (
                OSError,
                http.client.HTTPException,
                subprocess.TimeoutExpired,
            ) as exc:
                self.close()
                # Protocol errors can include raw request details.
                if attempt + 1 == _ATTEMPTS:
                    raise RuntimeError(
                        f"{suffix} 下载失败 {type(exc).__name__}"
                    ) from None
                _LOG.warning("%s 出现 %s，稍后重试", suffix, type(exc).__name__)
                time.sleep(2 ** (attempt + 1))
        raise RuntimeError("重试配置无效")

    def latest(self) -> int:
        """Return the last published hourly sequence."""
        seq = self._request(
            "replication-info", lambda response: _sequence(response.read(_INFO_LIMIT))
        )
        if seq is None:
            raise ValueError("缺少最新增量序号")
        return seq

    def _download(self, seq: int, kind: str, path: Path) -> bool:
        suffix = f"json-dumps/json-dump-{seq}/{kind}.tar.xz"
        with tempfile.TemporaryDirectory(dir=path.parent) as folder:
            partial = Path(folder) / "download"
            current = _Progress()

            def save(response: http.client.HTTPResponse) -> _Progress:
                result = _save_block(response, partial, current)
                if result.offset == result.total:
                    verify(partial, seq, kind)
                    partial.replace(path)
                return result

            while current.offset != current.total:
                result = self._request(suffix, save, current)
                if result is None:
                    return False
                current = result
        return True

    def download(self, folder: Path, numbers: range, kind: str) -> set[int]:
        """Cache verified packets and return the hours without this entity."""
        if kind not in KINDS:
            raise ValueError("无效的实体类型")
        missing: set[int] = set()
        for seq in numbers:
            dest = folder / str(seq) / f"{kind}.tar.xz"
            if not dest.resolve().is_relative_to(folder.resolve()):
                raise ValueError(f"增量包路径越界 {dest}")
            dest.parent.mkdir(parents=True, exist_ok=True)
            if not dest.is_file() and not self._download(seq, kind, dest):
                missing.add(seq)
            if (seq - numbers.start + 1) % _PROGRESS_INTERVAL == 0:
                _LOG.info("%s 已检查至 %d", kind, seq)
        return missing


def fetch(
    folder: Path, numbers: range, token_file: Path, interface: str
) -> tuple[range, Gaps]:
    """Return a contiguous published prefix and confirmed quiet entity types."""

    def pull(kind: str) -> set[int]:
        with closing(Feed(token_file, interface)) as client:
            return client.download(folder, numbers, kind)

    with ThreadPoolExecutor(max_workers=2) as pool:
        missing = list(pool.map(pull, KINDS))
    confirmed: set[tuple[int, str]] = set()
    ready = numbers.start - 1
    for seq in numbers:
        absent = [
            kind for kind, gaps in zip(KINDS, missing, strict=True) if seq in gaps
        ]
        # A missing file is normal for quiet entity types. Recheck 404s
        # after the initial pass before treating them as empty.
        if absent:
            with closing(Feed(token_file, interface)) as client:
                absent = [
                    kind
                    for kind in absent
                    if client.download(folder, range(seq, seq + 1), kind)
                ]
        if not absent:
            ready = seq
            continue
        confirmed.update((seq, kind) for kind in absent)
    # replication-info can advance before the JSON files are published.
    # A later complete hour confirms single-type gaps, never a whole gap.
    for seq in range(numbers.start, ready + 1):
        absent = [kind for kind in KINDS if (seq, kind) in confirmed]
        if len(absent) == len(KINDS):
            raise RuntimeError(f"{seq} 缺少整小时增量，拒绝跳过")
        if absent:
            _LOG.info("%d 无以下类型的变更包 %s", seq, absent)
    if ready < numbers.stop - 1:
        _LOG.warning("%d 起 JSON 包未齐，保留至下次同步", ready + 1)
    return range(numbers.start, ready + 1), frozenset(confirmed)
