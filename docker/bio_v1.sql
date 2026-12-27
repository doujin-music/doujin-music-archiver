BEGIN IMMEDIATE;
CREATE TABLE providers (
    provider TEXT PRIMARY KEY,
    next_scan INTEGER NOT NULL DEFAULT 0,
    next_request INTEGER NOT NULL DEFAULT 0,
    last_attempt INTEGER NOT NULL DEFAULT 0,
    failures INTEGER NOT NULL DEFAULT 0,
    last_error TEXT
) WITHOUT ROWID;

CREATE TABLE queue (
    provider TEXT NOT NULL REFERENCES providers(provider),
    artist_id TEXT NOT NULL,
    credits INTEGER NOT NULL,
    checked_at INTEGER,
    due INTEGER NOT NULL DEFAULT 0,
    failed INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(provider, artist_id)
) WITHOUT ROWID;
CREATE INDEX queue_due ON queue(provider, due, credits DESC, artist_id);

CREATE TABLE biographies (
    provider TEXT NOT NULL,
    artist_id TEXT NOT NULL,
    body TEXT NOT NULL CHECK(length(trim(body)) > 0),
    source_url TEXT NOT NULL,
    language TEXT,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY(provider, artist_id),
    FOREIGN KEY(provider, artist_id) REFERENCES queue(provider, artist_id)
) WITHOUT ROWID;
PRAGMA user_version=1;
COMMIT;
