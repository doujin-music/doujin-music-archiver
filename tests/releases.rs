use anyhow::Result;
use doujin_music_archiver::cache::MetadataCache;
use doujin_music_archiver::models::ProviderKind;
use doujin_music_archiver::providers::ProviderEndpoints;
use doujin_music_archiver::releases::{match_release, sync_releases, ReleaseSync};
use flate2::{write::GzEncoder, Compression};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::fs::{self, File};
use std::path::Path;

fn fixture(root: &Path) -> Result<(MetadataCache, Connection, ReleaseSync)> {
    let path = root.join("cache.db");
    let cache = MetadataCache::open(&path)?;
    let db = Connection::open(&path)?;
    db.execute_batch(
        "PRAGMA foreign_keys=ON;
         INSERT INTO catalog_albums(provider,album_id,title,catalog_number,track_count,updated_at)
         VALUES ('vocadb','7','Sunlight','XY-123',2,1),('touhoudb','7','Sunlight','XY-123',2,1);",
    )?;
    let options = ReleaseSync {
        provider: ProviderKind::VocaDb,
        album_id: None,
        pages: 1,
        cache_dir: Some(root.to_owned()),
        offline: true,
    };
    Ok((cache, db, options))
}

fn snapshot(root: &Path, name: &str, body: Value) -> Result<()> {
    let file = File::create(root.join(format!("vocadb-{name}.json.gz")))?;
    let mut encoder = GzEncoder::new(file, Compression::fast());
    serde_json::to_writer(&mut encoder, &body)?;
    encoder.finish()?;
    Ok(())
}

fn record() -> Value {
    json!({"id":7,"name":"Sunlight","barcode":"４５８２２９０３５０３１８","webLinks":[
        {"url":"https://alr.booth.pm/items/123","description":"通常盤"},
        {"url":"https://booth.pm/ja/items/124","description":"特装版"},
        {"url":"https://booth.pm/ja/items/125","description":"download"},
        {"url":"https://booth.pm/ja/items/126","disabled":true}
    ]})
}

#[test]
fn blank_titles_are_skipped_but_malformed_pages_rollback_and_resume() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (cache, db, options) = fixture(tmp.path())?;
    let endpoints = ProviderEndpoints::default();
    cache.set_watermark("vocadb:last_activity_ts", "before")?;
    snapshot(
        tmp.path(),
        "page-0",
        json!({"items":[record(),{"id":1,"name":"Missing links"}],"totalCount":3}),
    )?;
    assert!(sync_releases(&cache, &endpoints, &options).is_err());
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM catalog_releases", [], |r| r
            .get::<_, i32>(0))?,
        0
    );
    snapshot(
        tmp.path(),
        "page-0",
        json!({"items":[{"id":36347,"name":" ","webLinks":[]},record()],"totalCount":3}),
    )?;
    let first = sync_releases(&cache, &endpoints, &options)?;
    assert_eq!((first.next_offset, first.skipped), (Some(2), 1));
    snapshot(
        tmp.path(),
        "page-2",
        json!({"items":[record()],"totalCount":3}),
    )?;
    let last = sync_releases(&cache, &endpoints, &options)?;
    assert_eq!((last.changed, last.next_offset), (0, Some(3)));
    assert_eq!(
        cache.get_watermark("vocadb:last_activity_ts")?.as_deref(),
        Some("before")
    );
    let result = serde_json::to_value(cache.album_releases("vocadb", "7")?)?;
    let rows = result["releases"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["edition"], "special");
    assert_eq!(rows[1]["edition"], "standard");
    assert_eq!(rows[0]["catalog_number"], rows[1]["catalog_number"]);
    assert!(rows[0]["barcode"].is_null() && rows[1]["barcode"].is_null());
    assert_eq!(rows[2]["barcode"], "4582290350318");
    assert_eq!(rows[2]["links"], json!([]));
    assert_eq!(rows[0]["links"][0]["match_confidence"], "candidate");
    assert_eq!(rows[0]["links"][0]["availability"], "unknown");
    assert!(rows[0]["links"][0]["price"].is_null());
    assert_eq!(
        serde_json::to_value(cache.album_releases("touhoudb", "7")?)?["releases"],
        json!([])
    );
    db.execute("DELETE FROM catalog_albums WHERE provider='vocadb'", [])?;
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM catalog_purchase_links", [], |r| r
            .get::<_, i32>(0))?,
        0
    );
    Ok(())
}

#[test]
fn targeted_import_rejects_stale_titles_and_invalid_barcodes() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (cache, db, mut options) = fixture(tmp.path())?;
    let endpoints = ProviderEndpoints::default();
    options.album_id = Some(7);
    let mut entry = record();
    entry["name"] = json!("Wrong");
    snapshot(tmp.path(), "album-7", entry.clone())?;
    assert!(sync_releases(&cache, &endpoints, &options).is_err());
    entry["name"] = json!("Sunlight");
    entry["barcode"] = json!("4582290350317");
    snapshot(tmp.path(), "album-7", entry)?;
    assert_eq!(sync_releases(&cache, &endpoints, &options)?.changed, 4);
    assert_eq!(
        db.query_row("SELECT COUNT(barcode) FROM catalog_releases", [], |r| r
            .get::<_, i32>(0))?,
        0
    );
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM catalog_backfill_progress", [], |r| {
            r.get::<_, i32>(0)
        })?,
        0
    );
    Ok(())
}

#[test]
fn website_candidates_require_product_evidence_and_keep_verified_status() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (cache, _, mut options) = fixture(tmp.path())?;
    let page = tmp.path().join("page.html");
    let url = "https://alr.booth.pm/items/123";
    let check = |site: &str| match_release(&cache, "vocadb", "7", site, Some(&page));
    fs::write(
        &page,
        format!(r#"<h1>Sunlight</h1><p>品番 XY-123</p><a href="{url}">BOOTH</a>"#),
    )?;
    assert_eq!(check("https://example.org/sunlight/")?, 2);
    for html in [
        "<h1>Sunlight</h1>品番 XY-123 ダウンロード",
        "<h1>Sunlight CD</h1>品番 AB-321 物販商品",
    ] {
        fs::write(&page, html)?;
        assert!(check(url).is_err());
    }
    fs::write(
        &page,
        "<h1>Sunlight 通常盤 CD</h1><p>品番 XY-123 物販商品</p>",
    )?;
    assert!(check(url)? > 0);
    assert_eq!(check(url)?, 0);
    options.album_id = Some(7);
    snapshot(tmp.path(), "album-7", record())?;
    sync_releases(&cache, &ProviderEndpoints::default(), &options)?;
    let result = serde_json::to_value(cache.album_releases("vocadb", "7")?)?;
    let item = &result["releases"][1]["links"][0];
    assert_eq!(item["match_confidence"], "verified");
    assert_eq!(item["source"], "shop");
    assert!(item["last_checked_at"].is_number());
    assert_eq!(result["releases"][2]["links"], json!([]));
    Ok(())
}
