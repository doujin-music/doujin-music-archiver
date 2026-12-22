use doujin_music_archiver::cache::MetadataCache;
use doujin_music_archiver::cue::{format_cue_timestamp, parse_cue_file, resolve_cue_slices};
use doujin_music_archiver::encoding::{decode_text_bytes, recover_mojibake_str};
use doujin_music_archiver::executor::{
    apply_archive_plan, verify_ffmpeg_available, ExecuteOptions,
};
use doujin_music_archiver::incremental::{normalize_iso_utc, run_incremental_catalog_sync};
use doujin_music_archiver::models::{OutputAudioFormat, ProviderKind};
use doujin_music_archiver::planner::{
    build_archive_plan, validate_non_destructive_paths, PlanOptions,
};
use doujin_music_archiver::providers::{ProviderClient, ProviderEndpoints, SearchQuery};
use doujin_music_archiver::scanner::sha256_file;
use doujin_music_archiver::server::{run_server_with_listener, ServerConfig};
use doujin_music_archiver::sync::{run_full_catalog_sync, SyncOptions};
use doujin_music_archiver::vocadb_import::import_vocadb_bundle;
use encoding_rs::{GB18030, SHIFT_JIS};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use tempfile::TempDir;

#[test]
fn shift_jis_bytes_and_gbk_mojibake_recovery() {
    // 1. Raw Shift-JIS CUE bytes -> UTF-8 Japanese restoration
    let cue_jp = concat!(
        "PERFORMER \"アルストロメリアレコーズ\"\r\n",
        "TITLE \"Lovelight\"\r\n",
        "FILE \"CDImage.wav\" WAVE\r\n",
        "  TRACK 01 AUDIO\r\n",
        "    TITLE \"色は匂へど散りぬるを\"\r\n",
        "    INDEX 01 00:00:00\r\n",
        "  TRACK 02 AUDIO\r\n",
        "    TITLE \"Bad Apple!!\"\r\n",
        "    INDEX 00 00:01:10\r\n",
        "    INDEX 01 00:01:15\r\n",
    );
    let (sjis_bytes, _, unmappable) = SHIFT_JIS.encode(cue_jp);
    assert!(!unmappable);

    let decoded = decode_text_bytes(&sjis_bytes);
    assert_eq!(decoded.encoding, "Shift_JIS");
    assert!(decoded.text.contains("アルストロメリアレコーズ"));
    assert!(decoded.text.contains("色は匂へど散りぬるを"));

    let tmp = TempDir::new().unwrap();
    let cue_path = tmp.path().join("disc.cue");
    fs::write(&cue_path, &sjis_bytes).unwrap();
    let sheet = parse_cue_file(&cue_path).unwrap();
    assert_eq!(sheet.performer.as_deref(), Some("アルストロメリアレコーズ"));
    assert_eq!(sheet.files[0].tracks.len(), 2);
    assert_eq!(
        sheet.files[0].tracks[0].title.as_deref(),
        Some("色は匂へど散りぬるを")
    );
    // 00:01:15 at 75fps = 1.0 + 15/75 = 1.20s
    let idx01 = sheet.files[0].tracks[1].index_01.unwrap();
    assert!((idx01 - 1.20).abs() < 1e-6);
    assert_eq!(format_cue_timestamp(idx01), "00:01:15");

    // 2. Filename mojibake: Shift-JIS bytes misdecoded as GBK on Chinese Windows
    let (circle_sjis, _, _) = SHIFT_JIS.encode("アルストロメリアレコーズ");
    let (gbk_garbled, _, _) = GB18030.decode(&circle_sjis);
    let (restored, was_repaired) = recover_mojibake_str(&gbk_garbled);
    assert!(was_repaired);
    assert_eq!(restored, "アルストロメリアレコーズ");

    // 3. UTF-8 bytes misdecoded as Shift-JIS
    let (utf8_as_sjis, _, _) = SHIFT_JIS.decode("アルストロメリア".as_bytes());
    let (restored_utf8, repaired_utf8) = recover_mojibake_str(&utf8_as_sjis);
    assert!(repaired_utf8);
    assert_eq!(restored_utf8, "アルストロメリア");

    // 4. Clean Japanese & Chinese titles must NOT be falsely altered
    let (clean_jp, changed_jp) =
        recover_mojibake_str("東方紅魔郷 ～ the Embodiment of Scarlet Devil");
    assert!(!changed_jp);
    assert_eq!(clean_jp, "東方紅魔郷 ～ the Embodiment of Scarlet Devil");

    let (clean_zh, changed_zh) = recover_mojibake_str("星茶会 - 角色歌精选集");
    assert!(!changed_zh);
    assert_eq!(clean_zh, "星茶会 - 角色歌精选集");
}

