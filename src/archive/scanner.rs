use crate::encoding::recover_mojibake_str;
use crate::models::FolderHint;
use anyhow::{Context, Result};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "wav", "tak", "ape", "wv", "tta", "m4a", "mp3", "ogg", "opus",
];
const COVER_STEMS: &[&str] = &[
    "cover", "folder", "front", "jacket", "album", "thumb", "00", "01",
];
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp"];

#[derive(Debug, Clone)]
pub struct DiscoveredAlbumDir {
    pub dir: PathBuf,
    pub cue_files: Vec<PathBuf>,
    pub audio_files: Vec<PathBuf>,
    pub cover_file: Option<PathBuf>,
    pub hint: FolderHint,
}

/// Discover one or more album directories under `root`.
/// If `root` itself contains audio/CUE files, treats `root` as a single album;
/// otherwise scans immediate and nested subdirectories containing audio/CUE files.
pub fn discover_album_dirs(root: &Path) -> Result<Vec<DiscoveredAlbumDir>> {
    let mut out = Vec::new();
    visit_dir_recursive(root, &mut out)?;
    out.sort_by(|a, b| a.dir.cmp(&b.dir));
    Ok(out)
}

fn visit_dir_recursive(dir: &Path, out: &mut Vec<DiscoveredAlbumDir>) -> Result<()> {
    let mut cue_files = Vec::new();
    let mut audio_files = Vec::new();
    let mut image_files = Vec::new();
    let mut subdirs = Vec::new();

    for entry in fs::read_dir(dir)
        .with_context(|| format!("failed to read source directory {}", dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            subdirs.push(path);
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        if ext.eq_ignore_ascii_case("cue") {
            cue_files.push(path);
        } else if AUDIO_EXTENSIONS
            .iter()
            .any(|ae| ae.eq_ignore_ascii_case(ext))
        {
            audio_files.push(path);
        } else if IMAGE_EXTENSIONS
            .iter()
            .any(|ie| ie.eq_ignore_ascii_case(ext))
        {
            image_files.push(path);
        }
    }

    cue_files.sort();
    audio_files.sort();
    subdirs.sort();

    if !cue_files.is_empty() || !audio_files.is_empty() {
        let cover_file = select_best_cover(&image_files);
        let raw_folder_name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("album")
            .to_string();
        let hint = parse_folder_hint(&raw_folder_name);
        out.push(DiscoveredAlbumDir {
            dir: dir.to_path_buf(),
            cue_files,
            audio_files,
            cover_file,
            hint,
        });
    }

    for sub in subdirs {
        visit_dir_recursive(&sub, out)?;
    }
    Ok(())
}

fn select_best_cover(images: &[PathBuf]) -> Option<PathBuf> {
    if images.is_empty() {
        return None;
    }
    for preferred in COVER_STEMS {
        if let Some(found) = images.iter().find(|p| {
            p.file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase().contains(preferred))
                .unwrap_or(false)
        }) {
            return Some(found.clone());
        }
    }
    Some(images[0].clone())
}

