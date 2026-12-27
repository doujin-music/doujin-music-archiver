use crate::cache::{CheckpointRecord, MetadataCache};
use crate::cue::render_utf8_cue_for_split_tracks;
use crate::models::{
    AlbumApplyResult, AlbumPlan, ApplyReport, ArchivePlan, CoverAction, OutputAudioFormat,
    PlannedTrack, TrackAction,
};
use crate::planner::validate_non_destructive_paths;
use crate::providers::ProviderClient;
use crate::scanner::sha256_file;
use anyhow::{anyhow, bail, Context, Result};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct ExecuteOptions {
    pub ffmpeg_bin: String,
    pub resume: bool,
}

impl Default for ExecuteOptions {
    fn default() -> Self {
        Self {
            ffmpeg_bin: "ffmpeg".to_string(),
            resume: true,
        }
    }
}

/// Verify that the external `ffmpeg` binary is installed and executable.
pub fn verify_ffmpeg_available(ffmpeg_bin: &str) -> Result<String> {
    let out = Command::new(ffmpeg_bin)
        .arg("-version")
        .stdin(Stdio::null())
        .output()
        .with_context(|| {
            format!(
                "external ffmpeg binary '{}' not found (required for lossless CUE split & tag)",
                ffmpeg_bin
            )
        })?;
    if !out.status.success() {
        bail!(
            "'{} -version' exited with status {}",
            ffmpeg_bin,
            out.status
        );
    }
    let first_line = String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap_or("ffmpeg")
        .to_string();
    Ok(first_line)
}

pub fn apply_archive_plan(
    plan: &ArchivePlan,
    opts: &ExecuteOptions,
    client: Option<&ProviderClient>,
    cache: &MetadataCache,
) -> Result<ApplyReport> {
    verify_ffmpeg_available(&opts.ffmpeg_bin)?;
    validate_non_destructive_paths(Path::new(&plan.source_root), Path::new(&plan.target_root))?;

    fs::create_dir_all(&plan.target_root).with_context(|| {
        format!(
            "failed to create target root directory {}",
            plan.target_root
        )
    })?;

    let mut report = ApplyReport {
        job_id: plan.job_id.clone(),
        total_albums: plan.albums.len(),
        completed_albums: 0,
        resumed_from_checkpoint: 0,
        total_tracks: plan.summary.total_tracks,
        written_tracks: 0,
        duplicates: 0,
        failures: 0,
        albums: Vec::with_capacity(plan.albums.len()),
    };

    let mut verified_sources: HashMap<String, bool> = HashMap::new();

    for album in &plan.albums {
        if opts.resume {
            if let Some(cp) = cache.get_checkpoint(&plan.job_id, &album.album_key)? {
                if cp.status == "completed" && all_planned_outputs_exist(album) {
                    let dup_count = album.tracks.len();
                    report.completed_albums += 1;
                    report.resumed_from_checkpoint += 1;
                    report.duplicates += dup_count;
                    report.albums.push(AlbumApplyResult {
                        album_key: album.album_key.clone(),
                        source_dir: album.source_dir.clone(),
                        target_dir: album.target_dir.clone(),
                        status: "resumed_completed".to_string(),
                        written_tracks: 0,
                        duplicates: dup_count,
                        failures: 0,
                        errors: Vec::new(),
                    });
                    continue;
                }
            }
        }

        let res = execute_single_album(
            &plan.job_id,
            album,
            opts,
            client,
            cache,
            &mut verified_sources,
        )?;

        if res.failures == 0 {
            report.completed_albums += 1;
        }
        report.written_tracks += res.written_tracks;
        report.duplicates += res.duplicates;
        report.failures += res.failures;
        report.albums.push(res);

        // Incremental checkpoint flush on disk after every album so progress is never lost
        write_report_checkpoint_sidecar(Path::new(&plan.target_root), &report);
    }

    Ok(report)
}

fn all_planned_outputs_exist(album: &AlbumPlan) -> bool {
    album.tracks.iter().all(|t| {
        let p = Path::new(&t.output_file);
        p.is_file() && fs::metadata(p).map(|m| m.len() > 0).unwrap_or(false)
    })
}

