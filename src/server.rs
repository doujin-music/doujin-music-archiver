mod catalog_detail;
mod streaming;

use crate::cache::{AlbumPageRequest, AlbumSort, CatalogAlbumFilters, MetadataCache};
use crate::executor::{apply_archive_plan, ExecuteOptions};
use crate::incremental::run_incremental_catalog_sync;
use crate::models::{ApplyReport, ArchivePlan, CoverAction, OutputAudioFormat, ProviderKind};
use crate::planner::{build_archive_plan, validate_non_destructive_paths, PlanOptions};
use crate::providers::{ProviderClient, ProviderEndpoints};
use crate::sync::SyncOptions;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const MAX_SEARCH_CHARS: usize = 512;

fn album_sort(query: &HashMap<String, String>) -> Result<AlbumSort, &'static str> {
    match query.get("sort").map(String::as_str) {
        None | Some("") => Ok(AlbumSort::Default),
        Some("release_asc") => Ok(AlbumSort::ReleaseAsc),
        Some("release_desc") => Ok(AlbumSort::ReleaseDesc),
        Some(_) => Err("sort 仅支持 release_asc 或 release_desc"),
    }
}

#[derive(Clone)]
pub struct ServerConfig {
    pub cache_db: PathBuf,
    pub source_root: PathBuf,
    pub target_root: PathBuf,
    pub plan_path: PathBuf,
    pub output_format: OutputAudioFormat,
    pub providers: Vec<ProviderKind>,
    pub offline: bool,
    pub ffmpeg_bin: String,
    pub endpoints: ProviderEndpoints,
    pub bgm_token: Option<String>,
}

struct SharedState {
    source_root: PathBuf,
    target_root: PathBuf,
    plan_path: PathBuf,
    output_format: OutputAudioFormat,
    providers: Vec<ProviderKind>,
    offline: bool,
    plan: Option<ArchivePlan>,
    last_report: Option<ApplyReport>,
    sync_in_flight: Arc<AtomicBool>,
}

#[derive(Deserialize)]
struct AddAliasRequest {
    canonical: String,
    aliases: Vec<String>,
}

#[derive(Deserialize)]
struct UpdateConfigRequest {
    source_root: Option<String>,
    target_root: Option<String>,
    output_format: Option<OutputAudioFormat>,
    providers: Option<Vec<ProviderKind>>,
    offline: Option<bool>,
    rebuild_plan: Option<bool>,
}

#[derive(Serialize)]
struct UiStatePayload<'a> {
    source_root: String,
    target_root: String,
    output_format: OutputAudioFormat,
    providers: &'a [ProviderKind],
    offline: bool,
    sync_running: bool,
    plan: &'a Option<ArchivePlan>,
    last_report: &'a Option<ApplyReport>,
    archived_track_count: usize,
    track_exists: HashMap<String, bool>,
    cover_exists: HashMap<String, bool>,
    cache_stats: crate::cache::CacheStats,
    catalog_summary: crate::cache::CatalogSummary,
    sync_cursors: Vec<crate::cache::SyncCursorRecord>,
    circle_aliases: Vec<crate::cache::CircleAliasEntry>,
    checkpoints: Vec<crate::cache::CheckpointRecord>,
}

pub fn run_web_server(bind_addr: &str, cfg: ServerConfig) -> Result<()> {
    let listener = TcpListener::bind(bind_addr)
        .with_context(|| format!("failed to bind HTTP server on {bind_addr}"))?;
    println!("Web console listening on http://{bind_addr}");
    let stop = Arc::new(AtomicBool::new(false));
    run_server_with_listener(listener, cfg, stop)
}

