use crate::cache::MetadataCache;
use crate::executor::{apply_archive_plan, ExecuteOptions};
use crate::incremental::run_incremental_catalog_sync;
use crate::models::{ApplyReport, ArchivePlan, CoverAction, OutputAudioFormat, ProviderKind};
use crate::planner::{build_archive_plan, PlanOptions};
use crate::providers::{ProviderClient, ProviderEndpoints};
use crate::sync::SyncOptions;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const INDEX_HTML: &str = include_str!("web_ui.html");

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
    plan: Option<ArchivePlan>,
    last_report: Option<ApplyReport>,
    sync_in_flight: Arc<AtomicBool>,
}

#[derive(Deserialize)]
struct AddAliasRequest {
    canonical: String,
    aliases: Vec<String>,
}

#[derive(Serialize)]
struct UiStatePayload<'a> {
    source_root: String,
    target_root: String,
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
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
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
        ("GET", "/") | ("GET", "/index.html") => {
            write_response(
                &mut stream,
                200,
                "text/html; charset=utf-8",
                INDEX_HTML.as_bytes(),
            )?;
        }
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
            let payload = UiStatePayload {
                source_root: cfg.source_root.to_string_lossy().to_string(),
                target_root: cfg.target_root.to_string_lossy().to_string(),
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
        ("POST", "/api/plan") => {
            let cache = MetadataCache::open(&cfg.cache_db)?;
            let mut client = ProviderClient::new(cfg.endpoints.clone(), cfg.bgm_token.clone())?;
            let opts = PlanOptions {
                source_root: cfg.source_root.clone(),
                target_root: cfg.target_root.clone(),
                output_format: cfg.output_format,
                providers: cfg.providers.clone(),
                offline: cfg.offline,
            };
            match build_archive_plan(&opts, &mut client, &cache) {
                Ok(new_plan) => {
                    if let Ok(js_pretty) = serde_json::to_string_pretty(&new_plan) {
                        let _ = fs::write(&cfg.plan_path, js_pretty.as_bytes());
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
                serve_static_file(&mut stream, &p)?;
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
                serve_static_file(&mut stream, &p)?;
            } else {
                write_json_error(&mut stream, 404, "archived track not found")?;
            }
        }
        ("GET", "/api/catalog") => {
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
            let (total, items) = cache.query_catalog_albums(prov, kw, limit, offset)?;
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
        _ => {
            write_json_error(&mut stream, 404, "not found")?;
        }
    }

    Ok(())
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

fn serve_static_file(stream: &mut TcpStream, path: &Path) -> Result<()> {
    let bytes = fs::read(path)?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "ogg" | "opus" => "audio/ogg",
        "png" => "image/png",
        "webp" => "image/webp",
        _ => "image/jpeg",
    };
    write_response(stream, 200, mime, &bytes)
}

fn write_json_error(stream: &mut TcpStream, status: u16, message: &str) -> Result<()> {
    let body = json!({ "error": message }).to_string();
    write_response(
        stream,
        status,
        "application/json; charset=utf-8",
        body.as_bytes(),
    )
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
) -> Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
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
