use doujin_music_archiver::cache::{
    CatalogAlbumInput, CatalogSongInput, CatalogTrackInput, MetadataCache, SyncCursorRecord,
};
use doujin_music_archiver::models::{OutputAudioFormat, ProviderKind};
use doujin_music_archiver::planner::{build_archive_plan, PlanOptions};
use doujin_music_archiver::providers::{ProviderClient, ProviderEndpoints};
use doujin_music_archiver::server::{run_server_with_listener, ServerConfig};
use encoding_rs::SHIFT_JIS;
use reqwest::blocking::Client;
use std::fs;
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tempfile::TempDir;

fn seed_offline_catalog(cache: &MetadataCache) {
    let mut sng_cur = SyncCursorRecord {
        task_key: "touhoudb:original_songs".to_string(),
        provider: "touhoudb".to_string(),
        entity_kind: "original_songs".to_string(),
        next_offset: 0,
        total_count: Some(1),
        inserted_items: 0,
        duplicate_items: 0,
        failed_pages: 0,
        status: "running".to_string(),
        speed_per_sec: 0.0,
        eta_seconds: None,
        last_error: None,
        started_at: 1,
        updated_at: 1,
    };
    cache
        .commit_songs_page(
            &mut sng_cur,
            &[CatalogSongInput {
                provider: "touhoudb".to_string(),
                song_id: "289".to_string(),
                title: "Bad Apple!!".to_string(),
                artist: Some("ZUN".to_string()),
                song_type: Some("Original".to_string()),
                original_song_id: None,
                source_work: Some("東方幻想郷".to_string()),
                length_seconds: Some(210),
                publish_date: Some("1998-08-14".to_string()),
                source_url: Some("https://touhoudb.com/S/289".to_string()),
            }],
            1,
        )
        .unwrap();

    let mut alb_cur = SyncCursorRecord {
        task_key: "touhoudb:albums".to_string(),
        provider: "touhoudb".to_string(),
        entity_kind: "albums".to_string(),
        next_offset: 0,
        total_count: Some(1),
        inserted_items: 0,
        duplicate_items: 0,
        failed_pages: 0,
        status: "running".to_string(),
        speed_per_sec: 0.0,
        eta_seconds: None,
        last_error: None,
        started_at: 1,
        updated_at: 1,
    };
    cache
        .commit_albums_page(
            &mut alb_cur,
            &[CatalogAlbumInput {
                provider: "touhoudb".to_string(),
                album_id: "82".to_string(),
                title: "Lovelight".to_string(),
                circle: Some("Alstroemeria Records".to_string()),
                circle_aliases: vec!["アルストロメリアレコーズ".to_string()],
                album_artist: Some("Alstroemeria Records".to_string()),
                catalog_number: Some("ARCD0018".to_string()),
                event_name: Some("Comiket 74".to_string()),
                release_date: Some("2008-08-16".to_string()),
                cover_url: Some("https://touhoudb.com/cover/82.jpg".to_string()),
                source_url: Some("https://touhoudb.com/Al/82".to_string()),
                tracks: vec![
                    CatalogTrackInput {
                        disc_number: 1,
                        track_number: 1,
                        title: "Lovelight".to_string(),
                        artist: Some("Masayoshi Minoshima feat. ayame".to_string()),
                        duration_seconds: Some(240),
                        song_id: Some("1040".to_string()),
                        original_song_id: None,
                        original_title: None,
                        original_artist: None,
                        original_work: None,
                        original_url: None,
                    },
                    CatalogTrackInput {
                        disc_number: 1,
                        track_number: 2,
                        title: "Bad Apple!!".to_string(),
                        artist: Some("Masayoshi Minoshima feat. nomico".to_string()),
                        duration_seconds: Some(317),
                        song_id: Some("1041".to_string()),
                        original_song_id: Some("289".to_string()),
                        original_title: None,
                        original_artist: None,
                        original_work: None,
                        original_url: None,
                    },
                ],
            }],
            1,
        )
        .unwrap();
}