#[test]
fn cue_extension_drift_and_pregap_boundaries() {
    let tmp = TempDir::new().unwrap();
    // CUE still says CDImage.wav, while actual lossless file on disk is CDImage.flac
    let flac_dummy = tmp.path().join("CDImage.flac");
    fs::write(&flac_dummy, b"fLaC_dummy").unwrap();

    let cue_path = tmp.path().join("album.cue");
    let cue_body = concat!(
        "FILE \"CDImage.wav\" WAVE\n",
        "  TRACK 01 AUDIO\n",
        "    TITLE \"First\"\n",
        "    INDEX 01 00:00:00\n",
        "  TRACK 02 AUDIO\n",
        "    TITLE \"Second\"\n",
        "    INDEX 00 02:00:00\n",
        "    INDEX 01 02:02:00\n",
    );
    fs::write(&cue_path, cue_body).unwrap();

    let sheet = parse_cue_file(&cue_path).unwrap();
    let (slices, warnings) = resolve_cue_slices(&sheet, tmp.path()).unwrap();
    assert_eq!(slices.len(), 2);
    assert_eq!(slices[0].audio_path, flac_dummy);
    // Track 1 ends at Track 2's INDEX 00 (120.0s), excluding Track 2's 2s pregap
    assert!((slices[0].start_sec - 0.0).abs() < 1e-6);
    assert!((slices[0].end_sec.unwrap() - 120.0).abs() < 1e-6);
    // Track 2 starts at its INDEX 01 (122.0s) and runs to EOF (None)
    assert!((slices[1].start_sec - 122.0).abs() < 1e-6);
    assert!(slices[1].end_sec.is_none());
    assert!(!warnings.is_empty());
}

#[test]
fn circle_alias_unification_and_manual_pin_protection() {
    let cache = MetadataCache::open_in_memory().unwrap();
    cache
        .register_circle_aliases(
            "Alstroemeria Records",
            &[
                "アルストロメリアレコーズ".to_string(),
                "アルストロメリア・レコーズ".to_string(),
            ],
            "touhoudb",
            Some("166"),
        )
        .unwrap();

    assert_eq!(
        cache
            .resolve_canonical_circle("アルストロメリアレコーズ")
            .unwrap()
            .as_deref(),
        Some("Alstroemeria Records")
    );
    assert_eq!(
        cache
            .resolve_canonical_circle("alstroemeria-records")
            .unwrap()
            .as_deref(),
        Some("Alstroemeria Records")
    );

    // Variant kanji unification (`樂` vs `楽`, `櫻` vs `桜`)
    cache
        .register_circle_aliases("上海アリス幻樂団", &[], "manual", None)
        .unwrap();
    assert_eq!(
        cache
            .resolve_canonical_circle("上海アリス幻楽団")
            .unwrap()
            .as_deref(),
        Some("上海アリス幻樂団")
    );

    // Manual pin must NOT be overwritten by automatic provider updates
    cache
        .register_circle_aliases(
            "Team Shanghai Alice",
            &["上海アリス幻楽団".to_string()],
            "musicbrainz",
            None,
        )
        .unwrap();
    assert_eq!(
        cache
            .resolve_canonical_circle("上海アリス幻樂団")
            .unwrap()
            .as_deref(),
        Some("上海アリス幻樂団")
    );
}

#[test]
fn non_destructive_path_guard_rejects_overlap() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("rips");
    let nested = src.join("archived");
    fs::create_dir_all(&src).unwrap();

    assert!(validate_non_destructive_paths(&src, &src).is_err());
    assert!(validate_non_destructive_paths(&src, &nested).is_err());
    assert!(validate_non_destructive_paths(&src, tmp.path()).is_err());

    let sibling = tmp.path().join("library_out");
    assert!(validate_non_destructive_paths(&src, &sibling).is_ok());
}

