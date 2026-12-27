"""Check release projection within a caller-owned replication transaction."""

import sqlite3
from contextlib import closing
from pathlib import Path
from typing import Final
from unittest import TestCase

from data_enrichment.musicbrainz.match import load_existing
from data_enrichment.musicbrainz.project import project_releases
from data_enrichment.musicbrainz.records import Credit, Release
from data_enrichment.musicbrainz.stage import _INSERT, _RELEASES, _Package, _row
from data_enrichment.tests.test_musicbrainz_merge import (
    _ALBUM,
    _CATALOG,
    _FIRST,
    _SECOND,
)

_SCHEMA: Final = Path(__file__).resolve().parents[1] / "musicbrainz" / "v1.sql"
_BATCH: Final = """
CREATE TEMP TABLE batch(sequence INTEGER);
INSERT INTO batch VALUES (1234);
CREATE TABLE mb_review(sequence,kind,id,reason,body);
CREATE TABLE catalog_lyrics(
    provider,album_id,disc_number,track_number,body,
    FOREIGN KEY(provider,album_id,disc_number,track_number)
        REFERENCES catalog_tracks ON DELETE CASCADE
);
CREATE TABLE catalog_purchase_links(release_id INTEGER);
INSERT INTO mb_release_group(id,title,kind) VALUES ('group','Spring','Album');
"""


