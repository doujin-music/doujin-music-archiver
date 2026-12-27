"""Exercise MusicBrainz dump parsing with small local JSONL rows."""

import json
from unittest import TestCase

from data_enrichment.musicbrainz.records import Credit, Release, Track, parse_release


def _parse(**fields: object) -> Release:
    row = {
        "id": "release",
        "release-group": {"id": "group"},
        "title": "夕暮れ",
        "artist-credit": [{"artist": {"id": "a", "name": "花"}}],
        **fields,
    }
    return parse_release((json.dumps(row, ensure_ascii=False) + "\n").encode())


def _track(identifier: str, position: int) -> dict[str, object]:
    return {
        "id": identifier,
        "recording": {"id": "recording"},
        "title": "夜",
        "position": position,
        "number": "A1",
    }


class ParseReleaseTests(TestCase):
    """Keep edition, track and credit identities distinct."""

    def test_keeps_join_phrases_and_first_credit_per_artist(self) -> None:
        """An alias can repeat in print without duplicating a link."""
        artist = {"id": "a", "name": "花", "type": "Person"}
        fields = {
            "artist-credit": [
                {"name": "Hana", "artist": artist, "joinphrase": " feat. "},
                {"artist": {"id": "b", "name": "秋"}, "joinphrase": " ＆ "},
                {"name": "はな", "artist": artist, "joinphrase": None},
            ],
            "label-info": [
                {"catalog-number": "[none]", "label": None},
                {"catalog-number": "J-12", "label": {"name": "[no label]"}},
                {"catalog-number": "J-13", "label": {"name": "四季"}},
            ],
            "barcode": "０３６０-００ ２９１４５２",
            "date": "2020-05",
            "media": [{"format": "CD"}, {"format": "CD"}, {"format": "DVD"}],
            "disambiguation": "限定盤",
            "status": "Official",
            "cover-art-archive": {"front": True},
        }
        self.assertEqual(
            _parse(**fields),
            Release(
                "release",
                "group",
                "夕暮れ",
                "Hana feat. 秋 ＆ はな",
                "J-12",
                "036000291452",
                "2020-05",
                "四季",
                "CD+DVD",
                "限定盤",
                "Official",
                True,
                (Credit("a", "Hana", "花", "Person"), Credit("b", "秋", "秋", None)),
                (),
            ),
        )

    def test_keeps_pregap_audio_and_distinct_data_tracks(self) -> None:
        """Audio positions win collisions, including repeated recordings."""
        audio = _track("audio", 1)
        audio["length"] = 197999
        audio["artist-credit"] = [{"artist": {"id": "b", "name": "秋"}}]
        disc = {
            "position": 2,
            "pregap": _track("intro", 0),
            "tracks": [audio, _track("reprise", 2)],
            "data-tracks": [audio, _track("data", 1), _track("extra", 5)],
        }
        tracks = _parse(media=[disc]).tracks
        self.assertEqual(
            [(t.position, t.id) for t in tracks],
            [(0, "intro"), (1, "audio"), (2, "reprise"), (3, "data"), (5, "extra")],
        )
        self.assertEqual(
            tracks[1],
            Track(
                2,
                1,
                "夜",
                "秋",
                197,
                "audio",
                "recording",
                (Credit("b", "秋", "秋", None),),
            ),
        )

    def test_accepts_partial_tracks_and_unknown_lengths(self) -> None:
        """Missing credit and duration fields can be absent in the dump."""
        for length in (None, -5000, 0, 500):
            with self.subTest(length=length):
                track = _track("t", 1)
                del track["position"]
                track["title"] = "　"
                track["length"] = length
                track["recording"] = {
                    "id": "recording",
                    "artist-credit": [{"artist": {"id": "a", "name": "花"}}],
                }
                parsed = _parse(media=[{"tracks": [track]}]).tracks[0]
                self.assertEqual((parsed.disc, parsed.position), (1, 1))
                self.assertEqual((parsed.artist, parsed.title), ("花", "　"))
                self.assertIsNone(parsed.seconds)

    def test_skips_invalid_gtin_and_unknown_tracklists(self) -> None:
        """Invalid codes cannot act as evidence when merging editions."""
        for code in (None, "", "00000000", "036000291453", "AB12345"):
            with self.subTest(code=code):
                release = _parse(barcode=code, media=[{"track-count": 42}])
                self.assertIsNone(release.barcode)
                self.assertFalse(release.front)
                self.assertEqual(release.tracks, ())
        self.assertEqual(_parse(media=[]).tracks, ())

    def test_rejects_ambiguous_slots_and_missing_identities(self) -> None:
        """Malformed source rows must fail before entering staging."""
        for tracks in (
            [_track("a", 1), _track("b", 1)],
            [_track("a", 1), _track("a", 2)],
            [_track("a", 0)],
            [_track("a", 1) | {"recording": {}}],
        ):
            with self.subTest(tracks=tracks), self.assertRaises(ValueError):
                _parse(media=[{"tracks": tracks}])
        with self.assertRaises(ValueError):
            _parse(**{"release-group": {}})
        with self.assertRaises(TypeError):
            parse_release(b"[]")
