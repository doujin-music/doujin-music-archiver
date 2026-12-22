-- A filtered offset addresses a different list. Preserve the old cursors
-- and keep request reservations, cooldowns and the archive across cutover.
BEGIN IMMEDIATE;

CREATE TABLE unfiltered_progress AS
SELECT provider, next_start, scan_due, head_start, head_due, total, pages,
       rounds, last_attempt, last_success, failures, retry_at, last_error
FROM progress;

UPDATE progress
SET next_start = 0, scan_due = 0, head_start = 0, head_due = 0,
    total = NULL, pages = 0, rounds = 0, last_success = 0;

ALTER TABLE songs ADD COLUMN filtered INTEGER NOT NULL DEFAULT 0
    CHECK (filtered IN (0, 1));

PRAGMA user_version = 2;
COMMIT;