#[test]
fn offline_plan_resolves_metadata_and_lineage_from_local_catalog() {
    let tmp = TempDir::new().unwrap();
    let cache_path = tmp.path().join("offline_catalog.db");
    let cache = MetadataCache::open(&cache_path).unwrap();
    seed_offline_catalog(&cache);
    let rip_dir = tmp
        .path()
        .join("rips")
        .join("[080816] (C74) [アルストロメリアレコーズ] Lovelight [ARCD-0018]");
    let out_dir = tmp.path().join("library");
    fs::create_dir_all(&rip_dir).unwrap();
    write_tiny_wav(&rip_dir.join("CDImage.wav"));

    let cue_text = concat!(
        "PERFORMER \"アルストロメリアレコーズ\"\r\n",
        "TITLE \"Lovelight\"\r\n",
        "FILE \"CDImage.wav\" WAVE\r\n",
        "  TRACK 01 AUDIO\r\n",
        "    TITLE \"Track 1\"\r\n",
        "    INDEX 01 00:00:00\r\n",
        "  TRACK 02 AUDIO\r\n",
        "    TITLE \"Track 2\"\r\n",
        "    INDEX 01 00:00:10\r\n",
    );
    let (sjis_bytes, _, _) = SHIFT_JIS.encode(cue_text);
    fs::write(rip_dir.join("CDImage.cue"), &sjis_bytes).unwrap();

    // Point endpoints to an unreachable port: offline mode must succeed purely from SQLite
    let dead_endpoints = ProviderEndpoints {
        touhoudb_base: "http://127.0.0.1:9".to_string(),
        vocadb_base: "http://127.0.0.1:9".to_string(),
        utaitedb_base: "http://127.0.0.1:9".to_string(),
        musicbrainz_base: "http://127.0.0.1:9".to_string(),
        bangumi_base: "http://127.0.0.1:9".to_string(),
        vgmdb_base: "http://127.0.0.1:9".to_string(),
        cache_ttl_secs: 60,
    };
    let mut client = ProviderClient::new(dead_endpoints, None).unwrap();

    let plan = build_archive_plan(
        &PlanOptions {
            source_root: tmp.path().join("rips"),
            target_root: out_dir,
            output_format: OutputAudioFormat::Flac,
            providers: vec![ProviderKind::TouhouDb],
            offline: true,
        },
        &mut client,
        &cache,
    )
    .unwrap();

    assert_eq!(plan.summary.metadata_matched_albums, 1);
    assert_eq!(plan.summary.original_lineage_tracks, 1);
    assert!(plan.albums[0].target_dir.contains("Alstroemeria Records"));
    assert_eq!(plan.albums[0].tracks[1].tags.title, "Bad Apple!!");
    assert_eq!(
        plan.albums[0].tracks[1].tags.original_artist.as_deref(),
        Some("ZUN")
    );
    assert_eq!(
        plan.albums[0].tracks[1].tags.original_work.as_deref(),
        Some("東方幻想郷")
    );
}

struct TestServer {
    base: String,
    http: Client,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<anyhow::Result<()>>>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            worker.join().unwrap().unwrap();
        }
    }
}

fn start_test_server(root: &Path) -> TestServer {
    let http = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);

    let cfg = ServerConfig {
        cache_db: root.join("cache.db"),
        source_root: root.join("rips_a"),
        target_root: root.join("library"),
        plan_path: root.join("plan.json"),
        output_format: OutputAudioFormat::Flac,
        providers: Vec::new(),
        offline: true,
        ffmpeg_bin: "ffmpeg".to_string(),
        endpoints: ProviderEndpoints::default(),
        bgm_token: None,
    };

    fs::create_dir_all(&cfg.source_root).unwrap();
    let worker = thread::spawn(move || run_server_with_listener(listener, cfg, stop_bg));
    TestServer {
        base: format!("http://127.0.0.1:{port}"),
        http,
        stop,
        worker: Some(worker),
    }
}

