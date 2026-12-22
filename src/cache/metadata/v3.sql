-- Keep the original provider text, including events and unknown dates.
-- A validated ISO prefix sorts before its more precise dates in ASC.
ALTER TABLE catalog_albums ADD COLUMN release_key TEXT GENERATED ALWAYS AS (
    CASE
        WHEN release_date GLOB '[0-9][0-9][0-9][0-9]'
            THEN release_date
        WHEN release_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]'
            AND substr(release_date, 6) BETWEEN '01' AND '12'
            THEN release_date
        WHEN release_date GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]'
            AND date(release_date, '+0 days') = release_date
            THEN release_date
    END
) VIRTUAL;

CREATE INDEX catalog_albums_release
    ON catalog_albums (release_key DESC, updated_at DESC, album_id DESC, provider);

INSERT INTO catalog_schema_migrations (version) VALUES (3);
