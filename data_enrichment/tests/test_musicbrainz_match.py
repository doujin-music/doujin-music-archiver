"""Test cross-provider matching against an isolated legacy catalog."""

import sqlite3
from typing import Final
from unittest import TestCase

from data_enrichment.musicbrainz.match import Match, load_existing
from data_enrichment.musicbrainz.records import Credit, Release, Track

_TRACKS: Final = (
    Track(1, 1, "Intro", "A", 40, "t1", "r1", ()),
    Track(2, 1, "花", "A", 190, "t2", "r2", ()),
)
_RELEASE: Final = Release(
    id="release",
    group_id="group",
    title="Star Light",
    artist="A",
    number=None,
    barcode=None,
    date=None,
    label=None,
    media=None,
    comment=None,
    status=None,
    front=False,
    credits=(),
    tracks=_TRACKS,
)


class ExistingTests(TestCase):
    """Only suppress an incoming album when the full evidence agrees."""

    db: sqlite3.Connection

    def setUp(self) -> None:
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        self.db.executescript(
            """
            CREATE TABLE catalog_albums (
                provider, album_id, title, album_artist, catalog_number,
                release_date, track_count
            );
            CREATE TABLE catalog_tracks (
                provider, album_id, disc_number, track_number, title
            );
            CREATE TABLE catalog_releases (
                provider, album_id, catalog_number, barcode, release_date
            );
            """
        )

    def _album(
        self,
        source: Release = _RELEASE,
        provider: str = "bangumi",
        album_id: str = "1",
    ) -> None:
        self.db.execute(
            "INSERT INTO catalog_albums VALUES (?, ?, ?, ?, ?, ?, ?)",
            (
                provider,
                album_id,
                source.title,
                source.artist,
                source.number,
                source.date,
                len(source.tracks),
            ),
        )
        self.db.executemany(
            "INSERT INTO catalog_tracks VALUES (?, ?, ?, ?, ?)",
            (
                (provider, album_id, track.disc, track.position, track.title)
                for track in source.tracks
            ),
        )

    def test_number_requires_equal_normalized_title_and_ordered_tracks(self) -> None:
        self._album(_RELEASE._replace(title="Ｓｔａｒ　Light", number="ＡＢ-００１"))
        incoming = _RELEASE._replace(number="ab001")
        index = load_existing(self.db)
        self.db.close()
        self.assertEqual(index.match(incoming), Match("bangumi", "1", "catalog_number"))
        for changed in (
            incoming._replace(title="Star Light (Deluxe)"),
            incoming._replace(number="AB-002"),
            incoming._replace(tracks=()),
            incoming._replace(tracks=_TRACKS[:1]),
            incoming._replace(tracks=(_TRACKS[0], _TRACKS[1]._replace(disc=3))),
            incoming._replace(tracks=(_TRACKS[0], _TRACKS[1]._replace(position=2))),
            incoming._replace(tracks=(_TRACKS[0], _TRACKS[1]._replace(title="星"))),
        ):
            with self.subTest(changed=changed):
                self.assertIsNone(index.match(changed))

    def test_only_specific_artist_and_valid_full_day_support_an_exact_sequence(
        self,
    ) -> None:
        for i, (artist, day) in enumerate(
            (
                ("A", None),
                ("A", "2020-02"),
                ("A", "2020-02-31"),
                ("Various Artists", "2020-02-29"),
            )
        ):
            source = _RELEASE._replace(artist=artist, date=day)
            self._album(source, album_id=str(i))
            self.assertIsNone(load_existing(self.db).match(source))
        full = _RELEASE._replace(date="2020-02-29")
        self._album(full, album_id="valid")
        index = load_existing(self.db)
        self.assertEqual(index.match(full), Match("bangumi", "valid", "artist_date"))
        self.assertIsNone(index.match(full._replace(artist="B")))

    def test_paired_identifiers_and_dates_cannot_cross_editions(self) -> None:
        self._album()
        self.db.executemany(
            "INSERT INTO catalog_releases VALUES (?, ?, ?, ?, ?)",
            [
                ("bangumi", "1", "AB-001", "012345678905", "2020-06-08"),
                ("bangumi", "1", "AB-002", "4988005809612", "2020-06-08"),
            ],
        )
        index = load_existing(self.db)
        incoming = _RELEASE._replace(barcode="0012345678905")
        self.assertEqual(index.match(incoming), Match("bangumi", "1", "barcode"))
        self.assertIsNone(index.match(incoming._replace(number="AB-002")))
        self.assertIsNone(index.match(incoming._replace(date="2020-06-09")))

    def test_invalid_identifiers_incomplete_tracks_and_same_source_are_skipped(
        self,
    ) -> None:
        self._album(_RELEASE._replace(number="[none]"))
        self.db.execute(
            "INSERT INTO catalog_releases VALUES (?, ?, ?, ?, ?)",
            ("bangumi", "1", None, "012345678909", None),
        )
        self.assertIsNone(
            load_existing(self.db).match(
                _RELEASE._replace(number="[none]", barcode="012345678909")
            )
        )
        incoming = _RELEASE._replace(date="2001-01-01")
        self._album(incoming, provider="musicbrainz")
        self._album(incoming, provider="vocadb")
        self.db.execute(
            "UPDATE catalog_albums SET track_count=3 WHERE provider='vocadb'"
        )
        self.assertIsNone(load_existing(self.db).match(incoming))

    def test_only_confirmed_cross_provider_ties_have_a_stable_winner(self) -> None:
        incoming = _RELEASE._replace(number="AB-001")
        self._album(incoming)
        self._album(incoming, provider="vocadb")
        self.assertEqual(
            load_existing(self.db).match(incoming),
            Match("vocadb", "1", "catalog_number"),
        )
        self._album(incoming, provider="vocadb", album_id="2")
        self.assertIsNone(load_existing(self.db).match(incoming))

    def test_guest_in_title_requires_the_exact_track_credit(self) -> None:
        source = _RELEASE._replace(date="2024-08-21")
        self._album(
            source._replace(tracks=(_TRACKS[0], _TRACKS[1]._replace(title="花 + 彩")))
        )
        index = load_existing(self.db)
        duet = _TRACKS[1]._replace(
            artist="A + 彩",
            credits=(Credit("a", "A", "A", None), Credit("b", "彩", "彩", None)),
        )
        self.assertEqual(
            index.match(source._replace(tracks=(_TRACKS[0], duet))),
            Match("bangumi", "1", "artist_date"),
        )
        self.assertIsNone(index.match(source))
        other = duet._replace(artist="A + 葵")
        self.assertIsNone(index.match(source._replace(tracks=(_TRACKS[0], other))))

    def test_track_typography_preserves_edition_labels_and_word_spaces(self) -> None:
        source = _RELEASE._replace(number="AA-123")
        printed = _TRACKS[1]._replace(title="Can’t Stop（Instrumental）")
        self._album(source._replace(tracks=(_TRACKS[0], printed)))
        index = load_existing(self.db)
        for name, expected in (
            ("Can't Stop (Instrumental)", Match("bangumi", "1", "catalog_number")),
            ("Can't Stop (Live)", None),
            ("Can't Stop", None),
            ("Can'tStop (Instrumental)", None),
        ):
            track = _TRACKS[1]._replace(title=name)
            self.assertEqual(
                index.match(source._replace(tracks=(_TRACKS[0], track))), expected
            )
