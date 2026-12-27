//! Artist responses with and without the optional biography database.

use super::{artist, Query};
use crate::cache::MetadataCache;
use anyhow::Result;
use rusqlite::Connection;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

fn catalog(root: &Path) -> Result<PathBuf> {
    let path = root.join("cache.db");
    let cache = MetadataCache::open(&path)?;
    cache.conn.execute_batch(
        "INSERT INTO catalog_artists(provider, artist_id, name, description, source_url)
         VALUES ('vocadb','1','A',NULL,'https://vocadb.net/Ar/1'),
                ('vocadb','2','A','Original',NULL),
                ('touhoudb','1','A',NULL,NULL),
                ('musicbrainz','1','B','JP singer','https://musicbrainz.org/artist/1')",
    )?;
    Ok(path)
}

fn archive(root: &Path) -> Result<Connection> {
    let folder = root.join("biographies");
    fs::create_dir(&folder)?;
    let conn = Connection::open(folder.join("progress.db"))?;
    conn.execute_batch(
        "CREATE TABLE biographies(
             provider TEXT, artist_id TEXT, body TEXT, source_url TEXT,
             language TEXT, fetched_at INTEGER, PRIMARY KEY(provider,artist_id)
         );
         INSERT INTO biographies VALUES
             ('vocadb','1','Profile','https://vocadb.net/Ar/1',NULL,123),
             ('vocadb','2','Replacement','https://vocadb.net/Ar/2',NULL,124),
             ('musicbrainz','1','First line\nSecond line',
              'https://ja.wikipedia.org/w/index.php?oldid=123','ja',125)",
    )?;
    Ok(conn)
}

fn profile(path: &Path, provider: &str, id: &str) -> Result<Value> {
    let query = Query::from([
        ("provider".into(), provider.to_owned()),
        ("artist_id".into(), id.to_owned()),
    ]);
    let mut response = Vec::new();
    artist(&mut response, path, &query)?;
    let response = String::from_utf8(response)?;
    assert!(response.starts_with("HTTP/1.1 200 "));
    let (_, body) = response.split_once("\r\n\r\n").unwrap();
    let page: Value = serde_json::from_str(body)?;
    Ok(page["artist"].clone())
}

#[test]
fn artist_detail_supplements_only_the_exact_empty_credit() -> Result<()> {
    let dir = TempDir::new()?;
    let path = catalog(dir.path())?;
    let _archive = archive(dir.path())?;
    let matched = profile(&path, "vocadb", "1")?;
    assert_eq!(matched["description"], "Profile");
    assert_eq!(matched["description_url"], "https://vocadb.net/Ar/1");
    assert_eq!(matched["description_fetched_at"], 123);
    assert!(matched.get("description_language").is_none());
    assert!(profile(&path, "touhoudb", "1")?["description"].is_null());
    assert_eq!(profile(&path, "vocadb", "2")?["description"], "Original");
    let original = MetadataCache::open(&path)?
        .catalog_artist("vocadb", "1", None, 1, 0)?
        .unwrap();
    assert!(original.artist.description.is_none());
    Ok(())
}

#[test]
fn wiki_intro_retains_credits_source_and_disambiguation() -> Result<()> {
    let dir = TempDir::new()?;
    let path = catalog(dir.path())?;
    let original = profile(&path, "musicbrainz", "1")?;
    assert_eq!(original["description"], "JP singer");
    assert!(!dir.path().join("biographies").exists());
    let _archive = archive(dir.path())?;
    let enriched = profile(&path, "musicbrainz", "1")?;
    assert_eq!(enriched["source_url"], original["source_url"]);
    assert_eq!(enriched["disambiguation"], "JP singer");
    assert_eq!(enriched["description_language"], "ja");
    let text = enriched["description"].as_str().unwrap();
    assert!(text.starts_with("First line\nSecond line"));
    assert!(text.contains("https://ja.wikipedia.org/w/index.php?oldid=123"));
    assert!(text.contains("https://creativecommons.org/licenses/by-sa/4.0/"));
    Ok(())
}

#[test]
fn unavailable_archive_does_not_block_or_replace_catalog_metadata() -> Result<()> {
    let dir = TempDir::new()?;
    let path = catalog(dir.path())?;
    let archive = archive(dir.path())?;
    archive.execute_batch("BEGIN EXCLUSIVE")?;
    assert!(profile(&path, "vocadb", "1")?["description"].is_null());
    archive.execute_batch("ROLLBACK")?;
    let custom = dir.path().join("custom.db");
    fs::copy(&path, &custom)?;
    assert!(profile(&custom, "vocadb", "1")?["description"].is_null());
    archive.execute_batch("DROP TABLE biographies")?;
    assert_eq!(
        profile(&path, "musicbrainz", "1")?["description"],
        "JP singer"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn artist_detail_rejects_an_archive_outside_the_catalog_directory() -> Result<()> {
    let dir = TempDir::new()?;
    let outside = TempDir::new()?;
    let path = catalog(dir.path())?;
    let _archive = archive(outside.path())?;
    std::os::unix::fs::symlink(
        outside.path().join("biographies"),
        dir.path().join("biographies"),
    )?;
    assert!(profile(&path, "vocadb", "1")?["description"].is_null());
    Ok(())
}
