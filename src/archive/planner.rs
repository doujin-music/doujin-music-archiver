use crate::cache::MetadataCache;
use crate::cue::{parse_cue_file, resolve_cue_slices};
use crate::encoding::{recover_mojibake_str, sanitize_filename_component};
use crate::models::{
    AlbumMetadata, AlbumPlan, ArchivePlan, CoverAction, OutputAudioFormat, PlanSummary,
    PlannedTrack, ProviderKind, TrackAction, TrackTags,
};
use crate::providers::{ProviderClient, SearchQuery};
use crate::resolver::{resolve_album_metadata, resolve_album_metadata_offline};
use crate::scanner::{discover_album_dirs, parse_track_filename, sha256_file, DiscoveredAlbumDir};
use anyhow::{bail, Context, Result};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub struct PlanOptions {
    pub source_root: PathBuf,
    pub target_root: PathBuf,
    pub output_format: OutputAudioFormat,
    pub providers: Vec<ProviderKind>,
    pub offline: bool,
}

/// Ensure `target_root` never overlaps `source_root` so original rips can never be overwritten.
pub fn validate_non_destructive_paths(source_root: &Path, target_root: &Path) -> Result<()> {
    let src_abs = fs::canonicalize(source_root)
        .with_context(|| format!("source path does not exist: {}", source_root.display()))?;

    let tgt_abs = if target_root.exists() {
        fs::canonicalize(target_root)?
    } else {
        normalize_nonexistent_path(target_root)?
    };

    if src_abs == tgt_abs || tgt_abs.starts_with(&src_abs) || src_abs.starts_with(&tgt_abs) {
        bail!(
            "refusing overlapping paths to protect original rip files: source='{}', target='{}'",
            src_abs.display(),
            tgt_abs.display()
        );
    }
    Ok(())
}

fn normalize_nonexistent_path(path: &Path) -> Result<PathBuf> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut existing = abs.as_path();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        if let Some(name) = existing.file_name() {
            tail.push(name.to_os_string());
        }
        match existing.parent() {
            Some(p) if !p.as_os_str().is_empty() => existing = p,
            _ => break,
        }
    }
    let mut base = if existing.exists() {
        fs::canonicalize(existing)?
    } else {
        abs
    };
    for part in tail.into_iter().rev() {
        base.push(part);
    }
    Ok(base)
}

pub fn build_archive_plan(
    opts: &PlanOptions,
    client: &mut ProviderClient,
    cache: &MetadataCache,
) -> Result<ArchivePlan> {
    validate_non_destructive_paths(&opts.source_root, &opts.target_root)?;

    let discovered = discover_album_dirs(&opts.source_root)?;
    if discovered.is_empty() {
        bail!(
            "no audio or CUE files found under source directory {}",
            opts.source_root.display()
        );
    }

    let mut albums = Vec::with_capacity(discovered.len());
    let mut sha_memo: HashMap<PathBuf, String> = HashMap::new();

    let mut total_tracks = 0usize;
    let mut cue_split_tracks = 0usize;
    let mut mojibake_repaired_items = 0usize;
    let mut metadata_matched_albums = 0usize;
    let mut original_lineage_tracks = 0usize;

    for item in discovered {
        let (album_plan, repaired_count) =
            plan_single_album(&item, opts, client, cache, &mut sha_memo)?;
        total_tracks += album_plan.tracks.len();
        cue_split_tracks += album_plan
            .tracks
            .iter()
            .filter(|t| matches!(t.action, TrackAction::SplitFromCue { .. }))
            .count();
        mojibake_repaired_items += repaired_count;
        if album_plan.matched_metadata.is_some() {
            metadata_matched_albums += 1;
        }
        original_lineage_tracks += album_plan
            .tracks
            .iter()
            .filter(|t| t.tags.original_title.is_some())
            .count();
        albums.push(album_plan);
    }

    let job_id = compute_job_id(&opts.source_root, &opts.target_root, opts.output_format);

    Ok(ArchivePlan {
        schema_version: "1.0".to_string(),
        job_id,
        source_root: opts.source_root.to_string_lossy().to_string(),
        target_root: opts.target_root.to_string_lossy().to_string(),
        output_format: opts.output_format,
        summary: PlanSummary {
            total_albums: albums.len(),
            total_tracks,
            cue_split_tracks,
            mojibake_repaired_items,
            metadata_matched_albums,
            original_lineage_tracks,
        },
        albums,
    })
}