class ProjectTests(TestCase):
    """Use the same staging rows and schema as the initial import."""

    db: sqlite3.Connection

    def setUp(self) -> None:
        self.db = self.enterContext(closing(sqlite3.connect(":memory:")))
        self.db.executescript(_CATALOG)
        self.db.executescript(_SCHEMA.read_text(encoding="utf-8"))
        self.db.executescript(_BATCH)
        self.db.executescript(_RELEASES.replace("CREATE TABLE", "CREATE TEMP TABLE"))

    def _apply(self, *items: Release) -> int:
        self.db.execute("DELETE FROM temp.incoming")
        legacy = load_existing(self.db)
        self.db.executemany(
            _INSERT, (_row(_Package(item, True, True), legacy) for item in items)
        )
        return project_releases(self.db)

    def test_selects_primary_once_and_retains_its_id_across_packets(self) -> None:
        digital = _ALBUM._replace(id="digital", media="Digital Media", front=False)
        self.assertEqual(self._apply(digital, _ALBUM), 2)
        self.assertEqual(
            self.db.execute("SELECT album_id FROM catalog_albums").fetchall(),
            [("original",)],
        )
        self.assertEqual(self._apply(digital, _ALBUM), 0)
        previous = self.db.total_changes
        self.assertEqual(project_releases(self.db), 0)
        self.assertEqual(self.db.total_changes, previous)
        older = _ALBUM._replace(id="older", date="2020-01-02", media="Vinyl")
        self.assertEqual(self._apply(older), 1)
        self.assertEqual(
            self.db.execute(
                "SELECT rowid,edition FROM catalog_releases ORDER BY rowid"
            ).fetchall(),
            [(1, "2 · CD"), (2, "1 · Vinyl")],
        )
        self.assertEqual(
            self.db.execute(
                """SELECT album_id,reason,json_array_length(alternate_tracks)
                   FROM mb_release WHERE id='older'"""
            ).fetchone(),
            ("original", "same_recordings", 2),
        )
        self.assertEqual(self._apply(older._replace(media="Digital Media")), 1)
        self.assertEqual(
            self.db.execute("SELECT rowid,edition FROM catalog_releases").fetchall(),
            [(1, "1 · CD")],
        )

    def test_same_layout_corrections_update_credits_and_keep_lyrics(self) -> None:
        self._apply(_ALBUM)
        self.db.execute(
            "INSERT INTO catalog_lyrics VALUES ('musicbrainz','original',1,1,'manual')"
        )
        credit = Credit("new", "New", "New Singer", "Person")
        changed = _ALBUM._replace(
            credits=(credit,),
            artist="New",
            title="Updated",
            tracks=(_FIRST._replace(title="New title", credits=(credit,)), _SECOND),
        )
        self.assertEqual(self._apply(changed), 1)
        self.assertEqual(
            self.db.execute("SELECT title,album_artist FROM catalog_albums").fetchone(),
            ("Updated", "New"),
        )
        self.assertEqual(
            self.db.execute("SELECT artist_id FROM catalog_album_credits").fetchall(),
            [("new",)],
        )
        self.assertEqual(
            self.db.execute(
                """SELECT t.title,c.artist_id,l.body FROM catalog_tracks AS t
                   INNER JOIN catalog_track_credits AS c
                       USING(provider,album_id,disc_number,track_number)
                   INNER JOIN catalog_lyrics AS l
                       USING(provider,album_id,disc_number,track_number)"""
            ).fetchall(),
            [("New title", "new", "manual")],
        )
        self.assertEqual(self._apply(changed._replace(tracks=(_SECOND,))), 0)
        self.assertEqual(
            self.db.execute("SELECT reason FROM mb_review").fetchone(),
            ("lyrics_on_changed_tracks",),
        )
        self.assertEqual(
            self.db.execute("SELECT body FROM catalog_lyrics").fetchone(), ("manual",)
        )

    def test_new_layout_is_applied_only_when_no_release_needs_splitting(self) -> None:
        self._apply(_ALBUM)
        solo = _ALBUM._replace(tracks=(_FIRST._replace(recording="rec3", id="t3"),))
        second = solo._replace(id="b")
        self.assertEqual(self._apply(solo), 1)
        self.assertEqual(
            self.db.execute(
                "SELECT song_id,source_track_id FROM catalog_tracks"
            ).fetchall(),
            [("rec3", "t3")],
        )
        self.assertEqual(self._apply(second), 1)
        unrelated = _ALBUM._replace(id="independent", tracks=())
        self.assertEqual(self._apply(_ALBUM, _ALBUM._replace(id="b"), unrelated), 1)
        self.assertEqual(
            self.db.execute(
                "SELECT sequence,id,reason FROM mb_review ORDER BY id"
            ).fetchall(),
            [
                (1234, "b", "edition_needs_split"),
                (1234, "original", "shared_album_changed"),
            ],
        )
        self.assertEqual(
            self.db.execute(
                "SELECT album_id,track_count FROM catalog_albums ORDER BY album_id"
            ).fetchall(),
            [("independent", 0), ("original", 1)],
        )

    def test_legacy_target_wins_without_altering_other_sources(self) -> None:
        self.db.execute(
            """INSERT INTO catalog_albums(provider,album_id,title,catalog_number,
                                           track_count,updated_at)
               VALUES ('vocadb','1','Spring','ABC01',2,14)"""
        )
        self.db.execute(
            """INSERT INTO catalog_tracks(provider,album_id,disc_number,track_number,
                                          title,song_id)
               VALUES ('vocadb','1',1,1,'花','a'),('vocadb','1',1,2,'風','b')"""
        )
        other = _ALBUM._replace(id="other", number=None)
        self.assertEqual(self._apply(other, _ALBUM), 2)
        self.assertEqual(self._apply(other._replace(id="third")), 1)
        self.assertEqual(self._apply(_ALBUM._replace(comment="Corrected")), 1)
        self.assertEqual(
            self.db.execute(
                "SELECT DISTINCT provider,album_id FROM mb_release"
            ).fetchall(),
            [("vocadb", "1")],
        )
        self.assertEqual(
            self.db.execute("SELECT updated_at FROM catalog_albums").fetchall(), [(14,)]
        )
        self.assertIsNone(self.db.execute("SELECT 1 FROM catalog_releases").fetchone())

    def test_linked_edition_is_kept_for_review(self) -> None:
        self._apply(_ALBUM)
        self.db.execute("INSERT INTO catalog_purchase_links VALUES (1)")
        self.assertEqual(self._apply(_ALBUM._replace(media="Digital Media")), 0)
        self.assertEqual(
            self.db.execute("SELECT reason FROM mb_review").fetchall(),
            [("physical_edition_conflict",)],
        )
        self.assertEqual(
            self.db.execute("SELECT rowid,edition FROM catalog_releases").fetchall(),
            [(1, "1 · CD")],
        )

    def test_existing_catalog_id_without_import_mapping_is_not_claimed(self) -> None:
        self.db.execute(
            """INSERT INTO catalog_albums(provider,album_id,title,updated_at)
               VALUES ('musicbrainz','original','Local metadata',42)"""
        )
        self.assertEqual(self._apply(_ALBUM), 0)
        self.assertEqual(
            self.db.execute("SELECT title,updated_at FROM catalog_albums").fetchall(),
            [("Local metadata", 42)],
        )
        self.assertEqual(
            self.db.execute("SELECT reason FROM mb_review").fetchall(),
            [("unmapped_catalog_album",)],
        )

    def test_caller_can_roll_back_all_output_including_credits(self) -> None:
        with self.assertRaisesRegex(ValueError, "事务"):
            project_releases(self.db)
        self.assertEqual(self._apply(_ALBUM), 1)
        self.assertTrue(self.db.in_transaction)
        self.db.rollback()
        self.assertIsNone(self.db.execute("SELECT 1 FROM catalog_albums").fetchone())
        self.assertIsNone(self.db.execute("SELECT 1 FROM mb_release").fetchone())
        self.assertIsNone(
            self.db.execute("SELECT 1 FROM catalog_track_credits").fetchone()
        )
