-- Keep the queried album's spelling for aliases and merge repeated track credits.
WITH source AS (
    SELECT artist_id, role, credited_name
    FROM catalog_album_credits
    WHERE provider = ?1 AND album_id = ?2 AND artist_id IS NOT NULL
    UNION ALL
    SELECT artist_id, role, credited_name
    FROM catalog_track_credits
    WHERE provider = ?1 AND album_id = ?2 AND artist_id IS NOT NULL
),
credits AS (
    SELECT artist_id, role, MIN(credited_name) AS name,
           CASE
               WHEN role IN ('composer', 'arranger', 'vocalist', 'lyricist', 'producer', 'remixer') THEN 5
               WHEN role IN ('artist', 'instrumentalist', 'band', 'voice_actor', 'choir', 'backing_vocals') THEN 3
               WHEN role = 'circle' THEN 2
               ELSE 1
           END AS weight
    FROM source
    WHERE role NOT IN ('subject', 'original_work', 'publisher', 'distributor')
    GROUP BY artist_id, role
),
-- Drive each lookup from the small set of linked contributors. An album credit
-- can match a track credit, and UNION removes duplicates across tracks.
matches AS (
    SELECT c.album_id, s.artist_id, s.role, s.name, s.weight
    FROM credits AS s
    CROSS JOIN catalog_album_credits AS c INDEXED BY album_credits_artist
    WHERE c.provider = ?1 AND c.artist_id = s.artist_id
      AND c.role = s.role AND c.album_id <> ?2
    UNION
    SELECT c.album_id, s.artist_id, s.role, s.name, s.weight
    FROM credits AS s
    CROSS JOIN catalog_track_credits AS c INDEXED BY track_credits_artist
    WHERE c.provider = ?1 AND c.artist_id = s.artist_id
      AND c.role = s.role AND c.album_id <> ?2
),
contributors AS (
    SELECT album_id, artist_id, role, name, weight,
           ROW_NUMBER() OVER (
               PARTITION BY album_id, artist_id ORDER BY weight DESC, role
           ) AS preference
    FROM matches
)
SELECT a.rowid,
       json_group_array(
           json_object('artist_id', c.artist_id, 'name', c.name, 'role', c.role)
           ORDER BY c.weight DESC, c.role, c.artist_id
       ) AS shared
FROM contributors AS c
CROSS JOIN catalog_albums AS a ON a.provider = ?1 AND a.album_id = c.album_id
WHERE c.preference = 1
GROUP BY a.rowid
ORDER BY SUM(c.weight) DESC,
         -- Break ties by release proximity. Use the start of a partial date.
         ABS(julianday(substr(a.release_key || '-01-01', 1, 10))
             - julianday(substr(?3 || '-01-01', 1, 10))) ASC NULLS LAST,
         a.release_key DESC, a.album_id
LIMIT ?4;
