use anyhow::Result;
use doujin_music_archiver::cache::{CatalogAlbumFilters, MetadataCache, SearchField};
use rusqlite::Connection;
use tempfile::TempDir;

fn seed(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "INSERT INTO catalog_albums (
             provider, album_id, title, title_cn, track_count, updated_at
         ) VALUES ('touhoudb', '150', 'Lovelight', '光之爱', 2, 1),
                  ('touhoudb', '151', 'Another', NULL, 0, 2);
         INSERT INTO catalog_tracks (
             provider, album_id, disc_number, track_number, title, title_en, artist,
             original_artist
         ) VALUES ('touhoudb', '150', 1, 1, '苹果', 'Bad Apple!!', 'nomico', 'ZUN'),
                  ('touhoudb', '150', 1, 2, 'Rain', NULL, 'Haruka', NULL);
         INSERT INTO catalog_album_credits (
             provider, album_id, credited_name, role, raw_role, sort_order, source
         ) VALUES ('touhoudb', '150', 'Alice', 'designer', 'Designer', 0, 'album'),
                  ('touhoudb', '151', 'nomico', 'vocalist', 'Vocalist', 0, 'album');
         INSERT INTO catalog_track_credits (
             provider, album_id, disc_number, track_number, credited_name, role,
             raw_role, sort_order, source
         ) VALUES ('touhoudb', '150', 1, 1, 'nomico', 'vocalist', 'Vocalist', 0, 'song'),
                  ('touhoudb', '150', 1, 1, 'Haruka', 'lyricist', 'Lyricist', 1, 'song'),
                  ('touhoudb', '150', 1, 2, 'Rei', 'vocalist', 'Vocalist', 0, 'song')",
    )?;
    Ok(())
}

#[test]
fn role_and_artist_require_one_credit_on_one_track() -> Result<()> {
    let dir = TempDir::new()?;
    let path = dir.path().join("catalog.db");
    let cache = MetadataCache::open(&path)?;
    seed(&Connection::open(path)?)?;
    let search = |artist, role, keyword| {
        let filters = CatalogAlbumFilters {
            artist,
            keyword,
            ..Default::default()
        };
        cache.query_catalog_albums_by_role(filters, Some(role), 5, 0)
    };
    assert_eq!(search(Some("Haruka"), "vocalist", None)?.0, 0);
    assert_eq!(search(Some("ZUN"), "composer", None)?.0, 0);
    assert_eq!(search(Some("Haruka"), "lyricist", Some("Rain"))?.0, 0);
    assert_eq!(search(Some("Haruka"), "lyr", None)?.0, 0);
    assert_eq!(search(Some("Haruka"), "%", None)?.0, 0);
    let (count, albums) = search(Some(" HARUKA "), " Lyricist ", None)?;
    assert_eq!(count, 1);
    let hit = albums[0].search_match.as_ref().unwrap();
    assert_eq!(hit.field, SearchField::Artist);
    assert_eq!(hit.value, "Haruka");
    assert_eq!(hit.track.as_ref().unwrap().track_number, 1);
    assert_eq!(hit.track_count, 1);
    let (count, albums) = search(None, "vocalist", None)?;
    assert_eq!(count, 2);
    assert_eq!(albums[0].search_match.as_ref().unwrap().value, "nomico");
    assert_eq!(albums[1].search_match.as_ref().unwrap().track_count, 2);
    let (count, albums) = search(Some("Alice"), "designer", None)?;
    assert_eq!(count, 1);
    assert_eq!(albums[0].credits.len(), 1);
    let hit = albums[0].search_match.as_ref().unwrap();
    assert_eq!(hit.field, SearchField::AlbumArtist);
    assert_eq!(hit.value, "Alice");
    assert!(hit.track.is_none());
    Ok(())
}

