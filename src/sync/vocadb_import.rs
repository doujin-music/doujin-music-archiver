use crate::cache::{
    AlbumDetails, ArtistProfile, CatalogAlbumInput, CatalogSongInput, CatalogTrackInput,
    MetadataCache, SyncCursorRecord, TrackDetails,
};
use crate::sync::load_or_init_cursor;
use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

#[derive(Debug, Clone, Default)]
pub struct VocadbImportReport {
    pub artists_processed: u64,
    pub songs_processed: u64,
    pub albums_processed: u64,
    pub tracks_backfilled: usize,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "k", rename_all = "lowercase")]
enum BundleLine {
    Artist {
        id: String,
        name: String,
    },
    Song {
        id: String,
        title: String,
        #[serde(default)]
        artist: Option<String>,
        #[serde(rename = "type", default)]
        song_type: Option<String>,
        #[serde(default)]
        dur: Option<u32>,
        #[serde(default)]
        date: Option<String>,
    },
    Album {
        id: String,
        title: String,
        #[serde(default)]
        circle: Option<String>,
        #[serde(default)]
        aliases: Vec<String>,
        #[serde(default)]
        artist: Option<String>,
        #[serde(default)]
        cat: Option<String>,
        #[serde(default)]
        ev: Option<String>,
        #[serde(default)]
        date: Option<String>,
        #[serde(default)]
        cov: Option<String>,
        #[serde(default)]
        tracks: Vec<BundleTrack>,
    },
}

#[derive(Debug, Deserialize)]
struct BundleTrack {
    #[serde(default = "default_one")]
    d: u32,
    #[serde(default = "default_one")]
    n: u32,
    t: String,
    #[serde(default)]
    a: Option<String>,
    #[serde(default)]
    dur: Option<u32>,
    #[serde(default)]
    sid: Option<String>,
    #[serde(default)]
    oid: Option<String>,
}

fn default_one() -> u32 {
    1
}

/// Stream-import a VocaDB offline bundle (`.jsonl` or `.jsonl.gz`) into local SQLite,
/// updating `sync_cursors` (`vocadb:artists`, `vocadb:original_songs`, `vocadb:albums`)
/// and running cross-table original song lineage backfill.
pub fn import_vocadb_bundle(cache: &MetadataCache, path: &Path) -> Result<VocadbImportReport> {
    if !path.is_file() {
        return Err(anyhow!("VocaDB bundle file not found: {}", path.display()));
    }

    let is_gz = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("gz"))
        .unwrap_or(false);

    if is_gz {
        let mut child = Command::new("gzip")
            .arg("-dc")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .with_context(|| format!("failed to spawn gzip -dc on {}", path.display()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("missing gzip stdout"))?;
        let reader = BufReader::with_capacity(512 * 1024, stdout);
        let rep = ingest_bundle_reader(cache, reader)?;
        let status = child.wait()?;
        if !status.success() {
            return Err(anyhow!("gzip -dc exited with {status}"));
        }
        Ok(rep)
    } else {
        let file =
            File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
        let reader = BufReader::with_capacity(512 * 1024, file);
        ingest_bundle_reader(cache, reader)
    }
}

