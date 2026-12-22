use anyhow::Result;
use doujin_music_archiver::cache::MetadataCache;
use doujin_music_archiver::providers::ProviderEndpoints;
use flate2::{write::GzEncoder, Compression};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::fs::{self, File};
use std::path::Path;

fn seed(path: &Path) -> Result<(MetadataCache, Connection)> {
    let cache = MetadataCache::open(path)?;
    let db = Connection::open(path)?;
    db.execute_batch(
        "INSERT INTO catalog_albums(provider, album_id, title, track_count, updated_at)
         VALUES ('vocadb','7','First',1,1), ('vocadb','8','Second',1,2),
                ('touhoudb','7','Unrelated',1,3);
         INSERT INTO catalog_tracks(provider, album_id, disc_number, track_number,
                                    title, song_id, original_song_id, artist, duration_seconds)
         VALUES ('vocadb','7',1,1,'Mix', '99','12','Existing',310),
                ('vocadb','8',2,3,'Mix (CD)', '99',NULL,NULL,NULL),
                ('touhoudb','7',1,1,'Other', '99',NULL,NULL,NULL);
         INSERT INTO sync_cursors(task_key, provider, entity_kind, next_offset, status, started_at, updated_at)
         VALUES ('vocadb:albums','vocadb','albums',123,'running',0,0);",
    )?;
    Ok((cache, db))
}

fn write_album(root: &Path, album: &Value) -> Result<()> {
    let dir = root.join("vocadb/7");
    fs::create_dir_all(&dir)?;
    let mut output = GzEncoder::new(File::create(dir.join("7.json.gz"))?, Compression::fast());
    serde_json::to_writer(&mut output, album)?;
    output.finish()?;
    Ok(())
}

fn sample() -> Value {
    json!({
        "id":7, "name":"First", "version":3,
        "artists":[{"name":"Cover","roles":"Illustrator"}],
        "tracks":[{"id":21,"name":"Mix","discNumber":1,"trackNumber":1,"song":{
            "id":99,"name":"Mix","artistString":"Group","lengthSeconds":317,"version":5,
            "artists":[
                {"artist":{"id":1,"name":"A"},"name":"Alias","roles":"Lyricist, Arranger"},
                {"artist":{"id":1,"name":"A"},"name":"Alias","roles":"Lyricist"},
                {"artist":{"id":2,"name":"A"},"name":"Alias","roles":"Lyricist"},
                {"name":"Guest","categories":"Vocalist","roles":"Default"}
            ]
        }}]
    })
}

#[test]
fn cached_details_resume_without_overwriting_legacy_fields_or_crossing_providers() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (cache, db) = seed(&temp.path().join("cache.db"))?;
    let endpoints = ProviderEndpoints::default();
    let replay = || cache.backfill_details(temp.path(), &endpoints);
    write_album(temp.path(), &sample())?;
    let first = replay()?;
    assert_eq!((first.applied, first.missing), (1, 2));
    assert_eq!(replay()?.unchanged, 1);
    assert_eq!(
        cache.get_sync_cursor("vocadb:albums")?.unwrap().next_offset,
        123
    );
    assert!(!cache.has_catalog_song("vocadb", "99")?);
    let primary = &cache.get_catalog_album_tracks("vocadb", "7")?[0];
    assert_eq!(primary.duration_seconds, Some(310));
    assert!(primary.duration_source.is_none());
    assert_eq!(primary.artist.as_deref(), Some("Existing"));
    assert_eq!(primary.source_track_id.as_deref(), Some("21"));
    assert_eq!(primary.credits.len(), 4);
    assert_eq!(primary.credits[0].artist_id.as_deref(), Some("1"));
    assert_eq!(primary.credits[2].artist_id.as_deref(), Some("2"));
    assert_eq!(primary.credits[3].artist_id, None);
    let other = &cache.get_catalog_album_tracks("vocadb", "8")?[0];
    assert_eq!(other.credits, primary.credits);
    assert_eq!(other.duration_seconds, Some(317));
    assert_eq!(other.duration_source.as_deref(), Some("song.lengthSeconds"));
    assert!(other.source_track_id.is_none());
    assert!(cache.get_catalog_album_tracks("touhoudb", "7")?[0]
        .credits
        .is_empty());

    db.execute(
        "UPDATE catalog_tracks SET song_id='100' WHERE provider='vocadb' AND album_id='7'",
        [],
    )?;
    let replaced = &cache.get_catalog_album_tracks("vocadb", "7")?[0];
    assert!(replaced.credits.is_empty());
    assert!(replaced.source_track_id.is_none());
    db.execute(
        "UPDATE catalog_tracks SET song_id='99' WHERE provider='vocadb' AND album_id='7'",
        [],
    )?;
    assert_eq!(replay()?.applied, 1);
    assert_eq!(
        cache.get_catalog_album_tracks("vocadb", "7")?[0]
            .credits
            .len(),
        4
    );
    Ok(())
}

