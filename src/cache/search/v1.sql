-- Only search reads use this projection. Existing CLI databases can keep
-- synchronizing without computing search text on every track write.
CREATE TABLE catalog_search (
    id INTEGER PRIMARY KEY,
    provider TEXT NOT NULL,
    album_id TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    circle TEXT,
    body TEXT NOT NULL,
    UNIQUE (provider, album_id)
);
CREATE INDEX catalog_search_circle ON catalog_search(circle) WHERE circle IS NOT NULL;
CREATE TABLE catalog_search_pending (
    provider TEXT NOT NULL,
    album_id TEXT NOT NULL,
    PRIMARY KEY (provider, album_id)
) WITHOUT ROWID;

INSERT INTO catalog_search_pending (provider, album_id)
SELECT provider, album_id FROM catalog_albums;

CREATE TRIGGER search_album_insert AFTER INSERT ON catalog_albums BEGIN
    INSERT INTO catalog_search_pending VALUES (new.provider, new.album_id)
    ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER search_album_update AFTER UPDATE OF title, circle, album_artist,
    catalog_number, event_name, updated_at ON catalog_albums
WHEN (old.title, old.circle, old.album_artist, old.catalog_number, old.event_name, old.updated_at)
  IS NOT (new.title, new.circle, new.album_artist, new.catalog_number, new.event_name, new.updated_at)
BEGIN
    INSERT INTO catalog_search_pending VALUES (new.provider, new.album_id)
    ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER search_album_delete AFTER DELETE ON catalog_albums BEGIN
    DELETE FROM catalog_search WHERE provider = old.provider AND album_id = old.album_id;
    DELETE FROM catalog_search_pending WHERE provider = old.provider AND album_id = old.album_id;
END;
CREATE TRIGGER search_track_insert AFTER INSERT ON catalog_tracks BEGIN
    INSERT INTO catalog_search_pending VALUES (new.provider, new.album_id)
    ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER search_track_update AFTER UPDATE OF title, artist, original_title,
    original_artist, original_work ON catalog_tracks
WHEN (old.title, old.artist, old.original_title, old.original_artist, old.original_work)
  IS NOT (new.title, new.artist, new.original_title, new.original_artist, new.original_work)
BEGIN
    INSERT INTO catalog_search_pending VALUES (new.provider, new.album_id)
    ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER search_track_delete AFTER DELETE ON catalog_tracks BEGIN
    INSERT INTO catalog_search_pending VALUES (old.provider, old.album_id)
    ON CONFLICT DO NOTHING;
END;

-- The projection already contains the normalized text. Store only
-- postings, without a second copy, positions, or token counts.
CREATE VIRTUAL TABLE catalog_search_fts USING fts5(
    body, content='catalog_search', content_rowid='id',
    tokenize='trigram case_sensitive 1', detail=none, columnsize=0
);
CREATE TRIGGER search_doc_insert AFTER INSERT ON catalog_search BEGIN
    INSERT INTO catalog_search_fts(rowid, body) VALUES (new.id, new.body);
END;
CREATE TRIGGER search_doc_update AFTER UPDATE OF body ON catalog_search
WHEN old.body <> new.body BEGIN
    INSERT INTO catalog_search_fts(catalog_search_fts, rowid, body)
    VALUES ('delete', old.id, old.body);
    INSERT INTO catalog_search_fts(rowid, body) VALUES (new.id, new.body);
END;
CREATE TRIGGER search_doc_delete AFTER DELETE ON catalog_search BEGIN
    INSERT INTO catalog_search_fts(catalog_search_fts, rowid, body)
    VALUES ('delete', old.id, old.body);
END;
PRAGMA user_version = 1;
