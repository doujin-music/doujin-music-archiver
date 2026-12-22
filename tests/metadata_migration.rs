use anyhow::Result;
use doujin_music_archiver::cache::MetadataCache;
use rusqlite::Connection;

#[test]
fn legacy_catalog_migrates_once_without_resetting_search_or_sync() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("legacy.db");
    let db = Connection::open(&path)?;
    db.execute_batch(
        "CREATE TABLE catalog_albums (
            provider TEXT, album_id TEXT, title TEXT, circle TEXT, album_artist TEXT,
            catalog_number TEXT, event_name TEXT, release_date TEXT, cover_url TEXT,
            track_count INTEGER, source_url TEXT, updated_at INTEGER,
            PRIMARY KEY(provider, album_id)
         );
         INSERT INTO catalog_albums(provider, album_id, title, track_count, updated_at)
         VALUES ('vocadb', '8', '海', 0, 12);
         PRAGMA user_version = 1;",
    )?;
    let cache = MetadataCache::open(&path)?;
    cache.set_watermark("vocadb:last_activity_ts", "old")?;
    drop(cache);
    let cache = MetadataCache::open(&path)?;
    assert_eq!(
        cache.get_watermark("vocadb:last_activity_ts")?.as_deref(),
        Some("old")
    );
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |row| row.get::<_, u32>(0))?,
        1
    );
    let count: u32 = db.query_row(
        "SELECT count(*) FROM catalog_albums WHERE title='海' AND title_cn IS NULL",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(count, 1);
    let count: u32 = db.query_row("SELECT count(*) FROM catalog_lyrics", [], |row| row.get(0))?;
    assert_eq!(count, 0);
    Ok(())
}