#[test]
fn web_console_api_serves_state_and_manual_aliases() {
    let tmp = TempDir::new().unwrap();
    let rip_dir = tmp.path().join("rips").join("[ARCD-0018] Lovelight");
    let out_dir = tmp.path().join("library");
    fs::create_dir_all(&rip_dir).unwrap();
    write_synthetic_stereo_wav(&rip_dir.join("01. Lovelight.wav"), 8_000, 0.25);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);

    let cfg = ServerConfig {
        cache_db: tmp.path().join("cache.db"),
        source_root: tmp.path().join("rips"),
        target_root: out_dir,
        plan_path: tmp.path().join("plan.json"),
        output_format: OutputAudioFormat::Flac,
        providers: Vec::new(),
        offline: true,
        ffmpeg_bin: "ffmpeg".to_string(),
        endpoints: ProviderEndpoints::default(),
        bgm_token: None,
    };

    let srv_handle = thread::spawn(move || {
        run_server_with_listener(listener, cfg, stop_bg).unwrap();
    });

    let http = reqwest::blocking::Client::new();
    let base = format!("http://127.0.0.1:{port}");

    let legacy = http.get(format!("{base}/legacy")).send().unwrap();
    assert_eq!(legacy.status(), reqwest::StatusCode::NOT_FOUND);

    let alias_res = http
        .post(format!("{base}/api/aliases"))
        .json(&serde_json::json!({
            "canonical": "Alstroemeria Records",
            "aliases": ["アルストロメリアレコーズ"]
        }))
        .send()
        .unwrap();
    assert!(alias_res.status().is_success());

    let state: serde_json::Value = http
        .get(format!("{base}/api/state"))
        .send()
        .unwrap()
        .json()
        .unwrap();
    assert_eq!(state["plan"]["summary"]["total_tracks"].as_u64(), Some(1));
    assert!(state["circle_aliases"].as_array().unwrap().len() >= 2);

    stop.store(true, Ordering::Relaxed);
    let _ = srv_handle.join();
}

#[test]
fn full_catalog_sync_paginates_and_resumes_with_duplicate_tracking() {
    let server = MockMetadataServer::start();
    let tmp = TempDir::new().unwrap();
    let cache_path = tmp.path().join("sync_cache.db");

    let opts = SyncOptions {
        cache_db: cache_path.clone(),
        providers: vec![ProviderKind::TouhouDb],
        endpoints: server.endpoints(),
        bangumi_token: None,
        bangumi_mirror_prefix: String::new(),
        page_delay_ms: 0,
        max_pages_per_task: Some(2),
    };

    run_full_catalog_sync(&opts).unwrap();

    let cache = MetadataCache::open(&cache_path).unwrap();
    let summary = cache.catalog_summary().unwrap();
    assert_eq!(summary.total_albums, 1);
    assert_eq!(summary.total_tracks, 2);
    assert_eq!(summary.total_original_songs, 1);
    assert_eq!(summary.tracks_with_lineage, 1);

    let cursors = cache.list_sync_cursors().unwrap();
    let alb_cur = cursors
        .iter()
        .find(|c| c.task_key == "touhoudb:albums")
        .unwrap();
    assert_eq!(alb_cur.status, "completed");
    assert_eq!(alb_cur.inserted_items, 1);
    assert_eq!(alb_cur.duplicate_items, 0);

    // Run dynamic incremental sync: discovers newly added album #99 (sort=AdditionDate)
    // and replays /api/activityEntries edit on album #82 (updated event_name -> Comiket 74 Rev)
    run_incremental_catalog_sync(&opts).unwrap();

    let cache2 = MetadataCache::open(&cache_path).unwrap();
    let sum2 = cache2.catalog_summary().unwrap();
    assert_eq!(sum2.total_albums, 2);

    let (_, rows) = cache2
        .query_catalog_albums(Some("touhoudb"), Some("ARCD0018"), 10, 0)
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].event_name.as_deref(), Some("Comiket 74 Revised"));

    assert!(
        normalize_iso_utc("2026-12-13T07:37:09.46Z") > normalize_iso_utc("2026-12-13T07:37:09Z")
    );
}

#[test]
fn vocadb_sync_imports_originals_then_adds_and_refreshes_songs() {
    let server = MockMetadataServer::start();
    let tmp = TempDir::new().unwrap();
    let opts = server.vocadb_sync_options(&tmp, 2);
    let cache = MetadataCache::open(&opts.cache_db).unwrap();

    run_full_catalog_sync(&opts).unwrap();
    assert!(cache.has_catalog_song("vocadb", "289").unwrap());
    assert!(cache.has_catalog_song("vocadb", "290").unwrap());
    assert!(!cache.has_catalog_song("vocadb", "291").unwrap());
    let tracks = cache.get_catalog_album_tracks("vocadb", "82").unwrap();
    assert_eq!(tracks[1].original_title.as_deref(), Some("Old title"));

    run_incremental_catalog_sync(&opts).unwrap();
    assert!(cache.has_catalog_song("vocadb", "291").unwrap());
    let tracks = cache.get_catalog_album_tracks("vocadb", "82").unwrap();
    assert_eq!(tracks[1].original_title.as_deref(), Some("Bad Apple!!"));
}

#[test]
fn vocadb_incremental_sync_preserves_unfinished_original_song_offset() {
    let server = MockMetadataServer::start();
    let tmp = TempDir::new().unwrap();
    let opts = server.vocadb_sync_options(&tmp, 1);
    let cache = MetadataCache::open(&opts.cache_db).unwrap();

    run_incremental_catalog_sync(&opts).unwrap();
    let cursor = cache
        .get_sync_cursor("vocadb:original_songs")
        .unwrap()
        .unwrap();
    assert_eq!(cursor.next_offset, 1);
    assert!(!cache.has_catalog_song("vocadb", "290").unwrap());

    run_incremental_catalog_sync(&opts).unwrap();
    assert!(cache.has_catalog_song("vocadb", "290").unwrap());
    assert!(cache.has_catalog_song("vocadb", "291").unwrap());
}

