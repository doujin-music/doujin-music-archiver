"""Test catalog exports and updates against a temporary WAL."""

import gzip
import json
import sqlite3
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase

from data_enrichment.catalog import (
    AlbumFill,
    TrackFill,
    apply_catalog,
    export_catalog,
    read_catalog,
)
from data_enrichment.collect import Source


def _detail(album_id: str, artist: str, version: int = 1) -> dict[str, object]:
    return {
        "id": int(album_id),
        "name": f"Album {album_id}",
        "version": 1,
        "artists": [],
        "tracks": [
            {
                "discNumber": 1,
                "trackNumber": 1,
                "name": "Recording",
                "song": {
                    "id": 99,
                    "name": "Recording",
                    "version": version,
                    "artistString": artist,
                    "lengthSeconds": 214,
                    "artists": [
                        {"name": artist, "roles": "Vocalist", "categories": "Vocalist"}
                    ],
                },
            }
        ],
    }


def _exported(folder: Path, name: str) -> list[dict[str, object]]:
    records: list[dict[str, object]] = []
    with gzip.open(folder / f"{name}.jsonl.gz") as stream:
        for line in stream:
            record: object = json.loads(line)
            if not isinstance(record, dict):
                raise TypeError(name)
            records.append(record)
    return records


class CatalogTests(TestCase):
    """Keep one connection open to test backups of WAL pages."""

    def setUp(self) -> None:
        """Create independent releases sharing a numeric song ID."""
        self.root = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.database = self.root / "catalog.db"
        self.db = self.enterContext(
            closing(sqlite3.connect(self.database, isolation_level=None))
        )
        self.db.executescript("""
            PRAGMA journal_mode = WAL;
            PRAGMA wal_autocheckpoint = 0;
            CREATE TABLE catalog_albums(
                provider TEXT, album_id TEXT, title TEXT,
                circle TEXT, album_artist TEXT, PRIMARY KEY(provider, album_id));
            CREATE TABLE catalog_tracks(
                provider TEXT, album_id TEXT, disc_number INTEGER, track_number INTEGER,
                title TEXT, song_id TEXT, artist TEXT, duration_seconds INTEGER,
                PRIMARY KEY(provider, album_id, disc_number, track_number));
        """)
        cache = self.root / "cache"
        self.voca = Source("vocadb", ("1", "2", "3"), self.database, cache)
        self.touhou = Source("touhoudb", ("1",), self.database, cache)
        for source in (self.voca, self.touhou):
            for album_id in source.album_ids:
                self.db.execute(
                    "INSERT INTO catalog_albums(provider, album_id, title) VALUES(?,?,?)",
                    (source.provider, album_id, f"Album {album_id}"),
                )
                self.db.execute(
                    """INSERT INTO catalog_tracks(
                           provider, album_id, disc_number, track_number, title, song_id)
                       VALUES(?,?,1,1,?,'99')""",
                    (source.provider, album_id, f"Edit {album_id}"),
                )

    def test_song_reuse_is_limited_to_the_same_provider(self) -> None:
        """A shared song may have a different title per release."""
        self.voca.save("1", _detail("1", "Alice"))
        self.touhou.save("1", _detail("1", "Bob"))
        sources = [(self.voca, {"1"}), (self.touhou, {"1"})]
        with read_catalog(self.database) as snapshot:
            changes, stats = export_catalog(snapshot, sources, self.root)
        self.assertEqual(stats["vocadb"]["tracks"], 3)
        self.assertEqual(stats["touhoudb"]["tracks"], 1)
        self.assertEqual(len(changes), 4)
        self.assertEqual(len(_exported(self.root, "changes")), 4)
        tracks = _exported(self.root, "voca-family-tracks")
        self.assertCountEqual(
            [(r["provider"], r["title"], r["artist"]) for r in tracks],
            [
                ("vocadb", "Edit 1", "Alice"),
                ("vocadb", "Edit 2", "Alice"),
                ("vocadb", "Edit 3", "Alice"),
                ("touhoudb", "Edit 1", "Bob"),
            ],
        )
        self.assertTrue(all(r["credits"] for r in tracks))
        self.assertEqual(
            self.db.execute("SELECT count(artist) FROM catalog_tracks").fetchone(),
            (0,),
        )

    def test_conflict_requires_a_newer_revision(self) -> None:
        """A tie at the latest revision is ambiguous."""
        self.voca.save("1", _detail("1", "First", 2))
        self.voca.save("2", _detail("2", "Second", 2))
        for version, expected_count in ((1, 0), (3, 3)):
            with self.subTest(version=version):
                self.voca.save("3", _detail("3", "Third", version))
                folder = self.root / str(version)
                folder.mkdir()
                with read_catalog(self.database) as snapshot:
                    changes, stats = export_catalog(
                        snapshot, [(self.voca, {"1", "2", "3"})], folder
                    )
                self.assertEqual(len(changes), expected_count)
                self.assertEqual(
                    stats["vocadb"]["conflicting_song_ids"], int(version == 1)
                )
                rows = _exported(folder, "voca-family-tracks")
                self.assertEqual(
                    [r["artist"] for r in rows], ["Third"] * expected_count
                )

    def test_mismatched_album_does_not_invalidate_an_exact_song_id(self) -> None:
        """Skip a title mismatch only at the album level."""
        detail = _detail("1", "Alice")
        detail.update(name="Renamed", artistString="Other")
        self.voca.save("1", detail)
        with read_catalog(self.database) as snapshot:
            changes, stats = export_catalog(snapshot, [(self.voca, {"1"})], self.root)
        self.assertEqual(stats["vocadb"]["album_title_mismatches"], 1)
        self.assertEqual(_exported(self.root, "voca-family-albums"), [])
        self.assertEqual(len(changes), 3)
        self.assertTrue(all(isinstance(change, TrackFill) for change in changes))

    def test_backup_includes_wal_and_second_run_proposes_nothing(self) -> None:
        """Fill only missing values and preserve the original backup."""
        detail = _detail("1", "Alice")
        label = {"name": "Imprint", "roles": "Default", "categories": "Label"}
        group = {"name": "Circle", "roles": "Default", "categories": "Circle"}
        detail.update(artistString="Album Artist", artists=[label])
        self.voca.save("1", detail)
        self.voca.save("2", _detail("2", "Alice") | {"artists": [label, group]})
        self.db.execute(
            """UPDATE catalog_tracks SET artist='Explicit'
               WHERE provider='vocadb' AND album_id='1'"""
        )
        self.db.execute(
            "UPDATE catalog_tracks SET duration_seconds=192 WHERE album_id='2'"
        )
        sources = [(self.voca, {"1", "2"})]
        with read_catalog(self.database) as snapshot:
            changes, _ = export_catalog(snapshot, sources, self.root)
        self.assertIn(
            AlbumFill("vocadb", "1", "Album 1", None, "Album Artist"), changes
        )
        self.assertIn(AlbumFill("vocadb", "2", "Album 2", "Circle", None), changes)
        self.assertGreater((self.root / "catalog.db-wal").stat().st_size, 0)
        apply_catalog(self.database, self.root, changes)
        query = """SELECT artist, duration_seconds FROM catalog_tracks
                   WHERE provider='vocadb' ORDER BY album_id"""
        with read_catalog(self.root / "cache-before.db") as before:
            self.assertEqual(
                before.execute(query).fetchall(),
                [("Explicit", None), (None, 192), (None, None)],
            )
        self.assertEqual(
            self.db.execute(query).fetchall(),
            [("Explicit", 214), ("Alice", 192), ("Alice", 214)],
        )
        second = self.root / "again"
        second.mkdir()
        with read_catalog(self.database) as snapshot:
            repeated, _ = export_catalog(snapshot, sources, second)
        self.assertEqual(repeated, [])
        apply_catalog(self.database, second, repeated)
        self.assertFalse((second / "cache-before.db").exists())

    def test_concurrent_edit_rolls_back_the_entire_batch(self) -> None:
        """Preserve all prior rows and the concurrent edit."""
        detail = _detail("1", "Alice") | {"artistString": "Album Artist"}
        self.voca.save("1", detail)
        with read_catalog(self.database) as snapshot:
            changes, _ = export_catalog(snapshot, [(self.voca, {"1"})], self.root)
        self.db.execute(
            "UPDATE catalog_tracks SET artist='Concurrent' WHERE album_id='3'"
        )
        with self.assertRaises(ValueError):
            apply_catalog(self.database, self.root, changes)
        self.assertEqual(
            self.db.execute(
                "SELECT count(album_artist) FROM catalog_albums"
            ).fetchone(),
            (0,),
        )
        self.assertEqual(
            self.db.execute(
                """SELECT artist, duration_seconds FROM catalog_tracks
                   WHERE provider='vocadb' ORDER BY album_id"""
            ).fetchall(),
            [(None, None), (None, None), ("Concurrent", None)],
        )
