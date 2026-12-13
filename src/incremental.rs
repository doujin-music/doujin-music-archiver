use crate::cache::{CatalogSongInput, MetadataCache, SyncCursorRecord};
use crate::models::ProviderKind;
use crate::providers::{url_encode_component, DEFAULT_USER_AGENT};
use crate::sync::{
    convert_voca_album_entry, download_resumable_with_curl, fetch_with_retry, is_valid_zip,
    load_or_init_cursor, run_full_catalog_sync, sleep_ms, split_csv_names,
    sync_bangumi_official_archive, SyncOptions, VocaAlbumEntry, VocaArtistEntry, VocaPagedResponse,
    VocaSongEntry,
};
use anyhow::{anyhow, Context, Result};
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaActivityEntry {
    create_date: String,
    #[serde(default)]
    edit_event: String,
    entry: Option<VocaActivityTarget>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct VocaActivityTarget {
    id: u64,
    #[serde(default)]
    entry_type: String,
    #[serde(default)]
    song_type: Option<String>,
}

/// Run full-sync catch-up for any incomplete shard first, then perform fast watermark-based
/// dynamic incremental updates on all completed catalogs.
pub fn run_incremental_catalog_sync(opts: &SyncOptions) -> Result<()> {
    run_full_catalog_sync(opts)?;

    let cache = MetadataCache::open(&opts.cache_db)?;
    let http = Client::builder()
        .user_agent(DEFAULT_USER_AGENT)
        .http1_only()
        .timeout(Duration::from_secs(30))
        .build()
        .context("failed to build incremental sync HTTP client")?;

    for &provider in &opts.providers {
        match provider {
            ProviderKind::TouhouDb => {
                if let Err(e) = sync_vocadb_incremental(
                    &http,
                    &cache,
                    "touhoudb",
                    &opts.endpoints.touhoudb_base,
                    true,
                    opts,
                ) {
                    eprintln!("[WARN] touhoudb:incremental failed: {e}");
                }
            }
            ProviderKind::UtaiteDb => {
                if let Err(e) = sync_vocadb_incremental(
                    &http,
                    &cache,
                    "utaitedb",
                    &opts.endpoints.utaitedb_base,
                    true,
                    opts,
                ) {
                    eprintln!("[WARN] utaitedb:incremental failed: {e}");
                }
            }
            ProviderKind::VocaDb => {
                if let Err(e) = sync_vocadb_incremental(
                    &http,
                    &cache,
                    "vocadb",
                    &opts.endpoints.vocadb_base,
                    false,
                    opts,
                ) {
                    eprintln!("[WARN] vocadb:incremental failed: {e}");
                }
            }
            ProviderKind::Bangumi => {
                if let Err(e) = sync_bangumi_incremental(&http, &cache, opts) {
                    eprintln!("[WARN] bangumi:incremental failed: {e}");
                }
            }
            _ => {}
        }
    }

    Ok(())
}

fn sync_vocadb_incremental(
    http: &Client,
    cache: &MetadataCache,
    provider: &str,
    base_url: &str,
    include_original_songs: bool,
    opts: &SyncOptions,
) -> Result<()> {
    let Some(alb_cur) = cache.get_sync_cursor(&format!("{provider}:albums"))? else {
        return Ok(());
    };
    if alb_cur.status != "completed" {
        return Ok(());
    }

    let base = base_url.trim_end_matches('/');
    let task_key = format!("{provider}:incremental");
    let mut inc_cur = load_or_init_cursor(cache, &task_key, provider, "incremental")?;
    inc_cur.status = "running".to_string();
    inc_cur.last_error = None;
    cache.upsert_sync_cursor(&inc_cur)?;

    let run_start = Instant::now();
    let mut newly_seen_albums = HashSet::new();
    let mut newly_seen_songs = HashSet::new();
    let mut newly_seen_artists = HashSet::new();

    let res = (|| -> Result<(u64, u64)> {
        let new_artists =
            sweep_new_artists(http, cache, provider, base, opts, &mut newly_seen_artists)?;

        let new_songs = if include_original_songs {
            sweep_new_original_songs(http, cache, provider, base, opts, &mut newly_seen_songs)?
        } else {
            0
        };

        let new_albums =
            sweep_new_albums(http, cache, provider, base, opts, &mut newly_seen_albums)?;

        let refreshed_edits = replay_activity_edits(
            http,
            cache,
            provider,
            base,
            include_original_songs,
            opts,
            &newly_seen_albums,
            &newly_seen_songs,
            &newly_seen_artists,
        )?;

        Ok((new_artists + new_songs + new_albums, refreshed_edits))
    })();

    match res {
        Ok((added, refreshed)) => {
            let secs = run_start.elapsed().as_secs_f64().max(0.05);
            let total_touched = added + refreshed;
            inc_cur.inserted_items += added;
            inc_cur.duplicate_items += refreshed;
            inc_cur.next_offset += 1;
            inc_cur.total_count = Some(inc_cur.next_offset);
            inc_cur.speed_per_sec = ((total_touched as f64 / secs) * 10.0).round() / 10.0;
            inc_cur.eta_seconds = Some(0);
            inc_cur.status = "completed".to_string();
            cache.upsert_sync_cursor(&inc_cur)?;
            Ok(())
        }
        Err(e) => {
            inc_cur.failed_pages += 1;
            inc_cur.status = if e.to_string().contains("403") {
                "blocked_403".to_string()
            } else {
                "paused_error".to_string()
            };
            inc_cur.last_error = Some(e.to_string());
            cache.upsert_sync_cursor(&inc_cur)?;
            Err(e)
        }
    }
}

fn sweep_new_artists(
    http: &Client,
    cache: &MetadataCache,
    provider: &str,
    base: &str,
    opts: &SyncOptions,
    seen: &mut HashSet<u64>,
) -> Result<u64> {
    let max_pages = opts.max_pages_per_task.unwrap_or(20);
    let batch_size = 50u64;
    let mut start = 0u64;
    let mut added = 0u64;
    let mut latest_total: Option<u64> = None;

    for _ in 0..max_pages {
        let url = format!(
            concat!(
                "{}/api/artists?start={}&maxResults={}&sort=AdditionDate",
                "&getTotalCount=true&artistTypes=Circle,Label&fields=AdditionalNames",
            ),
            base, start, batch_size
        );
        let body = fetch_with_retry(http, &url, None)?;
        let page: VocaPagedResponse<VocaArtistEntry> = serde_json::from_str(&body)?;
        if page.total_count.is_some() {
            latest_total = page.total_count;
        }
        if page.items.is_empty() {
            break;
        }

        let page_len = page.items.len() as u64;
        let mut hit_existing = false;
        for art in page.items {
            let id_str = art.id.to_string();
            if cache.has_circle_source_id(provider, &id_str)? {
                hit_existing = true;
                continue;
            }
            let aliases = split_csv_names(art.additional_names.as_deref());
            cache.register_circle_aliases(&art.name, &aliases, provider, Some(&id_str))?;
            seen.insert(art.id);
            added += 1;
        }

        if hit_existing || page_len < batch_size {
            break;
        }
        start += page_len;
        sleep_ms(opts.page_delay_ms);
    }

    if let (true, Some(tot)) = (added > 0, latest_total) {
        refresh_base_cursor_totals(cache, &format!("{provider}:artists"), tot, added)?;
    }
    Ok(added)
}

fn sweep_new_original_songs(
    http: &Client,
    cache: &MetadataCache,
    provider: &str,
    base: &str,
    opts: &SyncOptions,
    seen: &mut HashSet<u64>,
) -> Result<u64> {
    let max_pages = opts.max_pages_per_task.unwrap_or(20);
    let batch_size = 50u64;
    let mut start = 0u64;
    let mut added = 0u64;
    let mut latest_total: Option<u64> = None;

    for _ in 0..max_pages {
        let url = format!(
            concat!(
                "{}/api/songs?start={}&maxResults={}&sort=AdditionDate",
                "&getTotalCount=true&songTypes=Original&fields=Albums,Artists,Names",
            ),
            base, start, batch_size
        );
        let body = fetch_with_retry(http, &url, None)?;
        let page: VocaPagedResponse<VocaSongEntry> = serde_json::from_str(&body)?;
        if page.total_count.is_some() {
            latest_total = page.total_count;
        }
        if page.items.is_empty() {
            break;
        }

        let page_len = page.items.len() as u64;
        let mut hit_existing = false;
        for s in page.items {
            let id_str = s.id.to_string();
            if cache.has_catalog_song(provider, &id_str)? {
                hit_existing = true;
                continue;
            }
            let input = convert_voca_song_entry(provider, base, s);
            cache.upsert_catalog_song_and_backfill(&input)?;
            seen.insert(input.song_id.parse().unwrap_or(0));
            added += 1;
        }

        if hit_existing || page_len < batch_size {
            break;
        }
        start += page_len;
        sleep_ms(opts.page_delay_ms);
    }

    if let (true, Some(tot)) = (added > 0, latest_total) {
        refresh_base_cursor_totals(cache, &format!("{provider}:original_songs"), tot, added)?;
    }
    Ok(added)
}

fn sweep_new_albums(
    http: &Client,
    cache: &MetadataCache,
    provider: &str,
    base: &str,
    opts: &SyncOptions,
    seen: &mut HashSet<u64>,
) -> Result<u64> {
    let max_pages = opts.max_pages_per_task.unwrap_or(20);
    let batch_size = 50u64;
    let mut start = 0u64;
    let mut added = 0u64;
    let mut latest_total: Option<u64> = None;

    for _ in 0..max_pages {
        let url = format!(
            concat!(
                "{}/api/albums?start={}&maxResults={}&sort=AdditionDate&getTotalCount=true",
                "&fields=Artists,Tracks,Names,MainPicture,ReleaseEvent&songFields=Artists",
            ),
            base, start, batch_size
        );
        let body = fetch_with_retry(http, &url, None)?;
        let page: VocaPagedResponse<VocaAlbumEntry> = serde_json::from_str(&body)?;
        if page.total_count.is_some() {
            latest_total = page.total_count;
        }
        if page.items.is_empty() {
            break;
        }

        let page_len = page.items.len() as u64;
        let mut hit_existing = false;
        let mut new_batch = Vec::new();
        for item in page.items {
            let id_num = item.id;
            let id_str = id_num.to_string();
            if cache.has_catalog_album(provider, &id_str)? {
                hit_existing = true;
                continue;
            }
            seen.insert(id_num);
            new_batch.push(convert_voca_album_entry(provider, base, item));
        }

        if !new_batch.is_empty() {
            added += new_batch.len() as u64;
            cache.upsert_catalog_albums_batch(&new_batch)?;
        }

        if hit_existing || page_len < batch_size {
            break;
        }
        start += page_len;
        sleep_ms(opts.page_delay_ms);
    }

    if let (true, Some(tot)) = (added > 0, latest_total) {
        refresh_base_cursor_totals(cache, &format!("{provider}:albums"), tot, added)?;
    }
    Ok(added)
}

#[allow(clippy::too_many_arguments)]
fn replay_activity_edits(
    http: &Client,
    cache: &MetadataCache,
    provider: &str,
    base: &str,
    include_original_songs: bool,
    opts: &SyncOptions,
    skip_albums: &HashSet<u64>,
    skip_songs: &HashSet<u64>,
    skip_artists: &HashSet<u64>,
) -> Result<u64> {
    let wm_key = format!("{provider}:last_activity_ts");
    let prev_wm_norm = cache.get_watermark(&wm_key)?.map(|s| normalize_iso_utc(&s));

    let max_pages = if prev_wm_norm.is_some() {
        opts.max_pages_per_task.unwrap_or(15)
    } else {
        opts.max_pages_per_task.unwrap_or(2)
    };

    let mut before_cursor: Option<String> = None;
    let mut newest_seen_raw: Option<String> = None;
    let mut edited_albums = Vec::new();
    let mut edited_songs = Vec::new();
    let mut edited_artists = Vec::new();
    let mut seen_alb = HashSet::new();
    let mut seen_sng = HashSet::new();
    let mut seen_art = HashSet::new();

    for _ in 0..max_pages {
        let url = match &before_cursor {
            Some(ts) => format!(
                "{base}/api/activityEntries?maxResults=50&before={}&fields=Entry",
                url_encode_component(ts)
            ),
            None => format!("{base}/api/activityEntries?maxResults=50&fields=Entry"),
        };
        let body = fetch_with_retry(http, &url, None)?;
        let page: VocaPagedResponse<VocaActivityEntry> = serde_json::from_str(&body)?;
        if page.items.is_empty() {
            break;
        }

        if newest_seen_raw.is_none() {
            newest_seen_raw = Some(page.items[0].create_date.clone());
        }

        let mut reached_watermark = false;
        let mut last_date_in_page = None;

        for act in page.items {
            let act_norm = normalize_iso_utc(&act.create_date);
            if let Some(ref wm) = prev_wm_norm {
                if act_norm <= *wm {
                    reached_watermark = true;
                    break;
                }
            }
            last_date_in_page = Some(act.create_date);
            if act.edit_event.eq_ignore_ascii_case("Deleted") {
                continue;
            }
            let Some(ent) = act.entry else {
                continue;
            };
            match ent.entry_type.as_str() {
                "Album" if !skip_albums.contains(&ent.id) && seen_alb.insert(ent.id) => {
                    edited_albums.push(ent.id);
                }
                "Song"
                    if include_original_songs
                        && ent.song_type.as_deref() == Some("Original")
                        && !skip_songs.contains(&ent.id)
                        && seen_sng.insert(ent.id) =>
                {
                    edited_songs.push(ent.id);
                }
                "Artist" if !skip_artists.contains(&ent.id) && seen_art.insert(ent.id) => {
                    edited_artists.push(ent.id);
                }
                _ => {}
            }
        }

        if reached_watermark || last_date_in_page.is_none() {
            break;
        }
        before_cursor = last_date_in_page;
        sleep_ms(opts.page_delay_ms);
    }

    let mut refreshed = 0u64;

    for art_id in edited_artists {
        let url = format!("{base}/api/artists/{art_id}?fields=AdditionalNames");
        if let Ok(raw) = fetch_with_retry(http, &url, None) {
            if let Ok(art) = serde_json::from_str::<VocaArtistEntry>(&raw) {
                let is_circle = art
                    .artist_type
                    .as_deref()
                    .map(|t| matches!(t, "Circle" | "Label"))
                    .unwrap_or(false);
                if is_circle {
                    let aliases = split_csv_names(art.additional_names.as_deref());
                    cache.register_circle_aliases(
                        &art.name,
                        &aliases,
                        provider,
                        Some(&art.id.to_string()),
                    )?;
                    refreshed += 1;
                }
            }
        }
        sleep_ms(opts.page_delay_ms);
    }

    for song_id in edited_songs {
        let url = format!("{base}/api/songs/{song_id}?fields=Albums,Artists,Names");
        if let Ok(raw) = fetch_with_retry(http, &url, None) {
            if let Ok(song) = serde_json::from_str::<VocaSongEntry>(&raw) {
                let input = convert_voca_song_entry(provider, base, song);
                cache.upsert_catalog_song_and_backfill(&input)?;
                refreshed += 1;
            }
        }
        sleep_ms(opts.page_delay_ms);
    }

    let mut refreshed_albums = Vec::new();
    for alb_id in edited_albums {
        let url = format!(
            concat!(
                "{}/api/albums/{}",
                "?fields=Artists,Tracks,Names,MainPicture,ReleaseEvent&songFields=Artists",
            ),
            base, alb_id
        );
        if let Ok(raw) = fetch_with_retry(http, &url, None) {
            if let Ok(alb) = serde_json::from_str::<VocaAlbumEntry>(&raw) {
                refreshed_albums.push(convert_voca_album_entry(provider, base, alb));
                refreshed += 1;
            }
        }
        sleep_ms(opts.page_delay_ms);
    }
    if !refreshed_albums.is_empty() {
        cache.upsert_catalog_albums_batch(&refreshed_albums)?;
    }

    if let Some(newest) = newest_seen_raw {
        cache.set_watermark(&wm_key, &newest)?;
    }

    Ok(refreshed)
}

fn sync_bangumi_incremental(
    http: &Client,
    cache: &MetadataCache,
    opts: &SyncOptions,
) -> Result<()> {
    let Some(subj_cur) = cache.get_sync_cursor("bangumi:archive_subjects")? else {
        return Ok(());
    };
    let Some(ep_cur) = cache.get_sync_cursor("bangumi:archive_episodes")? else {
        return Ok(());
    };
    if subj_cur.status != "completed" || ep_cur.status != "completed" {
        return Ok(());
    }

    let check_wm_key = "bangumi:last_release_check_epoch";
    let asset_wm_key = "bangumi:archive_asset_tag";
    let now = unix_now();

    if let Some(last_chk) = cache
        .get_watermark(check_wm_key)?
        .and_then(|s| s.parse::<i64>().ok())
    {
        // Avoid hitting GitHub Releases API more than once every 12h when already initialized
        if now - last_chk < 12 * 3600 && cache.get_watermark(asset_wm_key)?.is_some() {
            return Ok(());
        }
    }

    let mut inc_cur = load_or_init_cursor(cache, "bangumi:incremental", "bangumi", "incremental")?;
    inc_cur.status = "running".to_string();
    cache.upsert_sync_cursor(&inc_cur)?;

    let (latest_url, latest_size) = discover_latest_bangumi_asset(http)?;
    let latest_tag = format!("{latest_url}|{latest_size}");
    cache.set_watermark(check_wm_key, &now.to_string())?;

    let data_dir = opts
        .cache_db
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let zip_path = data_dir.join("bangumi_archive_latest.zip");

    // Bootstrap watermark on first run if local zip already matches latest release byte size
    let stored_tag = match cache.get_watermark(asset_wm_key)? {
        Some(t) => Some(t),
        None => {
            let local_size = fs::metadata(&zip_path).map(|m| m.len()).unwrap_or(0);
            if local_size > 0 && local_size == latest_size {
                cache.set_watermark(asset_wm_key, &latest_tag)?;
                Some(latest_tag.clone())
            } else {
                None
            }
        }
    };

    if stored_tag.as_deref() != Some(latest_tag.as_str()) {
        let dl_url = if opts.bangumi_mirror_prefix.trim().is_empty() {
            latest_url.clone()
        } else {
            format!(
                "{}/{}",
                opts.bangumi_mirror_prefix.trim_end_matches('/'),
                latest_url
            )
        };
        let next_zip = data_dir.join("bangumi_archive_latest.zip.next");
        download_resumable_with_curl(&dl_url, &next_zip)?;
        if !is_valid_zip(&next_zip) {
            let _ = fs::remove_file(&next_zip);
            return Err(anyhow!(
                "downloaded Bangumi Archive zip failed integrity check"
            ));
        }
        fs::rename(&next_zip, &zip_path)?;

        let mut reset_subj: SyncCursorRecord = subj_cur;
        reset_subj.status = "pending".to_string();
        reset_subj.next_offset = 0;
        cache.upsert_sync_cursor(&reset_subj)?;

        let mut reset_ep: SyncCursorRecord = ep_cur;
        reset_ep.status = "pending".to_string();
        reset_ep.next_offset = 0;
        cache.upsert_sync_cursor(&reset_ep)?;

        sync_bangumi_official_archive(http, cache, opts)?;
        cache.set_watermark(asset_wm_key, &latest_tag)?;
        inc_cur.inserted_items += 1;
    }

    inc_cur.next_offset += 1;
    inc_cur.total_count = Some(inc_cur.next_offset);
    inc_cur.eta_seconds = Some(0);
    inc_cur.status = "completed".to_string();
    cache.upsert_sync_cursor(&inc_cur)?;
    Ok(())
}

fn discover_latest_bangumi_asset(http: &Client) -> Result<(String, u64)> {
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
                let sz = asset.get("size").and_then(Value::as_u64).unwrap_or(0);
                return Ok((u.to_string(), sz));
            }
        }
    }
    Err(anyhow!(
        "no .zip asset found in bangumi/Archive latest release"
    ))
}