pub fn run_server_with_listener(
    listener: TcpListener,
    cfg: ServerConfig,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    listener.set_nonblocking(true)?;

    let initial_plan = if cfg.plan_path.is_file() {
        fs::read_to_string(&cfg.plan_path)
            .ok()
            .and_then(|s| serde_json::from_str::<ArchivePlan>(&s).ok())
    } else if cfg.source_root.exists() {
        let cache = MetadataCache::open(&cfg.cache_db)?;
        let mut client = ProviderClient::new(cfg.endpoints.clone(), cfg.bgm_token.clone())?;
        let opts = PlanOptions {
            source_root: cfg.source_root.clone(),
            target_root: cfg.target_root.clone(),
            output_format: cfg.output_format,
            providers: cfg.providers.clone(),
            offline: cfg.offline,
        };
        let built = build_archive_plan(&opts, &mut client, &cache).ok();
        if let Some(ref p) = built {
            if let Ok(js) = serde_json::to_string_pretty(p) {
                let _ = fs::write(&cfg.plan_path, js.as_bytes());
            }
        }
        built
    } else {
        None
    };

    let shared = Arc::new(Mutex::new(SharedState {
        source_root: cfg.source_root.clone(),
        target_root: cfg.target_root.clone(),
        plan_path: cfg.plan_path.clone(),
        output_format: cfg.output_format,
        providers: cfg.providers.clone(),
        offline: cfg.offline,
        plan: initial_plan,
        last_report: None,
        sync_in_flight: Arc::new(AtomicBool::new(false)),
    }));

    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let cfg_clone = cfg.clone();
                let state_clone = Arc::clone(&shared);
                thread::spawn(move || {
                    let _ = handle_connection(stream, &cfg_clone, &state_clone);
                });
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(15));
            }
            Err(_) => break,
        }
    }

    Ok(())
}

