"""Exercise resumption with real gzip files and a fake site."""

import gzip
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Event
from unittest import TestCase
from unittest.mock import call, patch

from data_enrichment.collect import Progress, Source, collect
from data_enrichment.download import DownloadError


def _album(album_id: str) -> dict[str, object]:
    return {
        "id": int(album_id),
        "name": f"Album {album_id}",
        "version": 1,
        "tracks": [],
        "artists": [],
    }


class CollectTests(TestCase):
    """Only valid, completely saved albums should count as ready."""

    def setUp(self) -> None:
        """Isolate both the local detail cache and the trial exports."""
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.source = Source(
            "vocadb", ("1", "2", "3", "4"), self.root / "cache.db", self.root / "cache"
        )
        self.stop = Event()
        self.client = self.enterContext(patch("data_enrichment.collect.AlbumClient"))
        self.fetch = self.client.return_value.__enter__.return_value.fetch
        self.fetch.side_effect = _album

    def _collect(self, limit: int | None = None, *, status: bool = False) -> Progress:
        return collect(self.source, 1, limit, self.stop, status=status)

    def test_resume_after_interruption_skips_completed_albums(self) -> None:
        """Keep the first response across interruption."""
        self.fetch.side_effect = [_album("1"), InterruptedError()]
        with self.assertRaises(InterruptedError):
            self._collect()
        self.fetch.reset_mock()
        self.fetch.side_effect = _album
        result = self._collect(2)
        self.assertEqual(self.fetch.call_args_list, [call("2"), call("3")])
        self.assertEqual(result.ready, {"1", "2", "3"})
        self.assertEqual((result.total, result.cached, result.fetched), (4, 1, 2))
        self.assertEqual(self.source.load("1").title, "Album 1")
        self.assertEqual(list(self.root.rglob("*.part")), [])

    def test_status_and_offline_use_only_relevant_trial_albums(self) -> None:
        """Check the seed without writing or starting a client."""
        seed = self.root / "metadata-20261216-171807" / "sources"
        seed.mkdir(parents=True)
        with gzip.open(seed / "vocadb.jsonl.gz", "wt", encoding="utf-8") as stream:
            for album_id in ("1", "9"):
                stream.write(json.dumps(_album(album_id)) + "\n")
        self.assertEqual(self._collect(status=True).ready, {"1"})
        self.assertFalse(self.source.cache.exists())
        self.assertEqual(self._collect(0).cached, 1)
        self.assertEqual(self.source.load("1").title, "Album 1")
        self.assertFalse(self.source.path("9").exists())
        self.client.assert_not_called()

    def test_rechecks_gzip_and_album_id_before_skipping_cached_details(self) -> None:
        """Corrupt and mismatched files are fetched again."""
        self.source.save("1", _album("1"))
        for album_id, content in [
            ("2", b"not gzip"),
            ("3", gzip.compress(json.dumps(_album("1")).encode())),
        ]:
            target = self.source.path(album_id)
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(content)
        with self.assertLogs("data_enrichment.collect", level="WARNING"):
            result = self._collect(2)
        self.assertEqual(result.ready, {"1", "2", "3"})
        self.assertEqual(self.fetch.call_args_list, [call("2"), call("3")])
        self.assertEqual(self.source.load("3").title, "Album 3")

    def test_missing_album_is_skipped_but_throttling_stops_the_site(self) -> None:
        """Record both a missing album and a later throttle."""
        self.fetch.side_effect = [
            DownloadError("HTTP 404", unavailable=True),
            _album("2"),
            DownloadError("HTTP 429", stop_provider=True),
        ]
        with self.assertLogs("data_enrichment.collect", level="WARNING"):
            result = self._collect()
        self.assertEqual(result.unavailable, {"1": "HTTP 404"})
        self.assertEqual(result.errors, {"3": "HTTP 429"})
        self.assertEqual(result.ready, {"2"})
        self.assertEqual(self.fetch.call_count, 3)

    def test_consecutive_failures_leave_incomplete_responses_pending(self) -> None:
        """Only checkpoint valid responses."""
        self.fetch.side_effect = [
            {"id": 1},
            DownloadError("HTTP 503"),
            DownloadError("HTTP 503"),
        ]
        with self.assertLogs("data_enrichment.collect", level="ERROR"):
            result = self._collect()
        self.assertEqual(set(result.errors), {"1", "2", "3"})
        self.assertFalse(result.ready)
        self.assertFalse(self.source.path("1").exists())
        self.fetch.side_effect = _album
        self.assertEqual(self._collect(1).ready, {"1"})

    def test_limited_runs_move_past_a_disappeared_album(self) -> None:
        """A removed album must not consume every one-album batch."""
        self.fetch.side_effect = [DownloadError("HTTP 404", unavailable=True)]
        with self.assertLogs("data_enrichment.collect", level="WARNING"):
            self._collect(1)
        self.fetch.side_effect = _album
        self.assertEqual(self._collect(1).ready, {"2"})
        self.assertEqual(self._collect().ready, {"1", "2", "3", "4"})

    def test_rejects_cache_paths_outside_the_root(self) -> None:
        """Do not write through a provider directory symlink."""
        self.source.cache.mkdir()
        (self.source.cache / self.source.provider).symlink_to(
            self.root, target_is_directory=True
        )
        with self.assertRaises(ValueError):
            self.source.save("1", _album("1"))
        with self.assertRaises(ValueError):
            self.source.path("../bad")
