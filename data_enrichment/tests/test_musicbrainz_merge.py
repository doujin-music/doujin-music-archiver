"""Exercise the staged MusicBrainz merge on a small SQLite catalog."""

import sqlite3
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import Final
from unittest import TestCase

from data_enrichment.musicbrainz.match import load_existing
from data_enrichment.musicbrainz.merge import build_copy, merge_into_copy
from data_enrichment.musicbrainz.records import Credit, Release, Track
from data_enrichment.musicbrainz.stage import (
    _ENTITIES,
    _INSERT,
    _RELEASES,
    _Package,
    _row,
)

_SNAPSHOT: Final = "20261219-001001"
_SEQUENCE: Final = 12345
_CREDIT: Final = Credit("singer", "Guest", "Guest Artist", "Person")
_FIRST: Final = Track(1, 1, "花", "Guest", 210, "t1", "rec1", (_CREDIT,))
_SECOND: Final = Track(1, 2, "風", "Guest", 160, "t2", "rec2", (_CREDIT,))
_ALBUM: Final = Release(
    id="original",
    group_id="group",
    title="Spring",
    artist="Aya",
    number="ABC-01",
    barcode=None,
    date="2023-04-01",
    label="Records",
    media="CD",
    comment=None,
    status="Official",
    front=True,
    credits=(Credit("artist", "Aya", "彩", "Person"),),
    tracks=(_FIRST, _SECOND),
)
_CATALOG: Final = """
PRAGMA foreign_keys=ON;
PRAGMA user_version=2;
CREATE TABLE catalog_schema_migrations(version INTEGER PRIMARY KEY);
INSERT INTO catalog_schema_migrations VALUES (1),(2),(3),(4);
CREATE TABLE catalog_albums(
    provider TEXT, album_id TEXT, title, album_artist, catalog_number, release_date,
    cover_url, track_count, source_url, updated_at, description, album_type, disc_count,
    label, PRIMARY KEY(provider,album_id)
);
CREATE TABLE catalog_tracks(
    provider TEXT, album_id TEXT, disc_number, track_number, title, artist,
    duration_seconds, source_track_id, song_id, duration_source, source_url,
    PRIMARY KEY(provider,album_id,disc_number,track_number)
);
CREATE TABLE catalog_artists(
    provider TEXT, artist_id TEXT, name, artist_type, description, source_url,
    PRIMARY KEY(provider,artist_id)
);
CREATE TABLE catalog_album_credits(
    provider TEXT, album_id TEXT, artist_id TEXT, credited_name, role, sort_order,
    source, PRIMARY KEY(provider,album_id,sort_order),
    FOREIGN KEY(provider,artist_id) REFERENCES catalog_artists,
    FOREIGN KEY(provider,album_id) REFERENCES catalog_albums
);
CREATE TABLE catalog_track_credits(
    provider TEXT, album_id TEXT, disc_number, track_number, artist_id TEXT,
    credited_name, role, sort_order, source,
    PRIMARY KEY(provider,album_id,disc_number,track_number,sort_order),
    FOREIGN KEY(provider,artist_id) REFERENCES catalog_artists,
    FOREIGN KEY(provider,album_id,disc_number,track_number) REFERENCES catalog_tracks
);
CREATE TABLE catalog_releases(
    provider TEXT, album_id TEXT, edition, catalog_number, barcode, media_type,
    release_date, UNIQUE(provider,album_id,edition),
    FOREIGN KEY(provider,album_id) REFERENCES catalog_albums
);
"""


def _finish(db: sqlite3.Connection) -> None:
    db.execute("CREATE TABLE finished(snapshot TEXT PRIMARY KEY)")
    db.execute("INSERT INTO finished VALUES (?)", (_SNAPSHOT,))