fn handle_connection(
    mut stream: TcpStream,
    cfg: &ServerConfig,
    shared: &Arc<Mutex<SharedState>>,
) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);

    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let method = parts[0];
    let raw_target = parts[1];

    let mut content_length: usize = 0;
    let mut range_header: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            if key.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            } else if key.eq_ignore_ascii_case("range") {
                range_header = Some(v.trim().to_string());
            }
        }
    }

    let mut body = vec![0u8; content_length.min(1024 * 1024)];
    if !body.is_empty() {
        reader.read_exact(&mut body)?;
    }

    let (path, query_str) = raw_target.split_once('?').unwrap_or((raw_target, ""));
    let query = parse_query(query_str);

    match (method, path) {
        ("GET", "/api/health") => {
            let payload = json!({ "status": "ok" }).to_string();
            write_response(
                &mut stream,
                200,
                "application/json; charset=utf-8",
                payload.as_bytes(),
            )?;
        }
        ("GET", "/api/state") => {
            let cache = MetadataCache::open(&cfg.cache_db)?;
            let guard = shared.lock().unwrap();
            let (track_exists, cover_exists, archived_count) = inspect_disk_status(&guard.plan);
            let sync_running = guard.sync_in_flight.load(Ordering::Relaxed);
            let payload = UiStatePayload {
                source_root: guard.source_root.to_string_lossy().to_string(),
                target_root: guard.target_root.to_string_lossy().to_string(),
                output_format: guard.output_format,
                providers: &guard.providers,
                offline: guard.offline,
                sync_running,
                plan: &guard.plan,
                last_report: &guard.last_report,
                archived_track_count: archived_count,
                track_exists,
                cover_exists,
                cache_stats: cache.stats()?,
                catalog_summary: cache.catalog_summary()?,
                sync_cursors: cache.list_sync_cursors()?,
                circle_aliases: cache.list_circle_aliases()?,
                checkpoints: cache.list_checkpoints()?,
            };
            let js = serde_json::to_string(&payload)?;
            write_response(
                &mut stream,
                200,
                "application/json; charset=utf-8",
                js.as_bytes(),
            )?;
        }
        ("POST", "/api/config") => {
            let parsed: Result<UpdateConfigRequest, _> = serde_json::from_slice(&body);
            let req = match parsed {
                Ok(r) => r,
                Err(e) => {
                    write_json_error(&mut stream, 400, &e.to_string())?;
                    return Ok(());
                }
            };

            let (next_opts, plan_out_path) = {
                let guard = shared.lock().unwrap();
                let src = req
                    .source_root
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| guard.source_root.clone());
                let tgt = req
                    .target_root
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| guard.target_root.clone());
                let fmt = req.output_format.unwrap_or(guard.output_format);
                let provs = req.providers.unwrap_or_else(|| guard.providers.clone());
                let off = req.offline.unwrap_or(guard.offline);
                (
                    PlanOptions {
                        source_root: src,
                        target_root: tgt,
                        output_format: fmt,
                        providers: provs,
                        offline: off,
                    },
                    guard.plan_path.clone(),
                )
            };

            if let Err(e) =
                validate_non_destructive_paths(&next_opts.source_root, &next_opts.target_root)
            {
                write_json_error(&mut stream, 400, &e.to_string())?;
                return Ok(());
            }

            {
                let mut guard = shared.lock().unwrap();
                guard.source_root = next_opts.source_root.clone();
                guard.target_root = next_opts.target_root.clone();
                guard.output_format = next_opts.output_format;
                guard.providers = next_opts.providers.clone();
                guard.offline = next_opts.offline;
            }

            if req.rebuild_plan.unwrap_or(true) {
                let cache = MetadataCache::open(&cfg.cache_db)?;
                let mut client = ProviderClient::new(cfg.endpoints.clone(), cfg.bgm_token.clone())?;
                match build_archive_plan(&next_opts, &mut client, &cache) {
                    Ok(new_plan) => {
                        if let Ok(js_pretty) = serde_json::to_string_pretty(&new_plan) {
                            let _ = fs::write(&plan_out_path, js_pretty.as_bytes());
                        }
                        let resp = json!({ "ok": true, "plan": new_plan }).to_string();
                        shared.lock().unwrap().plan = Some(new_plan);
                        write_response(
                            &mut stream,
                            200,
                            "application/json; charset=utf-8",
                            resp.as_bytes(),
                        )?;
                    }
                    Err(e) => {
                        write_json_error(&mut stream, 400, &e.to_string())?;
                    }
                }
            } else {
                let resp = json!({ "ok": true }).to_string();
                write_response(
                    &mut stream,
                    200,
                    "application/json; charset=utf-8",
                    resp.as_bytes(),
                )?;
            }
        }
        ("POST", "/api/plan") => {
            let (opts, plan_out_path) = {
                let guard = shared.lock().unwrap();
                (
                    PlanOptions {
                        source_root: guard.source_root.clone(),
                        target_root: guard.target_root.clone(),
                        output_format: guard.output_format,
                        providers: guard.providers.clone(),
                        offline: guard.offline,
                    },
                    guard.plan_path.clone(),
                )
            };
            let cache = MetadataCache::open(&cfg.cache_db)?;
            let mut client = ProviderClient::new(cfg.endpoints.clone(), cfg.bgm_token.clone())?;
            match build_archive_plan(&opts, &mut client, &cache) {
                Ok(new_plan) => {
                    if let Ok(js_pretty) = serde_json::to_string_pretty(&new_plan) {
                        let _ = fs::write(&plan_out_path, js_pretty.as_bytes());
                    }
                    let js = serde_json::to_string(&new_plan)?;
                    shared.lock().unwrap().plan = Some(new_plan);
                    write_response(
                        &mut stream,
                        200,
                        "application/json; charset=utf-8",
                        js.as_bytes(),
                    )?;
                }
                Err(e) => {
                    write_json_error(&mut stream, 400, &e.to_string())?;
                }
            }
        }
        ("POST", "/api/apply") => {
            let current_plan = shared.lock().unwrap().plan.clone();
            let Some(plan) = current_plan else {
                write_json_error(&mut stream, 400, "no active plan loaded")?;
                return Ok(());
            };
            let cache = MetadataCache::open(&cfg.cache_db)?;
            let client = ProviderClient::new(cfg.endpoints.clone(), cfg.bgm_token.clone())?;
            let exec_opts = ExecuteOptions {
                ffmpeg_bin: cfg.ffmpeg_bin.clone(),
                resume: true,
            };
            match apply_archive_plan(&plan, &exec_opts, Some(&client), &cache) {
                Ok(report) => {
                    let js = serde_json::to_string(&report)?;
                    shared.lock().unwrap().last_report = Some(report);
                    write_response(
                        &mut stream,
                        200,
                        "application/json; charset=utf-8",
                        js.as_bytes(),
                    )?;
                }
                Err(e) => {
                    write_json_error(&mut stream, 500, &e.to_string())?;
                }
            }
        }
        ("GET", "/api/aliases") => {
            let cache = MetadataCache::open(&cfg.cache_db)?;
            let prov = query.get("provider").map(String::as_str);
            let kw = query.get("q").map(String::as_str);
            let limit: usize = query
                .get("limit")
                .and_then(|s| s.parse().ok())
                .unwrap_or(50);
            let offset: usize = query
                .get("offset")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let (total, items) = cache.query_circle_aliases(prov, kw, limit, offset)?;
            let payload = json!({
                "total": total,
                "limit": limit,
                "offset": offset,
                "items": items,
            })
            .to_string();
            write_response(
                &mut stream,
                200,
                "application/json; charset=utf-8",
                payload.as_bytes(),
            )?;
        }
        ("POST", "/api/aliases") => {
            let parsed: Result<AddAliasRequest, _> = serde_json::from_slice(&body);
            match parsed {
                Ok(req) => {
                    let cache = MetadataCache::open(&cfg.cache_db)?;
                    cache.register_circle_aliases(&req.canonical, &req.aliases, "manual", None)?;
                    let ok = json!({ "ok": true }).to_string();
                    write_response(
                        &mut stream,
                        200,
                        "application/json; charset=utf-8",
                        ok.as_bytes(),
                    )?;
                }
                Err(e) => write_json_error(&mut stream, 400, &e.to_string())?,
            }
        }
        ("POST", "/api/sync/incremental") => {
            let lock_flag = {
                let guard = shared.lock().unwrap();
                Arc::clone(&guard.sync_in_flight)
            };
            if lock_flag
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                let busy = json!({ "status": "already_running" }).to_string();
                write_response(
                    &mut stream,
                    200,
                    "application/json; charset=utf-8",
                    busy.as_bytes(),
                )?;
                return Ok(());
            }

            let sync_opts = SyncOptions {
                cache_db: cfg.cache_db.clone(),
                providers: vec![
                    ProviderKind::TouhouDb,
                    ProviderKind::UtaiteDb,
                    ProviderKind::Bangumi,
                    ProviderKind::VocaDb,
                ],
                endpoints: cfg.endpoints.clone(),
                bangumi_token: cfg.bgm_token.clone(),
                bangumi_mirror_prefix: "https://gh-proxy.com".to_string(),
                page_delay_ms: 150,
                max_pages_per_task: Some(15),
            };
            thread::spawn(move || {
                let _ = run_incremental_catalog_sync(&sync_opts);
                lock_flag.store(false, Ordering::SeqCst);
            });

            let ok = json!({ "status": "started" }).to_string();
            write_response(
                &mut stream,
                200,
                "application/json; charset=utf-8",
                ok.as_bytes(),
            )?;
        }
        ("GET", "/api/cover") => {
            let a_idx: usize = query
                .get("album")
                .and_then(|s| s.parse().ok())
                .unwrap_or(usize::MAX);
            let cover_path = {
                let guard = shared.lock().unwrap();
                guard
                    .plan
                    .as_ref()
                    .and_then(|p| p.albums.get(a_idx))
                    .and_then(resolve_existing_cover_path)
            };
            if let Some(p) = cover_path {
                serve_static_asset(&mut stream, &p)?;
            } else {
                write_json_error(&mut stream, 404, "cover not found")?;
            }
        }
        ("GET", "/api/audio") => {
            let a_idx: usize = query
                .get("album")
                .and_then(|s| s.parse().ok())
                .unwrap_or(usize::MAX);
            let t_idx: usize = query
                .get("track")
                .and_then(|s| s.parse().ok())
                .unwrap_or(usize::MAX);
            let audio_path = {
                let guard = shared.lock().unwrap();
                guard
                    .plan
                    .as_ref()
                    .and_then(|p| p.albums.get(a_idx))
                    .and_then(|a| a.tracks.get(t_idx))
                    .map(|t| PathBuf::from(&t.output_file))
                    .filter(|p| p.is_file())
            };
            if let Some(p) = audio_path {
                serve_media_stream(&mut stream, &p, range_header.as_deref())?;
            } else {
                write_json_error(&mut stream, 404, "archived track not found")?;
            }
        }
        ("GET", "/api/streaming") => {
            let offline = shared
                .lock()
                .map_err(|_| anyhow::anyhow!("server state unavailable"))?
                .offline;
            if offline {
                return write_json_error(&mut stream, 403, "离线模式下无法查询流媒体");
            }
            let request = match streaming::Search::from_query(&query) {
                Ok(request) => request,
                Err(message) => return write_json_error(&mut stream, 400, message),
            };
            let results = match request.lookup() {
                Ok(results) => results,
                Err(_) => return write_json_error(&mut stream, 503, "无法初始化流媒体查询"),
            };
            write_response(
                &mut stream,
                200,
                "application/json; charset=utf-8",
                &serde_json::to_vec(&results)?,
            )?;
        }
        ("GET", "/api/catalog") => {
            let sort = match album_sort(&query) {
                Ok(sort) => sort,
                Err(message) => return write_json_error(&mut stream, 400, message),
            };
            let filters = CatalogAlbumFilters {
                provider: query.get("provider").map(String::as_str),
                keyword: query.get("q").map(String::as_str),
                circle: query.get("circle").map(String::as_str),
                artist: query.get("artist").map(String::as_str),
            };
            let role = query.get("role").map(String::as_str);
            if [filters.keyword, filters.circle, filters.artist, role]
                .into_iter()
                .flatten()
                .any(|s| s.contains('\0') || s.chars().count() > MAX_SEARCH_CHARS)
            {
                return write_json_error(
                    &mut stream,
                    400,
                    &format!("搜索字段不能包含空字符，且每项最多 {MAX_SEARCH_CHARS} 个字符"),
                );
            }
            let limit: usize = query
                .get("limit")
                .and_then(|s| s.parse().ok())
                .unwrap_or(50);
            let offset: usize = query
                .get("offset")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let (total, items) = match MetadataCache::open(&cfg.cache_db).and_then(|cache| {
                cache.catalog_page(
                    filters,
                    role,
                    AlbumPageRequest {
                        sort,
                        limit,
                        offset,
                    },
                )
            }) {
                Ok(page) => page,
                Err(err) => {
                    return write_json_error(&mut stream, 500, &format!("曲库搜索失败，{err}"));
                }
            };
            let payload = json!({
                "total": total,
                "limit": limit,
                "offset": offset,
                "items": items,
            })
            .to_string();
            write_response(
                &mut stream,
                200,
                "application/json; charset=utf-8",
                payload.as_bytes(),
            )?;
        }
        ("GET", "/api/catalog/artist") => {
            catalog_detail::artist(&mut stream, &cfg.cache_db, &query)?;
        }
        ("GET", "/api/catalog/related") => {
            catalog_detail::related(&mut stream, &cfg.cache_db, &query)?;
        }
        ("GET", "/api/catalog/lyrics") => {
            catalog_detail::lyrics(&mut stream, &cfg.cache_db, &query)?;
        }
        ("GET", "/api/catalog/releases") => {
            catalog_detail::releases(&mut stream, &cfg.cache_db, &query)?;
        }
        ("GET", "/api/catalog/tracks") => {
            let cache = MetadataCache::open(&cfg.cache_db)?;
            let prov = query.get("provider").map(String::as_str).unwrap_or("");
            let aid = query.get("album_id").map(String::as_str).unwrap_or("");
            let tracks = cache.get_catalog_album_tracks(prov, aid)?;
            let payload = serde_json::to_string(&tracks)?;
            write_response(
                &mut stream,
                200,
                "application/json; charset=utf-8",
                payload.as_bytes(),
            )?;
        }
        ("GET", asset_path) if !asset_path.starts_with("/api/") => {
            serve_ui_asset(&mut stream, discover_ui_dist_dir().as_deref(), asset_path)?;
        }
        _ => {
            write_json_error(&mut stream, 404, "not found")?;
        }
    }

    Ok(())
}

