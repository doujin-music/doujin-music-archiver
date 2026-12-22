-- Existing documents lack translated titles and structured credits.
INSERT OR IGNORE INTO catalog_search_pending (provider, album_id)
SELECT provider, album_id FROM catalog_albums;

CREATE TRIGGER search_album_translation AFTER UPDATE OF title_cn, title_en ON catalog_albums
WHEN (old.title_cn, old.title_en) IS NOT (new.title_cn, new.title_en)
BEGIN
    INSERT INTO catalog_search_pending VALUES (new.provider, new.album_id)
    ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER search_track_translation AFTER UPDATE OF title_cn, title_en ON catalog_tracks
WHEN (old.title_cn, old.title_en) IS NOT (new.title_cn, new.title_en)
BEGIN
    INSERT INTO catalog_search_pending VALUES (new.provider, new.album_id)
    ON CONFLICT DO NOTHING;
END;

CREATE TRIGGER search_album_credit_insert AFTER INSERT ON catalog_album_credits BEGIN
    INSERT INTO catalog_search_pending VALUES (new.provider, new.album_id)
    ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER search_album_credit_update AFTER UPDATE ON catalog_album_credits BEGIN
    INSERT INTO catalog_search_pending VALUES (new.provider, new.album_id), (old.provider, old.album_id)
    ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER search_album_credit_delete AFTER DELETE ON catalog_album_credits BEGIN
    INSERT INTO catalog_search_pending VALUES (old.provider, old.album_id)
    ON CONFLICT DO NOTHING;
END;

CREATE TRIGGER search_track_credit_insert AFTER INSERT ON catalog_track_credits BEGIN
    INSERT INTO catalog_search_pending VALUES (new.provider, new.album_id)
    ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER search_track_credit_update AFTER UPDATE ON catalog_track_credits BEGIN
    INSERT INTO catalog_search_pending VALUES (new.provider, new.album_id), (old.provider, old.album_id)
    ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER search_track_credit_delete AFTER DELETE ON catalog_track_credits BEGIN
    INSERT INTO catalog_search_pending VALUES (old.provider, old.album_id)
    ON CONFLICT DO NOTHING;
END;
PRAGMA user_version = 2;