fn convert_voca_song_entry(provider: &str, base: &str, s: VocaSongEntry) -> CatalogSongInput {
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
                .map(|dt| matches!(dt, "Album" | "OriginalAlbum" | "VideoGame" | "Game"))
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
}

fn refresh_base_cursor_totals(
    cache: &MetadataCache,
    task_key: &str,
    latest_total: u64,
    added: u64,
) -> Result<()> {
    if let Some(mut cur) = cache.get_sync_cursor(task_key)? {
        cur.total_count = Some(latest_total.max(cur.next_offset + added));
        cur.next_offset = cur.total_count.unwrap_or(cur.next_offset);
        cur.inserted_items += added;
        cache.upsert_sync_cursor(&cur)?;
    }
    Ok(())
}

/// Normalize ISO-8601 UTC timestamps (`YYYY-MM-DDTHH:MM:SS[.fff]Z`) to fixed 6-digit
/// microsecond precision (`YYYY-MM-DDTHH:MM:SS.uuuuuuZ`) for exact lexical ordering.
pub fn normalize_iso_utc(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('Z');
    let (head, frac) = match trimmed.split_once('.') {
        Some((h, f)) => (h, f),
        None => (trimmed, ""),
    };
    let mut micros = String::with_capacity(6);
    for ch in frac.chars().take(6) {
        if ch.is_ascii_digit() {
            micros.push(ch);
        }
    }
    while micros.len() < 6 {
        micros.push('0');
    }
    format!("{head}.{micros}Z")
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
