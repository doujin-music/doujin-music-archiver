"""Local examples for parsing album and song credits."""

from unittest import TestCase

from data_enrichment.credits import AlbumDetails, parse_album


def _album() -> dict[str, object]:
    return {
        "name": "Release",
        "id": 17,
        "version": 3,
        "artistString": "A feat. B",
        "artists": [{"name": "A", "roles": "Default", "categories": "Producer"}],
        "tracks": [],
    }


def _song() -> dict[str, object]:
    return {
        "name": "Original",
        "id": 22,
        "version": 4,
        "artistString": "B",
        "lengthSeconds": 183,
        "artists": [],
    }


def _parse_song(song: object) -> AlbumDetails:
    row = _album()
    row["tracks"] = [{"discNumber": 1, "trackNumber": 2, "name": "Edit", "song": song}]
    return parse_album("vocadb", "17", row)


class ParseAlbumTests(TestCase):
    """Check the album detail contract, including partial responses."""

    def test_preserves_credited_alias_and_expands_effective_roles(self) -> None:
        """An alias is distinct from the linked artist's normal name."""
        row = _song()
        row["artists"] = [
            {
                "name": " B ",
                "artist": {"name": "Original Name", "id": 5, "artistType": "Producer"},
                "roles": "Default",
                "categories": "Producer",
                "effectiveRoles": "Lyricist, Arranger, VoiceManipulator",
                "isSupport": False,
            }
        ]
        album = _parse_song(row)
        self.assertEqual(album.artist, "A feat. B")
        self.assertEqual(album.credits[0].role, "producer")
        self.assertEqual(album.tracks[0].title, "Edit")
        song = album.tracks[0].song
        if song is None:
            self.fail("Expected the linked song")
        self.assertEqual((song.song_id, song.song_title), ("22", "Original"))
        self.assertEqual((song.artist, song.duration_seconds), ("B", 183))
        self.assertEqual(
            [c.role for c in song.credits],
            ["lyricist", "arranger", "voice_manipulator"],
        )
        self.assertEqual({c.name for c in song.credits}, {"B"})
        self.assertEqual({c.artist_id for c in song.credits}, {5})
        self.assertEqual({c.raw_role for c in song.credits}, {"Default"})
        self.assertIs(song.credits[0].support, False)

    def test_uses_default_categories_without_inventing_roles(self) -> None:
        """Default roles retain the original categories."""
        row = _song()
        row["artists"] = [
            {"name": "One", "roles": "Default", "categories": "Vocalist, Producer"},
            {"name": "Two", "roles": "Default", "categories": "Subject"},
        ]
        song = _parse_song(row).tracks[0].song
        if song is None:
            self.fail("Expected the linked song")
        self.assertEqual(
            [(c.name, c.role) for c in song.credits],
            [("One", "vocalist"), ("One", "producer"), ("Two", "subject")],
        )
        self.assertIsNone(song.credits[0].artist_id)

    def test_retains_duplicate_numbers_and_unknown_song_values(self) -> None:
        """Accept both missing song links and empty credit lists."""
        row = _album()
        del row["artistString"]
        slot = {"name": "　", "discNumber": 2, "trackNumber": 1}
        song = _song() | {"lengthSeconds": 0, "artistString": " "}
        row["tracks"] = [slot, {**slot, "song": song}]
        album = parse_album("utaitedb", "17", row)
        self.assertIsNone(album.artist)
        self.assertEqual(len(album.tracks), 2)
        self.assertIsNone(album.tracks[0].song)
        self.assertEqual(album.tracks[0].title, "　")
        linked = album.tracks[1].song
        if linked is None:
            self.fail("Expected the linked song")
        self.assertEqual(linked.credits, ())
        self.assertIsNone(linked.artist)
        self.assertIsNone(linked.duration_seconds)

    def test_rejects_missing_roles_and_invalid_song_values(self) -> None:
        """The list response can omit artists on a valid song."""
        incomplete = _song()
        del incomplete["artists"]
        for invalid in (
            incomplete,
            _song() | {"artists": [{}]},
            _song() | {"artists": None},
            _song() | {"lengthSeconds": True},
            _song() | {"lengthSeconds": -1},
            _song() | {"id": 0},
        ):
            with (
                self.subTest(invalid=invalid),
                self.assertRaisesRegex(ValueError, "vocadb.*17"),
            ):
                _parse_song(invalid)

    def test_rejects_mismatched_or_incomplete_albums(self) -> None:
        """Do not checkpoint a stale response or a merged entry."""
        for invalid in (None, _album() | {"id": 99}, _album() | {"tracks": [None]}):
            with (
                self.subTest(invalid=invalid),
                self.assertRaisesRegex(ValueError, "touhoudb.*17"),
            ):
                parse_album("touhoudb", "17", invalid)
