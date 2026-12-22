-- Deliberately independent of the search projection's PRAGMA user_version.
ALTER TABLE catalog_albums ADD COLUMN title_cn TEXT;
ALTER TABLE catalog_albums ADD COLUMN title_en TEXT;
ALTER TABLE catalog_albums ADD COLUMN description TEXT;
ALTER TABLE catalog_albums ADD COLUMN album_type TEXT;
ALTER TABLE catalog_albums ADD COLUMN disc_count INTEGER CHECK (disc_count > 0);
ALTER TABLE catalog_albums ADD COLUMN duration_seconds INTEGER CHECK (duration_seconds > 0);
ALTER TABLE catalog_albums ADD COLUMN duration_raw TEXT;
ALTER TABLE catalog_albums ADD COLUMN label TEXT;
ALTER TABLE catalog_albums ADD COLUMN publisher TEXT;
ALTER TABLE catalog_albums ADD COLUMN metadata_version INTEGER;

ALTER TABLE catalog_tracks ADD COLUMN title_cn TEXT;
ALTER TABLE catalog_tracks ADD COLUMN title_en TEXT;
ALTER TABLE catalog_tracks ADD COLUMN track_type TEXT;
ALTER TABLE catalog_tracks ADD COLUMN description TEXT;
ALTER TABLE catalog_tracks ADD COLUMN source_track_id TEXT;
ALTER TABLE catalog_tracks ADD COLUMN duration_source TEXT;
ALTER TABLE catalog_tracks ADD COLUMN source_url TEXT;
ALTER TABLE catalog_tracks ADD COLUMN metadata_version INTEGER;
CREATE INDEX catalog_tracks_song ON catalog_tracks(provider, song_id) WHERE song_id IS NOT NULL;

CREATE TABLE catalog_artists (
    provider TEXT NOT NULL,
    artist_id TEXT NOT NULL CHECK (artist_id <> ''),
    name TEXT NOT NULL CHECK (name <> ''),
    artist_type TEXT,
    image_url TEXT,
    description TEXT,
    source_url TEXT,
    PRIMARY KEY (provider, artist_id)
) WITHOUT ROWID;

CREATE TABLE catalog_album_credits (
    provider TEXT NOT NULL,
    album_id TEXT NOT NULL,
    artist_id TEXT,
    credited_name TEXT NOT NULL CHECK (credited_name <> ''),
    role TEXT NOT NULL CHECK (role <> ''),
    raw_role TEXT,
    sort_order INTEGER NOT NULL CHECK (sort_order >= 0),
    source TEXT NOT NULL CHECK (source <> ''),
    PRIMARY KEY (provider, album_id, sort_order),
    FOREIGN KEY (provider, album_id) REFERENCES catalog_albums ON DELETE CASCADE,
    FOREIGN KEY (provider, artist_id) REFERENCES catalog_artists
) WITHOUT ROWID;
CREATE INDEX album_credits_artist ON catalog_album_credits(provider, artist_id)
    WHERE artist_id IS NOT NULL;

-- A linked song is optional. A track is identified by its album position.
CREATE TABLE catalog_track_credits (
    provider TEXT NOT NULL,
    album_id TEXT NOT NULL,
    disc_number INTEGER NOT NULL,
    track_number INTEGER NOT NULL,
    artist_id TEXT,
    credited_name TEXT NOT NULL CHECK (credited_name <> ''),
    role TEXT NOT NULL CHECK (role <> ''),
    raw_role TEXT,
    sort_order INTEGER NOT NULL CHECK (sort_order >= 0),
    source TEXT NOT NULL CHECK (source <> ''),
    PRIMARY KEY (provider, album_id, disc_number, track_number, sort_order),
    FOREIGN KEY (provider, album_id, disc_number, track_number)
        REFERENCES catalog_tracks ON DELETE CASCADE,
    FOREIGN KEY (provider, artist_id) REFERENCES catalog_artists
) WITHOUT ROWID;
CREATE INDEX track_credits_artist ON catalog_track_credits(provider, artist_id)
    WHERE artist_id IS NOT NULL;

CREATE TABLE catalog_lyrics (
    provider TEXT NOT NULL,
    album_id TEXT NOT NULL,
    disc_number INTEGER NOT NULL,
    track_number INTEGER NOT NULL,
    language TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('original','translation','timeline')),
    source TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (provider, album_id, disc_number, track_number, language, kind, source),
    FOREIGN KEY (provider, album_id, disc_number, track_number)
        REFERENCES catalog_tracks ON DELETE CASCADE
) WITHOUT ROWID;

CREATE TABLE catalog_backfill_progress (
    task_key TEXT PRIMARY KEY,
    next_offset INTEGER NOT NULL CHECK (next_offset >= 0),
    fingerprint BLOB
) WITHOUT ROWID;

-- An edit may replace the recording at a given position.
CREATE TRIGGER catalog_track_replaced AFTER UPDATE OF song_id ON catalog_tracks
WHEN old.song_id IS NOT NULL AND old.song_id IS NOT new.song_id
BEGIN
    DELETE FROM catalog_backfill_progress
        WHERE task_key = new.provider || ':detail:v1:' || new.album_id;
    DELETE FROM catalog_track_credits WHERE provider = new.provider AND album_id = new.album_id
        AND disc_number = new.disc_number AND track_number = new.track_number;
    UPDATE catalog_tracks SET metadata_version = NULL, source_track_id = NULL, source_url = NULL,
        title_cn = NULL, title_en = NULL, description = NULL, track_type = NULL, duration_source = NULL
    WHERE provider = new.provider AND album_id = new.album_id
        AND disc_number = new.disc_number AND track_number = new.track_number;
END;

INSERT INTO catalog_schema_migrations(version) VALUES (1);
