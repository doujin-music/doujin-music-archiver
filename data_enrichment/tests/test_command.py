"""Test the CLI with a local catalog and fake downloads."""

import gzip
import io
import json
import sqlite3
from contextlib import closing, redirect_stderr
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

from data_enrichment.__main__ import main
from data_enrichment.download import DownloadError
from data_enrichment.tests.test_catalog import _detail


class CommandTests(TestCase):
    """Verify export and explicit database updates."""

    def setUp(self) -> None:
        """Build two catalogs sharing the same numeric IDs."""
        self.base = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.db = self.base / "cache.db"
        self.output = self.base / "enrichment"
        self.options = ["--db", str(self.db), "--output", str(self.output)]
        with closing(sqlite3.connect(self.db)) as db:
            db.executescript("""
                CREATE TABLE catalog_albums(
                    provider TEXT, album_id TEXT, title TEXT, circle TEXT, album_artist TEXT
                );
                CREATE TABLE catalog_tracks(
                    provider TEXT, album_id TEXT, disc_number INTEGER, track_number INTEGER,
                    title TEXT, song_id TEXT, artist TEXT, duration_seconds INTEGER
                );
                INSERT INTO catalog_albums VALUES
                    ('vocadb','1','Album 1',NULL,NULL),
                    ('touhoudb','1','Album 1',NULL,NULL);
                INSERT INTO catalog_tracks VALUES
                    ('vocadb','1',1,1,'Recording','99',NULL,NULL),
                    ('touhoudb','1',1,1,'Recording','99',NULL,NULL);
            """)
        self.fetch = self.enterContext(
            patch("data_enrichment.collect.AlbumClient.fetch")
        )

    def _read_track(self, path: Path) -> tuple[str | None, int | None]:
        with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
            artist, duration = db.execute(
                "SELECT artist,duration_seconds FROM catalog_tracks WHERE provider='vocadb'"
            ).fetchone()
            return artist, duration

    def test_status_preview_then_offline_application_and_idempotency(self) -> None:
        """Preview offline and create one backup on application."""
        archive = self.base / "metadata-20261216-171807" / "sources"
        archive.mkdir(parents=True)
        with gzip.open(archive / "vocadb.jsonl.gz", "wt", encoding="utf-8") as stream:
            stream.write(json.dumps(_detail("1", "Alice")) + "\n")
        self.assertEqual(main([*self.options, "--status"]), 0)
        self.assertFalse(self.output.exists())
        self.assertEqual(main([*self.options, "--offline"]), 0)
        self.assertEqual(self._read_track(self.db), (None, None))
        self.assertEqual(list(self.output.rglob("cache-before.db")), [])
        for _ in range(2):
            self.assertEqual(main([*self.options, "--offline", "--apply"]), 0)
        self.fetch.assert_not_called()
        self.assertEqual(self._read_track(self.db), ("Alice", 214))
        [backup] = self.output.rglob("cache-before.db")
        self.assertEqual(self._read_track(backup), (None, None))
        self.assertEqual(len(list(self.output.rglob("summary.json"))), 3)

    def test_one_site_failure_preserves_other_cache_and_reports_partial_run(
        self,
    ) -> None:
        """Keep other sites' results when one fails."""
        with closing(sqlite3.connect(self.db)) as db, db:
            db.execute(
                "UPDATE catalog_albums SET album_id='2', title='Album 2' WHERE provider='touhoudb'"
            )
            db.execute(
                "UPDATE catalog_tracks SET album_id='2' WHERE provider='touhoudb'"
            )

        def fetch_album(album_id: str) -> dict[str, object]:
            if album_id == "2":
                raise DownloadError("HTTP 429", stop_provider=True)
            return _detail(album_id, "Alice")

        self.fetch.side_effect = fetch_album
        with self.assertLogs(level="WARNING"):
            code = main([*self.options, "--limit", "1"])
        self.assertEqual(code, 1)
        [summary] = self.output.rglob("summary.json")
        report = json.loads(summary.read_text(encoding="utf-8"))
        self.assertEqual(report["downloads"]["touhoudb"]["errors"], {"2": "HTTP 429"})
        self.assertEqual(report["downloads"]["vocadb"]["fetched"], 1)
        self.assertEqual(report["proposed_rows"], 1)
        self.assertTrue(list((self.output / "cache" / "vocadb").rglob("1.json.gz")))
        self.assertEqual(self._read_track(self.db), (None, None))

    def test_status_cannot_be_combined_with_writes_or_bad_limits(self) -> None:
        """Reject conflicting options before any requests."""
        for extra in (
            ["--status", "--apply"],
            ["--limit", "0"],
            ["--delay", "nan"],
            ["--offline", "--limit", "2"],
        ):
            with (
                self.subTest(extra=extra),
                redirect_stderr(io.StringIO()),
                self.assertRaises(SystemExit) as result,
            ):
                main([*self.options, *extra])
            self.assertEqual(result.exception.code, 2)
        self.fetch.assert_not_called()
        self.assertFalse(self.output.exists())
