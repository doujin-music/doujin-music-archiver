"""Check MusicBrainz entity staging against small compressed dumps."""

import gzip
import json
import sqlite3
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

from data_enrichment.musicbrainz.entities import stage_entities


class StageEntitiesTests(TestCase):
    """Check stage contents, relationship keys and import failures."""

    def setUp(self) -> None:
        self.source = Path(self.enterContext(TemporaryDirectory()))
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        self.db.executescript(
            """
            CREATE TABLE artist(id TEXT PRIMARY KEY, name TEXT NOT NULL, kind, comment);
            CREATE TABLE rg(id TEXT PRIMARY KEY, title TEXT NOT NULL,
                            kind, secondary, first_date);
            CREATE TABLE work(id TEXT PRIMARY KEY, title TEXT NOT NULL, languages, kind);
            CREATE TABLE performance(recording, work, PRIMARY KEY(recording, work));
            CREATE TABLE writer(work, artist, role, name, PRIMARY KEY(work, artist, role));
            """
        )
        self.counts: dict[str, int] = {}
        for kind in ("artist", "release-group", "work"):
            self._write(kind)

    def _write(self, kind: str, *rows: object) -> None:
        self.counts[kind] = len(rows)
        with gzip.open(self.source / f"{kind}.jsonl.gz", "wt", encoding="utf-8") as out:
            for row in rows:
                out.write(json.dumps(row, ensure_ascii=False) + "\n")

    def test_preserves_titles_languages_and_distinct_credits(self) -> None:
        """Keep a recording's multiple works and one author's roles."""
        artist = {"id": "a", "name": "作家", "type": "Person", "disambiguation": "JP"}
        self._write("artist", artist)
        self._write(
            "release-group",
            {
                "id": "rg",
                "title": "Étoiles",
                "primary-type": "Album",
                "secondary-types": ["Live", "Compilation"],
                "first-release-date": "1999",
            },
        )
        performance = {"type": "performance", "recording": {"id": "r"}}
        composer = {"type": "composer", "artist": artist}
        self._write(
            "work",
            {
                "id": "w",
                "title": "별",
                "type": "Song",
                "language": "mul",
                "languages": ["kor", "jpn"],
                "relations": [
                    performance,
                    performance,
                    composer,
                    composer,
                    {"type": "lyricist", "artist": artist},
                    {"type": "publisher", "label": {"id": "p"}},
                    {"type": "other", "recording": {"id": "ignored"}},
                ],
            },
            {
                "id": "w2",
                "title": "Stars",
                "language": "eng",
                "relations": [performance],
            },
        )
        stage_entities(self.db, self.source, self.counts)
        self.assertEqual(
            self.db.execute("SELECT id, name, kind, comment FROM artist").fetchone(),
            ("a", "作家", "Person", "JP"),
        )
        self.assertEqual(
            self.db.execute(
                "SELECT id, title, kind, secondary, first_date FROM rg"
            ).fetchone(),
            ("rg", "Étoiles", "Album", "Live, Compilation", "1999"),
        )
        self.assertEqual(
            self.db.execute(
                "SELECT title, languages, kind FROM work ORDER BY id"
            ).fetchall(),
            [("별", "kor, jpn", "Song"), ("Stars", "eng", None)],
        )
        self.assertEqual(
            self.db.execute(
                "SELECT recording, work FROM performance ORDER BY work"
            ).fetchall(),
            [("r", "w"), ("r", "w2")],
        )
        self.assertEqual(
            self.db.execute(
                "SELECT artist, role, name FROM writer ORDER BY role"
            ).fetchall(),
            [("a", "composer", "作家"), ("a", "lyricist", "作家")],
        )

    def test_duplicate_id_rejects_entity(self) -> None:
        """A repeated entity must fail even if both titles match."""
        row = {"id": "w", "title": "同名"}
        self._write("work", row, row)
        with self.assertRaises(sqlite3.IntegrityError):
            stage_entities(self.db, self.source, self.counts)
        self.assertEqual(self.db.execute("SELECT COUNT(*) FROM work").fetchone(), (0,))

    def test_count_mismatch_rolls_back_work_and_relationships(self) -> None:
        """An incomplete file cannot publish dangling relationships."""
        relation = {"type": "performance", "recording": {"id": "r"}}
        self._write("work", {"id": "w", "title": "Stars", "relations": [relation]})
        self.counts["work"] += 1
        with self.assertRaisesRegex(ValueError, "work.jsonl.gz.*2.*1"):
            stage_entities(self.db, self.source, self.counts)
        self.assertIsNone(self.db.execute("SELECT id FROM work").fetchone())
        self.assertIsNone(self.db.execute("SELECT work FROM performance").fetchone())

    def test_invalid_credit_reports_filename_and_line(self) -> None:
        """Reject an unidentifiable author instead of inventing one."""
        self._write(
            "work",
            {"id": "w", "title": "一"},
            {"id": "x", "title": "二", "relations": [{"type": "composer"}]},
        )
        with self.assertRaisesRegex(ValueError, "work.jsonl.gz:2.*artist"):
            stage_entities(self.db, self.source, self.counts)