#[test]
fn streaming_uses_live_offline_setting_and_requires_album_online() -> anyhow::Result<()> {
    let tmp = TempDir::new()?;
    let server = start_test_server(tmp.path());
    let streaming_url = format!("{}/api/streaming", server.base);
    for offline in [true, false, true] {
        server
            .http
            .post(format!("{}/api/config", server.base))
            .json(&serde_json::json!({ "offline": offline, "rebuild_plan": false }))
            .send()?
            .error_for_status()?;

        // Keep online requests invalid so this test never needs a provider.
        let mut request = server.http.get(&streaming_url);
        if offline {
            request = request.query(&[("album", "Lovelight")]);
        }
        let response = request.send()?;
        assert_eq!(response.status().as_u16(), if offline { 403 } else { 400 });
        let body: serde_json::Value = response.json()?;
        let error = body["error"].as_str().unwrap().to_lowercase();
        if offline {
            assert!(
                error.contains("offline") || error.contains("离线"),
                "{error}"
            );
        } else {
            assert!(error.contains("album") || error.contains("专辑"), "{error}");
        }
    }
    Ok(())
}

#[test]
fn catalog_combines_circle_and_track_artist_query_parameters() -> anyhow::Result<()> {
    let tmp = TempDir::new()?;
    seed_offline_catalog(&MetadataCache::open(&tmp.path().join("cache.db"))?);
    let server = start_test_server(tmp.path());
    for (circle, artist, total) in [
        ("Alstroemeria Records", "nomico", 1),
        ("SOUND HOLIC", "nomico", 0),
        ("Alstroemeria Records", "ZUN", 0),
    ] {
        let result: serde_json::Value = server
            .http
            .get(format!("{}/api/catalog", server.base))
            .query(&[("circle", circle), ("artist", artist)])
            .send()?
            .error_for_status()?
            .json()?;
        assert_eq!(result["total"], total, "{circle} / {artist}");
        assert_eq!(result["items"].as_array().unwrap().len(), total);
    }
    Ok(())
}

#[test]
fn server_dynamic_config_and_aliases_pagination() {
    let tmp = TempDir::new().unwrap();
    let rip1 = tmp.path().join("rips_a").join("[ARCD-0018] Lovelight");
    let rip2 = tmp.path().join("rips_b").join("[YHST-0001] Dolls");
    let out_dir = tmp.path().join("library");
    fs::create_dir_all(&rip1).unwrap();
    fs::create_dir_all(&rip2).unwrap();
    write_tiny_wav(&rip1.join("01. Lovelight.wav"));
    write_tiny_wav(&rip2.join("01. Dolls.wav"));
    write_tiny_wav(&rip2.join("02. Phantom.wav"));
    let server = start_test_server(tmp.path());
    let TestServer { http, base, .. } = &server;

    // 1. Reject overlapping source/target via POST /api/config
    let bad_cfg = http
        .post(format!("{base}/api/config"))
        .json(&serde_json::json!({
            "source_root": rip1.parent().unwrap().to_string_lossy(),
            "target_root": rip1.to_string_lossy()
        }))
        .send()
        .unwrap();
    assert_eq!(bad_cfg.status().as_u16(), 400);

    // 3. Switch source_root dynamically to `rips_b` and rebuild plan (2 tracks, WAV format)
    let ok_cfg = http
        .post(format!("{base}/api/config"))
        .json(&serde_json::json!({
            "source_root": tmp.path().join("rips_b").to_string_lossy(),
            "target_root": out_dir.to_string_lossy(),
            "output_format": "wav",
            "offline": true,
            "rebuild_plan": true
        }))
        .send()
        .unwrap();
    assert_eq!(ok_cfg.status().as_u16(), 200);
    let cfg_body: serde_json::Value = ok_cfg.json().unwrap();
    assert_eq!(
        cfg_body["plan"]["summary"]["total_tracks"].as_u64(),
        Some(2)
    );

    // 4. Paginated alias search endpoint
    http.post(format!("{base}/api/aliases"))
        .json(&serde_json::json!({
            "canonical": "SOUND HOLIC",
            "aliases": ["サウンドホリック"]
        }))
        .send()
        .unwrap();
    let alias_page: serde_json::Value = http
        .get(format!("{base}/api/aliases?q=ホリック&limit=10&offset=0"))
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(alias_page["total"].as_u64(), Some(1));
    assert_eq!(
        alias_page["items"][0]["canonical_name"].as_str(),
        Some("SOUND HOLIC")
    );
}

