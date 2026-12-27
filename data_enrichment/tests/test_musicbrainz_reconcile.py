"""Exercise snapshot recovery, including rollback and real hourly resumption."""

import hashlib
import json
import sqlite3
from contextlib import closing
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

from data_enrichment.musicbrainz import reconcile
from data_enrichment.musicbrainz.feed import KINDS
from data_enrichment.musicbrainz.match import load_existing
from data_enrichment.musicbrainz.sync import apply_packets, cursor
from data_enrichment.tests.test_musicbrainz_archive import _ID, _archive
from data_enrichment.tests.test_musicbrainz_merge import _CATALOG


class ReconcileTests(TestCase):
    """Use a tiny live file, an independent backup, and four XZ streams."""

    def setUp(self) -> None:
        self.data = Path(self.enterContext(TemporaryDirectory())).resolve()
        self.root = self.data / "musicbrainz"
        self.folder = self.root / "snapshots" / "20261226-001001"
        self.folder.mkdir(parents=True)
        self.request = self.root / "reconcile.request"
        self.db = self.enterContext(closing(sqlite3.connect(self.data / "cache.db")))
        schema = Path(__file__).resolve().parents[1] / "musicbrainz" / "v1.sql"
        self.db.executescript(_CATALOG + schema.read_text(encoding="utf-8"))
        self.db.executescript("""
            INSERT INTO mb_import VALUES ('initial',100,0,1);
            CREATE TABLE catalog_lyrics(provider,album_id);
            CREATE TABLE catalog_purchase_links(release_id);
            CREATE TABLE catalog_search_pending(provider TEXT);
        """)
        (self.folder / "verified").write_text("120", encoding="ascii")
        manifest = ""
        for kind in KINDS:
            contents = self._dump(kind, 120, "春")
            filename = f"{kind}.tar.xz"
            (self.folder / filename).write_bytes(contents)
            manifest += f"{hashlib.sha256(contents).hexdigest()} *{filename}\n"
        (self.folder / "SHA256SUMS").write_text(manifest, encoding="ascii")
        digest = hashlib.sha256(manifest.encode()).hexdigest()
        self.request.write_text(f"{self.folder.name} 120 {digest}\n", encoding="ascii")

    @staticmethod
    def _dump(kind: str, sequence: int, title: str) -> bytes:
        release = {
            "id": _ID,
            "title": title,
            "country": "JP",
            "artist-credit": [{"artist": {"id": "artist", "name": "Aya"}}],
            "release-group": {"id": "group", "title": title},
            "media": [
                {"tracks": [{"id": "t", "title": "花", "recording": {"id": "r"}}]}
            ],
        }
        return _archive(
            (
                "mbdump/" + kind,
                json.dumps(release).encode() if kind == "release" else b"",
            ),
            ("SCHEMA_SEQUENCE", b"31"),
            ("JSON_DUMPS_SCHEMA_NUMBER", b"1"),
            ("REPLICATION_SEQUENCE", str(sequence).encode()),
        )

    def test_verified_snapshot_bridges_gap_and_next_hour_applies(self) -> None:
        reconcile.run(self.data)
        self.assertFalse(self.request.exists())
        self.assertEqual(cursor(self.db), 120)
        self.assertEqual(
            self.db.execute(
                "SELECT first_sequence,sequence,written FROM mb_delta"
            ).fetchall(),
            [(101, 120, 1)],
        )
        backup = next((self.data / "backups").glob("*/before.db"))
        with closing(sqlite3.connect(backup)) as original:
            self.assertEqual(cursor(original), 100)
        packet = self.root / "packets" / "121"
        packet.mkdir(parents=True)
        (packet / "release.tar.xz").write_bytes(self._dump("release", 121, "夏"))
        gaps = frozenset((121, kind) for kind in KINDS if kind != "release")
        apply_packets(
            self.db, packet.parent, range(121, 122), gaps, load_existing(self.db)
        )
        self.assertEqual(cursor(self.db), 121)
        self.assertEqual(
            self.db.execute("SELECT title FROM mb_release").fetchall(), [("夏",)]
        )

    def test_corrupt_snapshot_does_not_advance_or_remove_request(self) -> None:
        (self.folder / "artist.tar.xz").write_bytes(b"truncated")
        with self.assertRaisesRegex(ValueError, "校验失败"):
            reconcile.run(self.data)
        self.assertEqual(cursor(self.db), 100)
        self.assertTrue(self.request.is_file())

    def test_mismatched_preview_counts_roll_back_live_catalog(self) -> None:
        snapshot = reconcile._read_request(self.request)
        changes = self.data / "changes.db"
        reconcile._stage(self.db, changes, snapshot)
        with self.assertRaisesRegex(ValueError, "已回滚"):
            reconcile._apply(self.db, changes, snapshot, reconcile._Counts(0, 0, 0))
        self.assertEqual(cursor(self.db), 100)
        self.assertEqual(self.db.execute("SELECT id FROM mb_release").fetchall(), [])

    def test_restart_after_index_failure_does_not_reapply_snapshot(self) -> None:
        with (
            patch.object(reconcile, "_refresh", side_effect=RuntimeError("index")),
            self.assertRaisesRegex(RuntimeError, "index"),
        ):
            reconcile.run(self.data)
        self.assertTrue(self.request.is_file())
        self.assertEqual(cursor(self.db), 120)
        reconcile.run(self.data)
        self.assertFalse(self.request.exists())
        self.assertEqual(
            self.db.execute("SELECT count(*) FROM mb_delta").fetchone(), (1,)
        )
