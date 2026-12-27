export type ProviderKind =
  | "touhou_db"
  | "voca_db"
  | "utaite_db"
  | "vgmdb"
  | "bangumi"
  | "music_brainz";

export type OutputAudioFormat = "flac" | "wav" | "copy";

export type ActiveTab = "archive" | "catalog" | "aliases" | "settings";
export type ViewMode = "table" | "grid";
export type CatalogSort = "" | "release_desc" | "release_asc";

export interface CreditFilters {
  circle: string;
  artist: string;
}

export interface StreamingQuery {
  album: string;
  title?: string;
  artist?: string | null;
  circle?: string | null;
}

export type StreamingResult =
  | {
      platform: string;
      status: "matched";
      title: string;
      artist: string;
      album: string;
      url: string;
    }
  | { platform: string; status: "failed" | "not_found" };

export interface OriginalTrackLineage {
  title: string;
  artist?: string;
  source_work?: string;
  source_url?: string;
  relation_type?: string;
}

export interface TrackMetadata {
  disc_number: number;
  track_number: number;
  title: string;
  artist?: string;
  duration_seconds?: number;
  original?: OriginalTrackLineage;
}

export interface AlbumMetadata {
  provider: ProviderKind;
  source_id: string;
  source_url?: string;
  title: string;
  circle?: string;
  circle_aliases?: string[];
  album_artist?: string;
  catalog_number?: string;
  event_name?: string;
  release_date?: string;
  cover_url?: string;
  tracks: TrackMetadata[];
  confidence: number;
}

export interface FolderHint {
  raw_folder_name: string;
  recovered_folder_name: string;
  mojibake_repaired: boolean;
  event_name?: string;
  release_date?: string;
  circle?: string;
  catalog_number?: string;
  album_title: string;
}

export type TrackAction =
  | {
      mode: "split_from_cue";
      start_sec: number;
      end_sec?: number;
      pregap_sec?: number;
    }
  | {
      mode: "transcode_or_copy";
    };

export interface TrackTags {
  title: string;
  artist?: string;
  album: string;
  album_artist?: string;
  circle?: string;
  catalog_number?: string;
  event?: string;
  date?: string;
  disc_number: number;
  track_number: number;
  total_tracks: number;
  original_title?: string;
  original_artist?: string;
  original_work?: string;
  original_url?: string;
  metadata_source?: string;
  metadata_url?: string;
}

export type CoverAction =
  | { kind: "copy_local"; source_path: string; target_path: string }
  | { kind: "download_remote"; url: string; target_path: string }
  | { kind: "none" };

export interface PlannedTrack {
  disc_number: number;
  track_number: number;
  source_file: string;
  source_sha256: string;
  action: TrackAction;
  output_file: string;
  output_format: OutputAudioFormat;
  tags: TrackTags;
}

export interface AlbumPlan {
  album_key: string;
  source_dir: string;
  target_dir: string;
  cue_source_path?: string;
  cue_detected_encoding?: string;
  target_cue_path: string;
  folder_hint: FolderHint;
  matched_metadata?: AlbumMetadata;
  cover_action: CoverAction;
  tracks: PlannedTrack[];
  warnings?: string[];
}

export interface PlanSummary {
  total_albums: number;
  total_tracks: number;
  cue_split_tracks: number;
  mojibake_repaired_items: number;
  metadata_matched_albums: number;
  original_lineage_tracks: number;
}

export interface ArchivePlan {
  schema_version: string;
  job_id: string;
  source_root: string;
  target_root: string;
  output_format: OutputAudioFormat;
  summary: PlanSummary;
  albums: AlbumPlan[];
}

export interface AlbumApplyResult {
  album_key: string;
  source_dir: string;
  target_dir: string;
  status: string;
  written_tracks: number;
  duplicates: number;
  failures: number;
  errors?: string[];
}

export interface ApplyReport {
  job_id: string;
  total_albums: number;
  completed_albums: number;
  resumed_from_checkpoint: number;
  total_tracks: number;
  written_tracks: number;
  duplicates: number;
  failures: number;
  albums: AlbumApplyResult[];
}

export interface CacheStats {
  http_entries: number;
  circle_aliases: number;
  checkpoints: number;
}

export interface CatalogSummary {
  total_albums: number;
  total_tracks: number;
  total_original_songs: number;
  total_circle_aliases: number;
  circle_non_empty_pct: number;
  catalog_no_non_empty_pct: number;
  release_date_non_empty_pct: number;
  cover_non_empty_pct: number;
  avg_tracks_per_album: number;
  tracks_with_lineage: number;
  lineage_pct: number;
}