fn write_tiny_wav(path: &Path) {
    let num_samples: u32 = 400;
    let data_bytes: u32 = num_samples * 4;
    let riff_size: u32 = 36 + data_bytes;
    let mut buf = Vec::with_capacity((44 + data_bytes) as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVEfmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes());
    buf.extend_from_slice(&8000u32.to_le_bytes());
    buf.extend_from_slice(&32000u32.to_le_bytes());
    buf.extend_from_slice(&4u16.to_le_bytes());
    buf.extend_from_slice(&16u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    buf.resize((44 + data_bytes) as usize, 0u8);
    fs::write(path, buf).unwrap();
}

#[test]
fn catalog_http_search_returns_track_evidence_and_validates_input() -> anyhow::Result<()> {
    let tmp = TempDir::new()?;
    seed_offline_catalog(&MetadataCache::open(&tmp.path().join("cache.db"))?);
    let server = start_test_server(tmp.path());
    let url = format!("{}/api/catalog", server.base);
    let body: serde_json::Value = server
        .http
        .get(&url)
        .query(&[("q", "nomico 東方"), ("circle", "アルストロメリアレコーズ")])
        .send()?
        .error_for_status()?
        .json()?;
    assert_eq!(body["total"], 1);
    assert_eq!(body["items"][0]["search_match"]["track"]["track_number"], 2);
    for invalid in ["nul\0byte".to_owned(), "あ".repeat(513)] {
        let response = server.http.get(&url).query(&[("q", invalid)]).send()?;
        assert_eq!(response.status().as_u16(), 400);
    }
    Ok(())
}

#[test]
fn catalog_http_filters_credits_and_preserves_legacy_track_fields() -> anyhow::Result<()> {
    let tmp = TempDir::new()?;
    let path = tmp.path().join("cache.db");
    seed_offline_catalog(&MetadataCache::open(&path)?);
    let conn = rusqlite::Connection::open(&path)?;
    conn.execute_batch(
        "INSERT INTO catalog_track_credits (
             provider, album_id, disc_number, track_number, credited_name, role, sort_order, source
         ) VALUES ('touhoudb', '82', 1, 2, 'Haruka', 'lyricist', 0, 'song'),
                  ('touhoudb', '82', 1, 2, 'nomico', 'vocalist', 1, 'song')",
    )?;
    let server = start_test_server(tmp.path());
    let url = format!("{}/api/catalog", server.base);
    for (role, count) in [("lyricist", 1), ("vocalist", 0)] {
        let body: serde_json::Value = server
            .http
            .get(&url)
            .query(&[("artist", "Haruka"), ("role", role)])
            .send()?
            .error_for_status()?
            .json()?;
        assert_eq!(body["total"], count);
    }
    let invalid = server.http.get(&url).query(&[("role", "a\0b")]).send()?;
    assert_eq!(invalid.status().as_u16(), 400);
    let tracks: serde_json::Value = server
        .http
        .get(format!("{url}/tracks?provider=touhoudb&album_id=82"))
        .send()?
        .error_for_status()?
        .json()?;
    assert_eq!(tracks[0]["credits"], serde_json::json!([]));
    assert_eq!(tracks[1]["artist"], "Masayoshi Minoshima feat. nomico");
    assert_eq!(tracks[1]["original_artist"], "ZUN");
    assert_eq!(tracks[1]["credits"][0]["name"], "Haruka");
    assert_eq!(tracks[1]["credits"][1]["role"], "vocalist");
    Ok(())
}