#[test]
fn vocadb_offline_bundle_import_and_lineage_backfill() {
    let tmp = TempDir::new().unwrap();
    let cache_path = tmp.path().join("vocadb_import.db");
    let bundle_path = tmp.path().join("sample.jsonl");
    let lines = concat!(
        r#"{"k":"artist","id":"1","name":"supercell","aliases":["ryo"]}"#,
        "\n",
        r#"{"k":"song","id":"100","title":"メルト","artist":"ryo feat. 初音ミク","#,
        r#""type":"Original","dur":257,"date":"2007-12-07"}"#,
        "\n",
        r#"{"k":"album","id":"10","title":"supercell","circle":"supercell","#,
        r#""cat":"MHCL-1493","date":"2009-03-04","#,
        r#""tracks":[{"d":1,"n":1,"t":"メルト (Album Mix)","sid":"101","oid":"100"}]}"#,
        "\n",
    );
    fs::write(&bundle_path, lines).unwrap();

    let cache = MetadataCache::open(&cache_path).unwrap();
    let rep = import_vocadb_bundle(&cache, &bundle_path).unwrap();
    assert_eq!(rep.artists_processed, 1);
    assert_eq!(rep.songs_processed, 1);
    assert_eq!(rep.albums_processed, 1);

    let tracks = cache.get_catalog_album_tracks("vocadb", "10").unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].original_title.as_deref(), Some("メルト"));
    assert_eq!(
        tracks[0].original_artist.as_deref(),
        Some("ryo feat. 初音ミク")
    );
}

#[test]
fn secondary_providers_bangumi_vgmdb_musicbrainz_contracts() {
    let server = MockMetadataServer::start();
    let cache = MetadataCache::open_in_memory().unwrap();
    let mut client = ProviderClient::new(server.endpoints(), None).unwrap();

    let bgm_q = SearchQuery {
        catalog_number: None,
        title: "放課後ティータイム".to_string(),
        circle: None,
        expected_tracks: 2,
    };
    let bgm_hits = client
        .search_provider(ProviderKind::Bangumi, &bgm_q, &cache)
        .unwrap();
    assert_eq!(bgm_hits.len(), 1);
    assert_eq!(bgm_hits[0].circle, None);
    assert_eq!(
        cache.resolve_canonical_circle("ポニーキャニオン").unwrap(),
        None
    );
    assert_eq!(bgm_hits[0].tracks.len(), 2);

    let vgm_q = SearchQuery {
        catalog_number: Some("ARCD-0018".to_string()),
        title: "Lovelight".to_string(),
        circle: None,
        expected_tracks: 2,
    };
    let vgm_hits = client
        .search_provider(ProviderKind::Vgmdb, &vgm_q, &cache)
        .unwrap();
    assert_eq!(vgm_hits.len(), 1);
    assert_eq!(
        vgm_hits[0].tracks[0]
            .original
            .as_ref()
            .and_then(|o| o.source_work.as_deref()),
        Some("東方Project")
    );

    let mb_hits = client
        .search_provider(ProviderKind::MusicBrainz, &vgm_q, &cache)
        .unwrap();
    assert_eq!(mb_hits.len(), 1);
    assert_eq!(
        mb_hits[0].tracks[1]
            .original
            .as_ref()
            .map(|o| o.title.as_str()),
        Some("Bad Apple!!")
    );
}