fn discover_ui_dist_dir() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("DMA_UI_DIR") {
        let p = PathBuf::from(explicit);
        if p.join("index.html").is_file() {
            return Some(p);
        }
    }
    let cwd_dist = PathBuf::from("ui").join("dist");
    if cwd_dist.join("index.html").is_file() {
        return Some(cwd_dist);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let candidates = [
                exe_dir.join("ui").join("dist"),
                exe_dir.join("..").join("ui").join("dist"),
                exe_dir.join("..").join("..").join("ui").join("dist"),
            ];
            for cand in candidates {
                if cand.join("index.html").is_file() {
                    return Some(cand);
                }
            }
        }
    }
    None
}

fn resolve_safe_dist_asset(dist_dir: &Path, req_path: &str) -> Option<PathBuf> {
    let rel = req_path.trim_start_matches('/');
    if rel.is_empty() || rel.contains("..") || rel.contains('\\') {
        return None;
    }
    let root_canon = fs::canonicalize(dist_dir).ok()?;
    let candidate = root_canon.join(rel);
    let cand_canon = fs::canonicalize(&candidate).ok()?;
    if cand_canon.starts_with(&root_canon) && cand_canon.is_file() {
        Some(cand_canon)
    } else {
        None
    }
}

fn inspect_disk_status(
    plan: &Option<ArchivePlan>,
) -> (HashMap<String, bool>, HashMap<String, bool>, usize) {
    let mut track_exists = HashMap::new();
    let mut cover_exists = HashMap::new();
    let mut count = 0usize;

    if let Some(p) = plan {
        for (a_idx, alb) in p.albums.iter().enumerate() {
            let has_cov = resolve_existing_cover_path(alb).is_some();
            cover_exists.insert(a_idx.to_string(), has_cov);
            for (t_idx, trk) in alb.tracks.iter().enumerate() {
                let ok = Path::new(&trk.output_file).is_file();
                if ok {
                    count += 1;
                }
                track_exists.insert(format!("{a_idx}:{t_idx}"), ok);
            }
        }
    }

    (track_exists, cover_exists, count)
}

