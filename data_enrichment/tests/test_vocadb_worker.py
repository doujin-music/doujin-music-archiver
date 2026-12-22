"""Exercise the server queue with a temporary catalog and no network."""

import sqlite3
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from threading import Event
from unittest import TestCase
from unittest.mock import call, patch

from data_enrichment.download import DownloadError
from data_enrichment.tests.test_catalog import _detail
from data_enrichment.vocadb_worker import run


class WorkerTests(TestCase):
    """Check restart, catalog updates and cooldown between passes."""

    def setUp(self) -> None:
        """Keep the live catalog and downloads outside the tests."""
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        database = self.root / "data" / "cache.db"
        database.parent.mkdir()
        self.db = self.enterContext(
            closing(sqlite3.connect(database, isolation_level=None))
        )
        self.db.executescript("""
            CREATE TABLE catalog_albums(provider TEXT, album_id TEXT);
            INSERT INTO catalog_albums VALUES
                ('vocadb','10'), ('vocadb','2'), ('touhoudb','1');
        """)
        self.stop = Event()
        self.fetch = self.enterContext(
            patch("data_enrichment.collect.AlbumClient.fetch")
        )
        self.wait = self.enterContext(patch.object(self.stop, "wait"))

    def test_workers_keep_matching_album_ids_in_separate_caches(self) -> None:
        """Fetch only the selected provider and report its own progress."""
        self.db.execute("INSERT INTO catalog_albums VALUES ('utaitedb','1')")
        self.fetch.side_effect = lambda key: _detail(key, "Alice")
        self.wait.side_effect = lambda seconds: self.stop.set()
        cache = self.root / "data" / "enrichment" / "cache"
        for provider in ("touhoudb", "utaitedb"):
            self.stop.clear()
            self.fetch.reset_mock()
            with self.assertLogs("data_enrichment.vocadb_worker", level="INFO") as logs:
                run(self.root, self.stop, provider=provider)
            self.fetch.assert_called_once_with("1")
            self.assertIn(f"{provider} 已缓存 1/1", logs.output[-1])
            self.assertTrue((cache / provider / "1" / "1.json.gz").is_file())
        self.assertFalse((cache / "vocadb").exists())

    def test_snapshot_refreshes_without_catalog_and_reuses_cache(self) -> None:
        """Reload provider IDs each pass with only a cache mount."""
        root = self.root / "worker"
        snapshot = self.root / "touhoudb.json"
        snapshot.write_text('["2", "10"]', encoding="utf-8")
        self.fetch.side_effect = lambda key: _detail(key, "Alice")

        def refresh_then_stop(seconds: float) -> None:
            if self.wait.call_count == 1:
                snapshot.write_text('["2", "10", "11"]', encoding="utf-8")
            else:
                self.stop.set()

        self.wait.side_effect = refresh_then_stop
        with patch("data_enrichment.vocadb_worker.read_catalog") as read_catalog:
            run(root, self.stop, provider="touhoudb", ids_dir=self.root)
            read_catalog.assert_not_called()
        self.assertEqual(self.fetch.call_args_list, [call("2"), call("10"), call("11")])
        self.assertFalse((root / "data" / "cache.db").exists())

    def test_invalid_snapshot_never_falls_back_to_available_database(self) -> None:
        """Fail before any requests for missing or malformed snapshots."""
        self.wait.side_effect = lambda seconds: self.stop.set()
        with self.assertRaises(FileNotFoundError):
            run(self.root, self.stop, ids_dir=self.root)
        snapshot = self.root / "vocadb.json"
        snapshot.write_text("{}", encoding="utf-8")
        with self.assertRaisesRegex(TypeError, "vocadb.json"):
            run(self.root, self.stop, ids_dir=self.root)
        for content in (
            "{",
            "[1]",
            '["0"]',
            '["01"]',
            '["２"]',
            '["1", "1"]',
            '["10", "2"]',
        ):
            with self.subTest(content=content):
                snapshot.write_text(content, encoding="utf-8")
                with self.assertRaisesRegex(ValueError, "vocadb.json"):
                    run(self.root, self.stop, ids_dir=self.root)
        self.fetch.assert_not_called()

    def test_snapshot_path_must_remain_in_the_supplied_directory(self) -> None:
        """Reject provider links to files outside the snapshot mount."""
        snapshots = self.root / "snapshots"
        snapshots.mkdir()
        target = self.root / "other.json"
        target.write_text("[]", encoding="utf-8")
        (snapshots / "vocadb.json").symlink_to(target)
        self.wait.side_effect = lambda seconds: self.stop.set()
        with self.assertRaisesRegex(ValueError, "超出目录"):
            run(self.root, self.stop, ids_dir=snapshots)
        self.fetch.assert_not_called()

    def test_restart_reuses_cache_and_next_scan_detects_new_ids(self) -> None:
        """Do not export the entire catalog or write a new database."""
        self.fetch.side_effect = lambda key: _detail(key, "Alice")
        self.wait.side_effect = lambda seconds: self.stop.set()
        run(self.root, self.stop)
        self.assertEqual(self.fetch.call_args_list, [call("2"), call("10")])
        self.assertEqual(self.wait.call_args_list, [call(21600)])
        self.stop.clear()
        self.fetch.reset_mock()

        def add_album_then_stop(seconds: float) -> None:
            if self.wait.call_count >= 3:
                self.stop.set()
            else:
                self.db.execute("INSERT INTO catalog_albums VALUES ('vocadb','11')")

        self.wait.side_effect = add_album_then_stop
        run(self.root, self.stop)
        self.fetch.assert_called_once_with("11")
        self.assertFalse((self.root / "data" / "enrichment" / "runs").exists())

    def test_paused_site_honours_retry_after_and_rotates_missing_ids(self) -> None:
        """Wait out rate limits and continue past the interrupted ID."""
        self.fetch.side_effect = [
            DownloadError("HTTP 429", stop_provider=True, retry_after=3600),
            DownloadError("HTTP 403", stop_provider=True),
            _detail("2", "Alice"),
            _detail("10", "Alice"),
        ]

        def stop_after_third_wait(seconds: float) -> None:
            if self.wait.call_count >= 3:
                self.stop.set()

        self.wait.side_effect = stop_after_third_wait
        with self.assertLogs(level="WARNING"):
            run(self.root, self.stop)
        self.assertEqual(
            self.wait.call_args_list, [call(3600), call(1800), call(21600)]
        )
        self.assertEqual(
            self.fetch.call_args_list, [call("2"), call("10"), call("2"), call("10")]
        )
