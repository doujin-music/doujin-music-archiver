"""Export Bangumi credits from the local ZIP."""

import gzip
import json
import math
import re
import sqlite3
from collections import defaultdict
from collections.abc import Iterator
from pathlib import Path
from typing import Final, NotRequired, TypedDict
from zipfile import ZipFile

# Bangumi's music positions distinguish artist from vocalist.
# https://github.com/bangumi/common/blob/master/subject_staffs.yml
_ROLES: Final = {
    3001: "artist",
    3002: "producer",
    3003: "composer",
    3004: "label",
    3005: "original_work",
    3006: "lyricist",
    3007: "recording",
    3008: "arranger",
    3009: "illustrator",
    3010: "script",
    3011: "publisher",
    3012: "mastering",
    3013: "mixing",
    3014: "instrumentalist",
    3015: "vocalist",
    3016: "narration",
    3017: "vocal_editing",
    3018: "vocal_direction",
    3019: "guest",
    3020: "sound_director",
    3021: "choir",
    3022: "backing_vocals",
    3023: "designer",
}
_MUSIC: Final = 3
_TRACK_ROLES: Final = frozenset(
    {"artist", "composer", "lyricist", "arranger", "vocalist"}
)
_FIELDS: Final = re.compile(
    "中文名|艺术家|歌手|作曲|作词|作詞|作詩|编曲|編曲|演唱|歌|声乐|歌唱|表演者|"
    "主唱|Vocals?|歌詞作者|播放时长|时长|发售日期|发行日期|录音|厂牌|发行方|"
    "发行商|出版方|制作人|社团|サークル|Circle|碟片数量|版本特性|插图|母带制作|"
    "混音|乐器|合唱|和声|原作|客串|设计|品番|目录编号|编号|Catalog|特设|官方网站|vgmdb",
    re.IGNORECASE,
)
_TRACK_SPEC: Final = re.compile(r"(?:(\d{1,3})\.)?(\d{1,3})(?:[-~](\d{1,3}))?")
_LABELS: Final = {
    "lyricist": "作词 作詞 作詩 作詞者 词 詞 填词 lyrics lyricist lyric",
    "composer": "作曲 作曲者 曲 composition composer music",
    "arranger": "编曲 編曲 編曲者 arrangement arranger arrange",
    "vocalist": "主唱 演唱 歌 歌手 歌唱 声乐 vocal vocals singer",
}
_BY_LABEL: Final = {
    word: role for role, words in _LABELS.items() for word in words.split()
}
_LABEL: Final = "(?ai:" + "|".join(_BY_LABEL) + "|作[编編]曲)"
_SEPARATOR: Final = "[&＆・･／/、]"
_TAG: Final = re.compile(
    rf"(?:^|[\s、,，／/;；])({_LABEL}(?:\s*{_SEPARATOR}\s*{_LABEL})*)\s*[:：]\s*"
)
_BAD_NAME: Final = re.compile(
    r"[:：。；;\t<>{}]|作曲|編曲|编曲|作词|作詞|原曲|演唱|主唱"
)
_MAX_NAME: Final = 80
type _Row = dict[str, object]
type _Key = tuple[int, int, int]


class _Credit(TypedDict):
    name: str
    role: str
    source: NotRequired[str]
    person_id: NotRequired[int]
    position: NotRequired[int]
    appear_eps: NotRequired[str]
    raw_role: NotRequired[str]


def _rows(archive: ZipFile, member: str) -> Iterator[_Row]:
    filename = member + ".jsonlines"
    try:
        stream = archive.open(filename)
    except KeyError as exc:
        raise ValueError(f"Bangumi Archive 缺少 {filename}") from exc
    with stream:
        for number, line in enumerate(stream, 1):
            try:
                row: object = json.loads(line)
            except ValueError as exc:
                raise ValueError(f"{filename} 第 {number} 行 JSON 无效") from exc
            if not isinstance(row, dict) or not row:
                raise ValueError(f"{filename} 第 {number} 行应为非空对象")
            yield row


