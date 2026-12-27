"""Offline tests of exact MusicBrainz to Wikipedia identity matching."""

import unittest
from unittest.mock import patch
from urllib.parse import parse_qs, urlsplit

from bio_http import Biography, FetchError
from bio_wiki import fetch_musicbrainz


def _link(mbid: str, qid: str, language: str) -> dict[str, object]:
    row: dict[str, object] = {
        "id": {"value": mbid},
        "item": {"value": f"http://www.wikidata.org/entity/{qid}"},
    }
    if language:
        row["site"] = {"value": f"https://{language}.wikipedia.org/"}
        row["title"] = {"value": f"春 {qid}"}
    return row


def _page(qid: str) -> dict[str, object]:
    return {
        "title": f"春 {qid}",
        "pageprops": {"wikibase_item": qid},
        "ns": 0,
        "lastrevid": 42,
        "extract": " 歌手。\n",
    }


class WikiTests(unittest.TestCase):
    """Verify identity, priority, batch boundaries and errors."""

    def setUp(self) -> None:
        """Use a full batch with no outbound requests or real delays."""
        self.get = self.enterContext(patch("bio_wiki.get_json"))
        self.enterContext(patch("bio_wiki.sleep"))
        self.ids = [f"00000000-0000-0000-0000-{n:012d}" for n in range(20)]

    def test_queries_only_unresolved_items_in_language_order(self) -> None:
        """Request each language once, skip ambiguous and unlinked IDs."""
        first, second, third, fourth, fifth = self.ids[:5]
        links = [
            _link(mbid, qid, language)
            for mbid, qid in [(first, "Q1"), (second, "Q2"), (third, "Q3")]
            for language in ("zh", "ja", "en")
        ]
        links.extend([_link(fourth, "Q4", "zh"), _link(fourth, "Q5", "")])
        disambiguation = {"wikibase_item": "Q2", "disambiguation": ""}
        self.get.side_effect = [
            {"results": {"bindings": links}},
            {
                "query": {
                    "pages": [
                        _page("Q1"),
                        {**_page("Q2"), "pageprops": disambiguation},
                        {**_page("Q3"), "pageprops": {"wikibase_item": "Q9"}},
                    ]
                }
            },
            {"query": {"pages": [_page("Q2"), {**_page("Q3"), "extract": " "}]}},
            {"query": {"pages": [_page("Q3")]}},
        ]
        result = fetch_musicbrainz(self.ids)
        self.assertEqual(set(result), set(self.ids))
        for mbid, lang in [(first, "zh"), (second, "ja"), (third, "en")]:
            url = f"https://{lang}.wikipedia.org/w/index.php?oldid=42"
            self.assertEqual(result[mbid], Biography("歌手。", url, lang))
        self.assertIsNone(result[fourth])
        self.assertIsNone(result[fifth])
        queries = [urlsplit(call.args[0]) for call in self.get.call_args_list]
        self.assertEqual(len(queries), 4)
        self.assertIn("wdt:P434", parse_qs(queries[0].query)["query"][0])
        self.assertEqual(parse_qs(queries[-1].query)["titles"], ["春 Q3"])

    def test_no_item_or_sitelink_means_no_request_by_name(self) -> None:
        """Do not use free-text matching for unresolved items."""
        self.get.return_value = {
            "results": {"bindings": [_link(self.ids[0], "Q1", "")]}
        }
        self.assertEqual(fetch_musicbrainz(self.ids), dict.fromkeys(self.ids))
        self.get.assert_called_once()

    def test_partial_response_or_error_does_not_mark_a_batch_missing(self) -> None:
        """A failed lookup remains retryable."""
        links = [_link(self.ids[0], "Q1", "zh")]
        responses: tuple[dict[str, object] | FetchError, ...] = (
            {"error": {"code": "maxlag"}},
            {"query": {"pages": [{"broken": True}]}},
            {"query": {"pages": [{**_page("Q1"), "extract": "\ud800"}]}},
            {"query": {"pages": [{**_page("Q1"), "extract": "\0"}]}},
            {"query": {"pages": []}},
            {"query": {"pages": []}, "continue": {"excontinue": 10}},
            FetchError("rate limited", 429, 300),
        )
        for response in responses:
            with self.subTest(response=response):
                self.get.side_effect = [{"results": {"bindings": links}}, response]
                with self.assertRaises(FetchError):
                    fetch_musicbrainz(self.ids)

    def test_rejects_malformed_and_oversized_queries_before_network(self) -> None:
        """Reject arbitrary strings before constructing a SPARQL literal."""
        self.assertEqual(fetch_musicbrainz([]), {})
        for batch in [['bad" }'], self.ids + [self.ids[0]]]:
            with self.assertRaises(ValueError):
                fetch_musicbrainz(batch)
        self.get.assert_not_called()
