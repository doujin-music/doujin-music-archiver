"""Test offline handling of publication lag, retry and token safety."""

import http.client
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