def _integer(row: _Row, field: str) -> int:
    value = row.get(field)
    if type(value) is not int:
        raise ValueError(f"Bangumi 字段 {field} 应为整数")
    return value


def _text(row: _Row, field: str) -> str:
    value = row.get(field)
    if not isinstance(value, str) or "\0" in value:
        raise ValueError(f"Bangumi 字段 {field} 应为字符串")
    return value


def _infobox(raw: str) -> dict[str, str]:
    fields: dict[str, list[str]] = defaultdict(list)
    for line in raw.splitlines():
        key, _, value = line.strip().lstrip("|").partition("=")
        key, value = key.strip(), value.strip()
        if _FIELDS.fullmatch(key) and value and not value.startswith("{"):
            fields[key].append(value)
    return {key: "\n".join(texts) for key, texts in fields.items()}


def _description(text: str) -> Iterator[_Credit]:
    for line in text.splitlines():
        tags = list(_TAG.finditer(line))
        for index, tag in enumerate(tags):
            end = tags[index + 1].start() if index + 1 < len(tags) else len(line)
            name = line[tag.end() : end].strip(" /／、，,;；\t　")
            if not name or len(name) > _MAX_NAME or _BAD_NAME.search(name):
                continue
            raw = tag[1]
            labels = re.split(
                _SEPARATOR,
                raw.replace("作編曲", "作曲/編曲").replace("作编曲", "作曲/编曲"),
            )
            for role in sorted({_BY_LABEL[label.strip().lower()] for label in labels}):
                yield _Credit(
                    name=name, role=role, source="episode.description", raw_role=raw
                )


def _people(archive: ZipFile, ids: set[int]) -> dict[int, list[_Credit]]:
    names = {_integer(p, "id"): _text(p, "name") for p in _rows(archive, "person")}
    staff: dict[int, list[_Credit]] = defaultdict(list)
    for link in _rows(archive, "subject-persons"):
        album = _integer(link, "subject_id")
        if album not in ids:
            continue
        person = _integer(link, "person_id")
        name = names.get(person)
        if not name or not name.strip():
            continue
        position = _integer(link, "position")
        staff[album].append(
            _Credit(
                person_id=person,
                name=name,
                role=_ROLES.get(position, "other"),
                position=position,
                appear_eps=_text(link, "appear_eps"),
            )
        )
    return staff


def _write_albums(
    db: sqlite3.Connection, archive: ZipFile, output: Path
) -> dict[int, list[_Credit]]:
    expected = {
        int(sid): title
        for sid, title in db.execute(
            "SELECT album_id, title FROM catalog_albums WHERE provider = 'bangumi'"
        )
    }
    staff = _people(archive, set(expected))
    matched: dict[int, list[_Credit]] = {}
    with gzip.open(
        output / "bangumi-albums.jsonl.gz", "xt", encoding="utf-8", compresslevel=5
    ) as dest:
        for row in _rows(archive, "subject"):
            sid = _integer(row, "id")
            if _integer(row, "type") != _MUSIC or sid not in expected:
                continue
            name = _text(row, "name")
            title = name if name.strip() else _text(row, "name_cn")
            if title != expected[sid]:
                continue
            if sid in matched:
                raise ValueError(f"Bangumi 音乐条目 {sid} 重复")
            matched[sid] = staff[sid]
            record = {
                "provider": "bangumi",
                "album_id": str(sid),
                "title": title,
                "infobox": _infobox(_text(row, "infobox")),
                "persons": staff[sid],
            }
            dest.write(
                json.dumps(record, ensure_ascii=False, separators=(",", ":")) + "\n"
            )
    return matched


def _positions(spec: str, discs: set[int]) -> Iterator[tuple[int, int]]:
    for part in re.split("[,，、]", spec):
        match = _TRACK_SPEC.fullmatch(part.strip())
        if not match:
            continue
        number, first, last = match.groups()
        if not number and discs != {1}:
            continue
        disc = int(number) if number else 1
        if disc in discs and int(first) > 0:
            for index in range(int(first), int(last or first) + 1):
                yield disc, index


