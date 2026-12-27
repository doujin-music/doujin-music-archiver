"""Exercise read-only release previews on two independent snapshots."""

import json
import sqlite3
import subprocess
import sys
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

from data_enrichment.musicbrainz.diff import ReleaseDiff, preview


class ReleaseDiffTests(TestCase):
    """Check edition-level changes and reject unfinished staging files."""

    catalog: Path
    releases: Path

    def setUp(self) -> None:
        root = Path(self.enterContext(TemporaryDirectory()))
        self.catalog = root / "目录 #1.db"
        self.releases = root / "releases.db"
        with closing(sqlite3.connect(self.catalog)) as db:
            db.executescript(
                """
                CREATE TABLE mb_import(snapshot TEXT PRIMARY KEY, sequence INTEGER);
                INSERT INTO mb_import VALUES ('prior', 1);
                CREATE TABLE mb_release(id TEXT PRIMARY KEY, album_id TEXT,
                                        fingerprint BLOB NOT NULL);
                INSERT INTO mb_release VALUES ('same','album',X'01'),
                                              ('edit','album',X'02'),
                                              ('missing','album',X'03');
                """
            )
        with closing(sqlite3.connect(self.releases)) as db:
            db.execute("CREATE TABLE incoming(id TEXT PRIMARY KEY, fingerprint BLOB)")

    def test_cli_counts_editions_and_leaves_both_files_unchanged(self) -> None:
        """A new MBID with the same fingerprint is still a new edition."""
        with closing(sqlite3.connect(self.releases)) as db:
            db.executescript(
                """
                CREATE TABLE finished(snapshot TEXT PRIMARY KEY);
                INSERT INTO finished VALUES ('next');
                INSERT INTO incoming VALUES ('same',X'01'), ('edit',X'04'), ('new',X'03');
                """
            )
        original = self.catalog.read_bytes(), self.releases.read_bytes()
        result = subprocess.run(
            [
                sys.executable,
                "-B",
                "-m",
                "data_enrichment.musicbrainz.diff",
                self.catalog,
                self.releases,
            ],
            cwd=Path(__file__).resolve().parents[2],
            capture_output=True,
            text=True,
            check=True,
            timeout=15,
        )
        self.assertEqual(
            json.loads(result.stdout),
            {
                "catalog_snapshot": "prior",
                "incoming_snapshot": "next",
                "added": 1,
                "changed": 1,
                "unchanged": 1,
                "missing_for_review": 1,
            },
        )
        self.assertEqual(
            original, (self.catalog.read_bytes(), self.releases.read_bytes())
        )

    def test_same_snapshot_matches_every_release(self) -> None:
        """A comparison against the imported stage is a verification."""
        with closing(sqlite3.connect(self.releases)) as db:
            db.executescript(
                """
                CREATE TABLE finished(snapshot TEXT PRIMARY KEY);
                INSERT INTO finished VALUES ('prior');
                INSERT INTO incoming VALUES ('missing',X'03'), ('edit',X'02'), ('same',X'01');
                """
            )
        self.assertEqual(
            preview(self.catalog, self.releases),
            ReleaseDiff("prior", "prior", 0, 0, 3, 0),
        )

    def test_rejects_missing_empty_and_ambiguous_markers(self) -> None:
        """Staging may stop before the final insert commits."""
        for sql in (
            "",
            "CREATE TABLE finished(snapshot TEXT PRIMARY KEY)",
            "INSERT INTO finished VALUES ('one'), ('two')",
        ):
            with closing(sqlite3.connect(self.releases)) as db, db:
                db.execute(sql)
            with self.subTest(sql=sql), self.assertRaisesRegex(ValueError, "完成标记"):
                preview(self.catalog, self.releases)

    def test_missing_input_is_never_created(self) -> None:
        """A misspelled filename cannot create a new database."""
        missing = self.catalog.with_name("absent.db")
        with self.assertRaises(FileNotFoundError):
            preview(self.catalog, missing)
        self.assertFalse(missing.exists())