#[test]
fn end_to_end_plan_and_ffmpeg_lossless_split_with_duplicates_and_resume() {
    let server = MockMetadataServer::start();
    let tmp = TempDir::new().unwrap();

    // Source album folder with katakana circle name (verifies alias -> Alstroemeria Records)
    let rip_dir = tmp
        .path()
        .join("rips")
        .join("[080816] (C74) [アルストロメリアレコーズ] Lovelight [ARCD-0018]");
    let out_dir = tmp.path().join("library");
    fs::create_dir_all(&rip_dir).unwrap();

    // Write a valid 2.5-second 44.1kHz stereo 16-bit PCM WAV image
    let wav_path = rip_dir.join("CDImage.wav");
    write_synthetic_stereo_wav(&wav_path, 44_100, 2.5);
    let orig_wav_sha = sha256_file(&wav_path).unwrap();

    // Write a minimal valid 1x1 PNG cover image
    let cover_path = rip_dir.join("jacket.png");
    write_minimal_png(&cover_path);
    let orig_cover_sha = sha256_file(&cover_path).unwrap();

    // Write a Shift-JIS CUE with 2 tracks (00:00:00 -> 00:01:15 = 1.20s, 00:01:15 -> EOF = 1.30s)
    let cue_text = concat!(
        "REM DATE 2008\r\n",
        "PERFORMER \"アルストロメリアレコーズ\"\r\n",
        "TITLE \"Lovelight\"\r\n",
        "FILE \"CDImage.wav\" WAVE\r\n",
        "  TRACK 01 AUDIO\r\n",
        "    TITLE \"Lovelight\"\r\n",
        "    INDEX 01 00:00:00\r\n",
        "  TRACK 02 AUDIO\r\n",
        "    TITLE \"Bad Apple!!\"\r\n",
        "    INDEX 01 00:01:15\r\n",
    );
    let (sjis_cue, _, _) = SHIFT_JIS.encode(cue_text);
    let cue_path = rip_dir.join("CDImage.cue");
    fs::write(&cue_path, &sjis_cue).unwrap();
    let orig_cue_sha = sha256_file(&cue_path).unwrap();

    let cache_db_path = tmp.path().join("cache.db");
    let cache = MetadataCache::open(&cache_db_path).unwrap();
    let mut client = ProviderClient::new(server.endpoints(), None).unwrap();

    let plan_opts = PlanOptions {
        source_root: tmp.path().join("rips"),
        target_root: out_dir.clone(),
        output_format: OutputAudioFormat::Flac,
        providers: vec![ProviderKind::TouhouDb, ProviderKind::Vgmdb],
        offline: false,
    };

    let plan = build_archive_plan(&plan_opts, &mut client, &cache).unwrap();
    assert_eq!(plan.summary.total_albums, 1);
    assert_eq!(plan.summary.total_tracks, 2);
    assert_eq!(plan.summary.cue_split_tracks, 2);
    assert_eq!(plan.summary.metadata_matched_albums, 1);
    assert_eq!(plan.summary.original_lineage_tracks, 1);

    let alb = &plan.albums[0];
    // Katakana folder circle `[アルストロメリアレコーズ]` unified to canonical `Alstroemeria Records`!
    assert!(alb.target_dir.contains("Alstroemeria Records"));
    assert_eq!(alb.tracks[1].tags.title, "Bad Apple!!");
    assert_eq!(
        alb.tracks[1].tags.original_title.as_deref(),
        Some("Bad Apple!!")
    );
    assert_eq!(alb.tracks[1].tags.original_artist.as_deref(), Some("ZUN"));
    assert_eq!(
        alb.tracks[1].tags.original_work.as_deref(),
        Some("東方幻想郷　～ Lotus Land Story")
    );
    assert!(cache.stats().unwrap().http_entries >= 2);

    // Execute FFmpeg lossless split & tag verification when ffmpeg is present in environment
    if verify_ffmpeg_available("ffmpeg").is_ok() {
        let exec_opts = ExecuteOptions {
            ffmpeg_bin: "ffmpeg".to_string(),
            resume: true,
        };
        let report1 = apply_archive_plan(&plan, &exec_opts, Some(&client), &cache).unwrap();
        assert_eq!(report1.completed_albums, 1);
        assert_eq!(report1.written_tracks, 2);
        assert_eq!(report1.duplicates, 0);
        assert_eq!(report1.failures, 0);

        let trk1_out = Path::new(&alb.tracks[0].output_file);
        let trk2_out = Path::new(&alb.tracks[1].output_file);
        assert!(trk1_out.is_file());
        assert!(trk2_out.is_file());
        assert!(Path::new(&alb.target_cue_path).is_file());

        // Verify UTF-8 CUE written cleanly
        let written_cue = fs::read_to_string(&alb.target_cue_path).unwrap();
        assert!(written_cue.contains("Bad Apple!!"));
        assert!(written_cue.contains("02. Bad Apple!!.flac"));

        // Verify embedded Vorbis tags, cover stream, and sample-exact duration with ffprobe
        if let Ok(probe_out) = Command::new("ffprobe")
            .args([
                "-v",
                "quiet",
                "-print_format",
                "json",
                "-show_format",
                "-show_streams",
            ])
            .arg(trk2_out)
            .output()
        {
            if probe_out.status.success() {
                let probe_json: serde_json::Value =
                    serde_json::from_slice(&probe_out.stdout).unwrap();
                let tags = &probe_json["format"]["tags"];
                assert_eq!(tags["TITLE"].as_str(), Some("Bad Apple!!"));
                assert_eq!(tags["ORIGINAL_ARTIST"].as_str(), Some("ZUN"));
                assert_eq!(
                    tags["ORIGINAL_WORK"].as_str(),
                    Some("東方幻想郷　～ Lotus Land Story")
                );
                assert_eq!(tags["CIRCLE"].as_str(), Some("Alstroemeria Records"));
                let dur: f64 = probe_json["format"]["duration"]
                    .as_str()
                    .unwrap()
                    .parse()
                    .unwrap();
                // 2.50s - 1.20s = 1.30s
                assert!(
                    (dur - 1.30).abs() < 0.02,
                    "unexpected split duration: {dur}"
                );
                let has_cover = probe_json["streams"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s["disposition"]["attached_pic"].as_i64() == Some(1));
                assert!(has_cover, "expected attached_pic cover stream in FLAC");
            }
        }

        // Verify original source rip files are 100% untouched (non-destructive guarantee)
        assert_eq!(sha256_file(&wav_path).unwrap(), orig_wav_sha);
        assert_eq!(sha256_file(&cover_path).unwrap(), orig_cover_sha);
        assert_eq!(sha256_file(&cue_path).unwrap(), orig_cue_sha);

        // Re-running with checkpoint resume skips completed album into `duplicates` (0 failures)
        let report2 = apply_archive_plan(&plan, &exec_opts, Some(&client), &cache).unwrap();
        assert_eq!(report2.resumed_from_checkpoint, 1);
        assert_eq!(report2.written_tracks, 0);
        assert_eq!(report2.duplicates, 2);
        assert_eq!(report2.failures, 0);

        // Partial recovery: remove track 2 (resume=false) -> 1 duplicate, 1 written
        fs::remove_file(trk2_out).unwrap();
        let report3 = apply_archive_plan(
            &plan,
            &ExecuteOptions {
                ffmpeg_bin: "ffmpeg".to_string(),
                resume: false,
            },
            Some(&client),
            &cache,
        )
        .unwrap();
        assert_eq!(report3.written_tracks, 1);
        assert_eq!(report3.duplicates, 1);
        assert_eq!(report3.failures, 0);
    }
}

