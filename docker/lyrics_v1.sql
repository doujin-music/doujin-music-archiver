-- This migration applies only to data/lyrics/progress.db.
BEGIN IMMEDIATE;

CREATE TABLE songs (
    provider TEXT NOT NULL,
    song_id TEXT NOT NULL,
    checked_at INTEGER NOT NULL,
    PRIMARY KEY (provider, song_id)
) WITHOUT ROWID;

-- Keep unsigned upstream identifiers as decimal strings.
CREATE TABLE versions (
    provider TEXT NOT NULL,
    song_id TEXT NOT NULL,
    entry_id TEXT NOT NULL,
    language TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('original', 'translation')),
    source TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (provider, song_id, entry_id),
    FOREIGN KEY (provider, song_id) REFERENCES songs
) WITHOUT ROWID;

CREATE TABLE progress (
    provider TEXT PRIMARY KEY,
    next_start INTEGER NOT NULL DEFAULT 0 CHECK (next_start >= 0),
    scan_due INTEGER NOT NULL DEFAULT 0,
    head_start INTEGER NOT NULL DEFAULT 0 CHECK (head_start >= 0),
    head_due INTEGER NOT NULL DEFAULT 0,
    total INTEGER,
    pages INTEGER NOT NULL DEFAULT 0,
    rounds INTEGER NOT NULL DEFAULT 0,
    last_attempt INTEGER NOT NULL DEFAULT 0,
    last_success INTEGER NOT NULL DEFAULT 0,
    failures INTEGER NOT NULL DEFAULT 0,
    retry_at INTEGER NOT NULL DEFAULT 0,
    last_error TEXT
);

CREATE TABLE replay (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    due INTEGER NOT NULL
);

PRAGMA user_version = 1;
COMMIT;
