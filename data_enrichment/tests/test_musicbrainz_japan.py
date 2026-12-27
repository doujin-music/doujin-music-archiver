"""Exercise incremental selection with the same schema as the full import."""

import json
import sqlite3
from contextlib import closing
from pathlib import Path
from typing import Final
from unittest import TestCase

from data_enrichment.musicbrainz.japan import prepare_japan
from data_enrichment.musicbrainz.match import load_existing
from data_enrichment.musicbrainz.stage import _RELEASES
from data_enrichment.tests.test_musicbrainz_merge import _CATALOG

_SCHEMA: Final = Path(__file__).resolve().parents[1] / "musicbrainz" / "v1.sql"
_JP: Final = {"iso-3166-1-codes": ["JP"]}


def _release(artist: str, group: str, **fields: object) -> dict[str, object]:
    return {
        "title": "星",
        "artist-credit": [{"artist": {"id": artist, "name": "彩"}}],
        "release-group": {"id": group, "title": "Embedded"},
        **fields,
    }


class JapanTests(TestCase):
    """Test batch dependencies, relationship replacement and review decisions."""

    db: sqlite3.Connection

    def setUp(self) -> None:
        self.db = self.enterContext(closing(sqlite3.connect(":memory:")))
        self.db.executescript(_CATALOG)
        self.db.executescript(_SCHEMA.read_text(encoding="utf-8"))
        self.db.executescript(_RELEASES.replace("CREATE TABLE", "CREATE TEMP TABLE"))
        self.db.executescript("""
            CREATE TEMP TABLE changes(kind,id,body,PRIMARY KEY(kind,id)) WITHOUT ROWID;
            CREATE TEMP TABLE batch(sequence);
            INSERT INTO batch VALUES (101);
            CREATE TABLE mb_review(sequence,kind,id,reason,body);
        """)

    def _add(self, kind: str, mbid: str, **fields: object) -> None:
        self.db.execute(
            "INSERT INTO changes VALUES (?,?,?)",
            (kind, mbid, json.dumps({"id": mbid, **fields})),
        )

    def _run(self) -> int:
        return prepare_japan(self.db, load_existing(self.db))

    def test_new_artist_and_japanese_pressing_use_complete_or_embedded_group(
        self,
    ) -> None:
        self._add("release", "artist", **_release("a", "g"))
        self._add("release", "country", **_release("b", "h", country="JP"))
        event = {"release-events": [{"area": None}, {"area": _JP}]}
        self._add("release", "event", **_release("b", "j", **event))
        self._add("release", "foreign", **_release("b", "foreign"))
        self._add("artist", "b", name="Joe", country="US")
        self._add("artist", "a", name="彩", area=_JP)
        self._add("release-group", "g", title="Full", **{"primary-type": "EP"})
        self._add("release-group", "foreign", title="Other")

        self.assertEqual(self._run(), 3)
        self.assertEqual(
            self.db.execute(
                "SELECT id,artist_jp,issued_jp FROM incoming ORDER BY id"
            ).fetchall(),
            [("artist", 1, 0), ("country", 0, 1), ("event", 0, 1)],
        )
        self.assertEqual(
            self.db.execute(
                "SELECT id,title,kind FROM mb_release_group ORDER BY id"
            ).fetchall(),
            [("g", "Full", "EP"), ("h", "Embedded", None), ("j", "Embedded", None)],
        )
        self.assertTrue(self.db.in_transaction)
        self.db.rollback()
        self.assertIsNone(self.db.execute("SELECT 1 FROM mb_japan_artist").fetchone())

    def test_work_matches_language_artist_or_new_and_existing_recording(self) -> None:
        self.db.execute("""INSERT INTO catalog_tracks(provider,album_id,disc_number,
                           track_number,song_id) VALUES ('musicbrainz','old',1,1,'old')""")
        self.db.execute("INSERT INTO mb_work(id,title) VALUES ('language','Old')")
        self.db.execute(
            "INSERT INTO mb_writer VALUES ('language','old','writer','Old')"
        )
        self._add("artist", "a", name="彩", country="JP")
        track = {"id": "t", "recording": {"id": "new"}, "title": "星"}
        self._add("release", "r", **_release("a", "g", media=[{"tracks": [track]}]))
        author = {"type": "arranger", "artist": {"id": "a", "name": "彩"}}
        writer = {"type": "composer", "artist": {"id": "b", "name": "Ben"}}
        self._add("work", "writer", title="Other", relations=[author])
        self._add(
            "work",
            "language",
            title="星",
            languages=["eng", "jpn"],
            relations=[writer, writer],
        )
        for recording in ("old", "new", "missing"):
            relation = {"type": "performance", "recording": {"id": recording}}
            self._add("work", recording, title=recording, relations=[relation])

        self.assertEqual(self._run(), 1)
        self.assertEqual(
            self.db.execute(
                "SELECT work,artist,role FROM mb_writer ORDER BY work"
            ).fetchall(),
            [("language", "b", "composer"), ("writer", "a", "arranger")],
        )
        self.assertEqual(
            self.db.execute(
                "SELECT recording,work FROM mb_performance ORDER BY work"
            ).fetchall(),
            [("new", "new"), ("old", "old")],
        )
        self.assertEqual(
            self.db.execute(
                "SELECT name FROM catalog_artists WHERE artist_id='b'"
            ).fetchone(),
            ("Ben",),
        )
        self.assertIsNone(
            self.db.execute("SELECT id FROM mb_work WHERE id='missing'").fetchone()
        )

    def test_area_change_and_deletion_leave_previous_catalog_links_for_review(
        self,
    ) -> None:
        self.db.executescript("""
            INSERT INTO mb_japan_artist VALUES ('a');
            INSERT INTO catalog_artists(provider,artist_id,name)
                VALUES ('musicbrainz','a','Old');
            INSERT INTO catalog_albums(provider,album_id) VALUES ('musicbrainz','r');
            INSERT INTO mb_release_group(id,title) VALUES ('g','星');
            INSERT INTO mb_release(
                id,group_id,layout,provider,album_id,reason,title,artist,
                front,artist_jp,issued_jp,fingerprint
            ) VALUES ('r','g',X'01','musicbrainz','r','primary','星','彩',0,1,0,X'01');
            INSERT INTO mb_work(id,title) VALUES ('w','星');
        """)
        self._add("artist", "a", name="Updated", country="US")
        self._add("release", "r", **_release("a", "g"))
        self._add("release-group", "g", deleted=True)
        self._add("work", "w")
        self.assertEqual(self._run(), 0)
        self.assertEqual(
            self.db.execute(
                "SELECT id,reason FROM mb_review WHERE sequence=101 ORDER BY id"
            ).fetchall(),
            [
                ("a", "artist_area_changed"),
                ("g", "possible_deletion"),
                ("r", "outside_japan"),
                ("w", "possible_deletion"),
            ],
        )
        self.assertIsNone(self.db.execute("SELECT 1 FROM mb_japan_artist").fetchone())
        self.assertEqual(
            self.db.execute("SELECT name FROM catalog_artists").fetchone(), ("Updated",)
        )
        self.assertEqual(
            self.db.execute("SELECT album_id FROM mb_release").fetchone(), ("r",)
        )
        self.assertEqual(self.db.execute("PRAGMA foreign_key_check").fetchall(), [])

    def test_invalid_payload_is_not_treated_as_a_deletion(self) -> None:
        self._add("artist", "a", country="JP")
        with self.assertRaisesRegex(ValueError, "name"):
            self._run()
