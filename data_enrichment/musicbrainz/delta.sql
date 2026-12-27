-- Keep the baseline and the application's migration numbers intact.
CREATE TABLE IF NOT EXISTS mb_delta (
    sequence INTEGER PRIMARY KEY,
    first_sequence INTEGER NOT NULL UNIQUE,
    applied_at INTEGER NOT NULL,
    empty_packets TEXT NOT NULL,
    entities INTEGER NOT NULL,
    selected INTEGER NOT NULL,
    written INTEGER NOT NULL,
    reviewed INTEGER NOT NULL,
    CHECK(first_sequence>0 AND sequence>=first_sequence)
);
CREATE TABLE IF NOT EXISTS mb_review (
    sequence INTEGER NOT NULL REFERENCES mb_delta(sequence)
        DEFERRABLE INITIALLY DEFERRED,
    kind TEXT NOT NULL,
    id TEXT NOT NULL,
    reason TEXT NOT NULL,
    body TEXT,
    PRIMARY KEY(sequence,kind,id,reason)
) WITHOUT ROWID;