struct MockMetadataServer {
    base_url: String,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockMetadataServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let base_url = format!("http://127.0.0.1:{}", addr.port());
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let mut buf = [0u8; 4096];
                        if let Ok(n) = stream.read(&mut buf) {
                            let req = String::from_utf8_lossy(&buf[..n]);
                            let path = req
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .unwrap_or("/");
                            let body = route_mock_response(path);
                            let resp = format!(
                                concat!(
                                    "HTTP/1.1 200 OK\r\n",
                                    "Content-Type: application/json; charset=utf-8\r\n",
                                    "Content-Length: {}\r\n",
                                    "Connection: close\r\n\r\n{}",
                                ),
                                body.len(),
                                body
                            );
                            let _ = stream.write_all(resp.as_bytes());
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base_url,
            stop,
            handle: Some(handle),
        }
    }

    fn vocadb_sync_options(&self, tmp: &TempDir, max_pages: u64) -> SyncOptions {
        SyncOptions {
            cache_db: tmp.path().join("vocadb.db"),
            providers: vec![ProviderKind::VocaDb],
            endpoints: ProviderEndpoints {
                vocadb_base: format!("{}/vocadb", self.base_url),
                ..self.endpoints()
            },
            bangumi_token: None,
            bangumi_mirror_prefix: String::new(),
            page_delay_ms: 0,
            max_pages_per_task: Some(max_pages),
        }
    }

    fn endpoints(&self) -> ProviderEndpoints {
        ProviderEndpoints {
            touhoudb_base: self.base_url.clone(),
            vocadb_base: self.base_url.clone(),
            utaitedb_base: self.base_url.clone(),
            musicbrainz_base: self.base_url.clone(),
            bangumi_base: self.base_url.clone(),
            vgmdb_base: self.base_url.clone(),
            cache_ttl_secs: 3600,
        }
    }
}

