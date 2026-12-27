"""Replay catalog imports and network failures against a private sidecar."""

import sqlite3
import unittest
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

import bio_worker as worker
from bio_http import Biography, FetchError


class WorkerTests(unittest.TestCase):
    """Verify durable queue state without touching an actual catalog."""

    def setUp(self) -> None:
        self.data = Path(self.enterContext(TemporaryDirectory())).resolve()
        with closing(sqlite3.connect(self.data / "cache.db")) as db, db:
            db.executescript("""
                CREATE TABLE catalog_artists(
                    provider TEXT, artist_id TEXT, description TEXT,
                    PRIMARY KEY(provider,artist_id));
                CREATE TABLE catalog_album_credits(provider TEXT,artist_id TEXT);
                CREATE TABLE catalog_track_credits(provider TEXT,artist_id TEXT);
                INSERT INTO catalog_artists VALUES
                    ('vocadb','1',NULL),('vocadb','2',' '),('vocadb','3','existing'),
                    ('vocadb','4',NULL),('bangumi','1',NULL),
                    ('musicbrainz','a','short disambiguation');
                INSERT INTO catalog_track_credits VALUES
                    ('vocadb','1'),('vocadb','2'),('vocadb','3'),('musicbrainz','a');
                INSERT INTO catalog_album_credits VALUES ('vocadb','2'),('bangumi','1');
            """)
        self.now = 1_800_000_000
        self.enterContext(patch("bio_worker.time", side_effect=lambda: self.now))
        self.fetch = self.enterContext(patch("bio_worker.fetch_native"))
        self.db = self.enterContext(closing(worker.open_state(self.data)))

    def test_restart_prioritizes_credited_gaps_and_preserves_text(self) -> None:
        """Avoid a second fetch after restart or an empty refresh erasing text."""
        self.fetch.return_value = Biography("简介", "https://vocadb.net/Ar/2")
        worker.collect(self.db, "vocadb")
        self.fetch.assert_called_once_with("vocadb", "2")
        with self.assertRaisesRegex(sqlite3.OperationalError, "readonly"):
            self.db.execute("UPDATE catalog.catalog_artists SET description='bad'")
        self.db.rollback()
        self.db.close()
        with closing(worker.open_state(self.data)) as db:
            worker.collect(db, "vocadb")
            self.fetch.assert_called_once()
            self.now += 120
            self.fetch.return_value = None
            worker.collect(db, "vocadb")
            self.fetch.assert_called_with("vocadb", "1")
            self.assertEqual(db.execute("SELECT count(*) FROM queue").fetchone(), (2,))
            self.now += 100 * 86400
            worker.collect(db, "vocadb")
            self.now += 120
            worker.collect(db, "vocadb")
            self.assertEqual(self.fetch.call_count, 4)
            self.assertEqual(
                db.execute(
                    "SELECT provider,artist_id,body FROM biographies"
                ).fetchall(),
                [("vocadb", "2", "简介")],
            )

    def test_cooldown_is_durable_and_isolated(self) -> None:
        """An unavailable site must not block another site's same numeric ID."""
        self.fetch.side_effect = FetchError("限流", 429, 7200)
        with self.assertLogs("bio_worker", level="WARNING"):
            worker.collect(self.db, "vocadb")
        self.now += 7100
        self.fetch.side_effect = None
        self.fetch.return_value = None
        worker.collect(self.db, "vocadb")
        worker.collect(self.db, "bangumi")
        self.assertEqual(self.fetch.call_count, 2)
        self.fetch.assert_called_with("bangumi", "1")
        self.now += 100
        worker.collect(self.db, "vocadb")
        self.fetch.assert_called_with("vocadb", "2")

    def test_wiki_uses_identity_and_commits_with_its_checkpoint(self) -> None:
        """A failed archive write must leave the batch eligible to retry."""
        bio = Biography(
            "维基导语", "https://zh.wikipedia.org/w/index.php?oldid=1", "zh"
        )
        with patch("bio_worker.fetch_musicbrainz", return_value={"a": bio}) as fetch:
            self.db.execute("""CREATE TRIGGER fail BEFORE INSERT ON biographies
                BEGIN SELECT RAISE(ABORT,'interrupted'); END""")
            with self.assertRaises(sqlite3.IntegrityError):
                worker.collect(self.db, "musicbrainz")
            self.assertIsNone(
                self.db.execute("SELECT checked_at FROM queue").fetchone()[0]
            )
            self.db.execute("DROP TRIGGER fail")
            self.now += 120
            worker.collect(self.db, "musicbrainz")
            fetch.assert_called_with(["a"])
        self.assertEqual(
            self.db.execute(
                "SELECT body,source_url,language FROM biographies"
            ).fetchone(),
            (bio.text, bio.url, bio.language),
        )
