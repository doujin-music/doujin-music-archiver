"""Read one MusicBrainz release at a time from the filtered JSONL dump."""

import json
import unicodedata
from collections.abc import Iterator
from typing import Final, NamedTuple

type _Row = dict[str, object]
_GTIN_LENGTHS: Final = frozenset({8, 12, 13, 14})
_MS_PER_SECOND: Final = 1_000


class Credit(NamedTuple):
    """A source artist MBID, printed credit and canonical artist name."""

    id: str
    name: str
    canonical: str
    kind: str | None


class Track(NamedTuple):
    """One occurrence of a recording, identified by the track MBID."""

    disc: int
    position: int
    title: str
    artist: str | None
    seconds: int | None
    id: str
    recording: str
    credits: tuple[Credit, ...]


class Release(NamedTuple):
    """One package with ordered tracks and its parent release group."""

    id: str
    group_id: str
    title: str
    artist: str
    number: str | None
    barcode: str | None
    date: str | None
    label: str | None
    media: str | None
    comment: str | None
    status: str | None
    front: bool
    credits: tuple[Credit, ...]
    tracks: tuple[Track, ...]


def _row(value: object, field: str) -> _Row:
    if not isinstance(value, dict):
        raise TypeError(f"{field} 应为对象")
    return value


def _items(row: _Row, field: str) -> Iterator[_Row]:
    items = row.get(field)
    if items is None:
        return
    if not isinstance(items, list):
        raise TypeError(f"{field} 应为数组")
    for item in items:
        yield _row(item, field)


def _text(row: _Row, field: str) -> str | None:
    value = row.get(field)
    if value is None:
        return None
    if not isinstance(value, str) or "\0" in value:
        raise ValueError(f"{field} 应为文本")
    return value.strip() or None


def _required(row: _Row, field: str) -> str:
    value = _text(row, field)
    if value is None:
        raise ValueError(f"缺少 MusicBrainz 字段 {field}")
    return value


def _title(row: _Row) -> str:
    # Keep intentionally blank titles, including ideographic spaces.
    value = row.get("title")
    if not isinstance(value, str) or "\0" in value:
        raise ValueError("title 应为标题文本")
    return value


def _credits(row: _Row) -> tuple[str, tuple[Credit, ...]]:
    parts: list[str] = []
    credits: dict[str, Credit] = {}
    for item in _items(row, "artist-credit"):
        artist = _row(item.get("artist"), "artist")
        mbid = _required(artist, "id")
        canonical = _required(artist, "name")
        name = _text(item, "name") or canonical
        join = item.get("joinphrase")
        if join is None:
            join = ""
        if not isinstance(join, str) or "\0" in join:
            raise ValueError("joinphrase 应为文本")
        # A single artist can appear under several names on the sleeve.
        parts.extend((name, join))
        if mbid not in credits:
            credits[mbid] = Credit(mbid, name, canonical, _text(artist, "type"))
    return "".join(parts).strip(), tuple(credits.values())


def _barcode(value: str | None) -> str | None:
    if not value:
        return None
    digits = "".join(unicodedata.normalize("NFKC", value).replace("-", "").split())
    if len(digits) not in _GTIN_LENGTHS or not digits.isascii() or not digits.isdigit():
        return None
    # Same GTIN checksum and all-zero exclusion as src/releases.rs.
    total = sum(int(c) * (3 if i % 2 else 1) for i, c in enumerate(reversed(digits)))
    return digits if total and total % 10 == 0 else None


def _label_info(row: _Row) -> tuple[str | None, str | None]:
    number = label = None
    for item in _items(row, "label-info"):
        candidate = _text(item, "catalog-number")
        if not number and candidate and candidate.lower() != "[none]":
            number = candidate
        if not label and item.get("label") is not None:
            name = _text(_row(item["label"], "label"), "name")
            if name and name.lower() != "[no label]":
                label = name
    return number, label


def _position(row: _Row, ordinal: int) -> int:
    position = row.get("position")
    if position is None:
        return ordinal
    if type(position) is not int or position < 1:
        raise ValueError(f"无效的 MusicBrainz 顺序号 {position!r}")
    return position


def _track(row: _Row, disc: int, position: int) -> Track:
    recording = _row(row.get("recording"), "recording")
    artist, credits = _credits(row if row.get("artist-credit") else recording)
    length = row.get("length")
    if length is not None and type(length) is not int:
        raise ValueError("length 应为毫秒整数")
    seconds = length // _MS_PER_SECOND if length is not None and length > 0 else None
    return Track(
        disc,
        position,
        _title(row),
        artist or None,
        seconds or None,
        _required(row, "id"),
        _required(recording, "id"),
        credits,
    )


def _tracks(medium: _Row, disc: int) -> Iterator[Track]:
    identifiers: set[str] = set()
    pregap = medium.get("pregap")
    if pregap is not None:
        gap = _track(_row(pregap, "pregap"), disc, 0)
        identifiers.add(gap.id)
        yield gap
    positions: set[int] = set()
    for ordinal, item in enumerate(_items(medium, "tracks"), 1):
        position = _position(item, ordinal)
        if position in positions:
            raise ValueError(f"第 {disc} 碟存在重复音轨位置 {position}")
        track = _track(item, disc, position)
        if track.id in identifiers:
            raise ValueError(f"第 {disc} 碟存在重复音轨 ID {track.id}")
        positions.add(position)
        identifiers.add(track.id)
        yield track
    # Some media also expose data tracks in the main track list.
    after = max(positions, default=0) + 1
    for item in _items(medium, "data-tracks"):
        if _required(item, "id") in identifiers:
            continue
        position = _position(item, after)
        track = _track(item, disc, after if position in positions else position)
        after = max(after, track.position + 1)
        positions.add(track.position)
        identifiers.add(track.id)
        yield track


def parse_release(line: bytes) -> Release:
    """Parse a UTF-8 JSONL line, retaining the release-specific credits.

    Raise TypeError for malformed containers and ValueError for
    invalid JSON, missing IDs or invalid positions.
    """
    row = _row(json.loads(line), "release")
    group = _row(row.get("release-group"), "release-group")
    artist, credits = _credits(row)
    if not credits:
        raise ValueError("发行记录缺少 artist-credit")
    number, label = _label_info(row)
    cover = row.get("cover-art-archive")
    front = cover is not None and _row(cover, "cover-art-archive").get("front") is True
    formats: dict[str, None] = {}
    tracks: list[Track] = []
    discs: set[int] = set()
    for ordinal, medium in enumerate(_items(row, "media"), 1):
        disc = _position(medium, ordinal)
        if disc in discs:
            raise ValueError(f"发行记录存在重复碟号 {disc}")
        discs.add(disc)
        if name := _text(medium, "format"):
            formats[name] = None
        tracks.extend(_tracks(medium, disc))
    return Release(
        _required(row, "id"),
        _required(group, "id"),
        _title(row),
        artist,
        number,
        _barcode(_text(row, "barcode")),
        _text(row, "date"),
        label,
        "+".join(formats) or None,
        _text(row, "disambiguation"),
        _text(row, "status"),
        front,
        credits,
        tuple(tracks),
    )