impl Drop for MockMetadataServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn route_mock_response(path: &str) -> &'static str {
    if path.starts_with("/vocadb/api/songs?") && path.contains("songTypes=Original&") {
        if path.contains("sort=AdditionDate") {
            return r#"{"totalCount":3,"items":[
                {"id":291,"name":"New original","songType":"Original"},
                {"id":289,"name":"Bad Apple!!","songType":"Original"}
            ]}"#;
        }
        if path.contains("start=0&") {
            return r#"{"totalCount":2,"items":[
                {"id":289,"name":"Old title","songType":"Original"}
            ]}"#;
        }
        if path.contains("start=1&") {
            return r#"{"totalCount":2,"items":[
                {"id":290,"name":"Second original","songType":"Original"}
            ]}"#;
        }
        return r#"{"totalCount":2,"items":[]}"#;
    }
    if path.starts_with("/vocadb/api/activityEntries") {
        return r#"{"items":[{
            "createDate":"2026-12-13T08:00:00.5Z",
            "editEvent":"Updated",
            "entry":{"id":289,"entryType":"Song","songType":"Original"}
        }]}"#;
    }
    let path = path.strip_prefix("/vocadb").unwrap_or(path);
    if path.starts_with("/api/artists?") {
        if path.contains("start=0&") {
            r#"{
              "totalCount": 1,
              "items": [{
                "id": 166,
                "name": "Alstroemeria Records",
                "additionalNames": "アルストロメリアレコーズ"
              }]
            }"#
        } else {
            r#"{ "totalCount": 1, "items": [] }"#
        }
    } else if path.starts_with("/api/songs?") {
        if path.contains("start=0&") {
            r#"{
              "totalCount": 1,
              "items": [{
                "id": 289,
                "name": "Bad Apple!!",
                "defaultName": "Bad Apple!!",
                "artistString": "ZUN",
                "songType": "Original",
                "albums": [{ "name": "東方幻想郷　～ Lotus Land Story", "discType": "Album" }]
              }]
            }"#
        } else {
            r#"{ "totalCount": 1, "items": [] }"#
        }
    } else if path.starts_with("/api/activityEntries") {
        r#"{
          "items": [{
            "createDate": "2026-12-13T08:00:00.5Z",
            "editEvent": "Updated",
            "entry": { "id": 82, "entryType": "Album" }
          }]
        }"#
    } else if path.starts_with("/api/albums/82") {
        r#"{
          "id": 82,
          "name": "Lovelight",
          "artistString": "Alstroemeria Records",
          "catalogNumber": "ARCD0018",
          "releaseEvent": { "name": "Comiket 74 Revised" },
          "releaseDate": { "year": 2008, "month": 8, "day": 16 },
          "artists": [{
            "categories": "Circle",
            "artist": {
              "id": 166,
              "name": "Alstroemeria Records",
              "additionalNames": "アルストロメリアレコーズ",
              "artistType": "Circle"
            }
          }],
          "tracks": [
            { "discNumber": 1, "trackNumber": 1, "name": "Lovelight" },
            {
              "discNumber": 1,
              "trackNumber": 2,
              "name": "Bad Apple!!",
              "song": { "id": 1041, "originalVersionId": 289 }
            }
          ]
        }"#
    } else if path.starts_with("/api/albums?") && path.contains("sort=AdditionDate") {
        if path.contains("start=0&") {
            r#"{
              "totalCount": 2,
              "items": [
                {
                  "id": 99,
                  "name": "Dolls",
                  "artistString": "Alstroemeria Records",
                  "catalogNumber": "ARCD0020",
                  "tracks": [{ "discNumber": 1, "trackNumber": 1, "name": "Dolls" }]
                },
                {
                  "id": 82,
                  "name": "Lovelight",
                  "catalogNumber": "ARCD0018",
                  "tracks": []
                }
              ]
            }"#
        } else {
            r#"{ "totalCount": 2, "items": [] }"#
        }
    } else if path.starts_with("/api/albums") {
        if path.contains("start=") && !path.contains("start=0&") {
            return r#"{ "totalCount": 1, "items": [] }"#;
        }
        r#"{
          "totalCount": 1,
          "items": [{
            "id": 82,
            "name": "Lovelight",
            "artistString": "Alstroemeria Records",
            "catalogNumber": "ARCD0018",
            "releaseEvent": { "name": "Comiket 74" },
            "releaseDate": { "year": 2008, "month": 8, "day": 16 },
            "artists": [{
              "categories": "Circle",
              "artist": {
                "id": 166,
                "name": "Alstroemeria Records",
                "additionalNames": "アルストロメリアレコーズ, アルストロメリア・レコーズ",
                "artistType": "Circle"
              }
            }],
            "tracks": [
              {
                "discNumber": 1,
                "trackNumber": 1,
                "name": "Lovelight",
                "song": {
                  "id": 1040,
                  "name": "Lovelight",
                  "artistString": "Masayoshi Minoshima feat. ayame",
                  "lengthSeconds": 240,
                  "songType": "Original"
                }
              },
              {
                "discNumber": 1,
                "trackNumber": 2,
                "name": "Bad Apple!!",
                "song": {
                  "id": 1041,
                  "name": "Bad Apple!!",
                  "artistString": "Masayoshi Minoshima feat. nomico",
                  "lengthSeconds": 317,
                  "songType": "Arrangement",
                  "originalVersionId": 289
                }
              }
            ]
          }]
        }"#
    } else if path.starts_with("/api/songs/289") {
        r#"{
          "id": 289,
          "name": "Bad Apple!!",
          "defaultName": "Bad Apple!!",
          "artistString": "ZUN",
          "albums": [
            { "name": "東方幻想郷　～ Lotus Land Story", "discType": "Album" }
          ]
        }"#
    } else if path.starts_with("/v0/search/subjects") {
        r#"{ "data": [{ "id": 1903 }] }"#
    } else if path.starts_with("/v0/subjects/1903") {
        r#"{
          "id": 1903,
          "name": "放課後ティータイム",
          "name_cn": "放学后Tea Time",
          "date": "2009-07-22",
          "images": { "large": "https://lain.bgm.tv/pic/cover/l/1903.jpg" },
          "infobox": [
            { "key": "厂牌", "value": "ポニーキャニオン" },
            { "key": "艺术家", "value": [{ "v": "放課後ティータイム" }] }
          ]
        }"#
    } else if path.starts_with("/v0/episodes") {
        r#"{
          "data": [
            { "disc": 1, "ep": 1, "sort": 1, "name": "カレーのちライス", "duration_seconds": 200 },
            { "disc": 1, "ep": 2, "sort": 2, "name": "わたしの恋はホッチキス", "duration_seconds": 264 }
          ]
        }"#
    } else if path.starts_with("/search/albums/") {
        r#"{ "results": { "albums": [{ "link": "album/4823", "catalog": "ARCD-0018" }] } }"#
    } else if path.starts_with("/album/4823") {
        r#"{
          "link": "album/4823",
          "catalog": "ARCD-0018",
          "release_date": "2008-08-16",
          "names": { "en": "Lovelight", "ja": "Lovelight" },
          "organizations": [{
            "role": "Publisher",
            "names": { "en": "Alstroemeria Records", "ja": "アルストロメリアレコーズ" }
          }],
          "products": [{
            "names": { "en": "Touhou Project", "ja": "東方Project" }
          }],
          "discs": [{
            "tracks": [
              { "names": { "en": "Lovelight" }, "track_length": "4:00" },
              { "names": { "en": "Bad Apple!!" }, "track_length": "5:17" }
            ]
          }]
        }"#
    } else if path.starts_with("/release/?query=") {
        r#"{ "releases": [{ "id": "mbid-arcd-0018" }] }"#
    } else if path.starts_with("/release/mbid-arcd-0018") {
        r#"{
          "id": "mbid-arcd-0018",
          "title": "Lovelight",
          "date": "2008-08-16",
          "artist-credit": [{ "name": "Alstroemeria Records", "joinphrase": "" }],
          "label-info": [{
            "catalog-number": "ARCD0018",
            "label": {
              "id": "lbl-1",
              "name": "Alstroemeria Records",
              "sort-name": "Alstroemeria Records"
            }
          }],
          "cover-art-archive": { "front": true },
          "media": [{
            "position": 1,
            "tracks": [
              { "position": 1, "title": "Lovelight", "length": 240000 },
              {
                "position": 2,
                "title": "Bad Apple!!",
                "length": 317000,
                "recording": {
                  "relations": [{
                    "type": "performance",
                    "work": {
                      "id": "w-arr",
                      "title": "Bad Apple!! (arrangement)",
                      "relations": [{
                        "type": "based on",
                        "direction": "forward",
                        "work": { "id": "w-orig", "title": "Bad Apple!!" }
                      }]
                    }
                  }]
                }
              }
            ]
          }]
        }"#
    } else {
        "{}"
    }
}