class MergeTests(TestCase):
    """Verify the actual staging layout, SQL projection and atomicity."""

    db: sqlite3.Connection
    inputs: Path

    def setUp(self) -> None:
        self.inputs = Path(self.enterContext(TemporaryDirectory()))
        self.db = self.enterContext(closing(sqlite3.connect(":memory:")))
        self.db.executescript(_CATALOG)
        with closing(sqlite3.connect(self.inputs / "entities.db")) as db, db:
            db.executescript(_ENTITIES)
            db.execute("INSERT INTO artist VALUES ('artist','彩','Person',NULL)")
            db.execute("INSERT INTO rg VALUES ('group','Spring','Album',NULL,NULL)")
            db.execute("INSERT INTO work VALUES ('w1','花','jpn','Song')")
            db.execute("INSERT INTO performance VALUES ('rec1','w1')")
            db.execute("INSERT INTO writer VALUES ('w1','writer','composer','Yu')")
            _finish(db)

    def _stage(self, *items: Release) -> None:
        existing = load_existing(self.db)
        with closing(sqlite3.connect(self.inputs / "releases.db")) as db, db:
            db.executescript(_RELEASES)
            for release in items:
                package = _Package(release, artist_jp=True, issued_jp=True)
                db.execute(_INSERT, _row(package, existing))
            _finish(db)

    def _merge(self) -> bool:
        return merge_into_copy(self.db, self.inputs, _SEQUENCE)

    def test_folds_identical_recordings_but_keeps_disc_and_order_changes(self) -> None:
        download = _ALBUM._replace(
            id="download",
            media="Digital Media",
            front=False,
            tracks=(_FIRST._replace(id="d1"), _SECOND._replace(id="d2")),
        )
        extra_disc = _ALBUM._replace(
            id="extra", tracks=(_FIRST, _SECOND._replace(disc=2, position=1))
        )
        reordered = _ALBUM._replace(
            id="reverse",
            tracks=(_SECOND._replace(position=1), _FIRST._replace(position=2)),
        )
        self._stage(download, extra_disc, reordered, _ALBUM)
        self.assertTrue(self._merge())
        self.assertEqual(
            self.db.execute(
                "SELECT album_id FROM catalog_albums ORDER BY album_id"
            ).fetchall(),
            [("extra",), ("original",), ("reverse",)],
        )
        self.assertEqual(
            self.db.execute(
                """SELECT album_id, reason, json_extract(alternate_tracks,'$[0][5]')
                   FROM mb_release WHERE id='download'"""
            ).fetchone(),
            ("original", "same_recordings", "d1"),
        )
        self.assertEqual(
            self.db.execute("SELECT media_type FROM catalog_releases").fetchall(),
            [("CD",)] * 3,
        )
        self.assertEqual(self.db.execute("PRAGMA foreign_key_check").fetchall(), [])

    def test_reuses_confirmed_old_album_without_replacing_credits_or_tracks(
        self,
    ) -> None:
        self.db.executescript(
            """
            INSERT INTO catalog_albums(provider,album_id,title,album_artist,
                                       catalog_number,track_count,updated_at)
            VALUES ('vocadb','9','Spring','Old Name','ABC01',2,42);
            INSERT INTO catalog_tracks(provider,album_id,disc_number,track_number,
                                       title,song_id)
            VALUES ('vocadb','9',1,1,'花','old1'), ('vocadb','9',1,2,'風','old2');
            INSERT INTO catalog_album_credits(provider,album_id,credited_name,sort_order)
            VALUES ('vocadb','9','Old Name',0);
            """
        )
        self._stage(_ALBUM, _ALBUM._replace(id="alternative", number=None))
        self.assertTrue(self._merge())
        self.assertEqual(
            self.db.execute(
                "SELECT album_artist,updated_at FROM catalog_albums"
            ).fetchall(),
            [("Old Name", 42)],
        )
        self.assertEqual(
            self.db.execute(
                "SELECT credited_name FROM catalog_album_credits"
            ).fetchall(),
            [("Old Name",)],
        )
        self.assertEqual(
            self.db.execute(
                "SELECT song_id FROM catalog_tracks ORDER BY track_number"
            ).fetchall(),
            [("old1",), ("old2",)],
        )
        self.assertEqual(
            self.db.execute(
                """SELECT provider,album_id,json_array_length(alternate_tracks)
                   FROM mb_release"""
            ).fetchall(),
            [("vocadb", "9", 2)] * 2,
        )

    def test_empty_track_lists_do_not_prove_identical_editions(self) -> None:
        empty = _ALBUM._replace(tracks=())
        self._stage(empty, empty._replace(id="empty2"))
        self.assertTrue(self._merge())
        self.assertEqual(
            self.db.execute("SELECT track_count FROM catalog_albums").fetchall(),
            [(0,), (0,)],
        )

    def test_works_join_to_recordings_and_replaying_snapshot_is_a_noop(self) -> None:
        self._stage(_ALBUM)
        self.assertTrue(self._merge())
        before = self.db.total_changes
        self.assertFalse(self._merge())
        self.assertEqual(self.db.total_changes, before)
        self.assertEqual(
            self.db.execute(
                """SELECT t.source_track_id,t.song_id,w.title,a.name
                   FROM catalog_tracks AS t
                   INNER JOIN mb_performance AS p ON p.recording=t.song_id
                   INNER JOIN mb_work AS w ON w.id=p.work
                   INNER JOIN mb_writer AS wr ON wr.work=w.id
                   INNER JOIN catalog_artists AS a
                     ON a.provider=t.provider AND a.artist_id=wr.artist"""
            ).fetchall(),
            [("t1", "rec1", "花", "Yu")],
        )
        self.assertEqual(self.db.execute("PRAGMA user_version").fetchone(), (2,))
        self.assertEqual(
            self.db.execute(
                "SELECT max(version) FROM catalog_schema_migrations"
            ).fetchone(),
            (4,),
        )

    def test_failure_at_last_credit_rolls_back_entire_projection(self) -> None:
        self._stage(_ALBUM)
        self.db.executescript(
            """CREATE TRIGGER fail_credit BEFORE INSERT ON catalog_track_credits
               BEGIN SELECT RAISE(ABORT, 'credit failed'); END;"""
        )
        with self.assertRaisesRegex(sqlite3.IntegrityError, "credit failed"):
            self._merge()
        self.assertFalse(self.db.in_transaction)
        self.assertEqual(
            self.db.execute("SELECT album_id FROM catalog_albums").fetchall(), []
        )
        self.assertEqual(
            self.db.execute("SELECT song_id FROM catalog_tracks").fetchall(), []
        )
        self.assertEqual(
            self.db.execute(
                "SELECT name FROM sqlite_schema WHERE name='mb_import'"
            ).fetchall(),
            [],
        )

    def test_inconsistent_snapshots_do_not_modify_the_catalog(self) -> None:
        self._stage(_ALBUM)
        with closing(sqlite3.connect(self.inputs / "entities.db")) as db, db:
            db.execute("UPDATE finished SET snapshot='different'")
        with self.assertRaisesRegex(ValueError, "快照不一致"):
            self._merge()
        self.assertIsNone(self.db.execute("SELECT 1 FROM catalog_albums").fetchone())

    def test_new_sequence_needs_an_incremental_update(self) -> None:
        self._stage(_ALBUM)
        self._merge()
        with self.assertRaisesRegex(ValueError, "增量"):
            merge_into_copy(self.db, self.inputs, _SEQUENCE + 1)
        self.assertEqual(
            self.db.execute("SELECT sequence FROM mb_import").fetchall(), [(_SEQUENCE,)]
        )

    def test_build_copy_never_overwrites_a_database(self) -> None:
        self._stage(_ALBUM)
        baseline = self.inputs / "before.db"
        candidate = self.inputs / "candidate.db"
        with closing(sqlite3.connect(baseline)) as db:
            self.db.backup(db)
        original = baseline.read_bytes()
        build_copy(baseline, self.inputs, candidate, _SEQUENCE)
        self.assertEqual(baseline.read_bytes(), original)
        with closing(sqlite3.connect(candidate)) as db:
            self.assertEqual(
                db.execute("SELECT id FROM mb_release").fetchall(), [("original",)]
            )
        with self.assertRaises(FileExistsError):
            build_copy(baseline, self.inputs, baseline, _SEQUENCE)
        self.assertEqual(baseline.read_bytes(), original)