fn resolve_existing_cover_path(alb: &crate::models::AlbumPlan) -> Option<PathBuf> {
    match &alb.cover_action {
        CoverAction::CopyLocal {
            source_path,
            target_path,
        } => {
            let tgt = PathBuf::from(target_path);
            if tgt.is_file() {
                Some(tgt)
            } else {
                let src = PathBuf::from(source_path);
                src.is_file().then_some(src)
            }
        }
        CoverAction::DownloadRemote { target_path, .. } => {
            let tgt = PathBuf::from(target_path);
            tgt.is_file().then_some(tgt)
        }
        CoverAction::None => None,
    }
}

fn mime_for_path(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "ogg" | "opus" => "audio/ogg",
        "png" => "image/png",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        _ => "image/jpeg",
    }
}

fn serve_ui_asset(stream: &mut impl Write, dist_dir: Option<&Path>, path: &str) -> Result<()> {
    let path = if path == "/" { "/index.html" } else { path };
    if let Some(asset) = dist_dir.and_then(|dir| resolve_safe_dist_asset(dir, path)) {
        return serve_static_asset(stream, &asset);
    }
    if path == "/index.html" {
        return write_response(
            stream,
            503,
            "text/plain; charset=utf-8",
            concat!(
                "未找到 Web 控制台。请在项目根目录执行以下命令后刷新页面。\n",
                "npm --prefix ui ci && npm --prefix ui run build\n\n",
                "如已构建，请将 DMA_UI_DIR 指向包含 index.html 的构建目录后重启服务。\n",
            )
            .as_bytes(),
        );
    }
    write_json_error(stream, 404, "not found")
}

