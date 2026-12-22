"""Exercise Bangumi attribution against small synthetic archives."""

import gzip
import json
import sqlite3
import tempfile
import unittest
from pathlib import Path
from zipfile import ZipFile

from data_enrichment.bangumi import export_bangumi

type _Record = dict[str, object]


def _episode(number: int, title: str, *, disc: int = 0, text: str = "") -> _Record:
    return {
        "id": 100 * disc + number,
        "subject_id": 1,
        "sort": number,
        "disc": disc,
        "name": title,
        "description": text,
        "type": 0,
    }


def _read(path: Path) -> list[_Record]:
    with gzip.open(path, "rt", encoding="utf-8") as stream:
        return [json.loads(line) for line in stream]


class BangumiExportTest(unittest.TestCase):
    """Verify scopes and collisions in an isolated library."""

    def setUp(self) -> None:
        self.folder = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.archive = self.folder / "archive.zip"
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        self.db.executescript("""
            CREATE TABLE catalog_albums (provider, album_id, title);
            CREATE TABLE catalog_tracks
                (provider, album_id, disc_number, track_number, title);
            INSERT INTO catalog_albums VALUES ('bangumi','1','Album');
            INSERT INTO catalog_tracks VALUES
                ('bangumi','1',1,1,'First'), ('bangumi','1',1,2,'Second'),
                ('vocadb','1',2,1,'Unrelated');
        """)

    def _export(
        self, links: list[tuple[int, str]], episodes: list[_Record]
    ) -> tuple[int, int]:
        subject = {
            "type": 3,
            "id": 1,
            "name": "Album",
            "infobox": "|作曲=Songwriter\n|播放时长=4:00\n|作词=",
        }
        people = [{"name": "Person", "id": 7}]
        relations = [
            {"subject_id": 1, "person_id": 7, "position": role, "appear_eps": spec}
            for role, spec in links
        ]
        with ZipFile(self.archive, "w") as archive:
            for key, rows in (
                ("subject", [subject]),
                ("person", people),
                ("subject-persons", relations),
                ("episode", episodes),
            ):
                archive.writestr(key + ".jsonlines", "\n".join(map(json.dumps, rows)))
        self.db.execute("PRAGMA query_only = ON")
        return export_bangumi(self.db, self.archive, self.folder)

    def test_exact_credits_override_text_and_do_not_spread_album_roles(self) -> None:
        episodes = [
            _episode(1, "First", text="作詞：Author　作編曲：Composer　歌：Other"),
            _episode(2, "Second"),
        ]
        counts = self._export([(3001, "1-2,1"), (3015, "1"), (3006, "")], episodes)
        self.assertEqual(counts, (1, 2))
        [album] = _read(self.folder / "bangumi-albums.jsonl.gz")
        self.assertEqual(album["infobox"], {"作曲": "Songwriter", "播放时长": "4:00"})
        self.assertEqual(album["album_id"], "1")
        first, second = _read(self.folder / "bangumi-tracks.jsonl.gz")
        credits = first["credits"]
        assert isinstance(credits, list)
        self.assertEqual(
            {(item["role"], item["name"]) for item in credits},
            {
                ("lyricist", "Author"),
                ("composer", "Composer"),
                ("arranger", "Composer"),
                ("artist", "Person"),
                ("vocalist", "Person"),
            },
        )
        self.assertEqual(
            second["credits"],
            [
                {
                    "name": "Person",
                    "person_id": 7,
                    "position": 3001,
                    "role": "artist",
                    "source": "subject-persons",
                    "appear_eps": "1-2,1",
                }
            ],
        )

    def test_multidisc_requires_explicit_disc_and_matching_title(self) -> None:
        self.db.execute("INSERT INTO catalog_tracks VALUES ('bangumi','1',2,1,'Last')")
        episodes = [
            _episode(1, "First"),
            _episode(2, "Old title"),
            _episode(1, "Last", disc=2),
        ]
        self.assertEqual(
            self._export([(3001, "1"), (3003, "1.2、2.1")], episodes), (1, 1)
        )
        [track] = _read(self.folder / "bangumi-tracks.jsonl.gz")
        self.assertEqual(track["disc_number"], 2)
        self.assertEqual(track["episode_id"], 201)

    def test_colliding_positions_and_special_tracks_are_omitted(self) -> None:
        episodes = [
            _episode(1, "First"),
            {**_episode(1, "Duplicate"), "sort": 1.2},
            {**_episode(2, "Second"), "type": 1},
        ]
        self.assertEqual(self._export([(3015, "1-2")], episodes), (1, 0))

    def test_bad_archive_row_reports_its_location(self) -> None:
        with ZipFile(self.archive, "w") as archive:
            archive.writestr("person.jsonlines", "invalid json")
        with self.assertRaisesRegex(ValueError, "person.jsonlines 第 1 行"):
            export_bangumi(self.db, self.archive, self.folder)
