"""Apply the Japanese subset rules to one batch of MusicBrainz changes."""

import json
import sqlite3
from collections.abc import Iterator
from typing import Final

from .entities import _entity, _Record, _record, _required, _Values
from .match import Existing
from .records import _items, parse_release
from .stage import _INSERT, _Package, _row

_ARTIST_URL: Final = "https://musicbrainz.org/artist/"
_GROUP: Final = """
INSERT INTO mb_release_group(id,title,kind,secondary,first_date)
VALUES (?,?,?,?,?)
ON CONFLICT(id) DO UPDATE SET title=excluded.title,kind=excluded.kind,
    secondary=excluded.secondary,first_date=excluded.first_date
"""


def _review(db: sqlite3.Connection, kind: str, mbid: str, reason: str) -> None:
    db.execute(
        """INSERT INTO mb_review(sequence,kind,id,reason,body)
           SELECT b.sequence,c.kind,c.id,?,c.body
           FROM temp.batch AS b CROSS JOIN temp.changes AS c
           WHERE c.kind=? AND c.id=?""",
        (reason, kind, mbid),
    )


def _changes(db: sqlite3.Connection, kind: str) -> Iterator[tuple[str, _Record, str]]:
    for mbid, body in db.execute(
        "SELECT id,body FROM temp.changes WHERE kind=?", (kind,)
    ):
        row = _record(json.loads(body), kind)
        if _required(row, "id") != mbid:
            raise ValueError(f"{kind} 增量编号不匹配 {mbid}")
        if len(row) == 1 or row.get("deleted") is True:
            _review(db, kind, mbid, "possible_deletion")
            continue
        if kind in ("release", "release-group") and not isinstance(
            row.get("title"), str
        ):
            raise ValueError(f"{kind} 缺少标题 {mbid}")
        yield mbid, row, body


def _in_japan(area: object) -> bool:
    if area is None:
        return False
    codes = _record(area, "area").get("iso-3166-1-codes", [])
    if not isinstance(codes, list):
        raise TypeError("iso-3166-1-codes 应为数组")
    return "JP" in codes


def _credited(row: _Record, artists: set[str]) -> bool:
    return any(
        _required(_record(item.get("artist"), "artist"), "id") in artists
        for item in _items(row, "artist-credit")
    )


def _artists(db: sqlite3.Connection) -> set[str]:
    artists = {row[0] for row in db.execute("SELECT id FROM mb_japan_artist")}
    for mbid, row, _ in _changes(db, "artist"):
        values = _entity("artist", row, [], [])
        known = db.execute(
            """SELECT 1 FROM catalog_artists
               WHERE provider='musicbrainz' AND artist_id=?""",
            (mbid,),
        ).fetchone()
        was_jp = mbid in artists
        is_jp = row.get("country") == "JP" or _in_japan(row.get("area"))
        # The packet may omit older releases of a reclassified artist.
        if (known or was_jp) and was_jp != is_jp:
            _review(db, "artist", mbid, "artist_area_changed")
        if is_jp and not was_jp:
            db.execute("INSERT INTO mb_japan_artist(id) VALUES (?)", (mbid,))
            artists.add(mbid)
        elif was_jp and not is_jp:
            db.execute("DELETE FROM mb_japan_artist WHERE id=?", (mbid,))
            artists.remove(mbid)
        if is_jp or known:
            db.execute(
                """INSERT INTO catalog_artists(
                       provider,artist_id,name,artist_type,description,source_url)
                   VALUES ('musicbrainz',?,?,?,?,?)
                   ON CONFLICT(provider,artist_id) DO UPDATE SET
                       name=excluded.name,artist_type=excluded.artist_type,
                       description=excluded.description""",
                (*values, _ARTIST_URL + mbid),
            )
    return artists


def _releases(
    db: sqlite3.Connection, artists: set[str], existing: Existing
) -> tuple[dict[str, _Record], set[str]]:
    groups: dict[str, _Record] = {}
    recordings: set[str] = set()
    for mbid, row, body in _changes(db, "release"):
        if not row.get("artist-credit"):
            raise ValueError(f"发行记录缺少 artist-credit {mbid}")
        artist_jp = _credited(row, artists)
        issued_jp = row.get("country") == "JP" or any(
            _in_japan(event.get("area")) for event in _items(row, "release-events")
        )
        if not (artist_jp or issued_jp):
            if db.execute("SELECT 1 FROM mb_release WHERE id=?", (mbid,)).fetchone():
                _review(db, "release", mbid, "outside_japan")
            continue
        release = parse_release(body.encode())
        groups[release.group_id] = _record(row["release-group"], "release-group")
        recordings.update(track.recording for track in release.tracks)
        db.execute(_INSERT, _row(_Package(release, artist_jp, issued_jp), existing))
    return groups, recordings


