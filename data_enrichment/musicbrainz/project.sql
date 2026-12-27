-- Work only on changed MBIDs. Preserve the catalog identities already
-- published, even if a better-looking edition appears in a later packet.
CREATE TEMP TABLE mb_plan (
    id TEXT PRIMARY KEY, provider TEXT, album_id TEXT, reason TEXT,
    new_layout INTEGER, new_media INTEGER, conflict TEXT
) WITHOUT ROWID;
CREATE INDEX temp.mb_incoming_layout ON incoming(group_id,layout);

INSERT INTO mb_plan(id,provider,album_id,reason,new_layout,new_media,conflict)
SELECT i.id,coalesce(r.provider,i.target_provider),
       coalesce(r.album_id,i.target_album),coalesce(r.reason,i.reason),
       r.layout IS NOT i.layout,
       (r.media NOT IN ('Digital Media','Other')
        OR i.media NOT IN ('Digital Media','Other'))
       AND (r.media,r.comment,r.number,r.barcode,r.date)
           IS NOT (i.media,i.comment,i.number,i.barcode,i.date),
       CASE
           WHEN r.id IS NULL THEN NULL
           WHEN i.target_provider IS NOT NULL
             AND (i.target_provider,i.target_album)<>(r.provider,r.album_id)
             THEN 'catalog_target_changed'
           WHEN (r.group_id,r.layout)=(i.group_id,i.layout) THEN NULL
           WHEN r.reason<>'primary' THEN 'edition_needs_split'
           WHEN EXISTS (
               SELECT 1 FROM mb_release AS other
               WHERE other.provider=r.provider AND other.album_id=r.album_id
                 AND other.id<>r.id
           ) OR EXISTS (
               SELECT 1 FROM temp.incoming AS other
               WHERE other.group_id=r.group_id AND other.layout=r.layout
           ) THEN 'shared_album_changed'
           WHEN EXISTS (
               SELECT 1 FROM mb_release AS other
               WHERE other.group_id=i.group_id AND other.layout=i.layout
           ) OR EXISTS (
               SELECT 1 FROM temp.incoming AS other
               WHERE other.group_id=i.group_id AND other.layout=i.layout
                 AND other.id<>i.id
           ) THEN 'merge_published_albums'
           WHEN r.layout<>i.layout AND EXISTS (
               SELECT 1 FROM catalog_lyrics AS l
               WHERE l.provider=r.provider AND l.album_id=r.album_id
           ) THEN 'lyrics_on_changed_tracks'
       END
FROM temp.incoming AS i LEFT JOIN mb_release AS r ON r.id=i.id
WHERE r.fingerprint IS NOT i.fingerprint;

-- Prefer an existing layout. For a completely new layout use the
-- same evidence and edition order as the initial snapshot.
WITH candidates AS (
    SELECT DISTINCT i.group_id,i.layout,r.id,r.provider,r.album_id,r.reason,
           r.status,r.issued_jp,r.front,r.date,0 AS fresh
    FROM mb_plan AS p CROSS JOIN temp.incoming AS i ON i.id=p.id
    CROSS JOIN mb_release AS r ON r.group_id=i.group_id AND r.layout=i.layout
    WHERE p.provider IS NULL
    UNION ALL
    SELECT i.group_id,i.layout,i.id,p.provider,p.album_id,p.reason,
           i.status,i.issued_jp,i.front,i.date,1
    FROM mb_plan AS p INNER JOIN temp.incoming AS i ON i.id=p.id
    WHERE p.conflict IS NULL
), ranked AS (
    SELECT group_id,layout,coalesce(provider,'musicbrainz') AS source,
           coalesce(album_id,id) AS target,
           row_number() OVER (
               PARTITION BY group_id,layout
               ORDER BY fresh,provider IS NULL,
                        CASE reason WHEN 'primary' THEN 0 WHEN 'barcode' THEN 1
                             WHEN 'catalog_number' THEN 2 ELSE 3 END,
                        status='Official' DESC,issued_jp DESC,front DESC,
                        date IS NULL,date,id
           ) AS priority
    FROM candidates
)
UPDATE mb_plan AS p
SET provider=w.source,album_id=w.target,
    reason=CASE WHEN w.source='musicbrainz' AND w.target=p.id
                THEN 'primary' ELSE 'same_recordings' END
