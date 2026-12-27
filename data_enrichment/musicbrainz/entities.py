"""Stage MusicBrainz artists, release groups and work relationships."""

import gzip
import json
import logging
import sqlite3
from itertools import batched
from pathlib import Path
from typing import Final

type _Record = dict[str, object]
type _Values = tuple[str | None, ...]

_LOG: Final = logging.getLogger(__name__)
_BATCH_SIZE: Final = 1_000
_WRITERS: Final = frozenset(
    {"composer", "lyricist", "writer", "librettist", "translator", "arranger"}
)
_INSERT: Final = {
    "artist": "INSERT INTO artist(id, name, kind, comment) VALUES (?, ?, ?, ?)",
    "release-group": (
        "INSERT INTO rg(id, title, kind, secondary, first_date) VALUES (?, ?, ?, ?, ?)"
    ),
    "work": "INSERT INTO work(id, title, languages, kind) VALUES (?, ?, ?, ?)",
}


def _record(value: object, field: str) -> _Record:
    if not isinstance(value, dict):
        raise TypeError(f"{field} 应为对象")
    return value


def _text(row: _Record, field: str) -> str | None:
    value = row.get(field)
    if value is None:
        return None
    if not isinstance(value, str) or "\0" in value:
        raise ValueError(f"{field} 应为文本")
    return value or None


def _required(row: _Record, field: str) -> str:
    value = _text(row, field)
    if value is None:
        raise ValueError(f"缺少 {field}")
    return value


def _joined(row: _Record, field: str) -> str | None:
    labels = row.get(field)
    if labels is None:
        return None
    if not isinstance(labels, list) or not all(isinstance(s, str) for s in labels):
        raise ValueError(f"{field} 应为文本数组")
    return ", ".join(dict.fromkeys(labels)) or None


def _relations(
    work: str, row: _Record, recordings: list[_Values], writers: list[_Values]
) -> None:
    relations = row.get("relations", [])
    if not isinstance(relations, list):
        raise TypeError("relations 应为数组")
    for item in relations:
        relation = _record(item, "relation")
        role = _required(relation, "type")
        if role == "performance":
            recording = _record(relation.get("recording"), "recording")
            recordings.append((_required(recording, "id"), work))
        elif role in _WRITERS:
            artist = _record(relation.get("artist"), "artist")
            writers.append(
                (work, _required(artist, "id"), role, _required(artist, "name"))
            )


def _entity(
    kind: str, row: _Record, recordings: list[_Values], writers: list[_Values]
) -> _Values:
    mbid = _required(row, "id")
    if kind == "artist":
        return (
            mbid,
            _required(row, "name"),
            _text(row, "type"),
            _text(row, "disambiguation"),
        )
    title = _required(row, "title")
    if kind == "release-group":
        return (
            mbid,
            title,
            _text(row, "primary-type"),
            _joined(row, "secondary-types"),
            _text(row, "first-release-date"),
        )
    _relations(mbid, row, recordings, writers)
    languages = _joined(row, "languages") or _text(row, "language")
    return mbid, title, languages, _text(row, "type")


def stage_entities(
    db: sqlite3.Connection, source: Path, counts: dict[str, int]
) -> None:
    """Stream filtered dumps into an empty stage, committing per entity.

    Raise ValueError on malformed rows or mismatched manifest counts.
    Duplicate entity IDs raise sqlite3.IntegrityError.
    """
    source = source.resolve()
    for kind, insert in _INSERT.items():
        path = (source / f"{kind}.jsonl.gz").resolve()
        if not path.is_relative_to(source):
            raise ValueError(f"{path} 在筛选目录之外")
        expected = counts[kind]
        total = 0
        with db, gzip.open(path, "rb") as stream:
            for batch in batched(stream, _BATCH_SIZE):
                recordings: list[_Values] = []
                writers: list[_Values] = []
                entities: list[_Values] = []
                for line in batch:
                    total += 1
                    try:
                        row = _record(json.loads(line), kind)
                        entities.append(_entity(kind, row, recordings, writers))
                    except (TypeError, ValueError) as exc:
                        raise ValueError(f"{path}:{total} {exc}") from exc
                db.executemany(insert, entities)
                if recordings:
                    db.executemany(
                        """INSERT INTO performance(recording, work) VALUES (?, ?)
                           ON CONFLICT(recording, work) DO NOTHING""",
                        recordings,
                    )
                if writers:
                    db.executemany(
                        """INSERT INTO writer(work, artist, role, name) VALUES (?, ?, ?, ?)
                           ON CONFLICT(work, artist, role) DO NOTHING""",
                        writers,
                    )
            if total != expected:
                raise ValueError(f"{path} 应有 {expected} 条记录，实际 {total} 条")
        _LOG.info("MusicBrainz %s 导入 %d 条记录", kind, total)