def _groups(
    db: sqlite3.Connection, artists: set[str], embedded: dict[str, _Record]
) -> None:
    for mbid, row, _ in _changes(db, "release-group"):
        changed = embedded.pop(mbid, None)
        prior = db.execute(
            "SELECT kind FROM mb_release_group WHERE id=?", (mbid,)
        ).fetchone()
        if changed is None and not _credited(row, artists):
            if not prior:
                continue
            if (
                "artist-credit" in row
                and not db.execute(
                    "SELECT 1 FROM mb_release WHERE group_id=? LIMIT 1", (mbid,)
                ).fetchone()
            ):
                _review(db, "release-group", mbid, "outside_japan")
                continue
        values = _entity("release-group", row, [], [])
        db.execute(_GROUP, values)
        if prior and prior[0] != values[2]:
            db.execute(
                """UPDATE catalog_albums SET album_type=?
                   WHERE provider='musicbrainz' AND album_id IN (
                       SELECT id FROM mb_release WHERE group_id=? AND reason='primary'
                   )""",
                (values[2], mbid),
            )
    # An embedded release group is less complete than its own dump.
    for mbid, row in embedded.items():
        if not db.execute(
            "SELECT 1 FROM mb_release_group WHERE id=?", (mbid,)
        ).fetchone():
            db.execute(_GROUP, _entity("release-group", row, [], []))


def _relations(
    db: sqlite3.Connection,
    mbid: str,
    performances: list[_Values],
    writers: list[_Values],
) -> None:
    db.execute("DELETE FROM mb_performance WHERE work=?", (mbid,))
    db.execute("DELETE FROM mb_writer WHERE work=?", (mbid,))
    db.executemany(
        """INSERT INTO mb_performance(recording,work) VALUES (?,?)
           ON CONFLICT(recording,work) DO NOTHING""",
        performances,
    )
    db.executemany(
        """INSERT INTO mb_writer(work,artist,role,name) VALUES (?,?,?,?)
           ON CONFLICT(work,artist,role) DO NOTHING""",
        writers,
    )
    db.executemany(
        """INSERT INTO catalog_artists(provider,artist_id,name,source_url)
           VALUES ('musicbrainz',?,?,?||?)
           ON CONFLICT(provider,artist_id) DO NOTHING""",
        ((artist, name, _ARTIST_URL, artist) for _, artist, _, name in writers),
    )


def _works(db: sqlite3.Connection, artists: set[str], recordings: set[str]) -> None:
    for mbid, row, _ in _changes(db, "work"):
        performances: list[_Values] = []
        writers: list[_Values] = []
        values = _entity("work", row, performances, writers)
        languages = values[2]
        language_jp = row.get("language") == "jpn" or (
            languages is not None and "jpn" in languages.split(", ")
        )
        writer_jp = any(artist in artists for _, artist, _, _ in writers)
        if not (language_jp or writer_jp) and not any(
            recording in recordings
            or db.execute(
                """SELECT 1 FROM catalog_tracks
                   WHERE provider='musicbrainz' AND song_id=? LIMIT 1""",
                (recording,),
            ).fetchone()
            for recording, _ in performances
        ):
            if db.execute("SELECT 1 FROM mb_work WHERE id=?", (mbid,)).fetchone():
                _review(db, "work", mbid, "outside_japan")
            continue
        db.execute(
            """INSERT INTO mb_work(id,title,languages,kind) VALUES (?,?,?,?)
               ON CONFLICT(id) DO UPDATE SET title=excluded.title,
                   languages=excluded.languages,kind=excluded.kind""",
            values,
        )
        if "relations" in row:
            _relations(db, mbid, performances, writers)


def prepare_japan(db: sqlite3.Connection, existing: Existing) -> int:
    """Stage selected releases and related entities in the caller's transaction.

    Return the number of incoming releases. Malformed records and SQLite
    errors propagate so the caller can roll back the entire batch.
    """
    artists = _artists(db)
    groups, recordings = _releases(db, artists, existing)
    _groups(db, artists, groups)
    _works(db, artists, recordings)
    count: int = db.execute("SELECT count(*) FROM temp.incoming").fetchone()[0]
    return count
