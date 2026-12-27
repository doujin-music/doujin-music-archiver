"""Exercise the album client against in-memory HTTP responses."""

import gzip
import http.client
import io
import os
import ssl
import unittest
from threading import Event
from unittest.mock import Mock, call, patch

from data_enrichment.download import AlbumClient, DownloadError

_ALBUM = b'{"id":42,"artists":[],"tracks":[]}'


def _response(
    status: int = 200, body: bytes = _ALBUM, headers: str = ""
) -> http.client.HTTPResponse:
    wire = (
        f"HTTP/1.1 {status} Response\r\n"
        f"Content-Type: application/json; charset=utf-8\r\n"
        f"Content-Length: {len(body)}\r\n{headers}\r\n"
    )
    sock = Mock()
    sock.makefile.return_value = io.BytesIO(wire.encode() + body)
    response = http.client.HTTPResponse(sock)
    response.begin()
    return response


class DownloadTests(unittest.TestCase):
    """Check transport limits, retries and failures."""

    def setUp(self) -> None:
        self.enterContext(patch.dict(os.environ))
        os.environ.pop("CATALOG_PROXY", None)
        self.https = self.enterContext(patch("http.client.HTTPSConnection"))
        self.conn = self.https.return_value
        self.enterContext(
            patch("data_enrichment.download.time.monotonic", return_value=1)
        )
        self.stop = Mock(spec=Event)
        self.stop.wait.return_value = False
        self.client = self.enterContext(AlbumClient("touhoudb", 0.5, stop=self.stop))

    def test_proxy_tunnels_to_album_provider(self) -> None:
        """Use the original album host as the TLS destination."""
        os.environ["CATALOG_PROXY"] = "127.0.0.1:7891"
        self.https.reset_mock()
        self.conn.getresponse.return_value = _response()
        with AlbumClient("utaitedb", 0) as client:
            self.assertEqual(client.fetch("42")["id"], 42)
        self.https.assert_called_once_with("127.0.0.1:7891", timeout=20)
        self.conn.set_tunnel.assert_called_once_with("utaitedb.net", 443)

    def test_requests_song_credits_reuses_connection_and_spaces_starts(self) -> None:
        self.conn.getresponse.side_effect = [
            _response(body=gzip.compress(_ALBUM), headers="Content-Encoding: gzip\r\n"),
            _response(body=b'{"id":43}'),
        ]
        self.assertEqual(self.client.fetch("42")["tracks"], [])
        self.assertEqual(self.client.fetch("43")["id"], 43)
        self.https.assert_called_once_with("touhoudb.com", timeout=20)
        self.assertEqual(
            self.conn.request.call_args_list[0].args,
            (
                "GET",
                (
                    "/api/albums/42?fields=Artists,Tracks,Discs,WebLinks,Identifiers"
                    "&songFields=Artists"
                ),
            ),
        )
        self.assertEqual(self.stop.wait.call_args_list, [call(0), call(0.5)])

    def test_honours_retry_after_in_seconds_and_http_date(self) -> None:
        self.conn.getresponse.side_effect = [
            _response(429, headers="Retry-After: 4\r\n"),
            _response(503, headers="Retry-After: Thu, 01 Jan 1970 00:00:30 GMT\r\n"),
            _response(),
        ]
        with patch("data_enrichment.download.time.time", return_value=10):
            self.assertEqual(self.client.fetch("42")["id"], 42)
        self.assertEqual(self.stop.wait.call_args_list, [call(0), call(4), call(20)])

    def test_stops_on_access_denied_or_excessive_cooldown(self) -> None:
        for status in (401, 403, 429):
            with self.subTest(status=status):
                self.conn.getresponse.return_value = _response(
                    status, headers="Retry-After: 3600\r\n"
                )
                with self.assertRaises(DownloadError) as caught:
                    self.client.fetch("42")
                self.assertTrue(caught.exception.stop_provider)
                self.assertFalse(caught.exception.unavailable)
                self.assertEqual(caught.exception.retry_after, 3600)
        self.assertEqual(self.conn.request.call_count, 3)

    def test_throttling_exhaustion_stops_site(self) -> None:
        self.conn.getresponse.side_effect = [_response(429) for _ in range(3)]
        with self.assertRaises(DownloadError) as caught:
            self.client.fetch("42")
        self.assertTrue(caught.exception.stop_provider)
        self.assertEqual(self.stop.wait.call_args_list, [call(0), call(1), call(2)])

    def test_bounded_transport_retries_preserve_cause(self) -> None:
        self.conn.request.side_effect = TimeoutError()
        with self.assertRaises(DownloadError) as caught:
            self.client.fetch("42")
        self.assertIsInstance(caught.exception.__cause__, TimeoutError)
        self.assertFalse(caught.exception.stop_provider)
        self.assertEqual(self.conn.request.call_count, 3)

    def test_certificate_failure_stops_without_retries(self) -> None:
        self.conn.request.side_effect = ssl.SSLCertVerificationError()
        with self.assertRaises(DownloadError) as caught:
            self.client.fetch("42")
        self.assertTrue(caught.exception.stop_provider)
        self.conn.request.assert_called_once()

    def test_gone_redirected_and_merged_albums_are_unavailable(self) -> None:
        for status in (404, 410, 302, 200):
            with self.subTest(status=status):
                self.conn.getresponse.return_value = _response(status, b'{"id":8}')
                with self.assertRaises(DownloadError) as caught:
                    self.client.fetch("42")
                self.assertTrue(caught.exception.unavailable)
                self.assertFalse(caught.exception.stop_provider)
        self.assertEqual(self.conn.request.call_count, 4)

    def test_rejects_malformed_and_oversized_responses(self) -> None:
        compressed = gzip.compress(_ALBUM + b" " * 300)
        responses = [
            _response(body=compressed, headers="Content-Encoding: gzip\r\n"),
            _response(body=_ALBUM + b" " * 300),
            _response(body=b"broken"),
            _response(body=b"[]"),
            _response(body=b'{"id":true}'),
        ]
        with patch("data_enrichment.download._MAX_BYTES", 100):
            for response in responses:
                self.conn.getresponse.return_value = response
                with self.assertRaises(DownloadError) as caught:
                    self.client.fetch("42")
                self.assertFalse(caught.exception.unavailable)

    def test_interruption_prevents_retry(self) -> None:
        self.conn.getresponse.return_value = _response(503)
        self.stop.wait.side_effect = [False, True]
        with self.assertRaises(InterruptedError):
            self.client.fetch("42")
        self.conn.request.assert_called_once()

    def test_rejects_non_numeric_paths_before_network_access(self) -> None:
        for value in ("0", "", "００２", "../1", "42?fields=x"):
            with self.subTest(value=value), self.assertRaises(DownloadError):
                self.client.fetch(value)
        self.conn.request.assert_not_called()
