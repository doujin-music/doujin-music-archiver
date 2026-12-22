"""Archive lyrics and publish them to current album tracks."""

import json
import sqlite3
from pathlib import Path
from typing import Final, NamedTuple

from lyric_page import Page

_REPLAY_BATCH: Final = 100
_MIGRATIONS: Final = ("lyrics_v1.sql", "lyrics_v2.sql", "lyrics_v3.sql")


def initialize_archive(state: sqlite3.Connection) -> None:
    """Migrate the worker database before opening a page transaction."""
    version = state.execute("PRAGMA user_version").fetchone()[0]
    if not 0 <= version <= len(_MIGRATIONS):
        raise RuntimeError(f"无法识别歌词归档版本 {version}，请核对服务器脚本")
    for name in _MIGRATIONS[version:]:
        script = Path(__file__).with_name(name)
        state.executescript(script.read_text(encoding="utf-8"))


def archive_page(
    state: sqlite3.Connection, provider: str, page: Page, checked_at: int
) -> None:
    """Save songs and texts in the caller's cursor transaction."""
    state.executemany(
        """INSERT INTO songs(provider, song_id, checked_at, filtered) VALUES (?, ?, ?, 1)
           ON CONFLICT DO UPDATE SET checked_at=excluded.checked_at, filtered=1
           WHERE songs.checked_at <= excluded.checked_at""",
        ((provider, song.song_id, checked_at) for song in page.songs),
    )
    # An empty response may mean restricted access. Keep prior texts.
    state.executemany(
        """INSERT INTO versions(
               provider, song_id, entry_id, language, kind, source, body
           )
           SELECT provider, song_id, ?, ?, ?, ?, ? FROM songs
           WHERE provider=? AND song_id=? AND checked_at=?
           ON CONFLICT DO UPDATE SET
               language=excluded.language, kind=excluded.kind,
               source=excluded.source, body=excluded.body
           WHERE (versions.language, versions.kind, versions.source, versions.body)
              IS NOT (excluded.language, excluded.kind, excluded.source, excluded.body)""",
        (
            (
                str(version.entry_id),
                version.language,
                version.kind,
                version.source,
                version.body,
                provider,
                song.song_id,
                checked_at,
            )
            for song in page.songs
            for version in song.versions
            if version.body.strip()
        ),
    )


class _Record(NamedTuple):
    provider: str
    song_id: str
    checked_at: int
    language: str | None = None
    kind: str | None = None
    source: str | None = None
    body: str | None = None


def _publish(catalog: sqlite3.Connection, rows: list[_Record], *, refresh: bool) -> int:
    if not rows:
        return 0
    # Check the live link and checkpoint in the write statement itself.
    # A new release invalidates the song checkpoint, so a replay may
    # fill missing positions but must not overwrite existing texts.
    with catalog:
        changed = catalog.executemany(
            """INSERT INTO catalog_lyrics(
                   provider, album_id, disc_number, track_number,
                   language, kind, source, body
               )
               SELECT t.provider, t.album_id, t.disc_number, t.track_number,
                      ?4, ?5, ?6, ?7
               FROM catalog_tracks AS t
               LEFT JOIN catalog_lyric_sync AS s
                   ON s.provider=t.provider AND s.song_id=t.song_id
               WHERE t.provider=?1 AND t.song_id=?2
                 AND (s.song_id IS NULL OR (?8 AND s.checked_at <= ?3))
               ON CONFLICT DO UPDATE SET body=excluded.body
               WHERE ?8 AND catalog_lyrics.body <> excluded.body""",
            ((*row, refresh) for row in rows if row.body and row.body.strip()),
        ).rowcount
        catalog.executemany(
            """INSERT INTO catalog_lyric_sync(provider, song_id, checked_at)
               SELECT ?1, ?2, ?3 WHERE EXISTS (
                   SELECT 1 FROM catalog_tracks WHERE provider=?1 AND song_id=?2
               )
               ON CONFLICT DO UPDATE SET checked_at=excluded.checked_at
               WHERE ?4 AND catalog_lyric_sync.checked_at < excluded.checked_at""",
            {(row.provider, row.song_id, row.checked_at, refresh) for row in rows},
        )
    return changed


def publish_page(
    catalog: sqlite3.Connection, provider: str, page: Page, checked_at: int
) -> int:
    """Commit a page and count changed lyric versions across tracks."""
    rows: list[_Record] = []
    for song in page.songs:
        if not song.versions:
            rows.append(_Record(provider, song.song_id, checked_at))
        for version in song.versions:
            rows.append(
                _Record(
                    provider,
                    song.song_id,
                    checked_at,
                    version.language,
                    version.kind,
                    version.source,
                    version.body,
                )
            )
    return _publish(catalog, rows, refresh=True)


def replay_missing(state: sqlite3.Connection, catalog: sqlite3.Connection) -> int:
    """Fill newly linked tracks in batches and count changes."""
    changed = 0
    cursor = ("", "")
    while True:
        # Keyset pagination uses catalog_tracks_song and releases each
        # read snapshot before the catalog writer starts.
        keys = catalog.execute(
            """SELECT DISTINCT t.provider, t.song_id FROM catalog_tracks AS t
               WHERE t.song_id IS NOT NULL AND (t.provider, t.song_id) > (?, ?)
                 AND NOT EXISTS (
                     SELECT 1 FROM catalog_lyric_sync AS s
                     WHERE s.provider=t.provider AND s.song_id=t.song_id
                 )
               ORDER BY t.provider, t.song_id LIMIT ?""",
            (*cursor, _REPLAY_BATCH),
        ).fetchall()
        if not keys:
            return changed
        cursor = keys[-1]
        # Pass only the bounded key list between the independent DBs.
        records = state.execute(
            """SELECT s.provider, s.song_id, s.checked_at,
                      v.language, v.kind, v.source, v.body
               FROM json_each(?) AS k
               INNER JOIN songs AS s
                   ON s.provider=json_extract(k.value, '$[0]')
                  AND s.song_id=json_extract(k.value, '$[1]')
               LEFT JOIN versions AS v
                   ON v.provider=s.provider AND v.song_id=s.song_id""",
            (json.dumps(keys),),
        )
        changed += _publish(catalog, [_Record(*row) for row in records], refresh=False)
