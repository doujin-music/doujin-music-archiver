use crate::cache::{
    CatalogAlbumInput, CatalogSongInput, CatalogTrackInput, MetadataCache, SyncCursorRecord,
};
use crate::models::ProviderKind;
use crate::providers::{ProviderEndpoints, DEFAULT_USER_AGENT};
use anyhow::{anyhow, Context, Result};
use reqwest::blocking::Client;
use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct SyncOptions {
    pub cache_db: PathBuf,
    pub providers: Vec<ProviderKind>,
    pub endpoints: ProviderEndpoints,
    pub bangumi_token: Option<String>,
    pub bangumi_mirror_prefix: String,
    pub page_delay_ms: u64,
    /// Optional cap of pages per shard (None = unlimited full-catalog sync)
    pub max_pages_per_task: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(
    rename_all = "camelCase",
    bound(deserialize = "T: serde::de::DeserializeOwned")
)]
pub(crate) struct VocaPagedResponse<T> {
    #[serde(default)]
    pub(crate) items: Vec<T>,
    #[serde(default)]
    pub(crate) total_count: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VocaArtistEntry {
    pub(crate) id: u64,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) additional_names: Option<String>,
    #[serde(default)]
    pub(crate) artist_type: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VocaSongEntry {
    pub(crate) id: u64,
    pub(crate) name: Option<String>,
    pub(crate) default_name: Option<String>,
    pub(crate) artist_string: Option<String>,
    pub(crate) song_type: Option<String>,
    pub(crate) original_version_id: Option<u64>,
    pub(crate) length_seconds: Option<u32>,
    pub(crate) publish_date: Option<String>,
    #[serde(default)]
    pub(crate) albums: Vec<VocaAlbumBrief>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VocaAlbumBrief {
    pub(crate) name: String,
    pub(crate) disc_type: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VocaAlbumEntry {
    pub(crate) id: u64,
    name: String,
    artist_string: Option<String>,
    catalog_number: Option<String>,
    release_event: Option<VocaNamedObj>,
    release_date: Option<VocaOptDate>,
    main_picture: Option<VocaPicObj>,
    #[serde(default)]
    artists: Vec<VocaAlbumArtistRef>,
    #[serde(default)]
    tracks: Vec<VocaAlbumTrackRef>,
}

#[derive(Debug, Deserialize)]
struct VocaNamedObj {
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VocaOptDate {
    year: Option<u32>,
    month: Option<u32>,
    day: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaPicObj {
    url_original: Option<String>,
    url_thumb: Option<String>,
}

#[derive(Debug, Deserialize)]
struct VocaAlbumArtistRef {
    #[serde(default)]
    categories: String,
    artist: Option<VocaAlbumArtistInner>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaAlbumArtistInner {
    name: String,
    additional_names: Option<String>,
    artist_type: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaAlbumTrackRef {
    #[serde(default = "default_disc")]
    disc_number: u32,
    track_number: u32,
    name: String,
    song: Option<VocaTrackSongRef>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaTrackSongRef {
    id: u64,
    artist_string: Option<String>,
    length_seconds: Option<u32>,
    original_version_id: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct BgmArchiveSubjectLine {
    id: u64,
    #[serde(rename = "type")]
    subject_type: u32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    name_cn: String,
    #[serde(default)]
    date: Option<String>,
    #[serde(default)]
    infobox: String,
}

#[derive(Debug, Deserialize)]
struct BgmArchiveEpisodeLine {
    subject_id: u64,
    #[serde(default)]
    sort: Option<f64>,
    #[serde(default)]
    ep: Option<f64>,
    #[serde(default)]
    disc: u32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    duration: String,
}

fn default_disc() -> u32 {
    1
}

/// Run incremental, checkpoint-resumable full-catalog sync across all requested providers.
pub fn run_full_catalog_sync(opts: &SyncOptions) -> Result<()> {
    let cache = MetadataCache::open(&opts.cache_db)?;
    let http = Client::builder()
        .user_agent(DEFAULT_USER_AGENT)
        .http1_only()
        .timeout(Duration::from_secs(30))
        .build()
        .context("failed to build sync HTTP client")?;

    for &provider in &opts.providers {
        match provider {
            ProviderKind::TouhouDb => {
                sync_vocadb_site(
                    &http,
                    &cache,
                    "touhoudb",
                    &opts.endpoints.touhoudb_base,
                    true,
                    opts,
                )?;
            }
            ProviderKind::UtaiteDb => {
                sync_vocadb_site(
                    &http,
                    &cache,
                    "utaitedb",
                    &opts.endpoints.utaitedb_base,
                    true,
                    opts,
                )?;
            }
            ProviderKind::VocaDb => {
                sync_vocadb_site(
                    &http,
                    &cache,
                    "vocadb",
                    &opts.endpoints.vocadb_base,
                    false,
                    opts,
                )?;
            }
            ProviderKind::Bangumi => {
                sync_bangumi_catalog(&http, &cache, opts)?;
            }
            _ => {}
        }
    }

    let _ = cache.backfill_all_missing_lineages();
    Ok(())
}

fn sync_vocadb_site(
    http: &Client,
    cache: &MetadataCache,
    provider: &str,
    base_url: &str,
    sync_original_songs_first: bool,
    opts: &SyncOptions,
) -> Result<()> {
    let base = base_url.trim_end_matches('/');

    // Phase 1: Sync all Circles & Labels + aliases
    if let Err(e) = sync_vocadb_artists(http, cache, provider, base, opts) {
        eprintln!("[WARN] {provider}:artists paused: {e}");
        if e.to_string().contains("403") {
            mark_blocked_task(
                cache,
                &format!("{provider}:albums"),
                provider,
                "albums",
                &e.to_string(),
            )?;
            return Ok(());
        }
    }

    // Phase 2: Sync Original songs so album tracks link lineage locally in SQLite
    if sync_original_songs_first {
        if let Err(e) = sync_vocadb_original_songs(http, cache, provider, base, opts) {
            eprintln!("[WARN] {provider}:original_songs paused: {e}");
        }
    }

    // Phase 3: Sync all Albums + Tracklists
    if let Err(e) = sync_vocadb_albums(http, cache, provider, base, opts) {
        eprintln!("[WARN] {provider}:albums paused: {e}");
    }

    Ok(())
}

fn sync_vocadb_artists(
    http: &Client,
    cache: &MetadataCache,
    provider: &str,
    base: &str,
    opts: &SyncOptions,
) -> Result<()> {
    let task_key = format!("{provider}:artists");
    let mut cur = load_or_init_cursor(cache, &task_key, provider, "artists")?;
    if cur.status == "completed" {
        if let Some(tot) = cur.total_count {
            if cur.next_offset >= tot {
                return Ok(());
            }
        }
    }

    cur.status = "running".to_string();
    cache.upsert_sync_cursor(&cur)?;

    let batch_size = 100u64;
    let run_start = Instant::now();
    let mut session_processed = 0u64;
    let mut pages = 0u64;

    loop {
        if let Some(max_p) = opts.max_pages_per_task {
            if pages >= max_p {
                break;
            }
        }
        let url = format!(
            concat!(
                "{}/api/artists?start={}&maxResults={}",
                "&getTotalCount=true&artistTypes=Circle,Label&fields=AdditionalNames",
            ),
            base, cur.next_offset, batch_size
        );
        let body = match fetch_with_retry(http, &url, None) {
            Ok(b) => b,
            Err(e) => {
                record_cursor_error(cache, &mut cur, &e)?;
                return Err(e);
            }
        };

        let page: VocaPagedResponse<VocaArtistEntry> = serde_json::from_str(&body)?;
        if let Some(tot) = page.total_count {
            cur.total_count = Some(tot);
        }
        if page.items.is_empty() {
            cur.status = "completed".to_string();
            cur.eta_seconds = Some(0);
            cache.upsert_sync_cursor(&cur)?;
            break;
        }

        let count = page.items.len() as u64;
        let mapped: Vec<(String, Vec<String>, Option<String>)> = page
            .items
            .into_iter()
            .map(|a| {
                let aliases = split_csv_names(a.additional_names.as_deref());
                (a.name, aliases, Some(a.id.to_string()))
            })
            .collect();

        let next_off = cur.next_offset + count;
        session_processed += count;
        update_speed_and_eta(&mut cur, run_start.elapsed(), session_processed, next_off);
        cache.commit_aliases_page(&mut cur, &mapped, next_off)?;

        pages += 1;
        if let Some(tot) = cur.total_count {
            if next_off >= tot {
                cur.status = "completed".to_string();
                cur.eta_seconds = Some(0);
                cache.upsert_sync_cursor(&cur)?;
                break;
            }
        }
        sleep_ms(opts.page_delay_ms);
    }

    Ok(())
}

fn sync_vocadb_original_songs(
    http: &Client,
    cache: &MetadataCache,
    provider: &str,
    base: &str,
    opts: &SyncOptions,
) -> Result<()> {
    let task_key = format!("{provider}:original_songs");
    let mut cur = load_or_init_cursor(cache, &task_key, provider, "original_songs")?;
    if cur.status == "completed" {
        if let Some(tot) = cur.total_count {
            if cur.next_offset >= tot {
                return Ok(());
            }
        }
    }

    cur.status = "running".to_string();
    cache.upsert_sync_cursor(&cur)?;

    let batch_size = 100u64;
    let run_start = Instant::now();
    let mut session_processed = 0u64;
    let mut pages = 0u64;

    loop {
        if let Some(max_p) = opts.max_pages_per_task {
            if pages >= max_p {
                break;
            }
        }
        let url = format!(
            concat!(
                "{}/api/songs?start={}&maxResults={}",
                "&getTotalCount=true&songTypes=Original&fields=Albums,Artists,Names",
            ),
            base, cur.next_offset, batch_size
        );
        let body = match fetch_with_retry(http, &url, None) {
            Ok(b) => b,
            Err(e) => {
                record_cursor_error(cache, &mut cur, &e)?;
                return Err(e);
            }
        };

        let page: VocaPagedResponse<VocaSongEntry> = serde_json::from_str(&body)?;
        if let Some(tot) = page.total_count {
            cur.total_count = Some(tot);
        }
        if page.items.is_empty() {
            cur.status = "completed".to_string();
            cur.eta_seconds = Some(0);
            cache.upsert_sync_cursor(&cur)?;
            break;
        }

        let count = page.items.len() as u64;
        let songs: Vec<CatalogSongInput> = page
            .items
            .into_iter()
            .map(|s| {
                let sid = s.id;
                let title = s
                    .default_name
                    .or(s.name)
                    .unwrap_or_else(|| format!("Song #{sid}"));
                let source_work = s
                    .albums
                    .iter()
                    .find(|a| {
                        a.disc_type
                            .as_deref()
                            .map(|dt| {
                                matches!(dt, "Album" | "OriginalAlbum" | "VideoGame" | "Game")
                            })
                            .unwrap_or(false)
                    })
                    .or_else(|| s.albums.first())
                    .map(|a| a.name.clone());
                CatalogSongInput {
                    provider: provider.to_string(),
                    song_id: sid.to_string(),
                    title,
                    artist: s.artist_string.filter(|v| !v.is_empty()),
                    song_type: s.song_type,
                    original_song_id: s
                        .original_version_id
                        .filter(|&v| v > 0)
                        .map(|v| v.to_string()),
                    source_work,
                    length_seconds: s.length_seconds.filter(|&v| v > 0),
                    publish_date: s.publish_date.map(|d| d.chars().take(10).collect()),
                    source_url: Some(format!("{base}/S/{sid}")),
                }
            })
            .collect();

        let next_off = cur.next_offset + count;
        session_processed += count;
        update_speed_and_eta(&mut cur, run_start.elapsed(), session_processed, next_off);
        cache.commit_songs_page(&mut cur, &songs, next_off)?;

        pages += 1;
        if let Some(tot) = cur.total_count {
            if next_off >= tot {
                cur.status = "completed".to_string();
                cur.eta_seconds = Some(0);
                cache.upsert_sync_cursor(&cur)?;
                break;
            }
        }
        sleep_ms(opts.page_delay_ms);
    }

    Ok(())
}

fn sync_vocadb_albums(
    http: &Client,
    cache: &MetadataCache,
    provider: &str,
    base: &str,
    opts: &SyncOptions,
) -> Result<()> {
    let task_key = format!("{provider}:albums");
    let mut cur = load_or_init_cursor(cache, &task_key, provider, "albums")?;
    if cur.status == "completed" {
        if let Some(tot) = cur.total_count {
            if cur.next_offset >= tot {
                return Ok(());
            }
        }
    }

    cur.status = "running".to_string();
    cache.upsert_sync_cursor(&cur)?;

    let batch_size = 50u64;
    let run_start = Instant::now();
    let mut session_processed = 0u64;
    let mut pages = 0u64;

    loop {
        if let Some(max_p) = opts.max_pages_per_task {
            if pages >= max_p {
                break;
            }
        }
        let url = format!(
            concat!(
                "{}/api/albums?start={}&maxResults={}&getTotalCount=true",
                "&fields=Artists,Tracks,Names,MainPicture,ReleaseEvent&songFields=Artists",
            ),
            base, cur.next_offset, batch_size
        );
        let body = match fetch_with_retry(http, &url, None) {
            Ok(b) => b,
            Err(e) => {
                record_cursor_error(cache, &mut cur, &e)?;
                return Err(e);
            }
        };

        let page: VocaPagedResponse<VocaAlbumEntry> = serde_json::from_str(&body)?;
        if let Some(tot) = page.total_count {
            cur.total_count = Some(tot);
        }
        if page.items.is_empty() {
            cur.status = "completed".to_string();
            cur.eta_seconds = Some(0);
            cache.upsert_sync_cursor(&cur)?;
            break;
        }

        let count = page.items.len() as u64;
        let albums: Vec<CatalogAlbumInput> = page
            .items
            .into_iter()
            .map(|item| convert_voca_album_entry(provider, base, item))
            .collect();

        let next_off = cur.next_offset + count;
        session_processed += count;
        update_speed_and_eta(&mut cur, run_start.elapsed(), session_processed, next_off);
        cache.commit_albums_page(&mut cur, &albums, next_off)?;

        pages += 1;
        if let Some(tot) = cur.total_count {
            if next_off >= tot {
                cur.status = "completed".to_string();
                cur.eta_seconds = Some(0);
                cache.upsert_sync_cursor(&cur)?;
                break;
            }
        }
        sleep_ms(opts.page_delay_ms);
    }

    Ok(())
}

pub(crate) fn convert_voca_album_entry(
    provider: &str,
    base: &str,
    item: VocaAlbumEntry,
) -> CatalogAlbumInput {
    let mut circle: Option<String> = None;
    let mut circle_aliases = Vec::new();

    for a in &item.artists {
        let is_circle = a.categories.contains("Circle")
            || a.categories.contains("Label")
            || a.artist
                .as_ref()
                .and_then(|i| i.artist_type.as_deref())
                .map(|t| matches!(t, "Circle" | "Label"))
                .unwrap_or(false);
        if is_circle {
            if let Some(inner) = &a.artist {
                if circle.is_none() {
                    circle = Some(inner.name.clone());
                } else {
                    circle_aliases.push(inner.name.clone());
                }
                circle_aliases.extend(split_csv_names(inner.additional_names.as_deref()));
            }
        }
    }

    let release_date = item
        .release_date
        .and_then(|d| match (d.year, d.month, d.day) {
            (Some(y), Some(m), Some(day)) => Some(format!("{y:04}-{m:02}-{day:02}")),
            (Some(y), Some(m), None) => Some(format!("{y:04}-{m:02}")),
            (Some(y), None, None) => Some(format!("{y:04}")),
            _ => None,
        });

    let cover_url = item
        .main_picture
        .and_then(|p| p.url_original.or(p.url_thumb))
        .filter(|s| !s.is_empty());

    let tracks = item
        .tracks
        .into_iter()
        .map(|t| {
            let orig_id = t
                .song
                .as_ref()
                .and_then(|s| s.original_version_id)
                .filter(|&id| id > 0)
                .map(|id| id.to_string());
            let orig_url = orig_id.as_ref().map(|oid| format!("{base}/S/{oid}"));
            CatalogTrackInput {
                disc_number: t.disc_number.max(1),
                track_number: t.track_number,
                title: t.name,
                artist: t
                    .song
                    .as_ref()
                    .and_then(|s| s.artist_string.clone())
                    .filter(|s| !s.is_empty()),
                duration_seconds: t
                    .song
                    .as_ref()
                    .and_then(|s| s.length_seconds)
                    .filter(|&d| d > 0),
                song_id: t.song.as_ref().map(|s| s.id.to_string()),
                original_song_id: orig_id,
                original_title: None,
                original_artist: None,
                original_work: None,
                original_url: orig_url,
            }
        })
        .collect();

    CatalogAlbumInput {
        provider: provider.to_string(),
        album_id: item.id.to_string(),
        title: item.name,
        circle: circle.clone(),
        circle_aliases,
        album_artist: item.artist_string.or(circle),
        catalog_number: item.catalog_number.filter(|s| !s.trim().is_empty()),
        event_name: item
            .release_event
            .and_then(|e| e.name)
            .filter(|s| !s.is_empty()),
        release_date,
        cover_url,
        source_url: Some(format!("{base}/Al/{}", item.id)),
        tracks,
    }
}

/// Sync Bangumi `type=3` (Music) catalog:
/// Attempts direct REST v0 pagination first; if `api.bgm.tv` is unreachable on the host ISP,
/// automatically streams Bangumi's official `bangumi/Archive` dump (`subject.jsonlines` +
/// `episode.jsonlines`) with byte-resumable download and line-offset checkpointing.
fn sync_bangumi_catalog(http: &Client, cache: &MetadataCache, opts: &SyncOptions) -> Result<()> {
    let base = opts.endpoints.bangumi_base.trim_end_matches('/');
    let probe_url = format!("{base}/v0/subjects?type=3&limit=1&offset=0");

    if fetch_with_retry_once(http, &probe_url, opts.bangumi_token.as_deref()).is_ok() {
        return sync_bangumi_rest(http, cache, base, opts);
    }

    if let Err(e) = sync_bangumi_official_archive(http, cache, opts) {
        eprintln!("[WARN] bangumi archive sync paused: {e}");
    }
    Ok(())
}

fn sync_bangumi_rest(
    http: &Client,
    cache: &MetadataCache,
    base: &str,
    opts: &SyncOptions,
) -> Result<()> {
    let task_key = "bangumi:music_subjects";
    let mut cur = load_or_init_cursor(cache, task_key, "bangumi", "music_subjects")?;
    if cur.status == "completed" {
        if let Some(tot) = cur.total_count {
            if cur.next_offset >= tot {
                return Ok(());
            }
        }
    }
    cur.status = "running".to_string();
    cache.upsert_sync_cursor(&cur)?;

    let limit = 50u64;
    let run_start = Instant::now();
    let mut session_processed = 0u64;
    let mut pages = 0u64;

    loop {
        if let Some(max_p) = opts.max_pages_per_task {
            if pages >= max_p {
                break;
            }
        }
        let url = format!(
            "{base}/v0/subjects?type=3&limit={limit}&offset={}",
            cur.next_offset
        );
        let raw = match fetch_with_retry(http, &url, opts.bangumi_token.as_deref()) {
            Ok(r) => r,
            Err(e) => {
                record_cursor_error(cache, &mut cur, &e)?;
                return Err(e);
            }
        };
        let v: Value = serde_json::from_str(&raw)?;
        if let Some(tot) = v.get("total").and_then(Value::as_u64) {
            cur.total_count = Some(tot);
        }
        let Some(arr) = v.get("data").and_then(Value::as_array) else {
            break;
        };
        if arr.is_empty() {
            cur.status = "completed".to_string();
            cur.eta_seconds = Some(0);
            cache.upsert_sync_cursor(&cur)?;
            break;
        }

        let count = arr.len() as u64;
        let mut albums = Vec::with_capacity(arr.len());
        for item in arr {
            let Some(id) = item.get("id").and_then(Value::as_u64) else {
                continue;
            };
            let name = item.get("name").and_then(Value::as_str).unwrap_or("");
            let name_cn = item.get("name_cn").and_then(Value::as_str).unwrap_or("");
            let title = if !name.trim().is_empty() {
                name.to_string()
            } else {
                name_cn.to_string()
            };
            let date = item
                .get("date")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let cover = item
                .get("images")
                .and_then(|im| im.get("large").or_else(|| im.get("common")))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            albums.push(CatalogAlbumInput {
                provider: "bangumi".to_string(),
                album_id: id.to_string(),
                title,
                circle: None,
                circle_aliases: Vec::new(),
                album_artist: None,
                catalog_number: None,
                event_name: None,
                release_date: date,
                cover_url: cover,
                source_url: Some(format!("https://bgm.tv/subject/{id}")),
                tracks: Vec::new(),
            });
        }

        let next_off = cur.next_offset + count;
        session_processed += count;
        update_speed_and_eta(&mut cur, run_start.elapsed(), session_processed, next_off);
        cache.commit_albums_page(&mut cur, &albums, next_off)?;

        pages += 1;
        if let Some(tot) = cur.total_count {
            if next_off >= tot {
                cur.status = "completed".to_string();
                cur.eta_seconds = Some(0);
                cache.upsert_sync_cursor(&cur)?;
                break;
            }
        }
        sleep_ms(opts.page_delay_ms);
    }

    Ok(())
}

pub(crate) fn sync_bangumi_official_archive(
    http: &Client,
    cache: &MetadataCache,
    opts: &SyncOptions,
) -> Result<()> {
    let subj_key = "bangumi:archive_subjects";
    let ep_key = "bangumi:archive_episodes";
    let mut subj_cur = load_or_init_cursor(cache, subj_key, "bangumi", "archive_subjects")?;
    let mut ep_cur = load_or_init_cursor(cache, ep_key, "bangumi", "archive_episodes")?;

    if subj_cur.status == "completed" && ep_cur.status == "completed" {
        return Ok(());
    }

    let data_dir = opts
        .cache_db
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(data_dir)?;
    let zip_path = data_dir.join("bangumi_archive_latest.zip");

    if !is_valid_zip(&zip_path) {
        subj_cur.status = "downloading_archive".to_string();
        cache.upsert_sync_cursor(&subj_cur)?;
        let raw_url = discover_latest_bangumi_zip_url(http)?;
        let dl_url = if opts.bangumi_mirror_prefix.trim().is_empty() {
            raw_url
        } else {
            format!(
                "{}/{}",
                opts.bangumi_mirror_prefix.trim_end_matches('/'),
                raw_url
            )
        };
        download_resumable_with_curl(&dl_url, &zip_path)?;
    }

    // Step 1: Stream `subject.jsonlines` -> filter `type == 3` (Music)
    let mut music_ids = HashSet::new();
    if subj_cur.status != "completed" {
        subj_cur.status = "running".to_string();
        cache.upsert_sync_cursor(&subj_cur)?;
        ingest_bangumi_subjects_from_zip(&zip_path, cache, &mut subj_cur, &mut music_ids)?;
    } else {
        load_existing_bangumi_ids_from_zip(&zip_path, &mut music_ids)?;
    }

    // Step 2: Stream `episode.jsonlines` -> ingest tracks belonging to `music_ids`
    if ep_cur.status != "completed" {
        ep_cur.status = "running".to_string();
        cache.upsert_sync_cursor(&ep_cur)?;
        ingest_bangumi_episodes_from_zip(&zip_path, cache, &mut ep_cur, &music_ids)?;
    }

    Ok(())
}

fn discover_latest_bangumi_zip_url(http: &Client) -> Result<String> {
    let api = "https://api.github.com/repos/bangumi/Archive/releases/latest";
    let text = fetch_with_retry(http, api, None)?;
    let val: Value = serde_json::from_str(&text)?;
    let assets = val
        .get("assets")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("missing assets in bangumi/Archive release"))?;
    for asset in assets.iter().rev() {
        if let Some(u) = asset.get("browser_download_url").and_then(Value::as_str) {
            if u.ends_with(".zip") {
                return Ok(u.to_string());
            }
        }
    }
    Err(anyhow!(
        "no .zip asset found in bangumi/Archive latest release"
    ))
}

pub(crate) fn is_valid_zip(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    Command::new("unzip")
        .arg("-tqq")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub(crate) fn download_resumable_with_curl(url: &str, dest: &Path) -> Result<()> {
    let status = Command::new("curl")
        .args([
            "-sS",
            "-L",
            "-C",
            "-",
            "--retry",
            "8",
            "--retry-delay",
            "3",
            "--retry-all-errors",
            "-A",
            DEFAULT_USER_AGENT,
            "-o",
        ])
        .arg(dest)
        .arg(url)
        .stdin(Stdio::null())
        .status()
        .context("failed to invoke curl for Bangumi Archive download")?;
    if !status.success() {
        return Err(anyhow!("curl exited with {} for {}", status, url));
    }
    Ok(())
}

fn ingest_bangumi_subjects_from_zip(
    zip_path: &Path,
    cache: &MetadataCache,
    cur: &mut SyncCursorRecord,
    music_ids: &mut HashSet<u64>,
) -> Result<()> {
    let mut child = Command::new("unzip")
        .arg("-p")
        .arg(zip_path)
        .arg("subject.jsonlines")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("failed to spawn unzip -p subject.jsonlines")?;

    let stdout = child.stdout.take().unwrap();
    let reader = BufReader::with_capacity(256 * 1024, stdout);
    let start_skip = cur.next_offset;
    let run_start = Instant::now();
    let mut line_no = 0u64;
    let mut batch = Vec::with_capacity(1000);

    for line_res in reader.lines() {
        let Ok(line) = line_res else {
            continue;
        };
        line_no += 1;
        let Ok(subj) = serde_json::from_str::<BgmArchiveSubjectLine>(&line) else {
            // Skip malformed/truncated JSONL line gracefully without crashing
            continue;
        };
        if subj.subject_type != 3 {
            continue;
        }
        music_ids.insert(subj.id);
        if line_no <= start_skip {
            continue;
        }

        let (circle, artist, catno, date_ib) = parse_wiki_infobox(&subj.infobox);
        let title = if !subj.name.trim().is_empty() {
            subj.name
        } else {
            subj.name_cn
        };
        batch.push(CatalogAlbumInput {
            provider: "bangumi".to_string(),
            album_id: subj.id.to_string(),
            title,
            circle: circle.clone(),
            circle_aliases: Vec::new(),
            album_artist: artist.or(circle),
            catalog_number: catno,
            event_name: None,
            release_date: subj.date.filter(|d| !d.is_empty()).or(date_ib),
            cover_url: None,
            source_url: Some(format!("https://bgm.tv/subject/{}", subj.id)),
            tracks: Vec::new(),
        });

        if batch.len() >= 1000 {
            let processed = line_no.saturating_sub(start_skip);
            update_speed_and_eta(cur, run_start.elapsed(), processed, line_no);
            cache.commit_albums_page(cur, &batch, line_no)?;
            batch.clear();
        }
    }

    if !batch.is_empty() {
        cache.commit_albums_page(cur, &batch, line_no)?;
    }
    let _ = child.wait();
    cur.total_count = Some(line_no);
    cur.status = "completed".to_string();
    cur.eta_seconds = Some(0);
    cache.upsert_sync_cursor(cur)?;
    Ok(())
}

fn load_existing_bangumi_ids_from_zip(zip_path: &Path, music_ids: &mut HashSet<u64>) -> Result<()> {
    let mut child = Command::new("unzip")
        .arg("-p")
        .arg(zip_path)
        .arg("subject.jsonlines")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let stdout = child.stdout.take().unwrap();
    for line in BufReader::with_capacity(256 * 1024, stdout)
        .lines()
        .map_while(Result::ok)
    {
        if let Ok(subj) = serde_json::from_str::<BgmArchiveSubjectLine>(&line) {
            if subj.subject_type == 3 {
                music_ids.insert(subj.id);
            }
        }
    }
    let _ = child.wait();
    Ok(())
}

fn ingest_bangumi_episodes_from_zip(
    zip_path: &Path,
    cache: &MetadataCache,
    cur: &mut SyncCursorRecord,
    music_ids: &HashSet<u64>,
) -> Result<()> {
    let mut child = Command::new("unzip")
        .arg("-p")
        .arg(zip_path)
        .arg("episode.jsonlines")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("failed to spawn unzip -p episode.jsonlines")?;

    let stdout = child.stdout.take().unwrap();
    let reader = BufReader::with_capacity(256 * 1024, stdout);
    let start_skip = cur.next_offset;
    let run_start = Instant::now();
    let mut line_no = 0u64;
    let mut batch: Vec<(String, CatalogTrackInput)> = Vec::with_capacity(2000);

    for line_res in reader.lines() {
        let Ok(line) = line_res else {
            continue;
        };
        line_no += 1;
        if line_no <= start_skip {
            continue;
        }
        let Ok(ep) = serde_json::from_str::<BgmArchiveEpisodeLine>(&line) else {
            continue;
        };
        if !music_ids.contains(&ep.subject_id) {
            continue;
        }
        let trk_no = ep
            .ep
            .or(ep.sort)
            .map(|v| v.round() as u32)
            .filter(|&n| n > 0)
            .unwrap_or(1);
        let title = if ep.name.trim().is_empty() {
            format!("Track {trk_no:02}")
        } else {
            ep.name
        };
        batch.push((
            ep.subject_id.to_string(),
            CatalogTrackInput {
                disc_number: ep.disc.max(1),
                track_number: trk_no,
                title,
                artist: None,
                duration_seconds: parse_duration_str(&ep.duration),
                song_id: None,
                original_song_id: None,
                original_title: None,
                original_artist: None,
                original_work: None,
                original_url: None,
            },
        ));

        if batch.len() >= 2000 {
            let processed = line_no.saturating_sub(start_skip);
            update_speed_and_eta(cur, run_start.elapsed(), processed, line_no);
            cache.commit_tracks_only_page(cur, &batch, line_no)?;
            batch.clear();
        }
    }

    if !batch.is_empty() {
        cache.commit_tracks_only_page(cur, &batch, line_no)?;
    }
    let _ = child.wait();
    cur.total_count = Some(line_no);
    cur.status = "completed".to_string();
    cur.eta_seconds = Some(0);
    cache.upsert_sync_cursor(cur)?;
    Ok(())
}

fn parse_wiki_infobox(
    raw: &str,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let mut circle = None;
    let mut artist = None;
    let mut catno = None;
    let mut date = None;

    for line in raw.lines() {
        let trimmed = line.trim().trim_start_matches('|').trim();
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if val.is_empty() || val.starts_with('{') {
            continue;
        }
        match key {
            "厂牌" | "サークル" | "社团" | "录音" if circle.is_none() => {
                circle = Some(val.to_string());
            }
            "艺术家" | "歌手" if artist.is_none() => {
                artist = Some(val.to_string());
            }
            "品番" | "目录编号" | "Catalog" if catno.is_none() => {
                catno = Some(val.to_string());
            }
            "发售日期" if date.is_none() => {
                date = Some(val.to_string());
            }
            _ => {}
        }
    }
    (circle, artist, catno, date)
}

fn parse_duration_str(s: &str) -> Option<u32> {
    let parts: Vec<&str> = s.trim().split(':').collect();
    match parts.len() {
        2 => {
            let m: u32 = parts[0].parse().ok()?;
            let sec: u32 = parts[1].parse().ok()?;
            Some(m * 60 + sec)
        }
        3 => {
            let h: u32 = parts[0].parse().ok()?;
            let m: u32 = parts[1].parse().ok()?;
            let sec: u32 = parts[2].parse().ok()?;
            Some(h * 3600 + m * 60 + sec)
        }
        _ => None,
    }
}

fn fetch_with_retry_once(http: &Client, url: &str, bearer: Option<&str>) -> Result<String> {
    let mut req = http.get(url).header("Accept", "application/json");
    if let Some(tok) = bearer.filter(|s| !s.trim().is_empty()) {
        req = req.bearer_auth(tok);
    }
    let resp = req.timeout(Duration::from_secs(6)).send()?;
    if !resp.status().is_success() {
        return Err(anyhow!("HTTP {} for {}", resp.status(), url));
    }
    Ok(resp.text()?)
}

pub(crate) fn fetch_with_retry(http: &Client, url: &str, bearer: Option<&str>) -> Result<String> {
    let mut last_err = None;
    for attempt in 0..4 {
        if attempt > 0 {
            sleep_ms(1200 * (attempt as u64));
        }
        let mut req = http.get(url).header("Accept", "application/json");
        if let Some(tok) = bearer.filter(|s| !s.trim().is_empty()) {
            req = req.bearer_auth(tok);
        }
        match req.send() {
            Ok(resp) => {
                let status = resp.status();
                if status == StatusCode::FORBIDDEN {
                    return Err(anyhow!("HTTP 403 Forbidden (Cloudflare/WAF) for {url}"));
                }
                if status == StatusCode::TOO_MANY_REQUESTS
                    || status == StatusCode::SERVICE_UNAVAILABLE
                    || status.is_server_error()
                {
                    last_err = Some(anyhow!("HTTP {status} for {url}"));
                    continue;
                }
                if !status.is_success() {
                    return Err(anyhow!("HTTP {status} for {url}"));
                }
                match resp.text() {
                    Ok(body) => return Ok(body),
                    Err(e) => {
                        last_err = Some(anyhow!("body read interrupted for {url}: {e}"));
                    }
                }
            }
            Err(e) => {
                last_err = Some(anyhow!("request failed for {url}: {e}"));
            }
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow!("exhausted retries for {url}")))
}

pub(crate) fn load_or_init_cursor(
    cache: &MetadataCache,
    task_key: &str,
    provider: &str,
    entity_kind: &str,
) -> Result<SyncCursorRecord> {
    if let Some(existing) = cache.get_sync_cursor(task_key)? {
        return Ok(existing);
    }
    let now = unix_now();
    Ok(SyncCursorRecord {
        task_key: task_key.to_string(),
        provider: provider.to_string(),
        entity_kind: entity_kind.to_string(),
        next_offset: 0,
        total_count: None,
        inserted_items: 0,
        duplicate_items: 0,
        failed_pages: 0,
        status: "pending".to_string(),
        speed_per_sec: 0.0,
        eta_seconds: None,
        last_error: None,
        started_at: now,
        updated_at: now,
    })
}

fn mark_blocked_task(
    cache: &MetadataCache,
    task_key: &str,
    provider: &str,
    entity_kind: &str,
    err_msg: &str,
) -> Result<()> {
    let mut cur = load_or_init_cursor(cache, task_key, provider, entity_kind)?;
    cur.status = "blocked_403".to_string();
    cur.last_error = Some(err_msg.to_string());
    cache.upsert_sync_cursor(&cur)
}

fn record_cursor_error(
    cache: &MetadataCache,
    cur: &mut SyncCursorRecord,
    err: &anyhow::Error,
) -> Result<()> {
    let msg = err.to_string();
    cur.failed_pages += 1;
    cur.status = if msg.contains("403") {
        "blocked_403".to_string()
    } else {
        "paused_error".to_string()
    };
    cur.last_error = Some(msg);
    cache.upsert_sync_cursor(cur)
}

fn update_speed_and_eta(
    cur: &mut SyncCursorRecord,
    elapsed: Duration,
    session_items: u64,
    current_offset: u64,
) {
    let secs = elapsed.as_secs_f64().max(0.05);
    let speed = ((session_items as f64 / secs) * 10.0).round() / 10.0;
    cur.speed_per_sec = speed;
    cur.eta_seconds = cur.total_count.map(|tot| {
        if speed > 0.0 && tot > current_offset {
            ((tot - current_offset) as f64 / speed).round() as u64
        } else {
            0
        }
    });
}

pub(crate) fn split_csv_names(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

pub(crate) fn sleep_ms(ms: u64) {
    if ms > 0 {
        thread::sleep(Duration::from_millis(ms));
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