fn serve_static_asset(stream: &mut impl Write, path: &Path) -> Result<()> {
    let bytes = fs::read(path)?;
    write_response(stream, 200, mime_for_path(path), &bytes)
}

fn serve_media_stream(
    stream: &mut TcpStream,
    path: &Path,
    range_header: Option<&str>,
) -> Result<()> {
    let mut file = File::open(path)?;
    let total_len = file.metadata()?.len();
    let mime = mime_for_path(path);

    if total_len == 0 {
        return write_response(stream, 200, mime, &[]);
    }

    if let Some((start, end)) = range_header.and_then(|h| parse_byte_range(h, total_len)) {
        let chunk_len = end - start + 1;
        file.seek(SeekFrom::Start(start))?;
        let header = format!(
            concat!(
                "HTTP/1.1 206 Partial Content\r\n",
                "Content-Type: {}\r\n",
                "Accept-Ranges: bytes\r\n",
                "Content-Range: bytes {}-{}/{}\r\n",
                "Content-Length: {}\r\n",
                "Cache-Control: no-store\r\n",
                "Connection: close\r\n\r\n",
            ),
            mime, start, end, total_len, chunk_len
        );
        stream.write_all(header.as_bytes())?;
        stream_reader_len(&mut file, stream, chunk_len)?;
        stream.flush()?;
        return Ok(());
    }

    let header = format!(
        concat!(
            "HTTP/1.1 200 OK\r\n",
            "Content-Type: {}\r\n",
            "Accept-Ranges: bytes\r\n",
            "Content-Length: {}\r\n",
            "Cache-Control: no-store\r\n",
            "Connection: close\r\n\r\n",
        ),
        mime, total_len
    );
    stream.write_all(header.as_bytes())?;
    stream_reader_len(&mut file, stream, total_len)?;
    stream.flush()?;
    Ok(())
}