FROM ranked AS w INNER JOIN temp.incoming AS i
    ON w.group_id=i.group_id AND w.layout=i.layout
WHERE w.priority=1 AND p.id=i.id AND p.provider IS NULL;

-- An MBID alone is insufficient permission to replace a catalog entry
-- that was not managed by the initial snapshot or a previous packet.
UPDATE mb_plan AS p SET conflict='unmapped_catalog_album'
WHERE p.provider='musicbrainz' AND p.conflict IS NULL
  AND EXISTS (
      SELECT 1 FROM catalog_albums AS a
      WHERE a.provider=p.provider AND a.album_id=p.album_id
  ) AND NOT EXISTS (
      SELECT 1 FROM mb_release AS r WHERE r.id=p.album_id AND r.reason='primary'
  );

-- Do not replace locally curated credits with the source's printed list.
UPDATE mb_plan AS p SET conflict='additional_credits'
WHERE p.reason='primary' AND p.conflict IS NULL AND (
    EXISTS (SELECT 1 FROM catalog_album_credits AS c
            WHERE c.provider='musicbrainz' AND c.album_id=p.id
              AND c.source<>'release.artist-credit')
    OR EXISTS (SELECT 1 FROM catalog_track_credits AS c
               WHERE c.provider='musicbrainz' AND c.album_id=p.id
                 AND c.source<>'track.artist-credit')
);

-- The original import assigns edition labels in date/MBID order.
-- Capture the old database IDs before reordering physical packages.
CREATE TEMP TABLE mb_media_albums(album_id TEXT PRIMARY KEY) WITHOUT ROWID;
INSERT INTO mb_media_albums(album_id)
SELECT DISTINCT album_id FROM mb_plan
WHERE provider='musicbrainz' AND new_media AND conflict IS NULL;
CREATE TEMP VIEW mb_physical AS
SELECT r.album_id,r.id,r.number,r.barcode,r.media,r.date,
       row_number() OVER (PARTITION BY r.album_id ORDER BY r.date,r.id)
           ||' · '||coalesce(r.comment,r.media) AS edition
FROM mb_media_albums AS a CROSS JOIN mb_release AS r
    ON r.provider='musicbrainz' AND r.album_id=a.album_id
WHERE r.media IS NOT NULL AND r.media NOT IN ('Digital Media','Other');
CREATE TEMP TABLE mb_old_media(id TEXT PRIMARY KEY,release_id INTEGER UNIQUE);
INSERT INTO mb_old_media(id,release_id)
SELECT p.id,c.rowid FROM mb_physical AS p
LEFT JOIN catalog_releases AS c
    ON c.provider='musicbrainz' AND c.album_id=p.album_id AND c.edition=p.edition
   AND (c.catalog_number,c.barcode,c.media_type,c.release_date)
        IS (p.number,p.barcode,p.media,p.date);
-- Keep custom package records and third-party purchase links untouched.
DELETE FROM mb_media_albums
WHERE album_id IN (
    SELECT c.album_id FROM mb_media_albums AS a CROSS JOIN catalog_releases AS c
        ON c.provider='musicbrainz' AND c.album_id=a.album_id
    LEFT JOIN mb_old_media AS o ON o.release_id=c.rowid
    WHERE o.id IS NULL OR EXISTS (
        SELECT 1 FROM catalog_purchase_links AS l WHERE l.release_id=c.rowid
    )
    UNION
    SELECT p.album_id FROM mb_physical AS p
    INNER JOIN mb_old_media AS o ON o.id=p.id WHERE o.release_id IS NULL
);
UPDATE mb_plan SET conflict='physical_edition_conflict'
WHERE provider='musicbrainz' AND new_media AND conflict IS NULL
  AND album_id NOT IN (SELECT album_id FROM mb_media_albums);

