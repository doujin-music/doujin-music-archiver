use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    TouhouDb,
    VocaDb,
    UtaiteDb,
    MusicBrainz,
    Bangumi,
    Vgmdb,
}

impl ProviderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TouhouDb => "touhoudb",
            Self::VocaDb => "vocadb",
            Self::UtaiteDb => "utaitedb",
            Self::MusicBrainz => "musicbrainz",
            Self::Bangumi => "bangumi",
            Self::Vgmdb => "vgmdb",
        }
    }

    pub fn default_chain() -> Vec<Self> {
        vec![
            Self::TouhouDb,
            Self::VocaDb,
            Self::UtaiteDb,
            Self::Vgmdb,
            Self::Bangumi,
            Self::MusicBrainz,
        ]
    }
}

impl fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProviderKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "touhoudb" | "thdb" => Ok(Self::TouhouDb),
            "vocadb" => Ok(Self::VocaDb),
            "utaitedb" => Ok(Self::UtaiteDb),
            "musicbrainz" | "mb" => Ok(Self::MusicBrainz),
            "bangumi" | "bgm" => Ok(Self::Bangumi),
            "vgmdb" => Ok(Self::Vgmdb),
            other => Err(format!("unknown metadata provider: {other}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputAudioFormat {
    Flac,
    Wav,
    Copy,
}

impl OutputAudioFormat {
    pub fn extension(&self, source_ext: &str) -> String {
        match self {
            Self::Flac => "flac".to_string(),
            Self::Wav => "wav".to_string(),
            Self::Copy => source_ext.trim_start_matches('.').to_ascii_lowercase(),
        }
    }
}

impl FromStr for OutputAudioFormat {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "flac" => Ok(Self::Flac),
            "wav" => Ok(Self::Wav),
            "copy" => Ok(Self::Copy),
            other => Err(format!(
                "unsupported audio format: {other} (expected flac, wav, or copy)"
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OriginalTrackLineage {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_work: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relation_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackMetadata {
    pub disc_number: u32,
    pub track_number: u32,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_seconds: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original: Option<OriginalTrackLineage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlbumMetadata {
    pub provider: ProviderKind,
    pub source_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub circle: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub circle_aliases: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album_artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    pub tracks: Vec<TrackMetadata>,
    pub confidence: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderHint {
    pub raw_folder_name: String,
    pub recovered_folder_name: String,
    pub mojibake_repaired: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub circle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_number: Option<String>,
    pub album_title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum TrackAction {
    SplitFromCue {
        start_sec: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        end_sec: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pregap_sec: Option<f64>,
    },
    TranscodeOrCopy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackTags {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    pub album: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album_artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub circle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    pub disc_number: u32,
    pub track_number: u32,
    pub total_tracks: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_artist: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_work: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CoverAction {
    CopyLocal {
        source_path: String,
        target_path: String,
    },
    DownloadRemote {
        url: String,
        target_path: String,
    },
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedTrack {
    pub disc_number: u32,
    pub track_number: u32,
    pub source_file: String,
    pub source_sha256: String,
    pub action: TrackAction,
    pub output_file: String,
    pub output_format: OutputAudioFormat,
    pub tags: TrackTags,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlbumPlan {
    pub album_key: String,
    pub source_dir: String,
    pub target_dir: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cue_source_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cue_detected_encoding: Option<String>,
    pub target_cue_path: String,
    pub folder_hint: FolderHint,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_metadata: Option<AlbumMetadata>,
    pub cover_action: CoverAction,
    pub tracks: Vec<PlannedTrack>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanSummary {
    pub total_albums: usize,
    pub total_tracks: usize,
    pub cue_split_tracks: usize,
    pub mojibake_repaired_items: usize,
    pub metadata_matched_albums: usize,
    pub original_lineage_tracks: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArchivePlan {
    pub schema_version: String,
    pub job_id: String,
    pub source_root: String,
    pub target_root: String,
    pub output_format: OutputAudioFormat,
    pub summary: PlanSummary,
    pub albums: Vec<AlbumPlan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumApplyResult {
    pub album_key: String,
    pub source_dir: String,
    pub target_dir: String,
    pub status: String,
    pub written_tracks: usize,
    pub duplicates: usize,
    pub failures: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyReport {
    pub job_id: String,
    pub total_albums: usize,
    pub completed_albums: usize,
    pub resumed_from_checkpoint: usize,
    pub total_tracks: usize,
    pub written_tracks: usize,
    pub duplicates: usize,
    pub failures: usize,
    pub albums: Vec<AlbumApplyResult>,
}
