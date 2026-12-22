"""Export credits and fill verified gaps in a local catalog."""

import gzip
import json
import logging
import re
import sqlite3
from collections import Counter
from collections.abc import Iterator, Sequence
from contextlib import closing, contextmanager
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Final, TextIO

from .collect import Source
from .credits import AlbumDetails, SongDetails

_LOG: Final = logging.getLogger(__name__)
_PLACEHOLDER: Final = re.compile(
    r"unknown(?: artist)?|various(?: artists?)?|v\.?a\.?|none|n/?a|"
    r"未定|不明|佚名|未知|群星|オムニバス|[?？-]+",
    re.IGNORECASE,
)


@dataclass(frozen=True, slots=True)
class AlbumFill:
    """Missing credits on one release."""

    provider: str
    album_id: str
    title: str
    circle: str | None
    album_artist: str | None


@dataclass(frozen=True, slots=True)
class TrackFill:
    """Proposed additions for an exact track and source song ID."""

    provider: str
    album_id: str
    disc_number: int
    track_number: int
    title: str
    song_id: str
    artist: str | None
    duration_seconds: int | None


type Fill = AlbumFill | TrackFill


@contextmanager
def read_catalog(database: Path) -> Iterator[sqlite3.Connection]:
    """Open a consistent snapshot without creating a missing catalog."""
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        db.execute("PRAGMA query_only=ON")
        db.execute("BEGIN")
        yield db


def _name(text: str | None) -> str | None:
    if text and not _PLACEHOLDER.fullmatch(text) and any(c.isalpha() for c in text):
        return text
    return None


def _add_album(
    source: Source,
    album_id: str,
    detail: AlbumDetails,
    existing: tuple[str | None, str | None],
    changes: list[Fill],
) -> None:
    circle, artist = existing
    groups = {c.name for c in detail.credits if c.role == "circle"}
    group = _name(next(iter(groups))) if circle is None and len(groups) == 1 else None
    name = _name(detail.artist) if artist is None else None
    if group or name:
        changes.append(AlbumFill(source.provider, album_id, detail.title, group, name))


def _record_song(
    songs: dict[str, SongDetails], conflicts: set[str], song: SongDetails
) -> None:
    # One ID can occur on many albums. A newer revision supersedes an
    # earlier conflict, but inconsistent results at the same revision
    # cannot be resolved from release order.
    key = song.song_id
    old = songs.get(key)
    if old is None or old.version < song.version:
        songs[key] = song
        conflicts.discard(key)
    elif old.version == song.version and old != song:
        conflicts.add(key)


def _write(stream: TextIO, record: dict[str, object]) -> None:
    stream.write(json.dumps(record, ensure_ascii=False, separators=(",", ":")) + "\n")


def _export_site(
    db: sqlite3.Connection,
    source: Source,
    ready: set[str],
    files: tuple[TextIO, TextIO],
    changes: list[Fill],
) -> Counter[str]:
    albums, tracks = files
    provider = source.provider
    stats: Counter[str] = Counter()
    songs: dict[str, SongDetails] = {}
    conflicts: set[str] = set()
    rows = db.execute(
        """SELECT album_id, title, circle, album_artist FROM catalog_albums
           WHERE provider=? ORDER BY album_id""",
        (provider,),
    )
    for album_id, title, circle, artist in rows:
        if album_id not in ready:
            continue
        detail = source.load(album_id)
        if title == detail.title:
            _write(
                albums,
                {
                    "provider": provider,
                    "album_id": album_id,
                    "title": title,
                    "source": "album_detail",
                    "disc_type": detail.disc_type,
                    "version": detail.version,
                    "artist": detail.artist,
                    "credits": [asdict(c) for c in detail.credits],
                },
            )
            stats["albums"] += 1
            _add_album(source, album_id, detail, (circle, artist), changes)
        else:
            stats["album_title_mismatches"] += 1
        for track in detail.tracks:
            if track.song is not None:
                _record_song(songs, conflicts, track.song)

    stats["conflicting_song_ids"] = len(conflicts)
    rows = db.execute(
        """SELECT album_id, disc_number, track_number, title, song_id, artist, duration_seconds
           FROM catalog_tracks WHERE provider=? AND song_id IS NOT NULL
           ORDER BY album_id, disc_number, track_number""",
        (provider,),
    )
    for album_id, disc, track, title, song_id, artist, duration in rows:
        song = songs.get(song_id)
        if song is None or song_id in conflicts:
            continue
        _write(
            tracks,
            {
                "provider": provider,
                "album_id": album_id,
                "disc_number": disc,
                "track_number": track,
                "title": title,
                "source": "album_detail",
                **asdict(song),
            },
        )
        stats["tracks"] += 1
        stats["tracks_with_credits"] += bool(song.credits)
        stats.update({c.role for c in song.credits})
        name = _name(song.artist) if artist is None else None
        seconds = song.duration_seconds if duration is None else None
        if name or seconds:
            changes.append(
                TrackFill(
                    provider, album_id, disc, track, title, song_id, name, seconds
                )
            )
    return stats


