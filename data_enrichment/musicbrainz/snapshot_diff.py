"""Reduce a verified MusicBrainz snapshot to changes for the hourly importer."""

import hashlib
import json
import logging
import sqlite3
from collections import defaultdict
from collections.abc import Iterable, Iterator
from dataclasses import dataclass, field
from pathlib import Path
from typing import Final

from .archive import rows
from .entities import _entity, _Record, _record, _Values
from .japan import _credited, _in_japan
from .records import _items, parse_release
from .stage import _json, _Package

_LOG: Final = logging.getLogger(__name__)
_REPORT: Final = 100_000
_SCHEMA: Final = """
CREATE TABLE changes(
    kind TEXT NOT NULL, id TEXT NOT NULL, body TEXT NOT NULL,
    PRIMARY KEY(kind,id)
) WITHOUT ROWID
"""
type _Source = Iterator[tuple[str, _Record, str]]
type _Changes = Iterator[tuple[str, str]]


@dataclass(slots=True)
class _Selection:
    artists: set[str] = field(default_factory=set)
    groups: set[str] = field(default_factory=set)
    recordings: set[str] = field(default_factory=set)


def _source(folder: Path, sequence: int, kind: str) -> _Source:
    path = (folder / f"{kind}.tar.xz").resolve(strict=True)
    if not path.is_relative_to(folder):
        raise ValueError(f"快照路径越界 {path}")
    for count, (mbid, body) in enumerate(rows(path, sequence, kind), 1):
        if count % _REPORT == 0:
            _LOG.info("快照 %s 已核对 %d 条", kind, count)
        yield mbid, _record(json.loads(body), kind), body


def _missing(ids: Iterable[str]) -> _Changes:
    # ID-only records trigger possible_deletion review in japan._changes.
    for mbid in ids:
        yield mbid, _json({"id": mbid})


def _artists(db: sqlite3.Connection, source: _Source, selected: _Selection) -> _Changes:
    prior = {
        row[0]: row
        for row in db.execute(
            """SELECT artist_id,name,artist_type,description
               FROM catalog_artists WHERE provider='musicbrainz'"""
        )
    }
    for (mbid,) in db.execute("SELECT id FROM mb_japan_artist"):
        selected.artists.add(mbid)
        prior.setdefault(mbid, ())
    for mbid, row, body in source:
        old = prior.pop(mbid, None)
        was_jp = mbid in selected.artists
        is_jp = row.get("country") == "JP" or _in_japan(row.get("area"))
        if not is_jp and old is None:
            continue
        if is_jp:
            selected.artists.add(mbid)
        else:
            selected.artists.discard(mbid)
        if _entity("artist", row, [], []) != old or is_jp != was_jp:
            yield mbid, body
    yield from _missing(prior)


def _releases(
    db: sqlite3.Connection, source: _Source, selected: _Selection
) -> _Changes:
    prior = dict(db.execute("SELECT id,fingerprint FROM mb_release"))
    for mbid, row, body in source:
        old = prior.pop(mbid, None)
        artist_jp = _credited(row, selected.artists)
        issued_jp = row.get("country") == "JP" or any(
            _in_japan(event.get("area")) for event in _items(row, "release-events")
        )
        if not (artist_jp or issued_jp):
            if old is not None:
                yield mbid, body
            continue
        release = parse_release(body.encode())
        package = _Package(release, artist_jp, issued_jp)
        # stage._row hashes the package, including both selection flags.
        if hashlib.sha256(_json(package).encode()).digest() != old:
            selected.groups.add(release.group_id)
            selected.recordings.update(track.recording for track in release.tracks)
            yield mbid, body
    yield from _missing(prior)


def _groups(db: sqlite3.Connection, source: _Source, selected: _Selection) -> _Changes:
    prior = {
        row[0]: row
        for row in db.execute(
            "SELECT id,title,kind,secondary,first_date FROM mb_release_group"
        )
    }
    for mbid, row, body in source:
        old = prior.pop(mbid, None)
        if (
            old is None
            and mbid not in selected.groups
            and not _credited(row, selected.artists)
        ):
            continue
        if _entity("release-group", row, [], []) != old:
            yield mbid, body
    yield from _missing(prior)


def _works(db: sqlite3.Connection, source: _Source, selected: _Selection) -> _Changes:
    prior = {
        row[0]: row for row in db.execute("SELECT id,title,languages,kind FROM mb_work")
    }
    selected.recordings.update(
        row[0]
        for row in db.execute(
            """SELECT song_id FROM catalog_tracks
               WHERE provider='musicbrainz' AND song_id IS NOT NULL"""
        )
    )
    recordings: defaultdict[str, set[_Values]] = defaultdict(set)
    authors: defaultdict[str, set[_Values]] = defaultdict(set)
    for link in db.execute("SELECT recording,work FROM mb_performance"):
        recordings[link[1]].add(link)
    for link in db.execute("SELECT work,artist,role,name FROM mb_writer"):
        authors[link[0]].add(link)

    for mbid, row, body in source:
        old = prior.pop(mbid, None)
        performances: list[_Values] = []
        writers: list[_Values] = []
        values = _entity("work", row, performances, writers)
        languages = values[2]
        if old is None:
            language_jp = row.get("language") == "jpn" or (
                languages is not None and "jpn" in languages.split(", ")
            )
            if not (
                language_jp
                or any(writer[1] in selected.artists for writer in writers)
                or any(link[0] in selected.recordings for link in performances)
            ):
                continue
        if old != values or (
            "relations" in row
            and (
                recordings.pop(mbid, set()) != set(performances)
                or authors.pop(mbid, set()) != set(writers)
            )
        ):
            yield mbid, body
    yield from _missing(prior)


def build_diff(
    catalog: sqlite3.Connection, stage: sqlite3.Connection, folder: Path, sequence: int
) -> None:
    """Compare four verified archives against a read-only catalog snapshot.

    Pass a fresh staging database. Each entity commits only after fully
    reading its archive. Discard incomplete stages on I/O or validation
    errors, and publish only after all four scans succeed.
    """
    folder = folder.resolve(strict=True)
    stage.execute(_SCHEMA)
    selected = _Selection()
    for kind, compare in (
        ("artist", _artists),
        ("release", _releases),
        ("release-group", _groups),
        ("work", _works),
    ):
        _LOG.info("开始核对快照 %s", kind)
        changes = compare(catalog, _source(folder, sequence, kind), selected)
        with stage:
            result = stage.executemany(
                "INSERT INTO changes(kind,id,body) VALUES (?,?,?)",
                ((kind, mbid, body) for mbid, body in changes),
            )
        _LOG.info("快照 %s 已写入 %d 条变更", kind, result.rowcount)