#[test]
fn artist_and_lyrics_endpoints_validate_keys_and_keep_track_lists_small() -> anyhow::Result<()> {
    let tmp = TempDir::new()?;
    let path = tmp.path().join("cache.db");
    seed_offline_catalog(&MetadataCache::open(&path)?);
    rusqlite::Connection::open(&path)?.execute_batch(
        "INSERT INTO catalog_artists(provider,artist_id,name) VALUES ('touhoudb','73','Singer');
         INSERT INTO catalog_track_credits(
           provider,album_id,disc_number,track_number,artist_id,credited_name,role,sort_order,source
         ) VALUES ('touhoudb','82',1,2,'73','Alias','vocalist',0,'test');
         INSERT INTO catalog_lyrics VALUES (
           'touhoudb','82',1,2,'ja','timeline','test','[00:01.05]First'
         );",
    )?;
    let server = start_test_server(tmp.path());
    let get = |query: &str| {
        server
            .http
            .get(format!("{}/api/catalog/{query}", server.base))
            .send()
    };
    let artist: serde_json::Value = get("artist?provider=touhoudb&artist_id=73&role=vocalist")?
        .error_for_status()?
        .json()?;
    assert_eq!(artist["artist"]["name"], "Singer");
    assert_eq!(artist["roles"][0]["album_count"], 1);
    assert_eq!(artist["items"][0]["album_id"], "82");
    assert_eq!(get("artist?provider=vocadb&artist_id=73")?.status(), 404);
    let tracks: serde_json::Value = get("tracks?provider=touhoudb&album_id=82")?
        .error_for_status()?
        .json()?;
    assert_eq!(tracks[0]["has_lyrics"], false);
    assert_eq!(tracks[1]["has_lyrics"], true);
    assert!(tracks[1].get("lyrics").is_none());
    let query = "lyrics?provider=touhoudb&album_id=82&disc_number=1&track_number=";
    let lyrics: serde_json::Value = get(&format!("{query}2"))?.error_for_status()?.json()?;
    assert_eq!(lyrics[0]["lines"][0]["time_ms"], 1050);
    let empty: serde_json::Value = get(&format!("{query}1"))?.error_for_status()?.json()?;
    assert_eq!(empty, serde_json::json!([]));
    for invalid in [
        "artist?provider=touhoudb",
        "artist?provider=touhoudb&artist_id=%00",
        "artist?provider=touhoudb&artist_id=73&limit=201",
        "artist?provider=touhoudb&artist_id=73&offset=-1",
        "lyrics?provider=touhoudb&album_id=82&disc_number=0&track_number=1",
        "lyrics?provider=touhoudb&album_id=82&disc_number=1",
        "lyrics?provider=touhoudb&album_id=82&disc_number=1&track_number=4294967296",
    ] {
        assert_eq!(get(invalid)?.status(), 400, "{invalid}");
    }
    Ok(())
}

