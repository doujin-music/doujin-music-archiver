"""Exercise the streaming reader using tiny in-memory tar archives."""

import io
import tarfile
from pathlib import Path
from tempfile import TemporaryDirectory
from typing import Final
from unittest import TestCase

from data_enrichment.musicbrainz.archive import rows, verify

_SEQUENCE: Final = 191354
_ID: Final = "0fae7c33-f020-43ce-a1ae-b1e784dd8797"
_LINE: Final = '{"id": "' + _ID + '", "title": "花"}'
_MEMBERS: Final = (
    ("README", b"ignored"),
    ("mbdump/release", _LINE.encode()),
    ("JSON_DUMPS_SCHEMA_NUMBER", b"1\n"),
    ("SCHEMA_SEQUENCE", b"31\n"),
    ("REPLICATION_SEQUENCE", b"191354\n"),
)


def _archive(*members: tuple[str, bytes]) -> bytes:
    target = io.BytesIO()
    with tarfile.open(fileobj=target, mode="w:xz") as archive:
        for name, contents in members:
            member = tarfile.TarInfo(name)
            member.size = len(contents)
            archive.addfile(member, io.BytesIO(contents))
    return target.getvalue()


class ArchiveTests(TestCase):
    """Cover late metadata, streaming and corruption checks."""

    def setUp(self) -> None:
        self.path = Path(self.enterContext(TemporaryDirectory())) / "packet.tar.xz"

    def test_yields_original_text_without_reserializing(self) -> None:
        lines = (_LINE + "\r\n" + _LINE).encode()
        self.path.write_bytes(_archive(("mbdump/release", lines), *_MEMBERS[2:]))
        self.assertEqual(
            list(rows(self.path, _SEQUENCE, "release")), [(_ID, _LINE)] * 2
        )
        verify(self.path, _SEQUENCE, "release")

    def test_sequence_is_checked_even_when_metadata_follows_payload(self) -> None:
        self.path.write_bytes(_archive(*_MEMBERS))
        stream = rows(self.path, _SEQUENCE + 1, "release")
        self.assertEqual(next(stream), (_ID, _LINE))
        with self.assertRaisesRegex(ValueError, "REPLICATION_SEQUENCE"):
            next(stream)

    def test_requires_matching_payload_and_unique_schema_headers(self) -> None:
        for members in (
            _MEMBERS[2:],
            _MEMBERS[:-1],
            (*_MEMBERS, _MEMBERS[1]),
            (*_MEMBERS, _MEMBERS[2]),
            (*_MEMBERS[:3], ("SCHEMA_SEQUENCE", b"99"), _MEMBERS[-1]),
            (*_MEMBERS[:2], ("JSON_DUMPS_SCHEMA_NUMBER", b"2"), *_MEMBERS[3:]),
        ):
            with self.subTest(members=members):
                self.path.write_bytes(_archive(*members))
                with self.assertRaises(ValueError):
                    verify(self.path, _SEQUENCE, "release")

    def test_truncated_xz_footer_is_not_a_complete_download(self) -> None:
        self.path.write_bytes(_archive(*_MEMBERS)[:-1])
        with self.assertRaises(OSError):
            verify(self.path, _SEQUENCE, "release")

    def test_bad_line_reports_location_without_exposing_the_contents(self) -> None:
        for invalid in (b"private", b'{"id":"private"}', b"private\xff"):
            body = _LINE.encode() + b"\n" + invalid
            self.path.write_bytes(_archive(("mbdump/release", body), *_MEMBERS[2:]))
            with self.assertRaisesRegex(ValueError, "mbdump/release 第 2 行") as error:
                verify(self.path, _SEQUENCE, "release")
            self.assertNotIn("private", str(error.exception))