export interface SyncCursorRecord {
  task_key: string;
  provider: string;
  entity_kind: string;
  next_offset: number;
  total_count: number | null;
  inserted_items: number;
  duplicate_items: number;
  failed_pages: number;
  status: string;
  speed_per_sec: number;
  eta_seconds: number | null;
  last_error: string | null;
  started_at: number;
  updated_at: number;
}

export interface CircleAliasEntry {
  alias_norm: string;
  alias_raw: string;
  canonical_name: string;
  source_provider: string;
}

export interface CheckpointRecord {
  job_id: string;
  album_key: string;
  source_dir: string;
  status: string;
  target_dir: string | null;
  tracks_written: number;
  tracks_duplicate: number;
  error_msg: string | null;
}

export interface UiStatePayload {
  source_root: string;
  target_root: string;
  output_format?: OutputAudioFormat;
  providers?: ProviderKind[];
  offline?: boolean;
  sync_running?: boolean;
  plan: ArchivePlan | null;
  last_report: ApplyReport | null;
  archived_track_count: number;
  track_exists: Record<string, boolean>;
  cover_exists: Record<string, boolean>;
  cache_stats: CacheStats;
  catalog_summary: CatalogSummary;
  sync_cursors: SyncCursorRecord[];
  circle_aliases: CircleAliasEntry[];
  checkpoints: CheckpointRecord[];
}

/** The best match and the number of distinct tracks matching the query. */
export interface CatalogSearchMatch {
  field:
    | "title"
    | "catalog_number"
    | "circle"
    | "album_artist"
    | "event"
    | "track"
    | "artist"
    | "original_title"
    | "original_artist"
    | "original_work";
  value: string;
  approximate?: boolean;
  track?: Pick<CatalogTrackRow, "disc_number" | "track_number" | "title">;
  track_count: number;
}

/** A source's ordered credit, which may have no linked artist profile. */
export interface CatalogCredit {
  readonly name: string;
  readonly role: string;
  readonly artist_id?: string | null;
  readonly raw_role?: string | null;
}

/** A single representative role for each contributor in both releases. */
export interface RelatedAlbum {
  readonly album: CatalogAlbumRow;
  readonly shared: readonly {
    readonly artist_id: string;
    readonly role: string;
    readonly name: string;
  }[];
}

export interface CatalogAlbumRow {
  provider: string;
  album_id: string;
  title: string;
  circle: string | null;
  album_artist: string | null;
  catalog_number: string | null;
  event_name: string | null;
  release_date: string | null;
  cover_url: string | null;
  track_count: number;
  source_url: string | null;
  search_match?: CatalogSearchMatch;
  label?: string | null;
  publisher?: string | null;
  disc_count?: number | null;
  duration_seconds?: number | null;
  duration_raw?: string | null;
  credits?: readonly CatalogCredit[];
}

export interface CatalogTrackRow {
  disc_number: number;
  track_number: number;
  title: string;
  artist: string | null;
  duration_seconds: number | null;
  original_title: string | null;
  original_artist: string | null;
  original_work: string | null;
  original_url: string | null;
  credits?: readonly CatalogCredit[];
}

export interface PagedResponse<T> {
  total: number;
  limit: number;
  offset: number;
  items: T[];
}

/** Profile and works are scoped to a single provider and artist ID. */
export interface ArtistPage extends PagedResponse<CatalogAlbumRow> {
  artist: {
    provider: string;
    artist_id: string;
    name: string;
    artist_type?: string | null;
    image_url?: string | null;
    source_url?: string | null;
    description?: string | null;
    description_url?: string | null;
    description_language?: string | null;
    description_fetched_at?: number | null;
    disambiguation?: string | null;
  };
  roles: { role: string; album_count: number }[];
}

/** One source and credit role per release timeline. */
export interface TimelineSource {
  readonly provider: string;
  readonly name: string;
  readonly artistId?: string;
  readonly role: "circle" | "vocalist" | "artist";
}

export type CatalogSelection =
  | { kind: "catalog"; album: CatalogAlbumRow; origin?: HTMLElement }
  | { kind: "timeline"; source: TimelineSource };

export type DrawerSelection =
  | { kind: "track"; albumIdx: number; trackIdx: number }
  | CatalogSelection
  | null;
