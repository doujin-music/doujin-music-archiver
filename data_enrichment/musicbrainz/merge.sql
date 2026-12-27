-- A MusicBrainz group can contain bonus discs or different recordings.
-- Rank editions only within an identical ordered recording layout.
CREATE TEMP TABLE preferred (
    group_id TEXT, layout BLOB, id TEXT NOT NULL,
    provider TEXT, album_id TEXT, PRIMARY KEY (group_id,layout)
) WITHOUT ROWID;
INSERT INTO preferred(group_id,layout,id,provider,album_id)
SELECT group_id,layout,id,target_provider,target_album
FROM (
    SELECT group_id,layout,id,target_provider,target_album,
           row_number() OVER (
               PARTITION BY group_id,layout
               ORDER BY target_provider IS NULL,
                        CASE reason WHEN 'barcode' THEN 0 WHEN 'catalog_number' THEN 1 ELSE 2 END,
                        status='Official' DESC, issued_jp DESC, front DESC,
                        date IS NULL,date,id
           ) AS priority
    FROM releases.incoming
)
WHERE priority=1;

INSERT INTO mb_release_group(id,title,kind,secondary,first_date)
SELECT id,title,kind,secondary,first_date FROM entities.rg ORDER BY id;
INSERT INTO mb_work(id,title,languages,kind)
SELECT id,title,languages,kind FROM entities.work ORDER BY id;
INSERT INTO mb_performance(recording,work)
SELECT recording,work FROM entities.performance;
INSERT INTO mb_writer(work,artist,role,name)
SELECT work,artist,role,name FROM entities.writer;

CREATE TEMP VIEW selected AS
SELECT r.id,r.title,r.artist,r.number,r.date,r.label,r.front,r.comment,
       r.credits,r.tracks,r.group_id
FROM preferred AS p INNER JOIN releases.incoming AS r ON r.id=p.id
WHERE p.provider IS NULL;

INSERT INTO catalog_albums(
    provider,album_id,title,album_artist,catalog_number,release_date,cover_url,
    track_count,source_url,updated_at,description,album_type,disc_count,label
)
SELECT 'musicbrainz',s.id,s.title,s.artist,s.number,s.date,
       CASE WHEN s.front THEN 'https://coverartarchive.org/release/'||s.id||'/front-500' END,
       json_array_length(s.tracks),'https://musicbrainz.org/release/'||s.id,
       unixepoch(),s.comment,g.kind,
       (SELECT max(json_extract(t.value,'$[0]')) FROM json_each(s.tracks) AS t),
       s.label
FROM selected AS s INNER JOIN mb_release_group AS g ON g.id=s.group_id
ORDER BY s.id;

INSERT INTO mb_release(
    id,group_id,layout,provider,album_id,reason,title,artist,number,barcode,date,
    label,media,comment,status,front,artist_jp,issued_jp,fingerprint,
    alternate_credits,alternate_tracks
)
SELECT r.id,r.group_id,r.layout,
       coalesce(r.target_provider,p.provider,'musicbrainz'),
       coalesce(r.target_album,p.album_id,p.id),
       CASE WHEN r.reason IS NOT NULL THEN r.reason
            WHEN r.id<>p.id THEN 'same_recordings' ELSE 'primary' END,
       r.title,r.artist,r.number,r.barcode,r.date,r.label,r.media,r.comment,
       r.status,r.front,r.artist_jp,r.issued_jp,r.fingerprint,
       CASE WHEN p.provider IS NOT NULL OR r.id<>p.id THEN r.credits END,
       CASE WHEN p.provider IS NOT NULL OR r.id<>p.id THEN r.tracks END
FROM releases.incoming AS r
INNER JOIN preferred AS p ON p.group_id=r.group_id AND p.layout=r.layout;