fn parse_byte_range(header_val: &str, total_len: u64) -> Option<(u64, u64)> {
    let spec = header_val.trim().strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (start_s, end_s) = first.split_once('-')?;
    if start_s.is_empty() {
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix);
        return Some((start, total_len - 1));
    }
    let start: u64 = start_s.parse().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_s.is_empty() {
        total_len - 1
    } else {
        end_s.parse::<u64>().ok()?.min(total_len - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

fn stream_reader_len(file: &mut File, stream: &mut TcpStream, mut remaining: u64) -> Result<()> {
    let mut buf = [0u8; 64 * 1024];
    while remaining > 0 {
        let to_read = (buf.len() as u64).min(remaining) as usize;
        let n = file.read(&mut buf[..to_read])?;
        if n == 0 {
            break;
        }
        stream.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    Ok(())
}

fn write_json_error(stream: &mut impl Write, status: u16, message: &str) -> Result<()> {
    let body = json!({ "error": message }).to_string();
    write_response(
        stream,
        status,
        "application/json; charset=utf-8",
        body.as_bytes(),
    )
}

fn write_response(
    stream: &mut impl Write,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    };
    let header = format!(
        concat!(
            "HTTP/1.1 {} {}\r\n",
            "Content-Type: {}\r\n",
            "Content-Length: {}\r\n",
            "Cache-Control: no-store\r\n",
            "Connection: close\r\n\r\n",
        ),
        status,
        reason,
        content_type,
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

fn parse_query(q: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in q.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        map.insert(percent_decode(k), percent_decode(v));
    }
    map
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
            out.push(bytes[i]);
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::serve_ui_asset;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn serves_built_ui_at_both_index_paths() {
        let dist = TempDir::new().unwrap();
        let html = "<div id=\"root\"></div>";
        fs::write(dist.path().join("index.html"), html).unwrap();

        for path in ["/", "/index.html"] {
            let mut response = Vec::new();
            serve_ui_asset(&mut response, Some(dist.path()), path).unwrap();
            let response = String::from_utf8(response).unwrap();
            assert!(response.starts_with("HTTP/1.1 200 OK\r\n"));
            assert!(response.contains("Content-Type: text/html"));
            assert!(response.ends_with(html));
        }
    }

    #[test]
    fn missing_ui_returns_build_instructions_only_for_index_paths() {
        for path in ["/", "/index.html"] {
            let mut response = Vec::new();
            serve_ui_asset(&mut response, None, path).unwrap();
            let response = String::from_utf8(response).unwrap();
            assert!(response.starts_with("HTTP/1.1 503 Service Unavailable\r\n"));
            assert!(response.contains("npm --prefix ui run build"));
            assert!(response.contains("DMA_UI_DIR"));
        }

        let mut response = Vec::new();
        serve_ui_asset(&mut response, None, "/assets/missing.js").unwrap();
        assert!(response.starts_with(b"HTTP/1.1 404 Not Found\r\n"));
    }
}
