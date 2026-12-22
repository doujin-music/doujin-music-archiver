BEGIN IMMEDIATE;

CREATE TABLE song_retries (
    provider TEXT NOT NULL REFERENCES progress(provider),
    song_id TEXT NOT NULL,
    failures INTEGER NOT NULL DEFAULT 0 CHECK (failures >= 0),
    retry_at INTEGER NOT NULL,
    last_error TEXT NOT NULL,
    PRIMARY KEY (provider, song_id)
) WITHOUT ROWID;
CREATE INDEX song_retries_due ON song_retries(retry_at);

ALTER TABLE progress ADD COLUMN last_repair INTEGER NOT NULL DEFAULT 0;

-- Retry the legacy parser failure without moving either cursor or
-- releasing any HTTP cooldown. The shared request timestamp survives.
UPDATE progress SET failures = 0, retry_at = 0, last_error = NULL
WHERE last_error = '歌词语言标签无效';

PRAGMA user_version = 3;
COMMIT;
