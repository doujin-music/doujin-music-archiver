"""Build a new, offline catalog from a backup and two completed stages."""

import argparse
import logging
import sqlite3
from contextlib import closing
from pathlib import Path
from typing import Final

_LOG: Final = logging.getLogger(__name__)
_SQL: Final = Path(__file__).resolve().parent
_CATALOG_VERSION: Final = 4
_SEARCH_VERSION: Final = 2


def _run_sql(db: sqlite3.Connection, script: Path) -> None:
    # executescript commits pending writes in Python's legacy mode.
    statement = ""
    for line in script.read_text(encoding="utf-8").splitlines(keepends=True):
        if line.startswith("--"):
            continue
        statement += line
        if sqlite3.complete_statement(statement):
            _LOG.info("%s", statement.strip().splitlines()[0])
            db.execute(statement)
            statement = ""
    if statement.strip():
        raise ValueError(f"SQL 语句不完整 {script}")


def _snapshot(db: sqlite3.Connection) -> str:
    releases = db.execute("SELECT snapshot FROM releases.finished").fetchall()
    entities = db.execute("SELECT snapshot FROM entities.finished").fetchall()
    if len(releases) != 1 or releases != entities:
        raise ValueError("两份中间库的快照不一致或未完成")
    snapshot: str = releases[0][0]
    return snapshot


def _already_imported(db: sqlite3.Connection, snapshot: str, sequence: int) -> bool:
    if not db.execute(
        "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='mb_import'"
    ).fetchone():
        return False
    if db.execute("SELECT snapshot,sequence FROM mb_import").fetchall() == [
        (snapshot, sequence)
    ]:
        return True
    raise ValueError("库内已有其他 MusicBrainz 快照，请先核对增量，禁止重复全量写入")


def merge_into_copy(db: sqlite3.Connection, inputs: Path, sequence: int) -> bool:
    """Import one verified snapshot transactionally, returning False on replay.

    The caller supplies an idle offline copy. Inconsistent stages raise
    ValueError. SQLite errors roll back the schema, data and cursor.
    """
    if db.in_transaction:
        raise ValueError("合并前必须结束现有事务")
    db.execute("PRAGMA foreign_keys=ON")
    root = inputs.resolve(strict=True)
    attached: list[str] = []
    try:
        for name in ("entities", "releases"):
            stage = (root / f"{name}.db").resolve(strict=True)
            if not stage.is_relative_to(root):
                raise ValueError(f"中间库在输入目录之外 {stage}")
            db.execute("ATTACH DATABASE ? AS ?", (stage.as_uri() + "?mode=ro", name))
            attached.append(name)
        snapshot = _snapshot(db)
        if _already_imported(db, snapshot, sequence):
            return False
        with db:
            db.execute("BEGIN IMMEDIATE")
            _run_sql(db, _SQL / "v1.sql")
            _run_sql(db, _SQL / "merge.sql")
            if db.execute(
                """SELECT (SELECT count(*) FROM mb_release)
                       <> (SELECT count(*) FROM releases.incoming)"""
            ).fetchone() != (0,):
                raise ValueError("有发行记录未能关联到目录")
            db.execute(
                """INSERT INTO mb_import(snapshot,sequence,imported_at,schema_version)
                   VALUES (?,?,unixepoch(),1)""",
                (snapshot, sequence),
            )
        return True
    finally:
        for name in reversed(attached):
            db.execute("DETACH DATABASE ?", (name,))


def build_copy(baseline: Path, inputs: Path, output: Path, sequence: int) -> None:
    """Copy a read-only baseline into a new file before merging.

    Refuse incompatible schemas and pre-existing destination files.
    """
    with closing(sqlite3.connect(baseline.as_uri() + "?mode=ro", uri=True)) as source:
        version = source.execute(
            "SELECT max(version) FROM catalog_schema_migrations"
        ).fetchone()
        search = source.execute("PRAGMA user_version").fetchone()
        if version != (_CATALOG_VERSION,) or search != (_SEARCH_VERSION,):
            raise ValueError(f"目录或搜索版本不兼容 {version} / {search}")
        output.touch(exist_ok=False)
        with closing(sqlite3.connect(output, uri=True)) as db:
            source.backup(db, pages=4096)
            db.execute("PRAGMA journal_mode=DELETE")
            db.execute("PRAGMA cache_size=-1048576")
            db.execute("PRAGMA temp_store=MEMORY")
            imported = merge_into_copy(db, inputs, sequence)
            _LOG.info("合并完成" if imported else "快照已经导入，跳过")


if __name__ == "__main__":
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(message)s")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("inputs", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--sequence", type=int, required=True)
    args = parser.parse_args()
    build_copy(
        args.baseline.resolve(),
        args.inputs.resolve(),
        args.output.resolve(),
        args.sequence,
    )