#[derive(Debug)]
struct LocalTrackDraft {
    disc_number: u32,
    track_number: u32,
    local_title: String,
    local_artist: Option<String>,
    source_file: PathBuf,
    action: TrackAction,
}

fn plan_single_album(
    item: &DiscoveredAlbumDir,
    opts: &PlanOptions,
    client: &mut ProviderClient,
    cache: &MetadataCache,
    sha_memo: &mut HashMap<PathBuf, String>,
) -> Result<(AlbumPlan, usize)> {
    let mut warnings = Vec::new();
    let mut mojibake_count = usize::from(item.hint.mojibake_repaired);

    let mut cue_source_path: Option<String> = None;
    let mut cue_detected_encoding: Option<String> = None;
    let mut cue_album_title: Option<String> = None;
    let mut cue_performer: Option<String> = None;
    let mut cue_catalog: Option<String> = None;
    let mut cue_date: Option<String> = None;
    let mut drafts: Vec<LocalTrackDraft> = Vec::new();

    if let Some(primary_cue) = item.cue_files.first() {
        match parse_cue_file(primary_cue) {
            Ok(sheet) => {
                cue_source_path = Some(primary_cue.to_string_lossy().to_string());
                if !sheet.detected_encoding.eq_ignore_ascii_case("UTF-8") {
                    mojibake_count += 1;
                }
                cue_detected_encoding = Some(sheet.detected_encoding.clone());
                cue_album_title = sheet.title.clone();
                cue_performer = sheet.performer.clone();
                cue_catalog = sheet.catalog.clone();
                cue_date = sheet.date.clone();

                match resolve_cue_slices(&sheet, &item.dir) {
                    Ok((slices, cue_warns)) => {
                        warnings.extend(cue_warns);
                        for s in slices {
                            let action = if s.multi_track_image
                                || s.start_sec > 0.0
                                || s.end_sec.is_some()
                            {
                                TrackAction::SplitFromCue {
                                    start_sec: s.start_sec,
                                    end_sec: s.end_sec,
                                    pregap_sec: s.pregap_sec,
                                }
                            } else {
                                TrackAction::TranscodeOrCopy
                            };
                            drafts.push(LocalTrackDraft {
                                disc_number: 1,
                                track_number: s.track_number,
                                local_title: s
                                    .title
                                    .unwrap_or_else(|| format!("Track {:02}", s.track_number)),
                                local_artist: s.performer,
                                source_file: s.audio_path,
                                action,
                            });
                        }
                    }
                    Err(e) => {
                        warnings.push(format!(
                            "CUE slice resolution failed ({e}), falling back to standalone files"
                        ));
                    }
                }
            }
            Err(e) => {
                warnings.push(format!(
                    "failed to parse CUE '{}' ({}), falling back to standalone audio files",
                    primary_cue.display(),
                    e
                ));
            }
        }
    }

    if drafts.is_empty() {
        for (idx, audio_path) in item.audio_files.iter().enumerate() {
            let stem = audio_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("track");
            let (trk_no, title, repaired) = parse_track_filename(stem, (idx + 1) as u32);
            if repaired {
                mojibake_count += 1;
            }
            drafts.push(LocalTrackDraft {
                disc_number: 1,
                track_number: trk_no,
                local_title: title,
                local_artist: None,
                source_file: audio_path.clone(),
                action: TrackAction::TranscodeOrCopy,
            });
        }
    }

    let query_catalog = item
        .hint
        .catalog_number
        .clone()
        .or_else(|| cue_catalog.clone());
    let query_title = cue_album_title
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| item.hint.album_title.clone());
    let query_circle = item.hint.circle.clone().or_else(|| cue_performer.clone());

    let sq = SearchQuery {
        catalog_number: query_catalog.clone(),
        title: query_title.clone(),
        circle: query_circle.clone(),
        expected_tracks: drafts.len(),
    };
    let matched_metadata: Option<AlbumMetadata> = if opts.offline {
        let outcome = resolve_album_metadata_offline(&opts.providers, &sq, cache);
        warnings.extend(outcome.warnings);
        outcome.matched
    } else if opts.providers.is_empty() {
        None
    } else {
        let outcome = resolve_album_metadata(&opts.providers, &sq, client, cache);
        warnings.extend(outcome.warnings);
        outcome.matched
    };

    // Resolve canonical circle via SQLite circle_aliases to eliminate romaji/kanji splits
    let raw_circle = matched_metadata
        .as_ref()
        .and_then(|m| m.circle.clone())
        .or_else(|| query_circle.clone());

    let canonical_circle = match &raw_circle {
        Some(c) => cache
            .resolve_canonical_circle(c)?
            .or_else(|| Some(c.clone())),
        None => None,
    };

    let final_album_title = matched_metadata
        .as_ref()
        .map(|m| m.title.clone())
        .unwrap_or(query_title);

    let final_catalog = matched_metadata
        .as_ref()
        .and_then(|m| m.catalog_number.clone())
        .or(query_catalog);

    let final_event = matched_metadata
        .as_ref()
        .and_then(|m| m.event_name.clone())
        .or_else(|| item.hint.event_name.clone());

    let final_date = matched_metadata
        .as_ref()
        .and_then(|m| m.release_date.clone())
        .or_else(|| item.hint.release_date.clone())
        .or(cue_date);

    let final_album_artist = matched_metadata
        .as_ref()
        .and_then(|m| m.album_artist.clone())
        .or_else(|| canonical_circle.clone())
        .or(cue_performer);

    let circle_dir_component = canonical_circle
        .as_deref()
        .map(sanitize_filename_component)
        .unwrap_or_else(|| "_UnknownCircle".to_string());

    let album_folder_label = match &final_catalog {
        Some(cat) if !cat.trim().is_empty() => {
            format!("[{}] {}", cat.trim(), final_album_title)
        }
        _ => final_album_title.clone(),
    };
    let album_dir_component = sanitize_filename_component(&album_folder_label);
    let target_dir = opts
        .target_root
        .join(&circle_dir_component)
        .join(&album_dir_component);

    let total_tracks = drafts.len() as u32;
    let mut planned_tracks = Vec::with_capacity(drafts.len());

    for draft in drafts {
        let sha = if let Some(cached) = sha_memo.get(&draft.source_file) {
            cached.clone()
        } else {
            let computed = sha256_file(&draft.source_file)?;
            sha_memo.insert(draft.source_file.clone(), computed.clone());
            computed
        };

        let matched_trk = matched_metadata.as_ref().and_then(|m| {
            m.tracks
                .iter()
                .find(|t| {
                    t.disc_number == draft.disc_number && t.track_number == draft.track_number
                })
                .or_else(|| {
                    m.tracks
                        .iter()
                        .find(|t| t.track_number == draft.track_number)
                })
        });

        let track_title = matched_trk.map(|t| t.title.clone()).unwrap_or_else(|| {
            let (rec, _) = recover_mojibake_str(&draft.local_title);
            rec
        });

        let track_artist = matched_trk
            .and_then(|t| t.artist.clone())
            .or(draft.local_artist)
            .or_else(|| final_album_artist.clone());

        let orig = matched_trk.and_then(|t| t.original.as_ref());

        let source_ext = draft
            .source_file
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("flac");
        // Multi-track image splitting cannot safely use stream `copy`; promote to FLAC
        let effective_format = match (&draft.action, opts.output_format) {
            (TrackAction::SplitFromCue { .. }, OutputAudioFormat::Copy) => OutputAudioFormat::Flac,
            (_, fmt) => fmt,
        };
        let out_ext = effective_format.extension(source_ext);
        let safe_track_title = sanitize_filename_component(&track_title);
        let out_filename = format!(
            "{:02}. {}.{}",
            draft.track_number, safe_track_title, out_ext
        );
        let output_file = target_dir.join(&out_filename);

        let tags = TrackTags {
            title: track_title,
            artist: track_artist,
            album: final_album_title.clone(),
            album_artist: final_album_artist.clone(),
            circle: canonical_circle.clone(),
            catalog_number: final_catalog.clone(),
            event: final_event.clone(),
            date: final_date.clone(),
            disc_number: draft.disc_number,
            track_number: draft.track_number,
            total_tracks,
            original_title: orig.map(|o| o.title.clone()),
            original_artist: orig.and_then(|o| o.artist.clone()),
            original_work: orig.and_then(|o| o.source_work.clone()),
            original_url: orig.and_then(|o| o.source_url.clone()),
            metadata_source: matched_metadata.as_ref().map(|m| m.provider.to_string()),
            metadata_url: matched_metadata.as_ref().and_then(|m| m.source_url.clone()),
        };

        planned_tracks.push(PlannedTrack {
            disc_number: draft.disc_number,
            track_number: draft.track_number,
            source_file: draft.source_file.to_string_lossy().to_string(),
            source_sha256: sha,
            action: draft.action,
            output_file: output_file.to_string_lossy().to_string(),
            output_format: effective_format,
            tags,
        });
    }

    let cover_action = if let Some(local_cov) = &item.cover_file {
        let ext = local_cov
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("jpg")
            .to_ascii_lowercase();
        CoverAction::CopyLocal {
            source_path: local_cov.to_string_lossy().to_string(),
            target_path: target_dir
                .join(format!("cover.{ext}"))
                .to_string_lossy()
                .to_string(),
        }
    } else if !opts.offline
        && matched_metadata
            .as_ref()
            .and_then(|m| m.cover_url.as_ref())
            .is_some()
    {
        let remote_url = matched_metadata
            .as_ref()
            .and_then(|m| m.cover_url.as_ref())
            .expect("checked is_some");
        let ext = infer_image_ext_from_url(remote_url);
        CoverAction::DownloadRemote {
            url: remote_url.clone(),
            target_path: target_dir
                .join(format!("cover.{ext}"))
                .to_string_lossy()
                .to_string(),
        }
    } else {
        CoverAction::None
    };

    let target_cue_path = target_dir
        .join(format!(
            "{}.cue",
            sanitize_filename_component(&final_album_title)
        ))
        .to_string_lossy()
        .to_string();

    let album_key = compute_album_key(&item.dir);

    Ok((
        AlbumPlan {
            album_key,
            source_dir: item.dir.to_string_lossy().to_string(),
            target_dir: target_dir.to_string_lossy().to_string(),
            cue_source_path,
            cue_detected_encoding,
            target_cue_path,
            folder_hint: item.hint.clone(),
            matched_metadata,
            cover_action,
            tracks: planned_tracks,
            warnings,
        },
        mojibake_count,
    ))
}

fn infer_image_ext_from_url(url: &str) -> &'static str {
    let clean = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    if clean.ends_with(".png") {
        "png"
    } else if clean.ends_with(".webp") {
        "webp"
    } else {
        "jpg"
    }
}

fn compute_job_id(source: &Path, target: &Path, fmt: OutputAudioFormat) -> String {
    let mut hasher = Sha256::new();
    hasher.update(source.to_string_lossy().as_bytes());
    hasher.update(b"|");
    hasher.update(target.to_string_lossy().as_bytes());
    hasher.update(b"|");
    hasher.update(format!("{fmt:?}").as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("job_{}", &digest[..16])
}

fn compute_album_key(dir: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(dir.to_string_lossy().as_bytes());
    let digest = hex::encode(hasher.finalize());
    format!("alb_{}", &digest[..16])
}
