-- Songs can exist only on album tracks. Keep this separate from song sync.
CREATE TABLE catalog_lyric_sync (
    provider TEXT NOT NULL,
    song_id TEXT NOT NULL,
    checked_at INTEGER NOT NULL,
    PRIMARY KEY (provider, song_id)
) WITHOUT ROWID;

-- New releases of a previously checked song need a copy too.
CREATE TRIGGER catalog_lyrics_new_track AFTER INSERT ON catalog_tracks
WHEN new.song_id IS NOT NULL
BEGIN
    DELETE FROM catalog_lyric_sync WHERE provider = new.provider AND song_id = new.song_id;
END;

CREATE TRIGGER catalog_lyrics_new_link AFTER UPDATE OF song_id ON catalog_tracks
WHEN new.song_id IS NOT NULL AND old.song_id IS NOT new.song_id
BEGIN
    DELETE FROM catalog_lyric_sync WHERE provider = new.provider AND song_id = new.song_id;
END;

-- Positions are reused when an album's track list is corrected.
CREATE TRIGGER catalog_lyrics_replaced
AFTER UPDATE OF song_id, source_track_id ON catalog_tracks
WHEN (old.song_id IS NOT NULL AND old.song_id IS NOT new.song_id)
  OR (old.song_id IS NULL AND old.source_track_id IS NOT NULL
      AND new.source_track_id IS NOT NULL AND old.source_track_id <> new.source_track_id)
BEGIN
    DELETE FROM catalog_lyrics
    WHERE provider = new.provider AND album_id = new.album_id
      AND disc_number = new.disc_number AND track_number = new.track_number;
END;

INSERT INTO catalog_schema_migrations (version) VALUES (2);
