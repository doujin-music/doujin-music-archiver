"""Offline boundary tests for biography requests."""

import os
import unittest
from email.message import Message
from unittest.mock import patch

from bio_http import FetchError, get_json


class BioHttpTests(unittest.TestCase):
    """Only contact configured upstreams and respect site cooldowns."""

    def test_external_link_never_connects(self) -> None:
        """Neither upstream data nor redirects can select a new origin."""
        with patch("bio_http.http.client.HTTPSConnection") as client:
            for url in (
                "http://vocadb.net/api/artists/1",
                "https://vocadb.net@127.0.0.1/",
                "https://vocadb.net:1234/",
            ):
                with self.assertRaises(ValueError):
                    get_json(url)
            client.assert_not_called()

    def test_proxy_limit_and_json_shape(self) -> None:
        """Keep the TLS origin and reject malformed responses."""
        url = "https://query.wikidata.org/sparql?format=json"
        with (
            patch.dict(os.environ, CATALOG_PROXY="127.0.0.1:7891"),
            patch("bio_http.http.client.HTTPSConnection") as client,
        ):
            conn = client.return_value
            response = conn.getresponse.return_value.__enter__.return_value
            response.status = 429
            response.getheader.return_value = "7200"
            with self.assertRaises(FetchError) as failure:
                get_json(url)
            self.assertEqual(failure.exception.retry_after, 7200)
            self.assertEqual(client.call_args.args[0], "127.0.0.1:7891")
            conn.set_tunnel.assert_called_with("query.wikidata.org", 443)
            response.status = 200
            response.headers = Message()
            response.headers["Content-Type"] = "application/sparql-results+json"
            response.read.return_value = b"[]"
            with self.assertRaises(FetchError):
                get_json(url)
            response.read.return_value = b'{"results": {}}'
            self.assertEqual(get_json(url), {"results": {}})