fn write_synthetic_stereo_wav(path: &Path, sample_rate: u32, seconds: f64) {
    let total_frames = (sample_rate as f64 * seconds).round() as u32;
    let num_channels: u16 = 2;
    let bits_per_sample: u16 = 16;
    let byte_rate = sample_rate * u32::from(num_channels) * u32::from(bits_per_sample / 8);
    let block_align = num_channels * (bits_per_sample / 8);
    let data_size = total_frames * u32::from(block_align);
    let riff_size = 36 + data_size;

    let mut bytes = Vec::with_capacity((44 + data_size) as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&riff_size.to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&num_channels.to_le_bytes());
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&byte_rate.to_le_bytes());
    bytes.extend_from_slice(&block_align.to_le_bytes());
    bytes.extend_from_slice(&bits_per_sample.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_size.to_le_bytes());

    for i in 0..total_frames {
        let sample = ((i % 100) as i16 - 50) * 200;
        bytes.extend_from_slice(&sample.to_le_bytes()); // L
        bytes.extend_from_slice(&sample.to_le_bytes()); // R
    }
    fs::write(path, bytes).unwrap();
}

fn write_minimal_png(path: &Path) {
    // Valid 1x1 RGB PNG (69 bytes)
    let png_hex = concat!(
        "89504e470d0a1a0a0000000d4948445200000001000000010802000000907753",
        "de0000000c49444154789c63507038000001a40121f71645f00000000049454e",
        "44ae426082",
    );
    let bytes = hex::decode(png_hex).unwrap();
    fs::write(path, bytes).unwrap();
}
