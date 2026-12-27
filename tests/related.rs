use std::collections::HashSet;

use anyhow::Result;
use doujin_music_archiver::cache::MetadataCache;
use rusqlite::Connection;
use tempfile::TempDir;

fn catalog(dir: &TempDir) -> Result<MetadataCache> {
    let path = dir.path().join("catalog.db");
    let cache = MetadataCache::open(&path)?;
    Connection::open(path)?.execute_batch(
        "INSERT INTO catalog_artists (provider, artist_id, name) VALUES
            ('touhoudb','1','A'), ('touhoudb','2','B'), ('touhoudb','3','Circle'),
            ('touhoudb','4','A'), ('touhoudb','5','Z'), ('vocadb','1','A');
         INSERT INTO catalog_albums (provider, album_id, title, updated_at) VALUES
            ('touhoudb','11','Seed',1), ('touhoudb','12','Shared musicians',1),
            ('touhoudb','13','Unrelated',1), ('vocadb','14','Other source',1),
            ('touhoudb','15','Same circle',1);
         INSERT INTO catalog_tracks (provider, album_id, disc_number, track_number, title) VALUES
            ('touhoudb','11',1,1,'Spring'), ('touhoudb','12',1,1,'Summer'),
            ('touhoudb','12',1,2,'Autumn');
         INSERT INTO catalog_album_credits (
            provider, album_id, artist_id, credited_name, role, sort_order, source
         ) VALUES
            ('touhoudb','11','1','A','composer',0,'album'),
            ('touhoudb','11','1','A','illustrator',1,'album'),
            ('touhoudb','11','3','Circle','circle',2,'album'),
            ('touhoudb','11','5','Z','subject',3,'album'),
            ('touhoudb','11','5','Z','original_work',4,'album'),
            ('touhoudb','11',NULL,'Guest','vocalist',5,'album'),
            ('touhoudb','12','1','A','illustrator',0,'album'),
            ('touhoudb','12','2','B','vocalist',1,'album'),
            ('touhoudb','13','4','A','composer',0,'album'),
            ('touhoudb','13','1','A','arranger',1,'album'),
            ('touhoudb','13',NULL,'Guest','vocalist',2,'album'),
            ('touhoudb','13','5','Z','subject',3,'album'),
            ('touhoudb','13','5','Z','original_work',4,'album'),
            ('vocadb','14','1','A','composer',0,'album'),
            ('touhoudb','15','3','Circle','circle',0,'album');
         INSERT INTO catalog_track_credits (
            provider, album_id, disc_number, track_number, artist_id,
            credited_name, role, sort_order, source
         ) VALUES
            ('touhoudb','11',1,1,'2','B','vocalist',0,'song'),
            ('touhoudb','12',1,1,'1','Alias','composer',0,'song'),
            ('touhoudb','12',1,2,'1','Alias','composer',0,'song')",
    )?;
    Ok(cache)
}

#[test]
fn matches_roles_across_credit_levels_once_per_linked_artist() -> Result<()> {
    let dir = TempDir::new()?;
    let cache = catalog(&dir)?;
    let albums = cache.related_albums("touhoudb", "11")?.unwrap();
    assert_eq!(albums.len(), 2);
    assert_eq!(albums[0].album.album_id, "12");
    assert_eq!(albums[1].album.album_id, "15");
    let shared = &albums[0].shared;
    assert_eq!(shared.len(), 2);
    assert!(shared
        .iter()
        .any(|c| c.artist_id == "1" && c.role == "composer"));
    assert!(shared
        .iter()
        .any(|c| c.artist_id == "2" && c.role == "vocalist" && c.name == "B"));
    Ok(())
}

#[test]
fn limits_distinct_albums_after_ranking() -> Result<()> {
    let dir = TempDir::new()?;
    let cache = catalog(&dir)?;
    let conn = Connection::open(dir.path().join("catalog.db"))?;
    for id in 20..32 {
        conn.execute(
            "INSERT INTO catalog_albums (provider, album_id, title, updated_at)
             VALUES ('touhoudb',?1,'Circle release',1)",
            [id],
        )?;
        conn.execute(
            "INSERT INTO catalog_album_credits (
                provider, album_id, artist_id, credited_name, role, sort_order, source
             ) VALUES ('touhoudb',?1,'3','Circle','circle',0,'album')",
            [id],
        )?;
    }
    let albums = cache.related_albums("touhoudb", "11")?.unwrap();
    let ids: HashSet<_> = albums
        .iter()
        .map(|item| item.album.album_id.as_str())
        .collect();
    assert_eq!(albums.len(), 10);
    assert_eq!(ids.len(), 10);
    assert_eq!(albums[0].album.album_id, "12");
    assert!(!ids.contains("11"));
    Ok(())
}

#[test]
fn distinguishes_a_missing_album_from_one_without_matches() -> Result<()> {
    let dir = TempDir::new()?;
    let cache = catalog(&dir)?;
    assert!(cache.related_albums("touhoudb", "14")?.is_none());
    assert!(cache.related_albums("touhoudb", "13")?.unwrap().is_empty());
    Ok(())
}

#[test]
fn closer_releases_win_ties_and_unknown_dates_come_last() -> Result<()> {
    let dir = TempDir::new()?;
    let cache = catalog(&dir)?;
    let conn = Connection::open(dir.path().join("catalog.db"))?;
    conn.execute_batch(
        "UPDATE catalog_albums SET release_date = '2011-03-31' WHERE album_id = '11';
         INSERT INTO catalog_albums (provider, album_id, title, release_date, updated_at)
         VALUES ('touhoudb','16','Later','2020',1), ('touhoudb','17','Near','2011-04',1);
         INSERT INTO catalog_album_credits (
             provider, album_id, artist_id, credited_name, role, sort_order, source
         ) VALUES ('touhoudb','16','3','Circle','circle',0,'album'),
                  ('touhoudb','17','3','Circle','circle',0,'album')",
    )?;
    let albums = cache.related_albums("touhoudb", "11")?.unwrap();
    let ids: Vec<_> = albums
        .iter()
        .map(|item| item.album.album_id.as_str())
        .collect();
    assert_eq!(ids, ["12", "17", "16", "15"]);
    Ok(())
}
