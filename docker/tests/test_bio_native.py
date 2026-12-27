"""Offline checks for profile identity and native biography extraction."""

import unittest
from unittest.mock import patch

from bio_http import Biography, FetchError
from bio_native import fetch_native


class NativeBiographyTests(unittest.TestCase):
    """Exercise each source without following external links."""

    def test_native_fields_and_source_pages(self) -> None:
        """Preserve raw text and record a stable page for each provider."""
        body = "  音楽家\r\nVocalist\n"
        for provider, host in (
            ("vocadb", "vocadb.net"),
            ("touhoudb", "touhoudb.com"),
            ("utaitedb", "utaitedb.net"),
        ):
            result = {
                "id": 42,
                "description": body,
                "webLinks": [{"url": "https://example.org/"}],
            }
            with (
                self.subTest(provider=provider),
                patch("bio_native.get_json", return_value=result) as request,
            ):
                self.assertEqual(
                    fetch_native(provider, "42"),
                    Biography(body, f"https://{host}/Ar/42"),
                )
                request.assert_called_once_with(
                    f"https://{host}/api/artists/42?fields=Description,WebLinks"
                )
        with patch(
            "bio_native.get_json", return_value={"id": 42, "summary": body}
        ) as request:
            self.assertEqual(
                fetch_native("bangumi", "42"),
                Biography(body, "https://bgm.tv/person/42"),
            )
            request.assert_called_once_with("https://api.bgm.tv/v0/persons/42")

    def test_empty_and_retired_profiles_do_not_supply_biographies(self) -> None:
        """Old entries may retain descriptions after deletion or a merge."""
        for fields in (
            {"description": " \r\n"},
            {"description": None},
            {"deleted": True, "description": "obsolete"},
            {"mergedTo": 9, "description": "redirected"},
        ):
            with patch("bio_native.get_json", return_value={"id": 1, **fields}):
                self.assertIsNone(fetch_native("vocadb", "1"))

    def test_invalid_identity_or_body_fails_without_attributing_content(self) -> None:
        """Malformed data must not be mistaken for a successful lookup."""
        for fields in (
            {"id": True},
            {"id": 2},
            {"id": "1"},
            {"deleted": "false"},
            {"mergedTo": True},
            {"description": 23},
            {"description": "\ud800"},
            {"description": "a\x00b"},
        ):
            result = {"id": 1, "description": "one", **fields}
            with (
                self.subTest(fields=fields),
                patch("bio_native.get_json", return_value=result),
                self.assertRaises(FetchError),
            ):
                fetch_native("touhoudb", "1")

    def test_invalid_requests_never_leave_the_worker(self) -> None:
        """Reject unknown providers and invalid URL components before I/O."""
        with patch("bio_native.get_json") as request:
            for provider, artist_id in (
                ("other", "1"),
                ("vocadb", "0"),
                ("bangumi", "1?fields=bad"),
            ):
                with self.assertRaises(FetchError):
                    fetch_native(provider, artist_id)
            request.assert_not_called()