fn execute_single_album(
    job_id: &str,
    album: &AlbumPlan,
    opts: &ExecuteOptions,
    client: Option<&ProviderClient>,
    cache: &MetadataCache,
    verified_sources: &mut HashMap<String, bool>,
) -> Result<AlbumApplyResult> {
    let target_dir = Path::new(&album.target_dir);
    fs::create_dir_all(target_dir)
        .with_context(|| format!("failed to create target album dir {}", target_dir.display()))?;

    let mut written_tracks = 0usize;
    let mut duplicates = 0usize;
    let mut failures = 0usize;
    let mut errors = Vec::new();

    // Prepare cover image in target directory (local copy or remote download)
    let resolved_cover_path = prepare_cover(&album.cover_action, client, &mut errors);

    for trk in &album.tracks {
        let out_path = Path::new(&trk.output_file);

        // Existing valid output track is classified under `duplicates` (NOT `failures`)
        if out_path.is_file() && fs::metadata(out_path).map(|m| m.len() > 0).unwrap_or(false) {
            duplicates += 1;
            continue;
        }

        // Verify source file integrity against plan SHA-256 once per source file
        if !verified_sources.contains_key(&trk.source_file) {
            match sha256_file(Path::new(&trk.source_file)) {
                Ok(actual_sha) if actual_sha == trk.source_sha256 => {
                    verified_sources.insert(trk.source_file.clone(), true);
                }
                Ok(actual_sha) => {
                    let msg = format!(
                        "source SHA-256 mismatch for '{}' (expected {}, got {})",
                        trk.source_file, trk.source_sha256, actual_sha
                    );
                    errors.push(msg);
                    failures += 1;
                    continue;
                }
                Err(e) => {
                    errors.push(format!(
                        "missing/unreadable source '{}': {}",
                        trk.source_file, e
                    ));
                    failures += 1;
                    continue;
                }
            }
        }

        match run_ffmpeg_track(&opts.ffmpeg_bin, trk, resolved_cover_path.as_deref()) {
            Ok(()) => {
                written_tracks += 1;
            }
            Err(e) => {
                failures += 1;
                errors.push(format!(
                    "track {:02} ('{}') failed: {}",
                    trk.track_number, trk.tags.title, e
                ));
            }
        }

        // Incremental per-track checkpoint update
        let _ = cache.upsert_checkpoint(&CheckpointRecord {
            job_id: job_id.to_string(),
            album_key: album.album_key.clone(),
            source_dir: album.source_dir.clone(),
            status: "in_progress".to_string(),
            target_dir: Some(album.target_dir.clone()),
            tracks_written: written_tracks,
            tracks_duplicate: duplicates,
            error_msg: errors.last().cloned(),
        });
    }

    // Emit normalized UTF-8 CUE referencing the archived split files
    if failures == 0 && !album.tracks.is_empty() {
        let cue_entries: Vec<(u32, String, Option<String>, String)> = album
            .tracks
            .iter()
            .map(|t| {
                let fname = Path::new(&t.output_file)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("track.flac")
                    .to_string();
                (
                    t.track_number,
                    t.tags.title.clone(),
                    t.tags.artist.clone(),
                    fname,
                )
            })
            .collect();

        let first_tags = &album.tracks[0].tags;
        let utf8_cue = render_utf8_cue_for_split_tracks(
            &first_tags.album,
            first_tags.album_artist.as_deref(),
            first_tags.catalog_number.as_deref(),
            first_tags.date.as_deref(),
            &cue_entries,
        );
        if let Err(e) = fs::write(&album.target_cue_path, utf8_cue.as_bytes()) {
            errors.push(format!(
                "failed to write UTF-8 CUE '{}': {}",
                album.target_cue_path, e
            ));
        }
    }

    let final_status = if failures == 0 { "completed" } else { "failed" };

    cache.upsert_checkpoint(&CheckpointRecord {
        job_id: job_id.to_string(),
        album_key: album.album_key.clone(),
        source_dir: album.source_dir.clone(),
        status: final_status.to_string(),
        target_dir: Some(album.target_dir.clone()),
        tracks_written: written_tracks,
        tracks_duplicate: duplicates,
        error_msg: if errors.is_empty() {
            None
        } else {
            Some(errors.join("; "))
        },
    })?;

    Ok(AlbumApplyResult {
        album_key: album.album_key.clone(),
        source_dir: album.source_dir.clone(),
        target_dir: album.target_dir.clone(),
        status: final_status.to_string(),
        written_tracks,
        duplicates,
        failures,
        errors,
    })
}

fn prepare_cover(
    action: &CoverAction,
    client: Option<&ProviderClient>,
    errors: &mut Vec<String>,
) -> Option<PathBuf> {
    match action {
        CoverAction::None => None,
        CoverAction::CopyLocal {
            source_path,
            target_path,
        } => {
            let tgt = PathBuf::from(target_path);
            if tgt.is_file() {
                return Some(tgt);
            }
            match fs::copy(source_path, &tgt) {
                Ok(_) => Some(tgt),
                Err(e) => {
                    errors.push(format!("cover copy warning ('{}'): {}", source_path, e));
                    None
                }
            }
        }
        CoverAction::DownloadRemote { url, target_path } => {
            let tgt = PathBuf::from(target_path);
            if tgt.is_file() {
                return Some(tgt);
            }
            let http = client?;
            match http.download_file(url, &tgt) {
                Ok(()) => Some(tgt),
                Err(e) => {
                    errors.push(format!("remote cover download warning ('{}'): {}", url, e));
                    None
                }
            }
        }
    }
}

