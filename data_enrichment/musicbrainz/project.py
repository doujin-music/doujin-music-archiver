"""Project staged MusicBrainz changes into the active catalog transaction."""

import sqlite3
from pathlib import Path
from typing import Final

from .merge import _run_sql

_SCRIPT: Final = Path(__file__).with_name("project.sql")
_CHANGES: Final = """
SELECT 1 FROM temp.incoming AS i
LEFT JOIN mb_release AS r ON r.id=i.id
WHERE r.fingerprint IS NOT i.fingerprint LIMIT 1
"""


def project_releases(db: sqlite3.Connection) -> int:
    """Apply incoming releases and return the number of changed MBIDs.

    The caller owns the transaction, temp.batch and temp.incoming.
    Ambiguous changes go to mb_review. SQL errors must roll back the
    enclosing batch, including its replication sequence.
    """
    if not db.in_transaction:
        raise ValueError("增量投影需要在同步事务内执行")
    if db.execute(_CHANGES).fetchone() is None:
        return 0
    _run_sql(db, _SCRIPT)
    count: int = db.execute("SELECT count(*) FROM temp.mb_plan").fetchone()[0]
    db.execute("DROP TABLE temp.mb_plan")
    return count