-- Keep every release MBID even if the catalog has only one edition name.
-- The existing physical-media endpoint must not list digital downloads.
INSERT INTO catalog_releases(
    provider,album_id,edition,catalog_number,barcode,media_type,release_date
)
SELECT provider,album_id,
       row_number() OVER (PARTITION BY provider,album_id ORDER BY date,id)
           ||' · '||coalesce(comment,media),
       number,barcode,media,date
FROM mb_release
WHERE provider='musicbrainz' AND media IS NOT NULL
  AND media NOT IN ('Digital Media','Other');

-- Credit and track tuples follow the named fields in records.py.
-- Materialize the credit list once so profiles precede all foreign keys.
CREATE TEMP TABLE credit (
    album TEXT NOT NULL,disc INTEGER,position INTEGER,ord INTEGER NOT NULL,
    artist TEXT NOT NULL,name TEXT NOT NULL,canonical TEXT NOT NULL,kind TEXT
);
INSERT INTO credit(album,ord,artist,name,canonical,kind)
SELECT s.id,c.key,json_extract(c.value,'$[0]'),json_extract(c.value,'$[1]'),
       json_extract(c.value,'$[2]'),json_extract(c.value,'$[3]')
FROM selected AS s CROSS JOIN json_each(s.credits) AS c;
INSERT INTO credit(album,disc,position,ord,artist,name,canonical,kind)
SELECT s.id,json_extract(t.value,'$[0]'),json_extract(t.value,'$[1]'),c.key,
       json_extract(c.value,'$[0]'),json_extract(c.value,'$[1]'),
       json_extract(c.value,'$[2]'),json_extract(c.value,'$[3]')
FROM selected AS s CROSS JOIN json_each(s.tracks) AS t
CROSS JOIN json_each(t.value,'$[7]') AS c;

INSERT INTO mb_japan_artist(id) SELECT id FROM entities.artist;
INSERT INTO catalog_artists(provider,artist_id,name,artist_type,description,source_url)
SELECT 'musicbrainz',id,name,kind,comment,'https://musicbrainz.org/artist/'||id
FROM entities.artist ORDER BY id;
INSERT INTO catalog_artists(provider,artist_id,name,artist_type,source_url)
SELECT 'musicbrainz',artist,canonical,kind,'https://musicbrainz.org/artist/'||artist
FROM credit WHERE true ON CONFLICT(provider,artist_id) DO NOTHING;
INSERT INTO catalog_artists(provider,artist_id,name,source_url)
SELECT 'musicbrainz',artist,name,'https://musicbrainz.org/artist/'||artist
FROM mb_writer WHERE true ON CONFLICT(provider,artist_id) DO NOTHING;

INSERT INTO catalog_album_credits(
    provider,album_id,artist_id,credited_name,role,sort_order,source
)
SELECT 'musicbrainz',album,artist,name,'artist',ord,'release.artist-credit'
FROM credit WHERE disc IS NULL ORDER BY album,ord;

INSERT INTO catalog_tracks(
    provider,album_id,disc_number,track_number,title,artist,duration_seconds,
    source_track_id,song_id,duration_source,source_url
)
SELECT 'musicbrainz',s.id,json_extract(t.value,'$[0]'),json_extract(t.value,'$[1]'),
       json_extract(t.value,'$[2]'),json_extract(t.value,'$[3]'),json_extract(t.value,'$[4]'),
       json_extract(t.value,'$[5]'),json_extract(t.value,'$[6]'),
       CASE WHEN json_extract(t.value,'$[4]') IS NOT NULL THEN 'track.length' END,
       'https://musicbrainz.org/recording/'||json_extract(t.value,'$[6]')
FROM selected AS s CROSS JOIN json_each(s.tracks) AS t;

INSERT INTO catalog_track_credits(
    provider,album_id,disc_number,track_number,artist_id,credited_name,role,sort_order,source
)
SELECT 'musicbrainz',album,disc,position,artist,name,'artist',ord,'track.artist-credit'
FROM credit WHERE disc IS NOT NULL;
DROP TABLE credit;
DROP VIEW selected;
DROP TABLE preferred;