fn run_ffmpeg_track(ffmpeg_bin: &str, trk: &PlannedTrack, cover_path: Option<&Path>) -> Result<()> {
    let out_path = Path::new(&trk.output_file);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let ext = out_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("flac");
    let part_path = out_path.with_extension(format!("part.{ext}"));
    if part_path.exists() {
        let _ = fs::remove_file(&part_path);
    }

    let mut cmd = Command::new(ffmpeg_bin);
    cmd.stdin(Stdio::null())
        .arg("-nostdin")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-y");

    // Input-scoped trim options BEFORE `-i <source_file>` leave secondary cover input untouched
    if let TrackAction::SplitFromCue {
        start_sec, end_sec, ..
    } = &trk.action
    {
        if *start_sec > 0.0 {
            cmd.arg("-ss").arg(format!("{start_sec:.6}"));
        }
        if let Some(end) = end_sec {
            cmd.arg("-to").arg(format!("{end:.6}"));
        }
    }

    cmd.arg("-i").arg(&trk.source_file);

    // Attach cover picture for FLAC container when available
    let embed_cover = trk.output_format == OutputAudioFormat::Flac
        && cover_path.map(|p| p.is_file()).unwrap_or(false);

    if let (true, Some(cov)) = (embed_cover, cover_path) {
        cmd.arg("-i")
            .arg(cov)
            .arg("-map")
            .arg("0:a:0")
            .arg("-map")
            .arg("1:v:0")
            .arg("-map_metadata")
            .arg("-1")
            .arg("-c:a")
            .arg("flac")
            .arg("-c:v")
            .arg("copy")
            .arg("-disposition:v:0")
            .arg("attached_pic")
            .arg("-metadata:s:v")
            .arg("title=Album cover")
            .arg("-metadata:s:v")
            .arg("comment=Cover (front)");
    } else {
        cmd.arg("-map").arg("0:a:0").arg("-map_metadata").arg("-1");
        match trk.output_format {
            OutputAudioFormat::Flac => {
                cmd.arg("-c:a").arg("flac");
            }
            OutputAudioFormat::Wav => {
                cmd.arg("-c:a").arg("pcm_s16le");
            }
            OutputAudioFormat::Copy => {
                cmd.arg("-c:a").arg("copy");
            }
        }
    }

    add_meta(&mut cmd, "TITLE", Some(&trk.tags.title));
    add_meta(&mut cmd, "ARTIST", trk.tags.artist.as_deref());
    add_meta(&mut cmd, "ALBUM", Some(&trk.tags.album));
    add_meta(&mut cmd, "ALBUMARTIST", trk.tags.album_artist.as_deref());
    add_meta(&mut cmd, "CIRCLE", trk.tags.circle.as_deref());
    add_meta(
        &mut cmd,
        "CATALOGNUMBER",
        trk.tags.catalog_number.as_deref(),
    );
    add_meta(&mut cmd, "EVENT", trk.tags.event.as_deref());
    add_meta(&mut cmd, "DATE", trk.tags.date.as_deref());
    add_meta(
        &mut cmd,
        "TRACKNUMBER",
        Some(&format!(
            "{}/{}",
            trk.tags.track_number, trk.tags.total_tracks
        )),
    );
    add_meta(
        &mut cmd,
        "DISCNUMBER",
        Some(&trk.tags.disc_number.to_string()),
    );
    add_meta(
        &mut cmd,
        "ORIGINAL_TITLE",
        trk.tags.original_title.as_deref(),
    );
    add_meta(
        &mut cmd,
        "ORIGINAL_ARTIST",
        trk.tags.original_artist.as_deref(),
    );
    add_meta(&mut cmd, "ORIGINAL_WORK", trk.tags.original_work.as_deref());
    add_meta(&mut cmd, "ORIGINAL_URL", trk.tags.original_url.as_deref());
    add_meta(
        &mut cmd,
        "METADATA_SOURCE",
        trk.tags.metadata_source.as_deref(),
    );
    add_meta(&mut cmd, "METADATA_URL", trk.tags.metadata_url.as_deref());

    cmd.arg(&part_path);

    let output = cmd.output().context("failed to execute ffmpeg process")?;
    if !output.status.success() {
        let _ = fs::remove_file(&part_path);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!(
            "ffmpeg exited with {}: {}",
            output.status,
            stderr.trim()
        ));
    }

    fs::rename(&part_path, out_path).with_context(|| {
        format!(
            "failed to atomically finalize '{}' -> '{}'",
            part_path.display(),
            out_path.display()
        )
    })?;

    Ok(())
}

fn add_meta(cmd: &mut Command, key: &str, val: Option<&str>) {
    if let Some(v) = val {
        let trimmed = v.trim();
        if !trimmed.is_empty() {
            cmd.arg("-metadata").arg(format!("{key}={trimmed}"));
        }
    }
}

fn write_report_checkpoint_sidecar(target_root: &Path, report: &ApplyReport) {
    if let Ok(json_str) = serde_json::to_string_pretty(report) {
        let primary = target_root.join(".archive-checkpoint.json");
        if fs::write(&primary, json_str.as_bytes()).is_err() {
            let fallback = target_root.join(format!(".archive-checkpoint.{}.json", report.job_id));
            let _ = fs::write(fallback, json_str.as_bytes());
        }
    }
}