def export_catalog(
    db: sqlite3.Connection, sources: Sequence[tuple[Source, set[str]]], output: Path
) -> tuple[list[Fill], dict[str, Counter[str]]]:
    """Export credits per provider to keep IDs separate."""
    changes: list[Fill] = []
    summary: dict[str, Counter[str]] = {}
    with (
        gzip.open(
            output / "voca-family-albums.jsonl.gz",
            "xt",
            encoding="utf-8",
            compresslevel=3,
        ) as albums,
        gzip.open(
            output / "voca-family-tracks.jsonl.gz",
            "xt",
            encoding="utf-8",
            compresslevel=3,
        ) as tracks,
    ):
        for source, ready in sources:
            _LOG.info("正在整理 %s 的曲目和署名", source.provider)
            summary[source.provider] = _export_site(
                db, source, ready, (albums, tracks), changes
            )
    with gzip.open(output / "changes.jsonl.gz", "xt", encoding="utf-8") as stream:
        for change in changes:
            _write(stream, {k: v for k, v in asdict(change).items() if v is not None})
    return changes, summary


def _apply(db: sqlite3.Connection, change: Fill) -> None:
    if isinstance(change, AlbumFill):
        result = db.execute(
            """UPDATE catalog_albums SET circle=COALESCE(circle, :circle),
                      album_artist=COALESCE(album_artist, :album_artist)
               WHERE provider=:provider AND album_id=:album_id AND title=:title
                 AND (:circle IS NULL OR circle IS NULL)
                 AND (:album_artist IS NULL OR album_artist IS NULL)""",
            asdict(change),
        )
    else:
        result = db.execute(
            """UPDATE catalog_tracks SET artist=COALESCE(artist, :artist),
                      duration_seconds=COALESCE(duration_seconds, :duration_seconds)
               WHERE provider=:provider AND album_id=:album_id AND title=:title
                 AND disc_number=:disc_number AND track_number=:track_number
                 AND song_id=:song_id AND (:artist IS NULL OR artist IS NULL)
                 AND (:duration_seconds IS NULL OR duration_seconds IS NULL)""",
            asdict(change),
        )
    if result.rowcount != 1:
        raise ValueError(
            f"曲库记录在导出后发生变化，已取消写入。请重跑 {change.provider}/{change.album_id}"
        )


def _verify(db: sqlite3.Connection) -> None:
    if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
        raise ValueError("SQLite 完整性检查失败，请先检查原库")
    if db.execute("PRAGMA foreign_key_check").fetchone() is not None:
        raise ValueError("曲库存在外键错误，请先检查原库")


def apply_catalog(database: Path, output: Path, changes: Sequence[Fill]) -> None:
    """Back up the locked catalog before writing the batch.

    Failed checks roll back the entire transaction.
    """
    if not changes:
        return
    backup = output / "cache-before.db"
    with closing(sqlite3.connect(database.as_uri() + "?mode=rw", uri=True)) as db, db:
        # A second reader can see committed WAL pages while the writer
        # reservation prevents changes between backup and update.
        db.execute("BEGIN IMMEDIATE")
        backup.touch(exist_ok=False)
        with read_catalog(database) as reader, closing(sqlite3.connect(backup)) as copy:
            reader.backup(copy)
            _verify(copy)
        _LOG.info("备份已校验 %s", backup)
        for change in changes:
            _apply(db, change)
        _verify(db)
