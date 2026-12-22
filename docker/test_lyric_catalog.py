"""Exercise publication and replay on isolated SQLite connections."""

import sqlite3
import unittest
from contextlib import closing
from dataclasses import replace
from pathlib import Path
from typing import Final
from unittest.mock import patch

import lyric_catalog
from lyric_catalog import archive_page, initialize_archive, publish_page, replay_missing
from lyric_page import Page, Song, Version

_MIGRATIONS: Final = Path(__file__).resolve().parents[1] / "src" / "cache" / "metadata"
_ORIGINAL: Final = Version(2**64 - 1, "ja", "original", "source A", "一")
_TRANSLATION: Final = Version(2, "en", "translation", "source B", "one")
_PAGE: Final = Page(
    3,
    (
        Song("10", (_ORIGINAL, _TRANSLATION)),
        Song("11", ()),
        Song("12", (_ORIGINAL,)),
    ),
)


class LyricCatalogTests(unittest.TestCase):
    """Exercise linked and unlinked songs with production triggers."""

    def setUp(self) -> None:
        """Use a fresh archive and migrated catalog per test."""
        self.state = self.enterContext(closing(sqlite3.connect(":memory:")))
        self.catalog = self.enterContext(closing(sqlite3.connect(":memory:")))
        self.state.execute("PRAGMA foreign_keys=ON")
        initialize_archive(self.state)
        self.catalog.executescript("""
            PRAGMA foreign_keys=ON;
            CREATE TABLE catalog_schema_migrations(version INTEGER PRIMARY KEY);
            CREATE TABLE catalog_albums(
                provider TEXT, album_id TEXT, PRIMARY KEY(provider, album_id)
            );
            CREATE TABLE catalog_tracks(
                provider TEXT, album_id TEXT, disc_number INTEGER,
                track_number INTEGER, song_id TEXT,
                PRIMARY KEY(provider, album_id, disc_number, track_number)
            );
            INSERT INTO catalog_tracks VALUES
                ('vocadb', '1', 1, 1, '10'), ('vocadb', '2', 2, 1, '10'),
                ('vocadb', '3', 1, 2, '11'), ('touhoudb', '1', 1, 1, '10');
        """)
        for migration in ("v1.sql", "v2.sql"):
            self.catalog.executescript(
                (_MIGRATIONS / migration).read_text(encoding="utf-8")
            )

    def test_archive_follows_caller_rollback_and_keeps_prior_versions(self) -> None:
        """A cursor failure rolls back both archive tables."""
        archive_page(self.state, "vocadb", _PAGE, 100)
        self.state.rollback()
        self.assertEqual(self.state.execute("SELECT song_id FROM songs").fetchall(), [])
        with self.state:
            archive_page(self.state, "vocadb", _PAGE, 100)
            archive_page(self.state, "vocadb", _PAGE, 100)
            updated = replace(_ORIGINAL, body="改")
            page = Page(1, (Song("10", (updated,)),))
            archive_page(self.state, "vocadb", page, 110)
            archive_page(self.state, "vocadb", Page(1, (Song("10", ()),)), 120)
            archive_page(self.state, "vocadb", _PAGE, 90)
        self.assertEqual(
            self.state.execute(
                "SELECT song_id, checked_at FROM songs ORDER BY song_id"
            ).fetchall(),
            [("10", 120), ("11", 100), ("12", 100)],
        )
        self.assertEqual(
            self.state.execute(
                "SELECT song_id, body FROM versions ORDER BY song_id, language"
            ).fetchall(),
            [("10", "one"), ("10", "改"), ("12", "一")],
        )

    def test_publish_fans_out_only_to_linked_tracks_and_preserves_lrc(self) -> None:
        """Count changed texts separately from checkpoints."""
        with self.catalog:
            self.catalog.execute("""
                INSERT INTO catalog_lyrics VALUES
                    ('vocadb','1',1,1,'ja','timeline','manual','[00:01]一')
            """)
        self.assertEqual(publish_page(self.catalog, "vocadb", _PAGE, 100), 4)
        self.assertEqual(publish_page(self.catalog, "vocadb", _PAGE, 100), 0)
        corrected = Page(1, (Song("10", (replace(_ORIGINAL, body="改"),)),))
        self.assertEqual(publish_page(self.catalog, "vocadb", corrected, 110), 2)
        empty = Page(1, (Song("10", ()),))
        self.assertEqual(publish_page(self.catalog, "vocadb", empty, 120), 0)
        self.assertEqual(publish_page(self.catalog, "vocadb", _PAGE, 90), 0)
        self.assertEqual(
            self.catalog.execute(
                "SELECT provider, song_id, checked_at FROM catalog_lyric_sync "
                "ORDER BY song_id"
            ).fetchall(),
            [("vocadb", "10", 120), ("vocadb", "11", 100)],
        )
        self.assertEqual(
            self.catalog.execute(
                "SELECT body FROM catalog_lyrics ORDER BY kind"
            ).fetchall(),
            [("改",), ("改",), ("[00:01]一",), ("one",), ("one",)],
        )

    def test_checkpoint_failure_rolls_back_track_lyrics(self) -> None:
        """A failed page must not leave a partial publication."""
        self.catalog.execute("""
            CREATE TRIGGER reject_sync BEFORE INSERT ON catalog_lyric_sync
            BEGIN SELECT RAISE(ABORT, 'checkpoint failed'); END
        """)
        with self.assertRaisesRegex(sqlite3.IntegrityError, "checkpoint failed"):
            publish_page(self.catalog, "vocadb", _PAGE, 100)
        self.assertEqual(
            self.catalog.execute("SELECT body FROM catalog_lyrics").fetchall(), []
        )

    def test_replay_uses_missing_checkpoints_without_replacing_newer_text(self) -> None:
        """Cover late links, newer text and unrelated providers."""
        with self.state:
            archive_page(self.state, "vocadb", _PAGE, 100)
        updated = Page(1, (Song("10", (replace(_ORIGINAL, body="改"),)),))
        publish_page(self.catalog, "vocadb", updated, 200)
        self.assertEqual(replay_missing(self.state, self.catalog), 0)
        self.assertEqual(
            self.catalog.execute(
                "SELECT song_id, checked_at FROM catalog_lyric_sync ORDER BY song_id"
            ).fetchall(),
            [("10", 200), ("11", 100)],
        )
        with self.catalog:
            self.catalog.execute("""
                INSERT INTO catalog_tracks(
                    provider, album_id, disc_number, track_number, song_id
                ) VALUES ('vocadb', '4', 1, 1, '10'), ('vocadb', '5', 1, 1, '12')
            """)
        with patch.object(lyric_catalog, "_REPLAY_BATCH", 1):
            self.assertEqual(replay_missing(self.state, self.catalog), 5)
            self.assertEqual(replay_missing(self.state, self.catalog), 0)
        self.assertEqual(
            self.catalog.execute(
                "SELECT provider, album_id, body FROM catalog_lyrics "
                "WHERE kind='original' ORDER BY album_id"
            ).fetchall(),
            [
                ("vocadb", "1", "改"),
                ("vocadb", "2", "改"),
                ("vocadb", "4", "一"),
                ("vocadb", "5", "一"),
            ],
        )
