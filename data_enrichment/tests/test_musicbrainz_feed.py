"""Test offline handling of publication lag, retry and token safety."""

import http.client
import io
import logging
import os
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import MagicMock, patch

from data_enrichment.musicbrainz.feed import (
    KINDS,
    AccessDenied,
    Feed,
    _connect,
    _sequence,
    fetch,
)
from data_enrichment.tests.test_musicbrainz_archive import _MEMBERS, _SEQUENCE, _archive


def _response(
    status: int,
    body: bytes,
    content_range: str = "",
    validator: str = "",
    *,
    truncate: bool = False,
) -> http.client.HTTPResponse:
    headers = f"HTTP/1.1 {status} Test\r\nContent-Length: {len(body)}\r\n"
    if content_range:
        headers += f"Content-Range: {content_range}\r\n"
    if validator:
        headers += validator + "\r\n"
    connection = MagicMock()
    if truncate:
        body = body[:-1]
    connection.makefile.return_value = io.BytesIO((headers + "\r\n").encode() + body)
    response = http.client.HTTPResponse(connection)
    response.begin()
    return response


class FeedTests(TestCase):
    """Use dummy local credentials and fake responses only."""

    def setUp(self) -> None:
        self.enterContext(patch.dict(os.environ))
        os.environ.pop("CATALOG_PROXY", None)
        self.folder = Path(self.enterContext(TemporaryDirectory()))
        self.token_file = self.folder / "credential"
        self.token_file.touch(mode=0o600, exist_ok=False)
        self.token_file.write_text("test-only", encoding="utf-8")
        self.feed = self.enterContext(closing(Feed(self.token_file, "eth0")))

    def test_default_route_needs_no_interface_tools(self) -> None:
        """Use the container's normal verified HTTPS connection."""
        with (
            patch("data_enrichment.musicbrainz.feed._address") as address,
            closing(_connect("default")) as connection,
        ):
            self.assertEqual(connection.host, "metabrainz.org")
            self.assertEqual(connection.port, 443)
            self.assertIsNotNone(connection.timeout)
            address.assert_not_called()

    def test_default_route_tunnels_to_metabrainz_when_proxy_is_configured(self) -> None:
        """The proxy receives a CONNECT request for the official HTTPS host."""
        os.environ["CATALOG_PROXY"] = "127.0.0.1:7891"
        with patch("http.client.HTTPSConnection") as https:
            _connect("default")
            self.assertEqual(https.call_args.args[0], "127.0.0.1:7891")
            https.return_value.set_tunnel.assert_called_once_with("metabrainz.org", 443)

    def test_replication_filename_must_match(self) -> None:
        self.assertEqual(
            _sequence(b'{"last_packet":"replication-191446.tar.bz2"}'), 191446
        )
        with self.assertRaises(ValueError):
            _sequence(b'{"last_packet":"../191446"}')

    def test_do_not_follow_redirects_or_retry_denied_credentials(self) -> None:
        for status, error in ((302, RuntimeError), (403, AccessDenied)):
            conn = MagicMock()
            conn.getresponse.return_value.status = status
            with patch("data_enrichment.musicbrainz.feed._connect", return_value=conn):
                with self.assertRaises(error) as failure:
                    self.feed.latest()
                self.assertNotIn("test-only", str(failure.exception))
                conn.request.assert_called_once()
                self.feed.close()

    def test_disconnect_retries_without_logging_request_data(self) -> None:
        with (
            patch.object(
                Feed, "_get", side_effect=http.client.RemoteDisconnected("test-only")
            ),
            patch("data_enrichment.musicbrainz.feed.time.sleep") as pause,
            self.assertLogs(
                "data_enrichment.musicbrainz.feed", logging.WARNING
            ) as logs,
            self.assertRaises(RuntimeError) as failure,
        ):
            self.feed.latest()
        self.assertGreater(pause.call_count, 0)
        self.assertNotIn("test-only", str(failure.exception))
        self.assertNotIn("test-only", " ".join(logs.output))

    def test_truncated_range_retries_only_the_failed_block(self) -> None:
        packet = _archive(*_MEMBERS)
        split = len(packet) - 17
        first = f"bytes 0-{split - 1}/{len(packet)}"
        last = f"bytes {split}-{len(packet) - 1}/{len(packet)}"
        etag = 'ETag: "version-1"'
        conn = MagicMock()
        conn.getresponse.side_effect = [
            _response(206, packet[:split], first, etag),
            _response(206, packet[split:], last, etag, truncate=True),
            _response(206, packet[split:], last, etag),
        ]
        with (
            patch("data_enrichment.musicbrainz.feed._CHUNK", split),
            patch("data_enrichment.musicbrainz.feed._connect", return_value=conn),
            patch("data_enrichment.musicbrainz.feed.time.sleep") as pause,
            self.assertLogs("data_enrichment.musicbrainz.feed", logging.WARNING),
        ):
            missing = self.feed.download(
                self.folder, range(_SEQUENCE, _SEQUENCE + 1), "release"
            )
        self.assertFalse(missing)
        pause.assert_called_once()
        headers = [call.kwargs["headers"] for call in conn.request.call_args_list]
        self.assertEqual(headers[0]["Range"], f"bytes=0-{split - 1}")
        self.assertNotIn("If-Range", headers[0])
        self.assertEqual(headers[1]["Range"], f"bytes={split}-{len(packet) - 1}")
        self.assertEqual(headers[1]["If-Range"], '"version-1"')
        self.assertEqual(headers[2], headers[1])
        self.assertEqual(
            (self.folder / str(_SEQUENCE) / "release.tar.xz").read_bytes(), packet
        )

    def test_weak_etag_uses_last_modified_across_multiple_blocks(self) -> None:
        packet = _archive(*_MEMBERS)
        size = 64
        modified = "Wed, 23 Dec 2026 02:00:00 GMT"
        validator = f'ETag: W/"weak"\r\nLast-Modified: {modified}'
        conn = MagicMock()
        conn.getresponse.side_effect = [
            _response(
                206,
                packet[start : start + size],
                f"bytes {start}-{min(start + size, len(packet)) - 1}/{len(packet)}",
                validator,
            )
            for start in range(0, len(packet), size)
        ]
        with (
            patch("data_enrichment.musicbrainz.feed._CHUNK", size),
            patch("data_enrichment.musicbrainz.feed._connect", return_value=conn),
        ):
            self.feed.download(self.folder, range(_SEQUENCE, _SEQUENCE + 1), "release")
        for request in conn.request.call_args_list[1:]:
            self.assertEqual(request.kwargs["headers"]["If-Range"], modified)
        self.assertEqual(
            (self.folder / str(_SEQUENCE) / "release.tar.xz").read_bytes(), packet
        )

    def test_rejects_invalid_range_or_version_without_publishing(self) -> None:
        tag = 'ETag: "original"'
        for status, span, validator in (
            (206, "bytes 1-2/4", tag),
            (206, "bytes 2-3/5", tag),
            (206, "bytes 2-3/*", tag),
            (206, "bytes 2-3/4", 'ETag: "updated"'),
            (206, "bytes 2-3/4", 'ETag: W/"weak"'),
            (206, "bytes 2-3/4", "Last-Modified: invalid"),
            (200, "", tag),
            (404, "", ""),
            (403, "", ""),
        ):
            conn = MagicMock()
            conn.getresponse.side_effect = [
                _response(206, b"ab", "bytes 0-1/4", tag),
                _response(status, b"cd", span, validator),
            ]
            with (
                self.subTest(status=status, span=span, validator=validator),
                patch("data_enrichment.musicbrainz.feed._CHUNK", 2),
                patch("data_enrichment.musicbrainz.feed._connect", return_value=conn),
                self.assertRaises(AccessDenied if status == 403 else RuntimeError),
            ):
                self.feed.download(self.folder, range(100, 101), "release")
            self.feed.close()
            self.assertEqual(conn.request.call_count, 2)
            self.assertFalse((self.folder / "100" / "release.tar.xz").exists())

    def test_single_response_still_verifies_archives_and_handles_404(self) -> None:
        packet = _archive(*_MEMBERS)
        span = f"bytes 0-{len(packet) - 1}/{len(packet)}"
        conn = MagicMock()
        conn.getresponse.side_effect = [
            _response(404, b""),
            _response(200, packet),
            _response(206, packet, span),
        ]
        with patch("data_enrichment.musicbrainz.feed._connect", return_value=conn):
            numbers = range(_SEQUENCE - 1, _SEQUENCE + 1)
            self.assertEqual(
                self.feed.download(self.folder, numbers, "release"), {_SEQUENCE - 1}
            )
            with self.assertRaisesRegex(ValueError, "REPLICATION_SEQUENCE"):
                self.feed.download(self.folder, range(100, 101), "release")
        self.assertFalse((self.folder / "100" / "release.tar.xz").exists())
        self.assertEqual(
            (self.folder / str(_SEQUENCE) / "release.tar.xz").read_bytes(), packet
        )

    def test_404_for_one_entity_needs_later_complete_hour(self) -> None:
        def download(folder: Path, numbers: range, kind: str) -> set[int]:
            return {seq for seq in numbers if kind == "work" and seq != 102}

        with patch.object(Feed, "download", side_effect=download):
            ready, gaps = fetch(self.folder, range(101, 104), self.token_file, "eth0")
        self.assertEqual(ready, range(101, 103))
        self.assertIn((101, "work"), gaps)

    def test_absent_interior_hour_cannot_be_skipped(self) -> None:
        with (
            patch.object(Feed, "download", return_value={102}),
            self.assertRaisesRegex(RuntimeError, "102"),
        ):
            fetch(self.folder, range(101, 104), self.token_file, "eth0")

    def test_incomplete_latest_hour_never_advances_cursor(self) -> None:
        with patch.object(Feed, "download", return_value={102}):
            ready, missing = fetch(
                self.folder, range(101, 103), self.token_file, "eth0"
            )
        self.assertEqual(ready, range(101, 102))
        self.assertEqual(missing, frozenset((102, kind) for kind in KINDS))
