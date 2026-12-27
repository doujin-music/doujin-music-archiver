use crate::encoding::{decode_text_bytes, recover_mojibake_str};
use anyhow::{anyhow, bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct CueSheet {
    pub detected_encoding: String,
    pub catalog: Option<String>,
    pub title: Option<String>,
    pub performer: Option<String>,
    pub date: Option<String>,
    pub genre: Option<String>,
    pub comment: Option<String>,
    pub files: Vec<CueFileEntry>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CueFileEntry {
    pub file_name: String,
    pub file_type: String,
    pub tracks: Vec<CueTrack>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CueTrack {
    pub number: u32,
    pub track_type: String,
    pub title: Option<String>,
    pub performer: Option<String>,
    pub isrc: Option<String>,
    pub index_00: Option<f64>,
    pub index_01: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedCueSlice {
    pub track_number: u32,
    pub title: Option<String>,
    pub performer: Option<String>,
    pub audio_path: PathBuf,
    pub start_sec: f64,
    pub end_sec: Option<f64>,
    pub pregap_sec: Option<f64>,
    pub multi_track_image: bool,
}

/// Parse a CUE file on disk, automatically recovering Shift-JIS / EUC-JP / GB18030 encodings.
pub fn parse_cue_file(path: &Path) -> Result<CueSheet> {
    let raw =
        fs::read(path).with_context(|| format!("failed to read CUE file: {}", path.display()))?;
    let decoded = decode_text_bytes(&raw);
    let (repaired_text, _) = recover_mojibake_str(&decoded.text);
    parse_cue_str(&repaired_text, &decoded.encoding)
}

/// Parse CUE text content into a structured `CueSheet`.
pub fn parse_cue_str(content: &str, detected_encoding: &str) -> Result<CueSheet> {
    let mut sheet = CueSheet {
        detected_encoding: detected_encoding.to_string(),
        catalog: None,
        title: None,
        performer: None,
        date: None,
        genre: None,
        comment: None,
        files: Vec::new(),
    };

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        let (cmd, rest) = split_first_token(line);
        match cmd.to_ascii_uppercase().as_str() {
            "CATALOG" => {
                sheet.catalog = Some(unquote(rest));
            }
            "REM" => {
                let (rem_key, rem_val) = split_first_token(rest);
                match rem_key.to_ascii_uppercase().as_str() {
                    "DATE" => sheet.date = Some(unquote(rem_val)),
                    "GENRE" => sheet.genre = Some(unquote(rem_val)),
                    "COMMENT" => sheet.comment = Some(unquote(rem_val)),
                    _ => {}
                }
            }
            "TITLE" => {
                let val = unquote(rest);
                if let Some(cur_file) = sheet.files.last_mut() {
                    if let Some(cur_track) = cur_file.tracks.last_mut() {
                        cur_track.title = Some(val);
                        continue;
                    }
                }
                sheet.title = Some(val);
            }
            "PERFORMER" => {
                let val = unquote(rest);
                if let Some(cur_file) = sheet.files.last_mut() {
                    if let Some(cur_track) = cur_file.tracks.last_mut() {
                        cur_track.performer = Some(val);
                        continue;
                    }
                }
                sheet.performer = Some(val);
            }
            "FILE" => {
                let (file_name, file_type) = parse_file_directive(rest)?;
                sheet.files.push(CueFileEntry {
                    file_name,
                    file_type,
                    tracks: Vec::new(),
                });
            }
            "TRACK" => {
                let (num_str, track_type) = split_first_token(rest);
                let number: u32 = num_str
                    .parse()
                    .with_context(|| format!("invalid TRACK number in CUE: {line}"))?;
                if sheet.files.is_empty() {
                    bail!("CUE TRACK {number} appeared before any FILE directive");
                }
                let cur_file = sheet.files.last_mut().expect("checked non-empty");
                cur_file.tracks.push(CueTrack {
                    number,
                    track_type: track_type.trim().to_string(),
                    title: None,
                    performer: None,
                    isrc: None,
                    index_00: None,
                    index_01: None,
                });
            }
            "ISRC" => {
                if let Some(cur_track) = sheet.files.last_mut().and_then(|f| f.tracks.last_mut()) {
                    cur_track.isrc = Some(unquote(rest));
                }
            }
            "INDEX" => {
                let (idx_num_str, ts_str) = split_first_token(rest);
                let idx_num: u32 = idx_num_str
                    .parse()
                    .with_context(|| format!("invalid INDEX number in CUE: {line}"))?;
                let secs = parse_cue_timestamp(ts_str.trim())?;
                if let Some(cur_track) = sheet.files.last_mut().and_then(|f| f.tracks.last_mut()) {
                    match idx_num {
                        0 => cur_track.index_00 = Some(secs),
                        1 => cur_track.index_01 = Some(secs),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    if sheet.files.is_empty() {
        bail!("CUE sheet contains no FILE entries");
    }

    Ok(sheet)
}

/// Convert CUE `MM:SS:FF` (75 CDDA frames/second) into exact seconds.
pub fn parse_cue_timestamp(ts: &str) -> Result<f64> {
    let cleaned = unquote(ts);
    let parts: Vec<&str> = cleaned.split(':').collect();
    if parts.len() != 3 {
        bail!("invalid CUE timestamp '{ts}' (expected MM:SS:FF)");
    }
    let minutes: u64 = parts[0]
        .parse()
        .with_context(|| format!("invalid minutes in '{ts}'"))?;
    let seconds: u64 = parts[1]
        .parse()
        .with_context(|| format!("invalid seconds in '{ts}'"))?;
    let frames: u64 = parts[2]
        .parse()
        .with_context(|| format!("invalid frames in '{ts}'"))?;
    if seconds >= 60 || frames >= 75 {
        bail!("out-of-range seconds/frames in CUE timestamp '{ts}'");
    }
    Ok((minutes as f64) * 60.0 + (seconds as f64) + (frames as f64) / 75.0)
}

/// Format seconds back into standard CUE `MM:SS:FF` (75 frames/sec).
pub fn format_cue_timestamp(seconds: f64) -> String {
    let clamped = seconds.max(0.0);
    let total_frames = (clamped * 75.0).round() as u64;
    let ff = total_frames % 75;
    let total_secs = total_frames / 75;
    let ss = total_secs % 60;
    let mm = total_secs / 60;
    format!("{mm:02}:{ss:02}:{ff:02}")
}

/// Resolve every audio track slice in a `CueSheet` against actual audio files in `source_dir`.
/// Handles extension drift (e.g. `FILE "CDImage.wav"` when compressed to `.flac` / `.tak`).
pub fn resolve_cue_slices(
    sheet: &CueSheet,
    source_dir: &Path,
) -> Result<(Vec<ResolvedCueSlice>, Vec<String>)> {
    let mut slices = Vec::new();
    let mut warnings = Vec::new();

    for file_entry in &sheet.files {
        let (resolved_audio, warn) = resolve_audio_file_for_cue(&file_entry.file_name, source_dir)?;
        if let Some(w) = warn {
            warnings.push(w);
        }

        let audio_tracks: Vec<&CueTrack> = file_entry
            .tracks
            .iter()
            .filter(|t| t.track_type.eq_ignore_ascii_case("AUDIO"))
            .collect();

        let is_multi_track = audio_tracks.len() > 1;

        for (i, trk) in audio_tracks.iter().enumerate() {
            let start_sec = trk.index_01.or(trk.index_00).unwrap_or(0.0);
            let pregap_sec = match (trk.index_00, trk.index_01) {
                (Some(i0), Some(i1)) if i1 > i0 => Some(i1 - i0),
                _ => None,
            };
            // End boundary is the next track's INDEX 00 (pregap) if present, else INDEX 01.
            let end_sec = audio_tracks
                .get(i + 1)
                .and_then(|next| next.index_00.filter(|&i0| i0 > start_sec).or(next.index_01));

            slices.push(ResolvedCueSlice {
                track_number: trk.number,
                title: trk.title.clone(),
                performer: trk.performer.clone().or_else(|| sheet.performer.clone()),
                audio_path: resolved_audio.clone(),
                start_sec,
                end_sec,
                pregap_sec,
                multi_track_image: is_multi_track,
            });
        }
    }

    if slices.is_empty() {
        bail!(
            "no AUDIO tracks resolved from CUE sheet in {}",
            source_dir.display()
        );
    }

    Ok((slices, warnings))
}

fn resolve_audio_file_for_cue(
    cue_file_name: &str,
    source_dir: &Path,
) -> Result<(PathBuf, Option<String>)> {
    // Strip any directory prefix inside CUE FILE directive
    let base_name = cue_file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(cue_file_name);

    let direct = source_dir.join(base_name);
    if direct.is_file() {
        return Ok((direct, None));
    }

    let cue_stem = Path::new(base_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(base_name);
    let (cue_stem_recovered, _) = recover_mojibake_str(cue_stem);

    let audio_exts = [
        "flac", "wav", "tak", "ape", "wv", "tta", "m4a", "mp3", "ogg", "opus",
    ];
    let mut dir_audio_files: Vec<PathBuf> = Vec::new();

    for entry in fs::read_dir(source_dir)
        .with_context(|| format!("failed to list directory {}", source_dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if !audio_exts.iter().any(|ae| ae.eq_ignore_ascii_case(ext)) {
            continue;
        }
        dir_audio_files.push(path.clone());

        let file_name_os = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        if file_name_os.eq_ignore_ascii_case(base_name) {
            return Ok((path, None));
        }

        let disk_stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let (disk_stem_recovered, _) = recover_mojibake_str(disk_stem);
        if disk_stem.eq_ignore_ascii_case(cue_stem)
            || disk_stem_recovered.eq_ignore_ascii_case(&cue_stem_recovered)
        {
            let warn = format!(
                "CUE referenced '{}' -> matched actual audio file '{}'",
                base_name, file_name_os
            );
            return Ok((path, Some(warn)));
        }
    }

    if dir_audio_files.len() == 1 {
        let only = dir_audio_files.remove(0);
        let warn = format!(
            "CUE referenced '{}' (missing) -> fell back to sole audio image '{}'",
            base_name,
            only.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
        );
        return Ok((only, Some(warn)));
    }

    Err(anyhow!(
        "audio file '{}' referenced by CUE not found in {}",
        cue_file_name,
        source_dir.display()
    ))
}

/// Render a clean UTF-8 `.cue` sheet describing the newly archived per-track files.
pub fn render_utf8_cue_for_split_tracks(
    album_title: &str,
    album_artist: Option<&str>,
    catalog_number: Option<&str>,
    date: Option<&str>,
    tracks: &[(u32, String, Option<String>, String)], // (track_no, title, artist, filename)
) -> String {
    let mut out = String::new();
    if let Some(d) = date {
        if !d.is_empty() {
            out.push_str(&format!("REM DATE {}\n", escape_cue_quoted(d)));
        }
    }
    if let Some(cat) = catalog_number {
        if !cat.is_empty() {
            out.push_str(&format!("REM CATALOG {}\n", escape_cue_quoted(cat)));
        }
    }
    if let Some(perf) = album_artist {
        if !perf.is_empty() {
            out.push_str(&format!("PERFORMER \"{}\"\n", escape_cue_quoted(perf)));
        }
    }
    out.push_str(&format!("TITLE \"{}\"\n", escape_cue_quoted(album_title)));

    for (track_no, title, artist, file_name) in tracks {
        let file_type = if file_name.to_ascii_lowercase().ends_with(".mp3") {
            "MP3"
        } else {
            "WAVE"
        };
        out.push_str(&format!(
            "FILE \"{}\" {}\n",
            escape_cue_quoted(file_name),
            file_type
        ));
        out.push_str(&format!("  TRACK {track_no:02} AUDIO\n"));
        out.push_str(&format!("    TITLE \"{}\"\n", escape_cue_quoted(title)));
        if let Some(art) = artist.as_deref().or(album_artist) {
            if !art.is_empty() {
                out.push_str(&format!("    PERFORMER \"{}\"\n", escape_cue_quoted(art)));
            }
        }
        out.push_str("    INDEX 01 00:00:00\n");
    }

    out
}

fn split_first_token(line: &str) -> (&str, &str) {
    let trimmed = line.trim();
    if let Some(idx) = trimmed.find(char::is_whitespace) {
        (&trimmed[..idx], trimmed[idx..].trim())
    } else {
        (trimmed, "")
    }
}

fn parse_file_directive(rest: &str) -> Result<(String, String)> {
    let trimmed = rest.trim();
    if let Some(stripped) = trimmed.strip_prefix('"') {
        if let Some(end_quote) = stripped.find('"') {
            let file_name = stripped[..end_quote].to_string();
            let file_type = stripped[end_quote + 1..].trim().to_string();
            return Ok((file_name, file_type));
        }
    }
    // Unquoted fallback: last whitespace-delimited token is WAVE/MP3/BINARY
    if let Some(idx) = trimmed.rfind(char::is_whitespace) {
        let file_name = unquote(&trimmed[..idx]);
        let file_type = trimmed[idx..].trim().to_string();
        return Ok((file_name, file_type));
    }
    bail!("malformed FILE directive in CUE: {rest}")
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn escape_cue_quoted(s: &str) -> String {
    s.replace('"', "'")
}