fn ingest_bundle_reader<R: BufRead>(
    cache: &MetadataCache,
    reader: R,
) -> Result<VocadbImportReport> {
    let start = Instant::now();
    let mut report = VocadbImportReport::default();

    let mut art_cur = prepare_import_cursor(cache, "vocadb:artists", "artists")?;
    let mut sng_cur = prepare_import_cursor(cache, "vocadb:original_songs", "original_songs")?;
    let mut alb_cur = prepare_import_cursor(cache, "vocadb:albums", "albums")?;

    let mut art_batch = Vec::with_capacity(2000);
    let mut sng_batch: Vec<CatalogSongInput> = Vec::with_capacity(2000);
    let mut alb_batch = Vec::with_capacity(500);

    for line_res in reader.lines() {
        let Ok(line) = line_res else {
            continue;
        };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(item) = serde_json::from_str::<BundleLine>(&line) else {
            // Skip truncated or malformed JSONL lines gracefully without crashing
            continue;
        };

        match item {
            BundleLine::Artist { id, name } => {
                // Compact artist lines do not identify circles. Only
                // aliases attached to an album's circle are unambiguous.
                art_batch.push(ArtistProfile {
                    source_url: Some(format!("https://vocadb.net/Ar/{id}")),
                    artist_id: id,
                    name,
                    ..Default::default()
                });
                report.artists_processed += 1;
                if art_batch.len() >= 2000 {
                    let off = report.artists_processed;
                    cache.commit_artist_profiles_page(&mut art_cur, &art_batch, &[], off)?;
                    art_batch.clear();
                }
            }
            BundleLine::Song {
                id,
                title,
                artist,
                song_type,
                dur,
                date,
            } => {
                let url = format!("https://vocadb.net/S/{id}");
                sng_batch.push(CatalogSongInput {
                    provider: "vocadb".to_string(),
                    song_id: id,
                    title,
                    artist,
                    song_type,
                    original_song_id: None,
                    source_work: None,
                    length_seconds: dur.filter(|&seconds| seconds > 0),
                    publish_date: date,
                    source_url: Some(url),
                });
                report.songs_processed += 1;
                if sng_batch.len() >= 2000 {
                    let off = report.songs_processed;
                    cache.commit_songs_page(&mut sng_cur, &sng_batch, off)?;
                    sng_batch.clear();
                }
            }
            BundleLine::Album {
                id,
                title,
                circle,
                aliases,
                artist,
                cat,
                ev,
                date,
                cov,
                tracks,
            } => {
                let (mapped_tracks, entries): (Vec<_>, Vec<_>) =
                    tracks.into_iter().map(convert_bundle_track).unzip();
                let details = AlbumDetails {
                    disc_count: mapped_tracks.iter().map(|track| track.disc_number).max(),
                    tracks: entries,
                    ..Default::default()
                };
                let source_url = Some(format!("https://vocadb.net/Al/{id}"));
                let album = CatalogAlbumInput {
                    provider: "vocadb".to_string(),
                    album_id: id,
                    title,
                    circle,
                    circle_aliases: aliases,
                    album_artist: artist,
                    catalog_number: cat,
                    event_name: ev,
                    release_date: date,
                    cover_url: cov,
                    source_url,
                    tracks: mapped_tracks,
                };
                alb_batch.push((album, details));
                report.albums_processed += 1;
                if alb_batch.len() >= 500 {
                    let off = report.albums_processed;
                    cache.commit_detailed_albums_page(&mut alb_cur, &alb_batch, off)?;
                    alb_batch.clear();
                }
            }
        }
    }

    if !art_batch.is_empty() {
        cache.commit_artist_profiles_page(
            &mut art_cur,
            &art_batch,
            &[],
            report.artists_processed,
        )?;
    }
    if !sng_batch.is_empty() {
        cache.commit_songs_page(&mut sng_cur, &sng_batch, report.songs_processed)?;
    }
    if !alb_batch.is_empty() {
        cache.commit_detailed_albums_page(&mut alb_cur, &alb_batch, report.albums_processed)?;
    }

    let secs = start.elapsed().as_secs_f64().max(0.05);
    finalize_import_cursor(cache, &mut art_cur, report.artists_processed, secs)?;
    finalize_import_cursor(cache, &mut sng_cur, report.songs_processed, secs)?;
    finalize_import_cursor(cache, &mut alb_cur, report.albums_processed, secs)?;

    report.tracks_backfilled = cache.backfill_all_missing_lineages()?;
    Ok(report)
}

fn convert_bundle_track(track: BundleTrack) -> (CatalogTrackInput, TrackDetails) {
    let song_id = track.sid.filter(|id| !id.is_empty() && id != "0");
    let original_id = track.oid.filter(|id| !id.is_empty() && id != "0");
    let duration_seconds = track.dur.filter(|&seconds| seconds > 0);
    let details = TrackDetails {
        disc_number: track.d.max(1),
        track_number: track.n.max(1),
        title: Some(track.t.clone()),
        song_id: song_id.clone(),
        source_url: song_id
            .as_ref()
            .map(|id| format!("https://vocadb.net/S/{id}")),
        duration_seconds,
        duration_source: duration_seconds.map(|_| "bundle.dur".to_owned()),
        ..Default::default()
    };
    let input = CatalogTrackInput {
        disc_number: details.disc_number,
        track_number: details.track_number,
        title: track.t,
        artist: track.a,
        duration_seconds,
        song_id,
        original_url: original_id
            .as_ref()
            .map(|id| format!("https://vocadb.net/S/{id}")),
        original_song_id: original_id,
        original_title: None,
        original_artist: None,
        original_work: None,
    };
    (input, details)
}

fn prepare_import_cursor(
    cache: &MetadataCache,
    task_key: &str,
    entity_kind: &str,
) -> Result<SyncCursorRecord> {
    let mut cur = load_or_init_cursor(cache, task_key, "vocadb", entity_kind)?;
    cur.status = "running".to_string();
    cur.last_error = None;
    cache.upsert_sync_cursor(&cur)?;
    Ok(cur)
}

fn finalize_import_cursor(
    cache: &MetadataCache,
    cur: &mut SyncCursorRecord,
    processed: u64,
    secs: f64,
) -> Result<()> {
    if processed > 0 {
        cur.next_offset = processed;
        cur.total_count = Some(processed);
        cur.speed_per_sec = ((processed as f64 / secs) * 10.0).round() / 10.0;
        cur.eta_seconds = Some(0);
        cur.status = "completed".to_string();
        cur.last_error = None;
        cache.upsert_sync_cursor(cur)?;
    }
    Ok(())
}
