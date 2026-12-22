"""Parse VocaDB-family album details without inferring track roles."""

import re
from collections.abc import Iterator
from dataclasses import dataclass
from typing import Final

type _Record = dict[str, object]
_ROLE_BOUNDARY: Final = re.compile(r"(?<!^)(?=[A-Z])")


@dataclass(frozen=True, slots=True)
class Credit:
    """One role under the credited name, with source evidence."""

    name: str
    role: str
    raw_role: str
    effective_roles: str
    categories: str
    artist_id: int | None
    artist_type: str | None
    support: bool | None


@dataclass(frozen=True, slots=True)
class SongDetails:
    """A specific song version and its credits."""

    song_id: str
    song_title: str
    version: int
    song_type: str | None
    artist: str | None
    duration_seconds: int | None
    credits: tuple[Credit, ...]


@dataclass(frozen=True, slots=True)
class TrackDetails:
    """An album entry, including tracks without a linked song."""

    disc_number: int
    track_number: int
    title: str
    song: SongDetails | None


@dataclass(frozen=True, slots=True)
class AlbumDetails:
    """Album-level credits and all track entries in source order."""

    title: str
    disc_type: str | None
    version: int
    credits: tuple[Credit, ...]
    tracks: tuple[TrackDetails, ...]
    artist: str | None = None


def _record(value: object, field: str) -> _Record:
    if not isinstance(value, dict):
        raise TypeError(f"{field} 应为对象")
    return value


def _items(row: _Record, field: str) -> Iterator[_Record]:
    values = row.get(field)
    if not isinstance(values, list):
        raise TypeError(f"缺少 {field} 或格式错误，需要带署名的专辑详情")
    for index, item in enumerate(values):
        yield _record(item, f"{field}[{index}]")


def _positive(value: object, field: str) -> int:
    if type(value) is not int or value <= 0:
        raise ValueError(f"{field} 应为正整数")
    return value


def _title(row: _Record) -> str:
    # Some source titles consist solely of ideographic spaces.
    title = row.get("name")
    if not isinstance(title, str) or "\0" in title:
        raise ValueError("name 应为标题文本")
    return title


def _optional_text(value: object, field: str) -> str | None:
    if value is None:
        return None
    if not isinstance(value, str) or "\0" in value:
        raise ValueError(f"{field} 应为文本")
    return value.strip() or None


def _required_text(row: _Record, field: str) -> str:
    value = _optional_text(row.get(field), field)
    if value is None:
        raise ValueError(f"缺少署名字段 {field}")
    return value


def _credits(row: _Record) -> Iterator[Credit]:
    for item in _items(row, "artists"):
        name = _required_text(item, "name")
        raw = _required_text(item, "roles")
        effective = (
            _required_text(item, "effectiveRoles") if "effectiveRoles" in item else raw
        )
        categories = _required_text(item, "categories")
        support = item.get("isSupport")
        if support is not None and not isinstance(support, bool):
            raise ValueError("isSupport 应为布尔值")
        artist_id = None
        artist_type = None
        if item.get("artist") is not None:
            artist = _record(item["artist"], "artist")
            artist_id = _positive(artist.get("id"), "artist.id")
            artist_type = _optional_text(artist.get("artistType"), "artistType")

        # Default denotes a category, never a more specific role.
        roles = categories if effective == "Default" else effective
        for part in roles.split(","):
            if not part.strip():
                raise ValueError("署名角色列表中含空值")
            yield Credit(
                name=name,
                role=_ROLE_BOUNDARY.sub("_", part.strip()).lower(),
                raw_role=raw,
                effective_roles=effective,
                categories=categories,
                artist_id=artist_id,
                artist_type=artist_type,
                support=support,
            )


def _song(value: object) -> SongDetails:
    song = _record(value, "song")
    seconds = song.get("lengthSeconds")
    if seconds is not None and (type(seconds) is not int or seconds < 0):
        raise ValueError("lengthSeconds 应为非负整数")
    return SongDetails(
        song_id=str(_positive(song.get("id"), "song.id")),
        song_title=_title(song),
        version=_positive(song.get("version"), "song.version"),
        song_type=_optional_text(song.get("songType"), "songType"),
        artist=_optional_text(song.get("artistString"), "artistString"),
        duration_seconds=seconds if seconds else None,
        credits=tuple(_credits(song)),
    )


def _track(row: _Record) -> TrackDetails:
    song = row.get("song")
    return TrackDetails(
        disc_number=_positive(row.get("discNumber"), "discNumber"),
        track_number=_positive(row.get("trackNumber"), "trackNumber"),
        title=_title(row),
        song=_song(song) if song is not None else None,
    )


def parse_album(provider: str, album_id: str, payload: object) -> AlbumDetails:
    """Parse a detail response for a specific provider and album ID.

    Return the original track sequence, including duplicate positions.
    Raise ValueError on malformed, incomplete or mismatched responses.
    """
    try:
        row = _record(payload, "album")
        if str(_positive(row.get("id"), "album.id")) != album_id:
            raise ValueError("响应中的 album.id 与请求不一致")
        return AlbumDetails(
            title=_title(row),
            disc_type=_optional_text(row.get("discType"), "discType"),
            version=_positive(row.get("version"), "album.version"),
            credits=tuple(_credits(row)),
            tracks=tuple(_track(track) for track in _items(row, "tracks")),
            artist=_optional_text(row.get("artistString"), "artistString"),
        )
    except (TypeError, ValueError) as exc:
        raise ValueError(f"{provider} 专辑 {album_id} 解析失败，{exc}") from exc
