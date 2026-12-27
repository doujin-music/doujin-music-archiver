-- Keep this import independent of the application's migration numbers.
CREATE TABLE mb_import (
    snapshot TEXT PRIMARY KEY,
    sequence INTEGER NOT NULL UNIQUE CHECK (sequence >= 0),
    imported_at INTEGER NOT NULL,
    schema_version INTEGER NOT NULL CHECK (schema_version = 1)
) WITHOUT ROWID;

CREATE TABLE mb_japan_artist (id TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TABLE mb_release_group (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    kind TEXT,
    secondary TEXT,
    first_date TEXT
) WITHOUT ROWID;

-- The catalog holds one track list. Preserve edition-specific identifiers
-- and alternate printed credits even when an old album wins the match.
CREATE TABLE mb_release (
    id TEXT PRIMARY KEY,
    group_id TEXT NOT NULL REFERENCES mb_release_group(id),
    layout BLOB NOT NULL,
    provider TEXT NOT NULL,
    album_id TEXT NOT NULL,
    reason TEXT NOT NULL,
    title TEXT NOT NULL,
    artist TEXT NOT NULL,
    number TEXT,
    barcode TEXT,
    date TEXT,
    label TEXT,
    media TEXT,
    comment TEXT,
    status TEXT,
    front INTEGER NOT NULL,
    artist_jp INTEGER NOT NULL,
    issued_jp INTEGER NOT NULL,
    fingerprint BLOB NOT NULL,
    alternate_credits TEXT,
    alternate_tracks TEXT,
    CHECK (artist_jp OR issued_jp),
    FOREIGN KEY (provider, album_id) REFERENCES catalog_albums
);
CREATE INDEX mb_release_album ON mb_release(provider, album_id);
CREATE INDEX mb_release_layout ON mb_release(group_id, layout);

-- A work can have several recordings, and a medley several works.
CREATE TABLE mb_work (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    languages TEXT,
    kind TEXT
) WITHOUT ROWID;
CREATE TABLE mb_performance (
    recording TEXT NOT NULL,
    work TEXT NOT NULL REFERENCES mb_work(id),
    PRIMARY KEY (recording, work)
) WITHOUT ROWID;
CREATE INDEX mb_performance_work ON mb_performance(work);
CREATE TABLE mb_writer (
    work TEXT NOT NULL REFERENCES mb_work(id),
    artist TEXT NOT NULL,
    role TEXT NOT NULL,
    name TEXT NOT NULL,
    PRIMARY KEY (work, artist, role)
) WITHOUT ROWID;
CREATE INDEX mb_writer_artist ON mb_writer(artist, role);