INSERT INTO mb_review(sequence,kind,id,reason,body)
SELECT b.sequence,'release',p.id,p.conflict,NULL
FROM mb_plan AS p CROSS JOIN temp.batch AS b WHERE p.conflict IS NOT NULL;
DELETE FROM mb_plan WHERE conflict IS NOT NULL;
CREATE TEMP VIEW mb_primary AS
SELECT i.id,i.group_id,i.title,i.artist,i.number,i.date,i.front,i.comment,
       i.label,i.tracks,i.credits
FROM mb_plan AS p CROSS JOIN temp.incoming AS i ON i.id=p.id
WHERE p.reason='primary';

INSERT INTO catalog_albums(
    provider,album_id,title,album_artist,catalog_number,release_date,cover_url,
    track_count,source_url,updated_at,description,album_type,disc_count,label
)
SELECT 'musicbrainz',s.id,s.title,s.artist,s.number,s.date,
       CASE WHEN s.front THEN
           'https://coverartarchive.org/release/'||s.id||'/front-500' END,
       json_array_length(s.tracks),'https://musicbrainz.org/release/'||s.id,
       unixepoch(),s.comment,g.kind,
       (SELECT max(json_extract(t.value,'$[0]')) FROM json_each(s.tracks) AS t),s.label
FROM mb_primary AS s CROSS JOIN mb_release_group AS g ON g.id=s.group_id
WHERE true ON CONFLICT(provider,album_id) DO UPDATE SET
    title=excluded.title,album_artist=excluded.album_artist,
    catalog_number=excluded.catalog_number,release_date=excluded.release_date,
    cover_url=excluded.cover_url,track_count=excluded.track_count,
    updated_at=excluded.updated_at,description=excluded.description,
    album_type=excluded.album_type,disc_count=excluded.disc_count,label=excluded.label;

INSERT INTO mb_release(
    id,group_id,layout,provider,album_id,reason,title,artist,number,barcode,date,
    label,media,comment,status,front,artist_jp,issued_jp,fingerprint,
    alternate_credits,alternate_tracks
)
SELECT i.id,i.group_id,i.layout,p.provider,p.album_id,p.reason,i.title,i.artist,
       i.number,i.barcode,i.date,i.label,i.media,i.comment,i.status,i.front,
       i.artist_jp,i.issued_jp,i.fingerprint,
       CASE WHEN p.reason<>'primary' THEN i.credits END,
       CASE WHEN p.reason<>'primary' THEN i.tracks END
FROM mb_plan AS p CROSS JOIN temp.incoming AS i ON i.id=p.id
WHERE true ON CONFLICT(id) DO UPDATE SET
    group_id=excluded.group_id,layout=excluded.layout,title=excluded.title,
    artist=excluded.artist,number=excluded.number,barcode=excluded.barcode,
    date=excluded.date,label=excluded.label,media=excluded.media,
    comment=excluded.comment,status=excluded.status,front=excluded.front,
    artist_jp=excluded.artist_jp,issued_jp=excluded.issued_jp,
    fingerprint=excluded.fingerprint,alternate_credits=excluded.alternate_credits,
    alternate_tracks=excluded.alternate_tracks;

DELETE FROM catalog_releases
WHERE provider='musicbrainz' AND album_id IN (SELECT album_id FROM mb_media_albums);
INSERT INTO catalog_releases(
    rowid,provider,album_id,edition,catalog_number,barcode,media_type,release_date
)
SELECT o.release_id,'musicbrainz',p.album_id,p.edition,p.number,p.barcode,p.media,p.date
FROM mb_physical AS p LEFT JOIN mb_old_media AS o ON o.id=p.id
ORDER BY o.release_id IS NULL,o.release_id;

