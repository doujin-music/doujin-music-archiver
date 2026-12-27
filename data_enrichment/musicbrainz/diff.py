"""Preview MusicBrainz release changes without modifying either database."""

import argparse
import json
import sqlite3
from contextlib import closing
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Final

_COUNTS: Final = """
SELECT count(*) FILTER (WHERE old.id IS NULL),
       count(*) FILTER (WHERE old.fingerprint <> new.fingerprint),
       count(*) FILTER (WHERE old.fingerprint = new.fingerprint),
       (SELECT count(*) FROM main.mb_release) - count(old.id)
FROM releases.incoming AS new
LEFT JOIN main.mb_release AS old ON old.id = new.id
"""


@dataclass(frozen=True, slots=True)
class ReleaseDiff:
    """Release counts by MBID, independent of catalog album deduplication."""

    catalog_snapshot: str
    incoming_snapshot: str
    added: int
    changed: int
    unchanged: int
    missing_for_review: int


def _readonly(path: Path) -> str:
    return path.resolve(strict=True).as_uri() + "?mode=ro"


def preview(catalog: Path, releases: Path) -> ReleaseDiff:
    """Compare a merged catalog to a complete release stage.

    Raise ValueError for missing or ambiguous import markers.
    A missing MBID can mean the release left the Japanese subset.
    """
    with closing(sqlite3.connect(_readonly(catalog), uri=True)) as db:
        db.execute("PRAGMA query_only=ON")
        db.execute("ATTACH DATABASE ? AS releases", (_readonly(releases),))
        db.execute("BEGIN")
        if not db.execute(
            "SELECT 1 FROM releases.sqlite_schema WHERE type='table' AND name='finished'"
        ).fetchone():
            raise ValueError(f"发行中间库缺少完成标记 {releases}")
        incoming = db.execute(
            "SELECT snapshot FROM releases.finished LIMIT 2"
        ).fetchall()
        if len(incoming) != 1 or not incoming[0][0]:
            raise ValueError(f"发行中间库完成标记无效 {releases}")
        current = db.execute(
            "SELECT snapshot FROM main.mb_import ORDER BY sequence DESC LIMIT 1"
        ).fetchone()
        if not current or not current[0]:
            raise ValueError(f"目录库缺少已合并的快照 {catalog}")
        # Each MBID is unique, so subtracting matches avoids a second join.
        return ReleaseDiff(current[0], incoming[0][0], *db.execute(_COUNTS).fetchone())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("catalog", type=Path)
    parser.add_argument("releases", type=Path)
    args = parser.parse_args()
    try:
        print(
            json.dumps(asdict(preview(args.catalog, args.releases)), ensure_ascii=False)
        )
    except (OSError, ValueError, sqlite3.Error) as exc:
        parser.error(str(exc))
