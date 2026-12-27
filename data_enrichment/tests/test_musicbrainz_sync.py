"""Exercise archive-to-catalog checkpoints with synthetic, offline changes."""

import json
import sqlite3
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

from data_enrichment.musicbrainz.match import load_existing
from data_enrichment.musicbrainz.sync import apply_packets, cursor
from data_enrichment.tests.test_musicbrainz_archive import _ID, _archive
from data_enrichment.tests.test_musicbrainz_merge import _CATALOG


class SyncTests(TestCase):
    """Check that a cursor and its catalog changes share a transaction."""

    def setUp(self) -> None:
        self.db = self.enterContext(closing(sqlite3.connect(":memory:")))
        self.cache = Path(self.enterContext(TemporaryDirectory()))
        schema = Path(__file__).resolve().parents[1] / "musicbrainz" / "v1.sql"
        self.db.executescript(_CATALOG + schema.read_text(encoding="utf-8"))
        self.db.executescript("""
            INSERT INTO mb_import VALUES ('baseline',100,0,1);
            CREATE TABLE catalog_lyrics(provider,album_id);
            CREATE TABLE catalog_purchase_links(release_id);
        """)

    def _write(self, number: int, title: str) -> None:
        folder = self.cache / str(number)
        folder.mkdir()
        item = {
            "id": _ID,
            "title": title,
            "country": "JP",
            "release-group": {"id": "group", "title": title},
            "artist-credit": [{"artist": {"id": "artist", "name": "Aya"}}],
            "media": [
                {
                    "format": "CD",
                    "tracks": [
                        {"id": "track", "title": "歌", "recording": {"id": "rec"}}
                    ],
                }
            ],
        }
        (folder / "release.tar.xz").write_bytes(
            _archive(
                ("REPLICATION_SEQUENCE", str(number).encode()),
                ("SCHEMA_SEQUENCE", b"31"),
                ("JSON_DUMPS_SCHEMA_NUMBER", b"1"),
                ("mbdump/release", json.dumps(item).encode()),
            )
        )

    def _run(self, numbers: range) -> None:
        gaps = frozenset(
            (number, kind)
            for number in numbers
            for kind in ("artist", "release-group", "work")
        )
        apply_packets(self.db, self.cache, numbers, gaps, load_existing(self.db))

    def test_last_revision_wins_and_restart_uses_committed_sequence(self) -> None:
        self._write(101, "Earlier")
        self._write(102, "Corrected")
        self._run(range(101, 103))
        self.assertEqual(cursor(self.db), 102)
        self.assertEqual(
            self.db.execute("SELECT title FROM catalog_albums").fetchall(),
            [("Corrected",)],
        )
        self._write(103, "Corrected")
        self._run(range(103, 104))
        self.assertEqual(
            self.db.execute(
                "SELECT written FROM mb_delta ORDER BY sequence"
            ).fetchall(),
            [(1,), (0,)],
        )
        self.assertFalse(self.db.execute("PRAGMA foreign_key_check").fetchall())

    def test_cannot_jump_a_packet(self) -> None:
        self._write(102, "new")
        with self.assertRaisesRegex(ValueError, "拒绝跳至"):
            self._run(range(102, 103))
        self.assertEqual(cursor(self.db), 100)

    def test_last_statement_failure_rolls_back_data_and_checkpoint(self) -> None:
        self._write(101, "first")
        self._run(range(101, 102))
        self.db.executescript("""
            CREATE TRIGGER stop_delta BEFORE INSERT ON mb_delta
            BEGIN SELECT RAISE(ABORT,'simulate failed checkpoint'); END;""")
        self._write(102, "bad")
        with self.assertRaisesRegex(sqlite3.IntegrityError, "checkpoint"):
            self._run(range(102, 103))
        self.assertEqual(cursor(self.db), 101)
        self.assertEqual(
            self.db.execute("SELECT title FROM mb_release").fetchall(), [("first",)]
        )
        self.assertEqual(
            self.db.execute("SELECT title FROM catalog_albums").fetchall(), [("first",)]
        )
