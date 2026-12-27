"""Compare four real archive streams with a small offline catalog."""

import json
import sqlite3
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import Final
from unittest import TestCase
from uuid import UUID

from data_enrichment.musicbrainz.match import load_existing
from data_enrichment.musicbrainz.snapshot_diff import build_diff
from data_enrichment.musicbrainz.sync import apply_packets
from data_enrichment.tests.test_musicbrainz_archive import _archive
from data_enrichment.tests.test_musicbrainz_merge import _CATALOG

_SCHEMA: Final = Path(__file__).resolve().parents[1] / "musicbrainz" / "v1.sql"
_ARTIST: Final = str(UUID(int=1))
_RELEASE: Final = str(UUID(int=2))
_GROUP: Final = str(UUID(int=3))
_WORK: Final = str(UUID(int=4))
_OTHER: Final = str(UUID(int=5))
_SEQUENCE: Final = 101
type _Row = dict[str, object]


class SnapshotDiffTests(TestCase):
    """Use the hourly importer to supply the reference projections."""

    def setUp(self) -> None:
        self.catalog = self.enterContext(closing(sqlite3.connect(":memory:")))
        self.catalog.executescript(_CATALOG + _SCHEMA.read_text(encoding="utf-8"))
        self.catalog.executescript("""
            INSERT INTO mb_import VALUES ('baseline',100,0,1);
            CREATE TABLE catalog_lyrics(provider,album_id);
            CREATE TABLE catalog_purchase_links(release_id);
        """)
        root = Path(self.enterContext(TemporaryDirectory()))
        self.folder = root / str(_SEQUENCE)
        self.folder.mkdir()
        self.artist: _Row = {"id": _ARTIST, "name": "彩", "country": "JP"}
        self.group: _Row = {"id": _GROUP, "title": "春", "primary-type": "Album"}
        self.release: _Row = {
            "id": _RELEASE,
            "title": "春",
            "artist-credit": [{"artist": {"id": _ARTIST, "name": "彩"}}],
            "release-group": {"id": _GROUP, "title": "Embedded"},
            "media": [
                {"tracks": [{"id": "t", "title": "花", "recording": {"id": "r"}}]}
            ],
        }
        self.recording: _Row = {"type": "performance", "recording": {"id": "r"}}
        self.writer: _Row = {
            "type": "composer",
            "artist": {"id": _ARTIST, "name": "彩"},
        }
        self.work: _Row = {"id": _WORK, "title": "花", "relations": [self.recording]}
        self.dumps: dict[str, list[_Row]] = {
            "artist": [self.artist],
            "release": [self.release],
            "release-group": [self.group],
            "work": [self.work],
        }

    def _write(self) -> None:
        for kind, records in self.dumps.items():
            lines = "\n".join(json.dumps(row, ensure_ascii=False) for row in records)
            (self.folder / f"{kind}.tar.xz").write_bytes(
                _archive(
                    ("mbdump/" + kind, lines.encode()),
                    ("SCHEMA_SEQUENCE", b"31"),
                    ("JSON_DUMPS_SCHEMA_NUMBER", b"1"),
                    ("REPLICATION_SEQUENCE", str(_SEQUENCE).encode()),
                )
            )

    def _baseline(self) -> None:
        self._write()
        apply_packets(
            self.catalog,
            self.folder.parent,
            range(_SEQUENCE, _SEQUENCE + 1),
            frozenset(),
            load_existing(self.catalog),
        )

    def _changes(self) -> dict[tuple[str, str], str]:
        self._write()
        self.catalog.execute("PRAGMA query_only=ON")
        with closing(sqlite3.connect(":memory:")) as stage:
            build_diff(self.catalog, stage, self.folder, _SEQUENCE)
            return {
                (kind, mbid): body
                for kind, mbid, body in stage.execute(
                    "SELECT kind,id,body FROM changes"
                )
            }

    def test_new_release_selects_its_group_and_recording(self) -> None:
        self.dumps["artist"].append({"id": _OTHER, "name": "Elsewhere"})
        self.dumps["release-group"].append({"id": _OTHER, "title": "Unrelated"})
        self.dumps["work"].append({"id": _OTHER, "title": "Unrelated"})
        changes = self._changes()
        self.assertEqual(
            set(changes),
            {
                ("artist", _ARTIST),
                ("release", _RELEASE),
                ("release-group", _GROUP),
                ("work", _WORK),
            },
        )
        self.assertEqual(
            changes["release", _RELEASE], json.dumps(self.release, ensure_ascii=False)
        )

    def test_artist_reclassification_changes_fingerprint_without_changing_tracks(
        self,
    ) -> None:
        self.release["release-events"] = [{"area": {"iso-3166-1-codes": ["JP"]}}]
        self._baseline()
        self.artist["country"] = "US"
        self.assertEqual(
            set(self._changes()), {("artist", _ARTIST), ("release", _RELEASE)}
        )

    def test_unchanged_release_still_links_a_new_work_and_changed_group(self) -> None:
        self._baseline()
        self.group["primary-type"] = "EP"
        self.dumps["work"].append(
            {"id": _OTHER, "title": "Second work", "relations": [self.recording]}
        )
        self.assertEqual(
            set(self._changes()), {("release-group", _GROUP), ("work", _OTHER)}
        )

    def test_unchanged_projections_skip_reordered_relations_and_duplicates(
        self,
    ) -> None:
        self.work["relations"] = [self.recording, self.writer]
        self._baseline()
        self.work["relations"] = [self.writer, self.recording, self.writer]
        self.assertEqual(self._changes(), {})
        self.writer["type"] = "lyricist"
        self.assertEqual(set(self._changes()), {("work", _WORK)})
        self.work["relations"] = [
            {"type": "composer", "artist": {"id": _ARTIST, "name": "彩"}}
        ]
        self.assertEqual(set(self._changes()), {("work", _WORK)})

    def test_missing_ids_are_review_markers_and_catalog_is_untouched(self) -> None:
        self._baseline()
        for records in self.dumps.values():
            records.clear()
        changes = self._changes()
        self.assertEqual(len(changes), 4)
        for (_, mbid), body in changes.items():
            self.assertEqual(json.loads(body), {"id": mbid})
        self.assertEqual(
            self.catalog.execute("SELECT id FROM mb_release").fetchall(), [(_RELEASE,)]
        )

    def test_late_sequence_mismatch_rolls_back_current_entity(self) -> None:
        self._write()
        with closing(sqlite3.connect(":memory:")) as stage:
            with self.assertRaisesRegex(ValueError, "REPLICATION_SEQUENCE"):
                build_diff(self.catalog, stage, self.folder, _SEQUENCE + 1)
            self.assertEqual(
                stage.execute("SELECT count(*) FROM changes").fetchone(), (0,)
            )
