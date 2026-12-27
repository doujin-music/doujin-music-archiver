"""Offline checks for VocaDB-family lyric requests and conversion."""

import json
import os
import ssl
import unittest
from email.message import Message
from unittest.mock import MagicMock, patch

import lyric_page
from lyric_page import FetchError, Page, Song, Version, fetch_page


class LyricPageTests(unittest.TestCase):
    """Check whole-page acceptance and failures without a network."""

    def setUp(self) -> None:
        """Use a fresh mock HTTPS response for each test."""
        self.enterContext(patch.dict(os.environ))
        os.environ.pop("CATALOG_PROXY", None)
        self.https = self.enterContext(patch("lyric_page.http.client.HTTPSConnection"))
        self.connection = self.https.return_value
        self.response: MagicMock = (
            self.connection.getresponse.return_value.__enter__.return_value
        )
        self.response.status = 200
        self.response.headers = Message()
        self.response.headers["Content-Type"] = "application/json; charset=utf-8"
        self.response.getheader.return_value = None

    def _fetch(self, payload: object, start: int = 0) -> Page:
        self.response.read.return_value = json.dumps(payload).encode()
        return fetch_page("vocadb", start)

    def test_proxy_connect_failure_does_not_retry_directly(self) -> None:
        """Keep the HTTPS origin even when the proxy is unavailable."""
        os.environ["CATALOG_PROXY"] = "127.0.0.1:7891"
        self.connection.request.side_effect = ConnectionRefusedError
        with self.assertRaises(FetchError):
            fetch_page("vocadb", 0)
        self.https.assert_called_once_with("127.0.0.1:7891", timeout=20)
        self.connection.set_tunnel.assert_called_once_with("vocadb.net", 443)

    def test_fetch_preserves_body_and_attribution(self) -> None:
        """Use later originals and retain multilingual codes."""
        lyrics = [
            {
                "id": 1,
                "translationType": "Romanized",
                "cultureCodes": ["en"],
                "value": "a",
            },
            {
                "id": 2,
                "translationType": "Original",
                "cultureCodes": ["JA-jp"],
                "value": " あ\r\n",
                "source": " author ",
                "url": " https://example.org ",
            },
            {
                "id": 3,
                "translationType": "Translation",
                "cultureCodes": ["zh-Hant", "en"],
                "value": "b",
            },
            {"id": 4, "translationType": "Translation", "value": "c"},
            {"id": 5, "translationType": "Original", "url": "https://example.org"},
            {"id": 6, "translationType": "Original", "value": "   "},
        ]
        page = self._fetch(
            {
                "totalCount": 101,
                "items": [{"id": 9, "lyrics": lyrics}, {"id": 8, "lyrics": lyrics[4:]}],
            },
            start=99,
        )
        self.https.assert_called_once_with("vocadb.net", timeout=20)
        self.connection.request.assert_called_once()
        expected_path = (
            "/api/songs?start=99&maxResults=100&fields=Lyrics"
            "&sort=AdditionDate&getTotalCount=true"
            "&advancedFilters%5B0%5D%5BfilterType%5D=Lyrics"
            "&advancedFilters%5B0%5D%5Bparam%5D=%2A"
        )
        self.assertEqual(self.connection.request.call_args.args, ("GET", expected_path))
        self.connection.close.assert_called_once()
        source = "vocadb song 9 · lyrics "
        versions = (
            Version(1, "ja-Latn", "original", source + "1 · Romanized", "a"),
            Version(
                2,
                "ja-JP",
                "original",
                source + "2 · author · https://example.org",
                " あ\r\n",
            ),
            Version(3, "mul", "translation", source + "3 · zh-Hant, en", "b"),
            Version(4, "und", "translation", source + "4", "c"),
        )
        self.assertEqual(page, Page(101, (Song("9", versions), Song("8", ()))))
        self.assertNotIn("あ", repr(page))

    def test_blank_codes_preserve_body_and_romanized_language(self) -> None:
        """An unspecified language does not conflict with a known language."""
        lyrics = [
            {
                "id": 1,
                "translationType": "Original",
                "cultureCodes": [""],
                "value": "a",
            },
            {
                "id": 2,
                "translationType": "Original",
                "cultureCodes": [" ", "ja"],
                "value": "b",
            },
            {"id": 3, "translationType": "Romanized", "value": "c"},
        ]
        page = self._fetch({"totalCount": 1, "items": [{"id": 1, "lyrics": lyrics}]})
        self.assertEqual(
            [(version.language, version.body) for version in page.songs[0].versions],
            [("und", "a"), ("ja", "b"), ("ja-Latn", "c")],
        )

    def test_empty_lyrics_are_isolated_unless_entire_filter_failed(self) -> None:
        """Preserve the page size for individual failures but detect a lost filter."""
        entry = {"id": 1, "translationType": "Original", "value": "a"}
        songs = [{"id": i, "lyrics": [entry]} for i in range(1, 101)]
        payload = {"totalCount": 100, "items": songs}
        self.assertEqual(len(self._fetch(payload).songs), 100)
        songs[-1]["lyrics"] = []
        page = self._fetch(payload)
        self.assertEqual(page.item_count, 100)
        self.assertEqual(len(page.songs), 99)
        self.assertEqual(page.failures[0].song_id, "100")
        with self.assertRaisesRegex(FetchError, "筛选"):
            self._fetch({"totalCount": 1, "items": [songs[-1]]})
        with self.assertRaisesRegex(FetchError, "重复"):
            self._fetch({"totalCount": 2, "items": [songs[-1], songs[-1]]})

    def test_conflicting_originals_and_script_region(self) -> None:
        """Use und-Latn when the original languages disagree."""
        lyrics = [
            {
                "id": 1,
                "translationType": "Original",
                "cultureCodes": ["ZH-hANS-cn"],
                "value": "a",
            },
            {
                "id": 2,
                "translationType": "Original",
                "cultureCodes": ["es-419"],
                "value": "b",
            },
            {"id": 3, "translationType": "Romanized", "value": "c"},
        ]
        page = self._fetch({"totalCount": 1, "items": [{"id": 1, "lyrics": lyrics}]})
        self.assertEqual(
            [version.language for version in page.songs[0].versions],
            ["zh-Hans-CN", "es-419", "und-Latn"],
        )

    def test_empty_page_and_missing_fields_are_distinct(self) -> None:
        """An absent list does not indicate an empty result."""
        self.assertEqual(self._fetch({"totalCount": 0, "items": []}), Page(0, ()))
        cases: tuple[dict[str, object], ...] = (
            {"items": []},
            {"totalCount": True, "items": []},
            {"totalCount": 0},
            {"totalCount": 1, "items": []},
            {"totalCount": 1, "items": [{"id": 5}]},
            {"totalCount": 1, "items": [{"id": 5, "lyrics": None}]},
            {"totalCount": 1, "items": [{"id": False, "lyrics": []}]},
        )
        for payload in cases:
            with self.subTest(payload=payload), self.assertRaises(FetchError):
                self._fetch(payload)

    def test_bad_version_retries_whole_song_only(self) -> None:
        """Never save a partial song or expose its body in the reason."""
        valid = {"id": 1, "translationType": "Original", "value": "private text"}
        for fields in (
            {"id": 0},
            {"id": 2, "translationType": "Other"},
            {"id": 2, "value": False},
            {"id": 2, "value": "\ud800"},
            {"id": 2, "cultureCodes": ["ja", "_"]},
            {"id": 2, "cultureCodes": "en"},
            {"id": 2, "value": "歌" * 350000},
        ):
            lyrics = [valid, {**valid, **fields}]
            with self.subTest(fields=fields.keys()):
                items = [{"id": 9, "lyrics": lyrics}, {"id": 10, "lyrics": [valid]}]
                page = self._fetch({"totalCount": 2, "items": items})
                self.assertEqual([song.song_id for song in page.songs], ["10"])
                self.assertEqual([item.song_id for item in page.failures], ["9"])
                self.assertNotIn("private text", page.failures[0].reason)

    def test_refetch_validates_id_and_respects_retry_header(self) -> None:
        """The individual retry uses the same conversion and HTTP handling."""
        entry = {
            "id": 1,
            "translationType": "Original",
            "cultureCodes": [""],
            "value": "a",
        }
        self.response.read.return_value = json.dumps(
            {"id": 9, "lyrics": [entry]}
        ).encode()
        with self.assertRaises(ValueError):
            lyric_page.fetch_song("vocadb", "../9")
        song = lyric_page.fetch_song("vocadb", "9")
        self.assertEqual(song.versions[0].language, "und")
        self.connection.request.assert_called_once()
        self.assertEqual(
            self.connection.request.call_args.args,
            ("GET", "/api/songs/9?fields=Lyrics"),
        )
        with self.assertRaisesRegex(FetchError, "编号"):
            lyric_page.fetch_song("vocadb", "10")
        self.response.status = 429
        self.response.getheader.return_value = "600"
        with self.assertRaises(FetchError) as caught:
            lyric_page.fetch_song("vocadb", "9")
        self.assertEqual(
            (caught.exception.status, caught.exception.retry_after), (429, 600)
        )

    def test_http_errors_never_retry_or_follow_redirects(self) -> None:
        """Pass both server wait formats through to the scheduler."""
        cases = (
            (403, " 30 ", 30.0),
            (429, "Thu, 01 Jan 1970 00:01:00 GMT", 50.0),
            (429, "invalid", 0.0),
            (302, None, 0.0),
        )
        for status, header, wait in cases:
            self.connection.request.reset_mock()
            self.response.status = status
            self.response.getheader.return_value = header
            with (
                patch("lyric_page.time.time", return_value=10),
                self.assertRaises(FetchError) as caught,
            ):
                fetch_page("utaitedb", 0)
            self.assertEqual(caught.exception.status, status)
            self.assertEqual(caught.exception.retry_after, wait)
            self.connection.request.assert_called_once()
            self.response.read.assert_not_called()

    def test_transport_parse_and_size_errors(self) -> None:
        """Reject oversized bodies, invalid JSON and broken TLS."""
        self.response.read.return_value = b"<html>"
        with self.assertRaises(FetchError):
            fetch_page("touhoudb", 0)
        with (
            patch.object(lyric_page, "_MAX_PAGE_BYTES", 4),
            self.assertRaisesRegex(FetchError, "上限"),
        ):
            fetch_page("touhoudb", 0)
        self.connection.request.side_effect = ssl.SSLCertVerificationError()
        with self.assertRaises(FetchError):
            fetch_page("touhoudb", 0)
        self.https.assert_called_with("touhoudb.com", timeout=20)