#[test]
fn missing_or_stale_credits_survive_but_explicit_empty_lists_clear() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (cache, _) = seed(&temp.path().join("cache.db"))?;
    let endpoints = ProviderEndpoints::default();
    let replay = || cache.backfill_details(temp.path(), &endpoints);
    let mut album = sample();
    write_album(temp.path(), &album)?;
    replay()?;
    album["artists"] = Value::Null;
    album["tracks"][0]["song"]
        .as_object_mut()
        .unwrap()
        .remove("artists");
    write_album(temp.path(), &album)?;
    replay()?;
    let album_count = || -> Result<_> {
        let (_, rows) = cache.query_catalog_albums(Some("vocadb"), Some("First"), 5, 0)?;
        Ok(rows[0].credits.len())
    };
    assert_eq!(album_count()?, 1);
    let tracks = || cache.get_catalog_album_tracks("vocadb", "7");
    assert_eq!(tracks()?[0].credits.len(), 4);
    album["artists"] = json!([]);
    album["tracks"][0]["song"]["artists"] = json!([]);
    album["tracks"][0]["song"]["version"] = json!(4);
    write_album(temp.path(), &album)?;
    replay()?;
    assert_eq!(album_count()?, 0);
    assert_eq!(tracks()?[0].credits.len(), 4);
    album["tracks"][0]["song"]["version"] = json!(6);
    write_album(temp.path(), &album)?;
    replay()?;
    assert!(tracks()?[0].credits.is_empty());
    assert!(cache.get_catalog_album_tracks("vocadb", "8")?[0]
        .credits
        .is_empty());
    Ok(())
}

#[test]
fn rejected_response_rolls_back_credits_and_progress_before_retry() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (cache, db) = seed(&temp.path().join("cache.db"))?;
    let endpoints = ProviderEndpoints::default();
    let replay = || cache.backfill_details(temp.path(), &endpoints);
    write_album(temp.path(), &json!({"id": 8, "name": "First"}))?;
    assert!(replay().is_err());
    write_album(temp.path(), &json!({"id": 7, "name": "Renamed"}))?;
    assert_eq!(replay()?.mismatched, 1);
    write_album(temp.path(), &sample())?;
    db.execute_batch(
        "CREATE TRIGGER interrupt BEFORE INSERT ON catalog_track_credits
         WHEN new.sort_order=1 BEGIN SELECT RAISE(ABORT, 'interrupted'); END;",
    )?;
    assert!(replay().is_err());
    let count: u32 = db.query_row(
        "SELECT (SELECT COUNT(*) FROM catalog_backfill_progress)
            + (SELECT COUNT(*) FROM catalog_artists)
            + (SELECT COUNT(*) FROM catalog_album_credits)
            + (SELECT COUNT(*) FROM catalog_track_credits)",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(count, 0);
    db.execute_batch("DROP TRIGGER interrupt")?;
    assert_eq!(replay()?.applied, 1);
    Ok(())
}

#[test]
fn expired_http_pages_and_song_details_are_replayed_without_network() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (cache, db) = seed(&temp.path().join("cache.db"))?;
    let endpoints = ProviderEndpoints::default();
    for (route, body) in [
        ("albums?start=0", json!({"items":[sample()]})),
        (
            "songs/99",
            json!({"id":99,"version":6,"artists":[{"name":"B","roles":"Composer"}]}),
        ),
        (
            "artists/1",
            json!({"id":1,"name":"A","description":"Profile"}),
        ),
    ] {
        let url = format!("https://vocadb.net/api/{route}");
        cache.put_http_json(route, "vocadb", &url, 200, &body.to_string(), 60)?;
    }
    db.execute("UPDATE http_cache SET expires_at=0", [])?;
    assert_eq!(cache.backfill_http(&endpoints)?, 3);
    assert_eq!(cache.backfill_http(&endpoints)?, 0);
    let second = &cache.get_catalog_album_tracks("vocadb", "8")?[0];
    assert_eq!(second.credits.len(), 1);
    assert_eq!(second.credits[0].name, "B");
    assert_eq!(second.credits[0].role, "composer");
    let bio: String = db.query_row(
        "SELECT description FROM catalog_artists WHERE provider='vocadb' AND artist_id='1'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(bio, "Profile");
    Ok(())
}

#[test]
fn duration_requires_exact_song_id_and_a_positive_time() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let (cache, db) = seed(&temp.path().join("cache.db"))?;
    db.execute_batch(
        "INSERT INTO catalog_songs(provider, song_id, title, length_seconds, updated_at)
         VALUES ('vocadb','12','Original',100,0), ('touhoudb','99','Other',0,0);
         UPDATE catalog_tracks SET original_song_id='12' WHERE provider='vocadb';",
    )?;
    assert_eq!(cache.backfill_song_durations()?, 0);
    db.execute(
        "INSERT INTO catalog_songs(provider, song_id, title, length_seconds, updated_at)
         VALUES ('vocadb','99','Mix',213,0)",
        [],
    )?;
    assert_eq!(cache.backfill_song_durations()?, 1);
    assert_eq!(cache.backfill_song_durations()?, 0);
    let second = &cache.get_catalog_album_tracks("vocadb", "8")?[0];
    assert_eq!(second.duration_seconds, Some(213));
    assert_eq!(
        second.duration_source.as_deref(),
        Some("catalog_songs.length_seconds")
    );
    Ok(())
}

#[test]
fn replacing_a_song_at_the_same_position_drops_the_old_recording_metadata() -> Result<()> {
    use doujin_music_archiver::vocadb_import::import_vocadb_bundle;

    let temp = tempfile::tempdir()?;
    let (cache, _) = seed(&temp.path().join("cache.db"))?;
    write_album(temp.path(), &sample())?;
    cache.backfill_details(temp.path(), &ProviderEndpoints::default())?;
    let bundle = temp.path().join("bundle.jsonl");
    fs::write(
        &bundle,
        r#"{"k":"album","id":"7","title":"First","tracks":[{"t":"New song","sid":"700"}]}"#,
    )?;
    import_vocadb_bundle(&cache, &bundle)?;
    let track = &cache.get_catalog_album_tracks("vocadb", "7")?[0];
    assert_eq!(track.song_id.as_deref(), Some("700"));
    assert!(track.credits.is_empty());
    assert!(track.artist.is_none());
    assert!(track.duration_seconds.is_none());
    assert!(track.original_song_id.is_none());
    assert!(track.original_title.is_none());
    Ok(())
}