#[test]
fn release_sort_precedes_paging_for_library_search_and_artist_works() -> anyhow::Result<()> {
    let temp = TempDir::new()?;
    let path = temp.path().join("cache.db");
    MetadataCache::open(&path)?;
    let db = rusqlite::Connection::open(&path)?;
    db.execute_batch(
        "INSERT INTO catalog_albums(provider, album_id, title, release_date, updated_at) VALUES
            ('vocadb','a','Blue','2024-02-29',2),
            ('vocadb','b','Blue duet','2024-02',4),
            ('vocadb','c','Blue concert','2024',5),
            ('vocadb','d','Blue reprise','2024-02-29',2),
            ('vocadb','e','Blue demo','C83',9),
            ('vocadb','f','Blue clip',NULL,8),
            ('vocadb','g','Blue mix','2023-02-29',7),
            ('vocadb','h','Blue band','2023-13',6),
            ('touhoudb','a','Other','2025-01-01',1);
         INSERT INTO catalog_artists(provider, artist_id, name) VALUES ('vocadb','73','Singer');
         INSERT INTO catalog_album_credits(
           provider, album_id, artist_id, credited_name, role, sort_order, source
         ) SELECT provider, album_id, '73', 'Singer', 'vocalist', 0, 'test'
           FROM catalog_albums WHERE provider='vocadb';",
    )?;
    let server = start_test_server(temp.path());
    let get = |path: &str| {
        server
            .http
            .get(format!("{}/api/catalog{path}", server.base))
            .send()
    };
    let page = |path: &str| -> anyhow::Result<serde_json::Value> {
        Ok(get(path)?.error_for_status()?.json()?)
    };
    assert_eq!(page("?limit=1")?["items"][0]["album_id"], "e");
    assert_eq!(page("?q=Blue")?["items"][0]["album_id"], "a");
    assert_eq!(
        page("?sort=release_desc")?["items"][0]["provider"],
        "touhoudb"
    );
    let artist = "/artist?provider=vocadb&artist_id=73";
    assert_eq!(page(artist)?["items"][0]["album_id"], "d");
    for route in [
        "?provider=vocadb",
        "?q=Blue&artist=Singer&role=vocalist",
        "?q=Bl",
        "/artist?provider=vocadb&artist_id=73&role=vocalist",
    ] {
        for (sort, expected) in [
            ("release_desc", ["d", "a", "b", "c", "e", "f", "g", "h"]),
            ("release_asc", ["c", "b", "d", "a", "e", "f", "g", "h"]),
        ] {
            let mut ids = Vec::new();
            for offset in [0, 3, 6] {
                let result = page(&format!("{route}&limit=3&offset={offset}&sort={sort}"))?;
                assert_eq!(result["total"], 8);
                for item in result["items"].as_array().unwrap() {
                    if route.starts_with("?q") {
                        assert!(item["search_match"].is_object());
                    }
                    ids.push(item["album_id"].as_str().unwrap().to_owned());
                }
            }
            assert_eq!(ids, expected, "{route} {sort}");
        }
    }
    for route in ["?provider=vocadb", artist] {
        assert_eq!(get(&format!("{route}&sort=invalid"))?.status(), 400);
    }
    db.execute(
        "UPDATE catalog_albums SET release_date='1999' WHERE album_id='e'",
        [],
    )?;
    assert_eq!(
        page("?q=Blue&sort=release_asc")?["items"][0]["album_id"],
        "e"
    );
    assert_eq!(
        page(&format!("{artist}&sort=release_asc"))?["items"][0]["album_id"],
        "e"
    );
    Ok(())
}

#[test]
fn catalog_http_releases_keep_searches_separate_and_validate_album() -> anyhow::Result<()> {
    let tmp = TempDir::new()?;
    seed_offline_catalog(&MetadataCache::open(&tmp.path().join("cache.db"))?);
    let server = start_test_server(tmp.path());
    let url = format!("{}/api/catalog/releases", server.base);
    let response = server
        .http
        .get(&url)
        .query(&[("provider", "touhoudb"), ("album_id", "82")])
        .send()?;
    let body: serde_json::Value = response.error_for_status()?.json()?;
    assert_eq!(body["releases"], serde_json::json!([]));
    let searches = body["search_links"].as_array().unwrap();
    assert_eq!(searches.len(), 3);
    assert!(searches
        .iter()
        .all(|s| s["url"].as_str().unwrap().contains("ARCD0018")));
    for (query, status) in [
        ("provider=touhoudb", 400),
        ("provider=touhoudb&album_id=unknown", 404),
    ] {
        assert_eq!(
            server
                .http
                .get(format!("{url}?{query}"))
                .send()?
                .status()
                .as_u16(),
            status
        );
    }
    Ok(())
}
