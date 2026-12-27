"""Find legacy albums using release evidence and complete track lists."""

import hashlib
import json
import re
import sqlite3
from collections import defaultdict
from collections.abc import Iterable
from dataclasses import dataclass
from datetime import date
from itertools import groupby
from operator import itemgetter
from typing import Final
from unicodedata import normalize

from .records import Release, _barcode

_PROVIDERS: Final = ("touhoudb", "vocadb", "utaitedb", "vgmdb", "bangumi")
_EVIDENCE: Final = ("barcode", "catalog_number", "artist_date")
_GENERIC_ARTISTS: Final = frozenset(
    {
        "unknown",
        "[unknown]",
        "various artists",
        "various",
        "v.a.",
        "va",
        "群星",
        "オムニバス",
    }
)
_NUMBER: Final = re.compile(r"[a-z0-9]{4,}")
_QUOTES: Final = str.maketrans("’‘“”", "''\"\"")
_BRACKETS: Final = re.compile(r" *([()\[\]~]) *")
_GTIN_WIDTH: Final = 14
type _Track = tuple[int, int, str]


def _text(value: str) -> str:
    # Retain punctuation and version suffixes that distinguish titles.
    return " ".join(normalize("NFKC", value).casefold().split())


def _number(value: str | None) -> str | None:
    if not value:
        return None
    compact = _text(value).replace("-", "").replace(" ", "")
    if not _NUMBER.fullmatch(compact) or not any(c.isdigit() for c in compact):
        return None
    return compact if compact.strip("0") else None


def _gtin(value: str | None) -> str | None:
    # Compare UPC and zero-prefixed EAN without rewriting either code.
    digits = _barcode(value)
    return digits.zfill(_GTIN_WIDTH) if digits else None


def _day(value: str | None) -> date | None:
    if not value or not re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}", value):
        return None
    try:
        return date.fromisoformat(value)
    except ValueError:
        return None


def _sequence(tracks: Iterable[_Track], expected: int) -> bytes | None:
    # Only one album's track titles need to be resident at a time.
    # Keep version labels even when sites typeset brackets differently.
    rows = sorted(
        (disc, pos, _BRACKETS.sub(r"\1", _text(name).translate(_QUOTES)))
        for disc, pos, name in tracks
    )
    if not rows or len(rows) != expected or any(not name for _, _, name in rows):
        return None
    return hashlib.sha256(json.dumps(rows, ensure_ascii=False).encode()).digest()


def _guest_sequence(release: Release) -> bytes | None:
    # Some sites print the guest suffix in the title instead of the
    # artist field. Never strip arbitrary parentheses or version names.
    rows: list[_Track] = []
    changed = False
    for track in release.tracks:
        title = track.title
        if len(track.credits) > 1 and track.artist:
            suffix = track.artist.removeprefix(release.artist)
            if suffix != track.artist and suffix.casefold().startswith(
                (" + ", " feat. ", " featuring ")
            ):
                title += suffix
                changed = True
        rows.append((track.disc, track.position, title))
    return _sequence(rows, len(rows)) if changed else None


@dataclass(frozen=True, slots=True)
class Match:
    """A retained catalog identity and its supporting evidence."""

    provider: str
    album_id: str
    reason: str


@dataclass(frozen=True, slots=True)
class _Edition:
    number: str | None
    barcode: str | None
    day: date | None

    def evidence(self, incoming: "_Edition", *, same_artist: bool) -> str | None:
        if self.day and incoming.day and self.day != incoming.day:
            return None
        if self.number and incoming.number and self.number != incoming.number:
            return None
        if self.barcode and incoming.barcode:
            return "barcode" if self.barcode == incoming.barcode else None
        if self.number and self.number == incoming.number:
            return "catalog_number"
        if self.day and self.day == incoming.day and same_artist:
            return "artist_date"
        return None


@dataclass(frozen=True, slots=True)
class _Candidate:
    provider: str
    album_id: str
    artist: str | None
    sequence: bytes
    editions: tuple[_Edition, ...]


@dataclass(frozen=True, slots=True)
class Existing:
    """Index complete legacy albums by normalized title."""

    _by_title: dict[str, list[_Candidate]]

    def match(self, release: Release) -> Match | None:
        """Return a confirmed match or None on conflict or ambiguity."""
        candidates = self._by_title.get(_text(release.title))
        if not candidates:
            return None
        sequence = _sequence(
            ((t.disc, t.position, t.title) for t in release.tracks), len(release.tracks)
        )
        if sequence is None:
            return None
        guest_sequence = _guest_sequence(release)
        artist = _text(release.artist)
        incoming = _Edition(
            _number(release.number), _gtin(release.barcode), _day(release.date)
        )
        matches: set[Match] = set()
        for album in candidates:
            same = bool(
                artist and artist not in _GENERIC_ARTISTS and artist == album.artist
            )
            if sequence != album.sequence and not (
                same and guest_sequence == album.sequence
            ):
                continue
            for edition in album.editions:
                if reason := edition.evidence(incoming, same_artist=same):
                    matches.add(Match(album.provider, album.album_id, reason))

        # Prefer stronger evidence before breaking cross-site ties.
        # Multiple albums on one site may still be distinct editions.
        for reason in _EVIDENCE:
            tied = [item for item in matches if item.reason == reason]
            if not tied:
                continue
            if len({item.provider for item in tied}) != len(tied):
                return None
            return min(tied, key=lambda item: _PROVIDERS.index(item.provider))
        return None


def load_existing(db: sqlite3.Connection) -> Existing:
    """Index the existing catalog using ordered scans, without writes.

    SQLite read failures propagate to the caller.
    """
    packages: dict[tuple[str, str], list[_Edition]] = defaultdict(list)
    for provider, album_id, number, barcode, day in db.execute(
        """SELECT provider, album_id, catalog_number, barcode, release_date
           FROM catalog_releases WHERE provider <> 'musicbrainz'"""
    ):
        packages[provider, album_id].append(
            _Edition(_number(number), _gtin(barcode), _day(day))
        )

    by_title: dict[str, list[_Candidate]] = defaultdict(list)
    rows = db.execute(
        """SELECT a.provider, a.album_id, a.title, a.album_artist,
                  a.catalog_number, a.release_date, a.track_count,
                  t.disc_number, t.track_number, t.title
           FROM catalog_albums AS a
           INNER JOIN catalog_tracks AS t USING (provider, album_id)
           WHERE a.provider <> 'musicbrainz' AND a.track_count > 0
           ORDER BY a.provider, a.album_id, t.disc_number, t.track_number"""
    )
    for key, tracks in groupby(rows, key=itemgetter(0, 1, 2, 3, 4, 5, 6)):
        provider, album_id, title, artist, catalog, released, count = key
        normalized = _text(title)
        if not normalized or provider not in _PROVIDERS:
            continue
        sequence = _sequence((row[7:10] for row in tracks), count)
        if sequence is None:
            continue
        number, day = _number(catalog), _day(released)
        editions = tuple(
            _Edition(item.number or number, item.barcode, item.day or day)
            for item in packages.get((provider, album_id), ())
        )
        by_title[normalized].append(
            _Candidate(
                provider,
                album_id,
                _text(artist) if artist else None,
                sequence,
                editions or (_Edition(number, None, day),),
            )
        )
    return Existing(by_title)