/// Extract event (`C74`, `M3-52`, `例大祭19`), date (`080816`, `2023-10-29`),
/// circle (`[Alstroemeria Records]`), catalog number (`ARCD-0018`), and title from folder name.
pub fn parse_folder_hint(raw_name: &str) -> FolderHint {
    let (recovered, mojibake_repaired) = recover_mojibake_str(raw_name);

    static TOKEN_RE: OnceLock<Regex> = OnceLock::new();
    static CAT_RE: OnceLock<Regex> = OnceLock::new();
    static EVENT_RE: OnceLock<Regex> = OnceLock::new();
    static DATE6_RE: OnceLock<Regex> = OnceLock::new();
    static DATE8_RE: OnceLock<Regex> = OnceLock::new();

    let token_re = TOKEN_RE.get_or_init(|| Regex::new(r"\[([^\[\]]+)\]|\(([^\(\)]+)\)").unwrap());
    let cat_re = CAT_RE.get_or_init(|| Regex::new(r"(?i)^[A-Z]{2,8}-?\d{3,6}[A-Z]?$").unwrap());
    let event_re = EVENT_RE.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)^(",
            r"C\d{2,3}|M3-\d{2,4}[^\s]*|M3-20\d{2}[^\s]*|",
            r"例大祭\d*|博麗神社例大祭\d*|紅楼夢\d*|秋季例大祭\d*|COMIC1☆\d+",
            r")$"
        ))
        .unwrap()
    });
    let date6_re = DATE6_RE.get_or_init(|| Regex::new(r"^(\d{2})(\d{2})(\d{2})$").unwrap());
    let date8_re = DATE8_RE
        .get_or_init(|| Regex::new(r"^(20\d{2}|19\d{2})[.\-/]?(\d{2})[.\-/]?(\d{2})$").unwrap());

    let mut event_name: Option<String> = None;
    let mut release_date: Option<String> = None;
    let mut circle: Option<String> = None;
    let mut catalog_number: Option<String> = None;

    for caps in token_re.captures_iter(&recovered) {
        let is_square = caps.get(1).is_some();
        let inner = caps
            .get(1)
            .or_else(|| caps.get(2))
            .map(|m| m.as_str().trim())
            .unwrap_or_default();
        if inner.is_empty() {
            continue;
        }
        let lower = inner.to_ascii_lowercase();
        const FORMAT_BADGES: &[&str] = &[
            "flac", "wav", "mp3", "tta", "tak", "ape", "flac+cue", "wav+cue", "tta+cue", "tak+cue",
            "320k", "lossless", "bk", "scans",
        ];
        if FORMAT_BADGES.contains(&lower.as_str()) {
            continue;
        }

        if event_name.is_none() && event_re.is_match(inner) {
            event_name = Some(inner.to_string());
            continue;
        }

        if release_date.is_none() {
            if let Some(d8) = date8_re.captures(inner) {
                release_date = Some(format!("{}-{}-{}", &d8[1], &d8[2], &d8[3]));
                continue;
            }
            if let Some(d6) = date6_re.captures(inner) {
                let yy: u32 = d6[1].parse().unwrap_or(0);
                let mm: u32 = d6[2].parse().unwrap_or(0);
                let dd: u32 = d6[3].parse().unwrap_or(0);
                if (1..=12).contains(&mm) && (1..=31).contains(&dd) {
                    let year = if yy >= 80 { 1900 + yy } else { 2000 + yy };
                    release_date = Some(format!("{year:04}-{mm:02}-{dd:02}"));
                    continue;
                }
            }
        }

        if catalog_number.is_none() && cat_re.is_match(inner) {
            catalog_number = Some(inner.to_ascii_uppercase());
            continue;
        }

        if is_square && circle.is_none() {
            // Strip nested producer credit like `Alstroemeria Records (Masayoshi Minoshima)`
            let clean_circle = inner
                .split(['(', '（'])
                .next()
                .unwrap_or(inner)
                .trim()
                .to_string();
            if !clean_circle.is_empty() {
                circle = Some(clean_circle);
            }
        }
    }

    // Strip bracketed/parenthesized metadata tags to isolate clean album title
    let stripped = token_re.replace_all(&recovered, " ");
    let collapsed: String = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    let album_title = if collapsed.is_empty() {
        recovered.trim().to_string()
    } else {
        collapsed
    };

    FolderHint {
        raw_folder_name: raw_name.to_string(),
        recovered_folder_name: recovered,
        mojibake_repaired,
        event_name,
        release_date,
        circle,
        catalog_number,
        album_title,
    }
}

/// Extract leading track number and clean track title from a standalone audio file stem,
/// e.g. `"02. Bad Apple!!"` or `"01_色は匂へど散りぬるを"`.
pub fn parse_track_filename(stem: &str, fallback_index: u32) -> (u32, String, bool) {
    let (recovered, repaired) = recover_mojibake_str(stem);
    static TRK_RE: OnceLock<Regex> = OnceLock::new();
    let re =
        TRK_RE.get_or_init(|| Regex::new(r"^\s*(?:(\d{1,2})-)?(\d{1,3})[\s._\-]+(.+)$").unwrap());
    if let Some(caps) = re.captures(&recovered) {
        let num: u32 = caps[2].parse().unwrap_or(fallback_index);
        let title = caps[3].trim().to_string();
        return (num, title, repaired);
    }
    (fallback_index, recovered.trim().to_string(), repaired)
}

/// Compute streaming SHA-256 hex digest of a file without modifying it.
pub fn sha256_file(path: &Path) -> Result<String> {
    let file = File::open(path)
        .with_context(|| format!("failed to open file for SHA-256: {}", path.display()))?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}