#[test]
fn search_upgrades_v1_and_tracks_credit_and_translation_edits() -> Result<()> {
    let dir = TempDir::new()?;
    let path = dir.path().join("catalog.db");
    let cache = MetadataCache::open(&path)?;
    let conn = Connection::open(path)?;
    seed(&conn)?;
    conn.execute_batch(include_str!("../src/cache/search/v1.sql"))?;
    conn.execute(
        "INSERT INTO catalog_search (provider, album_id, updated_at, body)
         VALUES ('touhoudb', '150', 1, ?1)",
        ["obsolete\t\t\t\t\t"],
    )?;
    conn.execute("DELETE FROM catalog_search_pending", [])?;
    cache.refresh_search_index()?;
    assert_eq!(
        cache.query_catalog_albums(None, Some("obsolete"), 5, 0)?.0,
        0
    );
    for (keyword, expected) in [
        ("光之爱", "光之爱"),
        ("Bad Apple!!", "Bad Apple!!"),
        ("Alice", "Alice"),
        ("Alice Bad Apple!!", "Bad Apple!!"),
    ] {
        let (count, albums) = cache.query_catalog_albums(None, Some(keyword), 5, 0)?;
        assert_eq!(count, 1);
        assert_eq!(albums[0].search_match.as_ref().unwrap().value, expected);
    }
    let (_, albums) = cache.query_catalog_albums(None, None, 5, 0)?;
    assert_eq!(albums[1].title_cn.as_deref(), Some("光之爱"));
    assert_eq!(albums[1].credits.len(), 1);
    conn.execute_batch(
        "UPDATE catalog_album_credits SET credited_name = 'Beatrice' WHERE role = 'designer';
         DELETE FROM catalog_track_credits WHERE role = 'lyricist';
         UPDATE catalog_albums SET title_en = 'Bright' WHERE album_id = '151';
         UPDATE catalog_tracks SET title_cn = '初夏雨' WHERE track_number = 2",
    )?;
    for (keyword, expected) in [("Beatrice", 1), ("Alice", 0), ("Bright", 1), ("初夏雨", 1)] {
        assert_eq!(
            cache.query_catalog_albums(None, Some(keyword), 5, 0)?.0,
            expected
        );
    }
    let role_count = || {
        cache
            .query_catalog_albums_by_role(Default::default(), Some("lyricist"), 5, 0)
            .map(|page| page.0)
    };
    assert_eq!(role_count()?, 0);
    conn.execute(
        "UPDATE catalog_track_credits SET role = 'lyricist' WHERE credited_name = 'Rei'",
        [],
    )?;
    assert_eq!(role_count()?, 1);
    conn.execute(
        "INSERT INTO catalog_track_credits (
            provider, album_id, disc_number, track_number, credited_name, role, sort_order, source
         ) VALUES ('touhoudb', '150', 1, 2, '雪\t月', 'arranger', 1, 'song')",
        [],
    )?;
    let (total, page) = cache.query_catalog_albums(None, Some("雪 月"), 5, 0)?;
    assert_eq!(total, 1);
    assert_eq!(page[0].search_match.as_ref().unwrap().value, "雪\t月");
    Ok(())
}

#[test]
fn reindex_batches_preserve_album_and_track_boundaries() -> Result<()> {
    let dir = TempDir::new()?;
    let path = dir.path().join("catalog.db");
    let cache = MetadataCache::open(&path)?;
    let conn = Connection::open(path)?;
    // More than one search indexing batch, including an artist who
    // changes roles across tracks and appears on every album.
    conn.execute_batch(
        "WITH RECURSIVE ids(n) AS (
             VALUES (1) UNION ALL SELECT n + 1 FROM ids WHERE n < 1100
         )
         INSERT INTO catalog_albums (provider, album_id, title, track_count, updated_at)
         SELECT 'vocadb', n, 'Collection ' || n, 2, n FROM ids;
         WITH tracks(n, title) AS (VALUES (1, 'Autumn'), (2, 'Winter'))
         INSERT INTO catalog_tracks (provider, album_id, disc_number, track_number, title)
         SELECT a.provider, a.album_id, 1, t.n, t.title
         FROM catalog_albums AS a CROSS JOIN tracks AS t;
         INSERT INTO catalog_track_credits (
             provider, album_id, disc_number, track_number, credited_name, role,
             sort_order, source
         )
         SELECT provider, album_id, disc_number, track_number, 'Miku',
                CASE track_number WHEN 1 THEN 'vocalist' ELSE 'composer' END, 0, 'song'
         FROM catalog_tracks",
    )?;
    let filters = CatalogAlbumFilters {
        keyword: Some("Winter"),
        artist: Some("Miku"),
        ..Default::default()
    };
    let (total, page) = cache.query_catalog_albums_by_role(filters, Some("composer"), 2, 1099)?;
    assert_eq!(total, 1100);
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].album_id, "1");
    let (total, _) = cache.query_catalog_albums_by_role(filters, Some("vocalist"), 2, 0)?;
    assert_eq!(total, 0);
    let (_, page) = cache.query_catalog_albums_by_role(filters, Some("composer"), 2, 0)?;
    assert_eq!(page[0].album_id, "1100");
    Ok(())
}