-- Replacing a recording through UPDATE fires the app's metadata reset
-- trigger. Remove displaced positions first, retaining unchanged ones.
CREATE TEMP TABLE mb_tracks (
    album TEXT,disc INTEGER,position INTEGER,track TEXT NOT NULL,
    PRIMARY KEY(album,disc,position)
) WITHOUT ROWID;
INSERT INTO mb_tracks(album,disc,position,track)
SELECT s.id,json_extract(t.value,'$[0]'),json_extract(t.value,'$[1]'),t.value
FROM mb_primary AS s CROSS JOIN json_each(s.tracks) AS t;
DELETE FROM catalog_track_credits
WHERE provider='musicbrainz' AND album_id IN (SELECT id FROM mb_primary);
DELETE FROM catalog_album_credits
WHERE provider='musicbrainz' AND album_id IN (SELECT id FROM mb_primary);
DELETE FROM catalog_tracks AS t
WHERE t.provider='musicbrainz'
  AND t.album_id IN (SELECT id FROM mb_plan WHERE reason='primary' AND new_layout)
  AND NOT EXISTS (
      SELECT 1 FROM mb_tracks AS n WHERE n.album=t.album_id
        AND n.disc=t.disc_number AND n.position=t.track_number
        AND json_extract(n.track,'$[6]')=t.song_id
  );
INSERT INTO catalog_tracks(
    provider,album_id,disc_number,track_number,title,artist,duration_seconds,
    source_track_id,song_id,duration_source,source_url
)
SELECT 'musicbrainz',album,disc,position,json_extract(track,'$[2]'),
       json_extract(track,'$[3]'),json_extract(track,'$[4]'),
       json_extract(track,'$[5]'),json_extract(track,'$[6]'),
       CASE WHEN json_extract(track,'$[4]') IS NOT NULL THEN 'track.length' END,
       'https://musicbrainz.org/recording/'||json_extract(track,'$[6]')
FROM mb_tracks WHERE true
ON CONFLICT(provider,album_id,disc_number,track_number) DO UPDATE SET
    title=excluded.title,artist=excluded.artist,
    duration_seconds=excluded.duration_seconds,source_track_id=excluded.source_track_id,
    duration_source=excluded.duration_source,source_url=excluded.source_url;

CREATE TEMP TABLE mb_credits AS
SELECT s.id AS album,NULL AS disc,NULL AS position,c.key AS ord,c.value AS credit
FROM mb_primary AS s CROSS JOIN json_each(s.credits) AS c
UNION ALL
SELECT t.album,t.disc,t.position,c.key,c.value
FROM mb_tracks AS t CROSS JOIN json_each(t.track,'$[7]') AS c;
INSERT INTO catalog_artists(provider,artist_id,name,artist_type,source_url)
SELECT 'musicbrainz',json_extract(credit,'$[0]'),json_extract(credit,'$[2]'),
       json_extract(credit,'$[3]'),
       'https://musicbrainz.org/artist/'||json_extract(credit,'$[0]')
FROM mb_credits WHERE true ON CONFLICT(provider,artist_id) DO NOTHING;
INSERT INTO catalog_album_credits(
    provider,album_id,artist_id,credited_name,role,sort_order,source
)
SELECT 'musicbrainz',album,json_extract(credit,'$[0]'),json_extract(credit,'$[1]'),
       'artist',ord,'release.artist-credit' FROM mb_credits WHERE disc IS NULL;
INSERT INTO catalog_track_credits(
    provider,album_id,disc_number,track_number,artist_id,credited_name,
    role,sort_order,source
)
SELECT 'musicbrainz',album,disc,position,json_extract(credit,'$[0]'),
       json_extract(credit,'$[1]'),'artist',ord,'track.artist-credit'
FROM mb_credits WHERE disc IS NOT NULL;

DROP TABLE mb_credits;
DROP TABLE mb_tracks;
DROP VIEW mb_primary;
DROP TABLE mb_old_media;
DROP VIEW mb_physical;
DROP TABLE mb_media_albums;
DROP INDEX temp.mb_incoming_layout;