def _relations(
    db: sqlite3.Connection, staff: dict[int, list[_Credit]]
) -> dict[_Key, list[_Credit]]:
    discs: dict[int, set[int]] = defaultdict(set)
    for sid, number in db.execute(
        "SELECT DISTINCT album_id, disc_number FROM catalog_tracks WHERE provider='bangumi'"
    ):
        discs[int(sid)].add(number)
    credits: dict[_Key, list[_Credit]] = defaultdict(list)
    for sid, people in staff.items():
        for person in people:
            if person["role"] not in _TRACK_ROLES or not person["appear_eps"].strip():
                continue
            credit = _Credit(**person, source="subject-persons")
            for disc, number in _positions(person["appear_eps"], discs[sid]):
                credits[sid, disc, number].append(credit)
    return credits


def _episodes(
    archive: ZipFile, ids: set[int], credits: dict[_Key, list[_Credit]]
) -> dict[_Key, tuple[int, str]]:
    matched: dict[_Key, tuple[int, str]] = {}
    seen: set[_Key] = set()
    for row in _rows(archive, "episode"):
        sid = _integer(row, "subject_id")
        if sid not in ids:
            continue
        number = row.get("ep")
        if number is None:
            number = row.get("sort")
        if (
            not isinstance(number, (float, int))
            or isinstance(number, bool)
            or not math.isfinite(number)
        ):
            raise ValueError(f"Bangumi 音乐条目 {sid} 曲号无效")
        # The Rust importer rounds and clamps the catalog key. Reject
        # collisions even if only one episode has a credit or a title.
        key = sid, max(_integer(row, "disc"), 1), max(int(number + 0.5), 1)
        if key in seen:
            matched.pop(key, None)
            continue
        seen.add(key)
        title = _text(row, "name")
        if _integer(row, "type") or number != key[2] or not title.strip():
            continue
        description = _text(row, "description")
        if description.strip():
            credits[key].extend(_description(description))
        if credits.get(key):
            matched[key] = _integer(row, "id"), title
    return matched


def _merge(credits: list[_Credit]) -> list[_Credit]:
    # Prefer explicit person links over potentially conflicting text.
    linked = {credit["role"] for credit in credits if "person_id" in credit}
    result: dict[tuple[str, int | str], _Credit] = {}
    for credit in credits:
        role = credit["role"]
        if role in linked and "person_id" not in credit:
            continue
        result[role, credit.get("person_id", credit["name"])] = credit
    return list(result.values())


def export_bangumi(
    db: sqlite3.Connection, archive: Path, output: Path
) -> tuple[int, int]:
    """Write album and track gzip JSONL into an empty output directory.

    Match the local catalog by provider, ID, track position and title.
    Return the number of albums and credited tracks. Invalid archive
    records raise ValueError. ZIP, SQLite and file errors propagate.
    """
    with ZipFile(archive) as bundle:
        staff = _write_albums(db, bundle, output)
        credits = _relations(db, staff)
        ids = set(staff)
        del staff
        episodes = _episodes(bundle, ids, credits)
    tracks = db.execute("""
        SELECT album_id, disc_number, track_number, title FROM catalog_tracks
        WHERE provider='bangumi' ORDER BY album_id, disc_number, track_number
    """)
    count = 0
    with gzip.open(
        output / "bangumi-tracks.jsonl.gz", "xt", encoding="utf-8", compresslevel=5
    ) as dest:
        for sid, disc, number, title in tracks:
            key = int(sid), disc, number
            if key not in episodes or episodes[key][1] != title:
                continue
            record = {
                "provider": "bangumi",
                "album_id": sid,
                "disc_number": disc,
                "track_number": number,
                "title": title,
                "episode_id": episodes[key][0],
                "credits": _merge(credits[key]),
            }
            dest.write(
                json.dumps(record, ensure_ascii=False, separators=(",", ":")) + "\n"
            )
            count += 1
    return len(ids), count
