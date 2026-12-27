pub mod artist;
mod metadata;
pub mod related;
mod search;

use metadata::load_album_credits;
pub(crate) use metadata::write::save_progress;
use metadata::write::{apply_album, apply_song, save_artist, WriteMode};
pub(crate) use metadata::{AlbumDetails, AlbumPatch, ArtistProfile, CreditInput, TrackDetails};
pub use metadata::{CatalogCredit, ReplayReport};

use crate::models::{AlbumMetadata, OriginalTrackLineage, ProviderKind, TrackMetadata};
use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
pub use search::{CatalogSearchMatch, MatchedTrack, SearchField};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheStats {
    pub http_entries: u64,
    pub circle_aliases: u64,
    pub checkpoints: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CircleAliasEntry {
    pub alias_norm: String,
    pub alias_raw: String,
    pub canonical_name: String,
    pub source_provider: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckpointRecord {
    pub job_id: String,
    pub album_key: String,
    pub source_dir: String,
    pub status: String,
    pub target_dir: Option<String>,
    pub tracks_written: usize,
    pub tracks_duplicate: usize,
    pub error_msg: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncCursorRecord {
    pub task_key: String,
    pub provider: String,
    pub entity_kind: String,
    pub next_offset: u64,
    pub total_count: Option<u64>,
    pub inserted_items: u64,
    pub duplicate_items: u64,
    pub failed_pages: u64,
    pub status: String,
    pub speed_per_sec: f64,
    pub eta_seconds: Option<u64>,
    pub last_error: Option<String>,
    pub started_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogSummary {
    pub total_albums: u64,
    pub total_tracks: u64,
    pub total_original_songs: u64,
    pub total_circle_aliases: u64,
    pub circle_non_empty_pct: f64,
    pub catalog_no_non_empty_pct: f64,
    pub release_date_non_empty_pct: f64,
    pub cover_non_empty_pct: f64,
    pub avg_tracks_per_album: f64,
    pub tracks_with_lineage: u64,
    pub lineage_pct: f64,
}

/// Album search criteria. Blank values leave a field unrestricted.
#[derive(Debug, Clone, Copy, Default)]
pub struct CatalogAlbumFilters<'a> {
    /// Exact source identifier, such as `vocadb`.
    pub provider: Option<&'a str>,
    /// Space-separated terms across album metadata and a single track.
    pub keyword: Option<&'a str>,
    /// Text in the circle name.
    pub circle: Option<&'a str>,
    /// Text in the album artist or a track artist.
    pub artist: Option<&'a str>,
}

/// Release dates are optional. The default keeps the endpoint's own order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum AlbumSort {
    #[default]
    Default,
    ReleaseAsc,
    ReleaseDesc,
}

impl AlbumSort {
    // Only these fixed clauses can reach ORDER BY. Both queries alias
    // catalog_albums as a and end with its unique provider/album key.
    fn order_by(self) -> &'static str {
        match self {
            Self::Default => "a.updated_at DESC, a.album_id DESC, a.provider",
            Self::ReleaseAsc => {
                "a.release_key ASC NULLS LAST, a.updated_at DESC, a.album_id DESC, a.provider"
            }
            Self::ReleaseDesc => {
                "a.release_key DESC NULLS LAST, a.updated_at DESC, a.album_id DESC, a.provider"
            }
        }
    }
}

/// Apply the requested order to the entire result before taking a page.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AlbumPageRequest {
    pub sort: AlbumSort,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogAlbumRow {
    pub provider: String,
    pub album_id: String,
    pub title: String,
    pub circle: Option<String>,
    pub album_artist: Option<String>,
    pub catalog_number: Option<String>,
    pub event_name: Option<String>,
    pub release_date: Option<String>,
    pub cover_url: Option<String>,
    pub track_count: u32,
    pub source_url: Option<String>,
    pub title_cn: Option<String>,
    pub title_en: Option<String>,
    pub description: Option<String>,
    pub album_type: Option<String>,
    pub disc_count: Option<u32>,
    pub duration_seconds: Option<u32>,
    pub duration_raw: Option<String>,
    pub label: Option<String>,
    pub publisher: Option<String>,
    #[serde(default)]
    pub credits: Vec<CatalogCredit>,
    /// Best match, omitted for unfiltered browsing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub search_match: Option<CatalogSearchMatch>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogTrackRow {
    pub disc_number: u32,
    pub track_number: u32,
    pub title: String,
    pub artist: Option<String>,
    pub duration_seconds: Option<u32>,
    pub original_title: Option<String>,
    pub original_artist: Option<String>,
    pub original_work: Option<String>,
    pub original_url: Option<String>,
    pub title_cn: Option<String>,
    pub title_en: Option<String>,
    pub track_type: Option<String>,
    pub description: Option<String>,
    pub source_track_id: Option<String>,
    pub duration_source: Option<String>,
    pub source_url: Option<String>,
    pub song_id: Option<String>,
    pub original_song_id: Option<String>,
    #[serde(default)]
    pub has_lyrics: bool,
    #[serde(default)]
    pub credits: Vec<CatalogCredit>,
}

#[derive(Debug, Clone)]
pub struct CatalogSongInput {
    pub provider: String,
    pub song_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub song_type: Option<String>,
    pub original_song_id: Option<String>,
    pub source_work: Option<String>,
    pub length_seconds: Option<u32>,
    pub publish_date: Option<String>,
    pub source_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CatalogTrackInput {
    pub disc_number: u32,
    pub track_number: u32,
    pub title: String,
    pub artist: Option<String>,
    pub duration_seconds: Option<u32>,
    pub song_id: Option<String>,
    pub original_song_id: Option<String>,
    pub original_title: Option<String>,
    pub original_artist: Option<String>,
    pub original_work: Option<String>,
    pub original_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CatalogAlbumInput {
    pub provider: String,
    pub album_id: String,
    pub title: String,
    pub circle: Option<String>,
    pub circle_aliases: Vec<String>,
    pub album_artist: Option<String>,
    pub catalog_number: Option<String>,
    pub event_name: Option<String>,
    pub release_date: Option<String>,
    pub cover_url: Option<String>,
    pub source_url: Option<String>,
    pub tracks: Vec<CatalogTrackInput>,
}

pub struct MetadataCache {
    pub(crate) conn: Connection,
}

impl MetadataCache {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create cache dir {}", parent.display()))?;
            }
        }
        let conn = Connection::open(path)
            .with_context(|| format!("failed to open SQLite cache {}", path.display()))?;
        conn.busy_timeout(Duration::from_millis(8000))?;
        let cache = Self { conn };
        cache.init_schema()?;
        Ok(cache)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let cache = Self { conn };
        cache.init_schema()?;
        Ok(cache)
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            "
            PRAGMA foreign_keys = ON;
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;

            CREATE TABLE IF NOT EXISTS http_cache (
                cache_key TEXT PRIMARY KEY,
                provider TEXT NOT NULL,
                url TEXT NOT NULL,
                status_code INTEGER NOT NULL,
                response_json TEXT NOT NULL,
                fetched_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS circle_aliases (
                alias_norm TEXT PRIMARY KEY,
                alias_raw TEXT NOT NULL,
                canonical_name TEXT NOT NULL,
                source_provider TEXT NOT NULL,
                source_id TEXT,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS checkpoints (
                job_id TEXT NOT NULL,
                album_key TEXT NOT NULL,
                source_dir TEXT NOT NULL,
                status TEXT NOT NULL,
                target_dir TEXT,
                tracks_written INTEGER NOT NULL DEFAULT 0,
                tracks_duplicate INTEGER NOT NULL DEFAULT 0,
                error_msg TEXT,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (job_id, album_key)
            );

            CREATE TABLE IF NOT EXISTS catalog_songs (
                provider TEXT NOT NULL,
                song_id TEXT NOT NULL,
                title TEXT NOT NULL,
                artist TEXT,
                song_type TEXT,
                original_song_id TEXT,
                source_work TEXT,
                length_seconds INTEGER,
                publish_date TEXT,
                source_url TEXT,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (provider, song_id)
            );

            CREATE TABLE IF NOT EXISTS catalog_albums (
                provider TEXT NOT NULL,
                album_id TEXT NOT NULL,
                title TEXT NOT NULL,
                circle TEXT,
                album_artist TEXT,
                catalog_number TEXT,
                event_name TEXT,
                release_date TEXT,
                cover_url TEXT,
                track_count INTEGER NOT NULL DEFAULT 0,
                source_url TEXT,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (provider, album_id)
            );

            CREATE INDEX IF NOT EXISTS idx_catalog_albums_catno
                ON catalog_albums(catalog_number);
            CREATE INDEX IF NOT EXISTS idx_catalog_albums_title
                ON catalog_albums(title);
            CREATE INDEX IF NOT EXISTS idx_catalog_albums_provider_updated
                ON catalog_albums(provider, updated_at DESC);

            CREATE TABLE IF NOT EXISTS catalog_tracks (
                provider TEXT NOT NULL,
                album_id TEXT NOT NULL,
                disc_number INTEGER NOT NULL,
                track_number INTEGER NOT NULL,
                title TEXT NOT NULL,
                artist TEXT,
                duration_seconds INTEGER,
                song_id TEXT,
                original_song_id TEXT,
                original_title TEXT,
                original_artist TEXT,
                original_work TEXT,
                original_url TEXT,
                PRIMARY KEY (provider, album_id, disc_number, track_number)
            );

            CREATE INDEX IF NOT EXISTS idx_catalog_tracks_orig_id
                ON catalog_tracks(provider, original_song_id);

            CREATE TABLE IF NOT EXISTS sync_cursors (
                task_key TEXT PRIMARY KEY,
                provider TEXT NOT NULL,
                entity_kind TEXT NOT NULL,
                next_offset INTEGER NOT NULL DEFAULT 0,
                total_count INTEGER,
                inserted_items INTEGER NOT NULL DEFAULT 0,
                duplicate_items INTEGER NOT NULL DEFAULT 0,
                failed_pages INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL,
                speed_per_sec REAL NOT NULL DEFAULT 0.0,
                eta_seconds INTEGER,
                last_error TEXT,
                started_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS sync_watermarks (
                watermark_key TEXT PRIMARY KEY,
                watermark_value TEXT NOT NULL,
                updated_at INTEGER NOT NULL
            );
            ",
        )?;
        metadata::migrate(&self.conn)
    }

    pub fn get_http_json(&self, cache_key: &str) -> Result<Option<String>> {
        let now = unix_now();
        let row: Option<String> = self
            .conn
            .query_row(
                "SELECT response_json FROM http_cache WHERE cache_key = ?1 AND expires_at > ?2",
                params![cache_key, now],
                |r| r.get(0),
            )
            .optional()?;
        Ok(row)
    }

    pub fn put_http_json(
        &self,
        cache_key: &str,
        provider: &str,
        url: &str,
        status_code: u16,
        response_json: &str,
        ttl_seconds: i64,
    ) -> Result<()> {
        let now = unix_now();
        let expires_at = now + ttl_seconds.max(60);
        self.conn.execute(
            "INSERT INTO http_cache (
                cache_key, provider, url, status_code, response_json, fetched_at, expires_at
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(cache_key) DO UPDATE SET
               status_code = excluded.status_code,
               response_json = excluded.response_json,
               fetched_at = excluded.fetched_at,
               expires_at = excluded.expires_at",
            params![
                cache_key,
                provider,
                url,
                status_code as i64,
                response_json,
                now,
                expires_at,
            ],
        )?;
        Ok(())
    }

    pub fn clear_expired_http(&self) -> Result<usize> {
        let now = unix_now();
        let deleted = self.conn.execute(
            "DELETE FROM http_cache WHERE expires_at <= ?1",
            params![now],
        )?;
        Ok(deleted)
    }

    /// Register a circle's canonical name along with romaji / kana / variant kanji aliases.
    /// Existing user-pinned ("manual") aliases are never overwritten by automatic API imports.
    pub fn register_circle_aliases(
        &self,
        canonical_name: &str,
        aliases: &[String],
        provider: &str,
        source_id: Option<&str>,
    ) -> Result<()> {
        let canonical_trimmed = canonical_name.trim();
        if canonical_trimmed.is_empty() {
            return Ok(());
        }
        let now = unix_now();
        let mut all_names: Vec<&str> = Vec::with_capacity(aliases.len() + 1);
        all_names.push(canonical_trimmed);
        for a in aliases {
            let t = a.trim();
            if !t.is_empty() {
                all_names.push(t);
            }
        }

        for raw in all_names {
            let norm = normalize_circle_key(raw);
            if norm.is_empty() {
                continue;
            }
            self.conn.execute(
                "INSERT INTO circle_aliases (
                    alias_norm, alias_raw, canonical_name, source_provider, source_id, updated_at
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(alias_norm) DO UPDATE SET
                   alias_raw = excluded.alias_raw,
                   canonical_name = excluded.canonical_name,
                   source_provider = excluded.source_provider,
                   source_id = excluded.source_id,
                   updated_at = excluded.updated_at
                 WHERE circle_aliases.source_provider != 'manual'
                    OR excluded.source_provider = 'manual'",
                params![norm, raw, canonical_trimmed, provider, source_id, now],
            )?;
        }
        Ok(())
    }

    /// Resolve a circle name (romaji, katakana, or kanji variant) to its canonical name.
    pub fn resolve_canonical_circle(&self, raw_circle: &str) -> Result<Option<String>> {
        let norm = normalize_circle_key(raw_circle);
        if norm.is_empty() {
            return Ok(None);
        }
        let found: Option<String> = self
            .conn
            .query_row(
                "SELECT canonical_name FROM circle_aliases WHERE alias_norm = ?1",
                params![norm],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found)
    }

    pub fn get_checkpoint(
        &self,
        job_id: &str,
        album_key: &str,
    ) -> Result<Option<CheckpointRecord>> {
        let rec = self
            .conn
            .query_row(
                "SELECT job_id, album_key, source_dir, status, target_dir,
                        tracks_written, tracks_duplicate, error_msg
                 FROM checkpoints
                 WHERE job_id = ?1 AND album_key = ?2",
                params![job_id, album_key],
                |r| {
                    Ok(CheckpointRecord {
                        job_id: r.get(0)?,
                        album_key: r.get(1)?,
                        source_dir: r.get(2)?,
                        status: r.get(3)?,
                        target_dir: r.get(4)?,
                        tracks_written: r.get::<_, i64>(5)? as usize,
                        tracks_duplicate: r.get::<_, i64>(6)? as usize,
                        error_msg: r.get(7)?,
                    })
                },
            )
            .optional()?;
        Ok(rec)
    }

    pub fn upsert_checkpoint(&self, rec: &CheckpointRecord) -> Result<()> {
        let now = unix_now();
        self.conn.execute(
            "INSERT INTO checkpoints (
                job_id, album_key, source_dir, status, target_dir,
                tracks_written, tracks_duplicate, error_msg, updated_at
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(job_id, album_key) DO UPDATE SET
               status = excluded.status,
               target_dir = excluded.target_dir,
               tracks_written = excluded.tracks_written,
               tracks_duplicate = excluded.tracks_duplicate,
               error_msg = excluded.error_msg,
               updated_at = excluded.updated_at",
            params![
                rec.job_id,
                rec.album_key,
                rec.source_dir,
                rec.status,
                rec.target_dir,
                rec.tracks_written as i64,
                rec.tracks_duplicate as i64,
                rec.error_msg,
                now
            ],
        )?;
        Ok(())
    }

    pub fn stats(&self) -> Result<CacheStats> {
        let http_entries: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM http_cache", [], |r| r.get(0))?;
        let circle_aliases: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM circle_aliases", [], |r| r.get(0))?;
        let checkpoints: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM checkpoints", [], |r| r.get(0))?;
        Ok(CacheStats {
            http_entries: http_entries as u64,
            circle_aliases: circle_aliases as u64,
            checkpoints: checkpoints as u64,
        })
    }

    pub fn list_circle_aliases(&self) -> Result<Vec<CircleAliasEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT alias_norm, alias_raw, canonical_name, source_provider
             FROM circle_aliases
             ORDER BY updated_at DESC, canonical_name ASC
             LIMIT 300",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(CircleAliasEntry {
                alias_norm: r.get(0)?,
                alias_raw: r.get(1)?,
                canonical_name: r.get(2)?,
                source_provider: r.get(3)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn query_circle_aliases(
        &self,
        provider: Option<&str>,
        keyword: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<(u64, Vec<CircleAliasEntry>)> {
        let p_filter = provider
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("");
        let kw = keyword
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("");
        let like_pat = format!("%{kw}%");
        let norm_kw = normalize_circle_key(kw);
        let norm_pat = format!("%{norm_kw}%");

        let total: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM circle_aliases
             WHERE (?1 = '' OR source_provider = ?1)
               AND (
                   ?2 = ''
                   OR canonical_name LIKE ?3
                   OR alias_raw LIKE ?3
                   OR (?4 != '' AND alias_norm LIKE ?5)
               )",
            params![p_filter, kw, like_pat, norm_kw, norm_pat],
            |r| r.get(0),
        )?;

        let mut stmt = self.conn.prepare(
            "SELECT alias_norm, alias_raw, canonical_name, source_provider
             FROM circle_aliases
             WHERE (?1 = '' OR source_provider = ?1)
               AND (
                   ?2 = ''
                   OR canonical_name LIKE ?3
                   OR alias_raw LIKE ?3
                   OR (?4 != '' AND alias_norm LIKE ?5)
               )
             ORDER BY
               CASE WHEN source_provider = 'manual' THEN 0 ELSE 1 END ASC,
               updated_at DESC,
               canonical_name ASC
             LIMIT ?6 OFFSET ?7",
        )?;
        let rows = stmt.query_map(
            params![
                p_filter,
                kw,
                like_pat,
                norm_kw,
                norm_pat,
                limit.min(300) as i64,
                offset as i64,
            ],
            |r| {
                Ok(CircleAliasEntry {
                    alias_norm: r.get(0)?,
                    alias_raw: r.get(1)?,
                    canonical_name: r.get(2)?,
                    source_provider: r.get(3)?,
                })
            },
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok((total as u64, out))
    }

    pub fn list_checkpoints(&self) -> Result<Vec<CheckpointRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT job_id, album_key, source_dir, status, target_dir,
                    tracks_written, tracks_duplicate, error_msg
             FROM checkpoints
             ORDER BY updated_at DESC
             LIMIT 200",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(CheckpointRecord {
                job_id: r.get(0)?,
                album_key: r.get(1)?,
                source_dir: r.get(2)?,
                status: r.get(3)?,
                target_dir: r.get(4)?,
                tracks_written: r.get::<_, i64>(5)? as usize,
                tracks_duplicate: r.get::<_, i64>(6)? as usize,
                error_msg: r.get(7)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_sync_cursor(&self, task_key: &str) -> Result<Option<SyncCursorRecord>> {
        let rec = self
            .conn
            .query_row(
                "SELECT task_key, provider, entity_kind, next_offset, total_count,
                        inserted_items, duplicate_items, failed_pages, status,
                        speed_per_sec, eta_seconds, last_error, started_at, updated_at
                 FROM sync_cursors
                 WHERE task_key = ?1",
                params![task_key],
                map_cursor_row,
            )
            .optional()?;
        Ok(rec)
    }

    pub fn list_sync_cursors(&self) -> Result<Vec<SyncCursorRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT task_key, provider, entity_kind, next_offset, total_count,
                    inserted_items, duplicate_items, failed_pages, status,
                    speed_per_sec, eta_seconds, last_error, started_at, updated_at
             FROM sync_cursors
             ORDER BY task_key ASC",
        )?;
        let rows = stmt.query_map([], map_cursor_row)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn upsert_sync_cursor(&self, rec: &SyncCursorRecord) -> Result<()> {
        let now = unix_now();
        self.conn.execute(
            "INSERT INTO sync_cursors (
                task_key, provider, entity_kind, next_offset, total_count,
                inserted_items, duplicate_items, failed_pages, status,
                speed_per_sec, eta_seconds, last_error, started_at, updated_at
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(task_key) DO UPDATE SET
               next_offset = excluded.next_offset,
               total_count = COALESCE(excluded.total_count, sync_cursors.total_count),
               inserted_items = excluded.inserted_items,
               duplicate_items = excluded.duplicate_items,
               failed_pages = excluded.failed_pages,
               status = excluded.status,
               speed_per_sec = excluded.speed_per_sec,
               eta_seconds = excluded.eta_seconds,
               last_error = excluded.last_error,
               updated_at = excluded.updated_at",
            params![
                rec.task_key,
                rec.provider,
                rec.entity_kind,
                rec.next_offset as i64,
                rec.total_count.map(|v| v as i64),
                rec.inserted_items as i64,
                rec.duplicate_items as i64,
                rec.failed_pages as i64,
                rec.status,
                rec.speed_per_sec,
                rec.eta_seconds.map(|v| v as i64),
                rec.last_error,
                rec.started_at,
                now,
            ],
        )?;
        Ok(())
    }

    /// Atomically persist a page of circle aliases and advance the sync cursor.
    pub fn commit_aliases_page(
        &self,
        cursor: &mut SyncCursorRecord,
        items: &[(String, Vec<String>, Option<String>)],
        next_offset: u64,
    ) -> Result<()> {
        self.commit_artist_profiles_page(cursor, &[], items, next_offset)
    }

    pub(crate) fn commit_artist_profiles_page(
        &self,
        cursor: &mut SyncCursorRecord,
        artists: &[ArtistProfile],
        items: &[(String, Vec<String>, Option<String>)],
        next_offset: u64,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let now = unix_now();
        let ids: Vec<_> = artists.iter().map(|a| &a.artist_id).collect();
        let mut inserted: u64 = tx.query_row(
            "SELECT count(DISTINCT k.value) FROM json_each(?1) AS k
             WHERE NOT EXISTS (
                 SELECT 1 FROM catalog_artists WHERE provider=?2 AND artist_id=k.value
             )",
            params![serde_json::to_string(&ids)?, cursor.provider],
            |row| row.get(0),
        )?;
        let mut dups = u64::try_from(artists.len())? - inserted;
        for artist in artists {
            save_artist(&tx, &cursor.provider, artist)?;
        }

        for (canonical, aliases, source_id) in items {
            let canon = canonical.trim();
            if canon.is_empty() {
                continue;
            }
            if artists.is_empty() {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM circle_aliases WHERE alias_norm=?1)",
                    params![normalize_circle_key(canon)],
                    |row| row.get(0),
                )?;
                inserted += u64::from(!exists);
                dups += u64::from(exists);
            }

            let mut all_raw: Vec<&str> = Vec::with_capacity(aliases.len() + 1);
            all_raw.push(canon);
            for a in aliases {
                let t = a.trim();
                if !t.is_empty() {
                    all_raw.push(t);
                }
            }
            for raw in all_raw {
                let norm = normalize_circle_key(raw);
                if norm.is_empty() {
                    continue;
                }
                tx.execute(
                    "INSERT INTO circle_aliases (
                        alias_norm, alias_raw, canonical_name, source_provider,
                        source_id, updated_at
                     )
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(alias_norm) DO UPDATE SET
                       alias_raw = excluded.alias_raw,
                       canonical_name = excluded.canonical_name,
                       source_provider = excluded.source_provider,
                       source_id = excluded.source_id,
                       updated_at = excluded.updated_at
                     WHERE circle_aliases.source_provider != 'manual'",
                    params![norm, raw, canon, cursor.provider, source_id, now],
                )?;
            }
        }

        cursor.inserted_items += inserted;
        cursor.duplicate_items += dups;
        cursor.next_offset = next_offset;
        cursor.updated_at = now;
        write_cursor_in_tx(&tx, cursor)?;
        tx.commit()?;
        Ok(())
    }

    /// Atomically persist a page of catalog songs and advance the sync cursor.
    pub fn commit_songs_page(
        &self,
        cursor: &mut SyncCursorRecord,
        songs: &[CatalogSongInput],
        next_offset: u64,
    ) -> Result<()> {
        self.write_songs_page(cursor, songs.iter().map(|entry| (entry, None)), next_offset)
    }

    pub(crate) fn commit_detailed_songs_page(
        &self,
        cursor: &mut SyncCursorRecord,
        songs: &[(CatalogSongInput, TrackDetails)],
        next_offset: u64,
    ) -> Result<()> {
        self.write_songs_page(
            cursor,
            songs.iter().map(|(entry, details)| (entry, Some(details))),
            next_offset,
        )
    }

    fn write_songs_page<'a>(
        &self,
        cursor: &mut SyncCursorRecord,
        songs: impl Iterator<Item = (&'a CatalogSongInput, Option<&'a TrackDetails>)>,
        next_offset: u64,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let now = unix_now();
        let mut inserted = 0u64;
        let mut dups = 0u64;

        for (s, details) in songs {
            let exists: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM catalog_songs WHERE provider = ?1 AND song_id = ?2",
                    params![s.provider, s.song_id],
                    |r| r.get(0),
                )
                .optional()?;
            if exists.is_some() {
                dups += 1;
            } else {
                inserted += 1;
            }
            tx.execute(
                "INSERT INTO catalog_songs (
                    provider, song_id, title, artist, song_type, original_song_id,
                    source_work, length_seconds, publish_date, source_url, updated_at
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(provider, song_id) DO UPDATE SET
                   title = excluded.title,
                   artist = COALESCE(excluded.artist, catalog_songs.artist),
                   song_type = COALESCE(excluded.song_type, catalog_songs.song_type),
                   original_song_id = COALESCE(
                       excluded.original_song_id, catalog_songs.original_song_id
                   ),
                   source_work = COALESCE(excluded.source_work, catalog_songs.source_work),
                   length_seconds = COALESCE(
                       excluded.length_seconds, catalog_songs.length_seconds
                   ),
                   publish_date = COALESCE(excluded.publish_date, catalog_songs.publish_date),
                   source_url = COALESCE(excluded.source_url, catalog_songs.source_url),
                   updated_at = excluded.updated_at",
                params![
                    s.provider,
                    s.song_id,
                    s.title,
                    s.artist,
                    s.song_type,
                    s.original_song_id,
                    s.source_work,
                    s.length_seconds.map(i64::from),
                    s.publish_date,
                    s.source_url,
                    now,
                ],
            )?;
            if let Some(details) = details {
                apply_song(&tx, &s.provider, details, WriteMode::Sync)?;
            }
        }

        cursor.inserted_items += inserted;
        cursor.duplicate_items += dups;
        cursor.next_offset = next_offset;
        cursor.updated_at = now;
        write_cursor_in_tx(&tx, cursor)?;
        tx.commit()?;
        Ok(())
    }

    /// Atomically persist a batch of catalog albums + tracks (auto-joining original songs
    /// already present in `catalog_songs`) and advance the sync cursor.
    pub fn commit_albums_page(
        &self,
        cursor: &mut SyncCursorRecord,
        albums: &[CatalogAlbumInput],
        next_offset: u64,
    ) -> Result<()> {
        self.write_albums_page(
            cursor,
            albums.iter().map(|entry| (entry, None)),
            next_offset,
        )
    }

    pub(crate) fn commit_detailed_albums_page(
        &self,
        cursor: &mut SyncCursorRecord,
        albums: &[(CatalogAlbumInput, AlbumDetails)],
        next_offset: u64,
    ) -> Result<()> {
        self.write_albums_page(
            cursor,
            albums.iter().map(|(entry, details)| (entry, Some(details))),
            next_offset,
        )
    }

    fn write_albums_page<'a>(
        &self,
        cursor: &mut SyncCursorRecord,
        albums: impl Iterator<Item = (&'a CatalogAlbumInput, Option<&'a AlbumDetails>)>,
        next_offset: u64,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let now = unix_now();
        let mut inserted = 0u64;
        let mut dups = 0u64;

        for (alb, details) in albums {
            let exists: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM catalog_albums WHERE provider = ?1 AND album_id = ?2",
                    params![alb.provider, alb.album_id],
                    |r| r.get(0),
                )
                .optional()?;
            if exists.is_some() {
                dups += 1;
            } else {
                inserted += 1;
            }

            if let Some(canon) = alb
                .circle
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let mut all_names: Vec<&str> = Vec::with_capacity(alb.circle_aliases.len() + 1);
                all_names.push(canon);
                for a in &alb.circle_aliases {
                    let t = a.trim();
                    if !t.is_empty() {
                        all_names.push(t);
                    }
                }
                for raw in all_names {
                    let norm = normalize_circle_key(raw);
                    if !norm.is_empty() {
                        tx.execute(
                            "INSERT INTO circle_aliases (
                                alias_norm, alias_raw, canonical_name,
                                source_provider, source_id, updated_at
                             )
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                             ON CONFLICT(alias_norm) DO UPDATE SET
                               canonical_name = excluded.canonical_name,
                               updated_at = excluded.updated_at
                             WHERE circle_aliases.source_provider != 'manual'",
                            params![norm, raw, canon, alb.provider, alb.album_id, now],
                        )?;
                    }
                }
            }

            let trk_count = i64::try_from(alb.tracks.len())?;
            tx.execute(
                "INSERT INTO catalog_albums (
                    provider, album_id, title, circle, album_artist, catalog_number,
                    event_name, release_date, cover_url, track_count, source_url, updated_at
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(provider, album_id) DO UPDATE SET
                   title = excluded.title,
                   circle = COALESCE(excluded.circle, catalog_albums.circle),
                   album_artist = COALESCE(excluded.album_artist, catalog_albums.album_artist),
                   catalog_number = COALESCE(
                       excluded.catalog_number, catalog_albums.catalog_number
                   ),
                   event_name = COALESCE(excluded.event_name, catalog_albums.event_name),
                   release_date = COALESCE(excluded.release_date, catalog_albums.release_date),
                   cover_url = COALESCE(excluded.cover_url, catalog_albums.cover_url),
                   track_count = CASE
                       WHEN excluded.track_count > 0 THEN excluded.track_count
                       ELSE catalog_albums.track_count
                   END,
                   source_url = COALESCE(excluded.source_url, catalog_albums.source_url),
                   updated_at = excluded.updated_at",
                params![
                    alb.provider,
                    alb.album_id,
                    alb.title,
                    alb.circle,
                    alb.album_artist,
                    alb.catalog_number,
                    alb.event_name,
                    alb.release_date,
                    alb.cover_url,
                    trk_count,
                    alb.source_url,
                    now,
                ],
            )?;

            for trk in &alb.tracks {
                let mut orig_title = trk.original_title.clone();
                let mut orig_artist = trk.original_artist.clone();
                let mut orig_work = trk.original_work.clone();
                let mut orig_url = trk.original_url.clone();

                if orig_title.is_none() {
                    if let Some(ref oid) = trk.original_song_id {
                        if let Some((t, a, w, u)) = tx
                            .query_row(
                                "SELECT title, artist, source_work, source_url
                                 FROM catalog_songs
                                 WHERE provider = ?1 AND song_id = ?2",
                                params![alb.provider, oid],
                                |r| {
                                    Ok((
                                        r.get::<_, String>(0)?,
                                        r.get::<_, Option<String>>(1)?,
                                        r.get::<_, Option<String>>(2)?,
                                        r.get::<_, Option<String>>(3)?,
                                    ))
                                },
                            )
                            .optional()?
                        {
                            orig_title = Some(t);
                            orig_artist = a;
                            orig_work = w;
                            orig_url = u;
                        }
                    }
                }

                // An omitted ID is a partial update. A different known
                // ID is a replacement and cannot inherit the old audio.
                tx.prepare_cached(
                    "INSERT INTO catalog_tracks (
                        provider, album_id, disc_number, track_number, title, artist,
                        duration_seconds, song_id, original_song_id,
                        original_title, original_artist, original_work, original_url
                     )
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                     ON CONFLICT(provider, album_id, disc_number, track_number) DO UPDATE SET
                       title = excluded.title,
                       song_id = COALESCE(excluded.song_id, catalog_tracks.song_id),
                       artist = COALESCE(excluded.artist,
                           IIF(excluded.song_id <> song_id, NULL, artist)),
                       duration_seconds = COALESCE(excluded.duration_seconds,
                           IIF(excluded.song_id <> song_id, NULL, duration_seconds)),
                       original_song_id = COALESCE(excluded.original_song_id,
                           IIF(excluded.song_id <> song_id, NULL, original_song_id)),
                       original_title = COALESCE(excluded.original_title,
                           IIF(excluded.song_id <> song_id, NULL, original_title)),
                       original_artist = COALESCE(excluded.original_artist,
                           IIF(excluded.song_id <> song_id, NULL, original_artist)),
                       original_work = COALESCE(excluded.original_work,
                           IIF(excluded.song_id <> song_id, NULL, original_work)),
                       original_url = COALESCE(excluded.original_url,
                           IIF(excluded.song_id <> song_id, NULL, original_url))",
                )?
                .execute(params![
                    alb.provider,
                    alb.album_id,
                    trk.disc_number,
                    trk.track_number,
                    trk.title,
                    trk.artist,
                    trk.duration_seconds.map(i64::from),
                    trk.song_id,
                    trk.original_song_id,
                    orig_title,
                    orig_artist,
                    orig_work,
                    orig_url,
                ])?;
            }
            if let Some(details) = details {
                apply_album(
                    &tx,
                    (&alb.provider, &alb.album_id),
                    &alb.title,
                    details,
                    WriteMode::Sync,
                )?;
            }
        }

        cursor.inserted_items += inserted;
        cursor.duplicate_items += dups;
        cursor.next_offset = next_offset;
        cursor.updated_at = now;
        write_cursor_in_tx(&tx, cursor)?;
        tx.commit()?;
        Ok(())
    }

    /// Persist a batch of tracks for existing Bangumi subjects and refresh `track_count`.
    pub fn commit_tracks_only_page(
        &self,
        cursor: &mut SyncCursorRecord,
        tracks: &[(String, CatalogTrackInput)],
        next_offset: u64,
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        let now = unix_now();
        let mut inserted = 0u64;
        let mut dups = 0u64;
        let mut touched_albums = std::collections::HashSet::new();

        for (album_id, trk) in tracks {
            let exists: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM catalog_tracks
                     WHERE provider = ?1 AND album_id = ?2
                       AND disc_number = ?3 AND track_number = ?4",
                    params![
                        cursor.provider,
                        album_id,
                        trk.disc_number as i64,
                        trk.track_number as i64
                    ],
                    |r| r.get(0),
                )
                .optional()?;
            if exists.is_some() {
                dups += 1;
            } else {
                inserted += 1;
            }
            tx.execute(
                "INSERT INTO catalog_tracks (
                    provider, album_id, disc_number, track_number, title,
                    artist, duration_seconds
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(provider, album_id, disc_number, track_number) DO UPDATE SET
                   title = excluded.title,
                   duration_seconds = COALESCE(
                       excluded.duration_seconds, catalog_tracks.duration_seconds
                   )",
                params![
                    cursor.provider,
                    album_id,
                    trk.disc_number as i64,
                    trk.track_number as i64,
                    trk.title,
                    trk.artist,
                    trk.duration_seconds.map(i64::from),
                ],
            )?;
            touched_albums.insert(album_id.as_str());
        }

        for aid in touched_albums {
            tx.execute(
                "UPDATE catalog_albums
                 SET track_count = (
                     SELECT COUNT(*) FROM catalog_tracks
                     WHERE provider = ?1 AND album_id = ?2
                 )
                 WHERE provider = ?1 AND album_id = ?2",
                params![cursor.provider, aid],
            )?;
        }

        cursor.inserted_items += inserted;
        cursor.duplicate_items += dups;
        cursor.next_offset = next_offset;
        cursor.updated_at = now;
        write_cursor_in_tx(&tx, cursor)?;
        tx.commit()?;
        Ok(())
    }

    pub fn has_catalog_album(&self, provider: &str, album_id: &str) -> Result<bool> {
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM catalog_albums WHERE provider = ?1 AND album_id = ?2",
                params![provider, album_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    pub fn has_catalog_song(&self, provider: &str, song_id: &str) -> Result<bool> {
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM catalog_songs WHERE provider = ?1 AND song_id = ?2",
                params![provider, song_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    pub fn has_circle_source_id(&self, provider: &str, source_id: &str) -> Result<bool> {
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM circle_aliases
                 WHERE source_provider = ?1 AND source_id = ?2
                 LIMIT 1",
                params![provider, source_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    pub fn get_watermark(&self, key: &str) -> Result<Option<String>> {
        let val: Option<String> = self
            .conn
            .query_row(
                "SELECT watermark_value FROM sync_watermarks WHERE watermark_key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(val)
    }

    pub fn set_watermark(&self, key: &str, value: &str) -> Result<()> {
        let now = unix_now();
        self.conn.execute(
            "INSERT INTO sync_watermarks (watermark_key, watermark_value, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(watermark_key) DO UPDATE SET
               watermark_value = excluded.watermark_value,
               updated_at = excluded.updated_at",
            params![key, value, now],
        )?;
        Ok(())
    }

    /// Upsert a single catalog song and backfill any referencing `catalog_tracks` rows.
    pub fn upsert_catalog_song_and_backfill(&self, s: &CatalogSongInput) -> Result<usize> {
        self.write_song_and_lineage(s, None)
    }

    pub(crate) fn upsert_detailed_song(
        &self,
        song: &CatalogSongInput,
        details: &TrackDetails,
    ) -> Result<usize> {
        self.write_song_and_lineage(song, Some(details))
    }

    fn write_song_and_lineage(
        &self,
        s: &CatalogSongInput,
        details: Option<&TrackDetails>,
    ) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let now = unix_now();
        tx.execute(
            "INSERT INTO catalog_songs (
                provider, song_id, title, artist, song_type, original_song_id,
                source_work, length_seconds, publish_date, source_url, updated_at
             )
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(provider, song_id) DO UPDATE SET
               title = excluded.title,
               artist = COALESCE(excluded.artist, catalog_songs.artist),
               song_type = COALESCE(excluded.song_type, catalog_songs.song_type),
               original_song_id = COALESCE(
                   excluded.original_song_id, catalog_songs.original_song_id
               ),
               source_work = COALESCE(excluded.source_work, catalog_songs.source_work),
               length_seconds = COALESCE(
                   excluded.length_seconds, catalog_songs.length_seconds
               ),
               publish_date = COALESCE(excluded.publish_date, catalog_songs.publish_date),
               source_url = COALESCE(excluded.source_url, catalog_songs.source_url),
               updated_at = excluded.updated_at",
            params![
                s.provider,
                s.song_id,
                s.title,
                s.artist,
                s.song_type,
                s.original_song_id,
                s.source_work,
                s.length_seconds.map(i64::from),
                s.publish_date,
                s.source_url,
                now,
            ],
        )?;
        let updated_tracks = tx.execute(
            "UPDATE catalog_tracks
             SET original_title = ?3,
                 original_artist = COALESCE(?4, original_artist),
                 original_work = COALESCE(?5, original_work),
                 original_url = COALESCE(?6, original_url)
             WHERE provider = ?1 AND original_song_id = ?2",
            params![
                s.provider,
                s.song_id,
                s.title,
                s.artist,
                s.source_work,
                s.source_url,
            ],
        )?;
        if let Some(details) = details {
            apply_song(&tx, &s.provider, details, WriteMode::Sync)?;
        }
        tx.commit()?;
        Ok(updated_tracks)
    }

    /// Upsert a batch of newly added or edited catalog albums + tracks without altering
    /// initial full-sync offset cursors.
    pub fn upsert_catalog_albums_batch(&self, albums: &[CatalogAlbumInput]) -> Result<()> {
        let Some(first) = albums.first() else {
            return Ok(());
        };
        let mut cursor = self.incremental_cursor(&first.provider)?;
        let offset = cursor.next_offset;
        self.commit_albums_page(&mut cursor, albums, offset)
    }

    pub(crate) fn upsert_detailed_albums_batch(
        &self,
        albums: &[(CatalogAlbumInput, AlbumDetails)],
    ) -> Result<()> {
        let Some((first, _)) = albums.first() else {
            return Ok(());
        };
        let mut cursor = self.incremental_cursor(&first.provider)?;
        let offset = cursor.next_offset;
        self.commit_detailed_albums_page(&mut cursor, albums, offset)
    }

    fn incremental_cursor(&self, provider: &str) -> Result<SyncCursorRecord> {
        let task_key = format!("{provider}:incremental");
        if let Some(existing) = self.get_sync_cursor(&task_key)? {
            return Ok(existing);
        }
        Ok(SyncCursorRecord {
            task_key,
            provider: provider.to_owned(),
            entity_kind: "incremental".to_string(),
            next_offset: 0,
            total_count: None,
            inserted_items: 0,
            duplicate_items: 0,
            failed_pages: 0,
            status: "running".to_string(),
            speed_per_sec: 0.0,
            eta_seconds: None,
            last_error: None,
            started_at: unix_now(),
            updated_at: unix_now(),
        })
    }

    /// Backfill `original_title / original_artist / original_work / original_url` on any
    /// `catalog_tracks` rows whose `original_song_id` now exists in `catalog_songs`.
    pub fn backfill_all_missing_lineages(&self) -> Result<usize> {
        let updated = self.conn.execute(
            "UPDATE catalog_tracks
             SET original_title = (
                     SELECT s.title FROM catalog_songs s
                     WHERE s.provider = catalog_tracks.provider
                       AND s.song_id = catalog_tracks.original_song_id
                 ),
                 original_artist = (
                     SELECT s.artist FROM catalog_songs s
                     WHERE s.provider = catalog_tracks.provider
                       AND s.song_id = catalog_tracks.original_song_id
                 ),
                 original_work = (
                     SELECT s.source_work FROM catalog_songs s
                     WHERE s.provider = catalog_tracks.provider
                       AND s.song_id = catalog_tracks.original_song_id
                 ),
                 original_url = COALESCE(
                     original_url,
                     (
                         SELECT s.source_url FROM catalog_songs s
                         WHERE s.provider = catalog_tracks.provider
                           AND s.song_id = catalog_tracks.original_song_id
                     )
                 )
             WHERE original_song_id IS NOT NULL
               AND (original_title IS NULL OR original_title = '')
               AND EXISTS (
                   SELECT 1 FROM catalog_songs s
                   WHERE s.provider = catalog_tracks.provider
                     AND s.song_id = catalog_tracks.original_song_id
               )",
            [],
        )?;
        Ok(updated)
    }

    pub fn catalog_summary(&self) -> Result<CatalogSummary> {
        let (total_albums, with_circle, with_cat, with_date, with_cover, sum_tracks): (
            i64,
            i64,
            i64,
            i64,
            i64,
            i64,
        ) = self.conn.query_row(
            "SELECT
                COUNT(*),
                COALESCE(SUM(
                    CASE WHEN circle IS NOT NULL AND circle != '' THEN 1 ELSE 0 END
                ), 0),
                COALESCE(SUM(
                    CASE WHEN catalog_number IS NOT NULL AND catalog_number != '' THEN 1 ELSE 0 END
                ), 0),
                COALESCE(SUM(
                    CASE WHEN release_date IS NOT NULL AND release_date != '' THEN 1 ELSE 0 END
                ), 0),
                COALESCE(SUM(
                    CASE WHEN cover_url IS NOT NULL AND cover_url != '' THEN 1 ELSE 0 END
                ), 0),
                COALESCE(SUM(track_count), 0)
             FROM catalog_albums",
            [],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )?;

        let (total_tracks, with_lineage): (i64, i64) = self.conn.query_row(
            "SELECT
                COUNT(*),
                COALESCE(SUM(
                    CASE WHEN original_title IS NOT NULL AND original_title != '' THEN 1 ELSE 0 END
                ), 0)
             FROM catalog_tracks",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;

        let total_original_songs: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM catalog_songs", [], |r| r.get(0))?;
        let total_circle_aliases: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM circle_aliases", [], |r| r.get(0))?;

        let pct = |num: i64, den: i64| -> f64 {
            if den <= 0 {
                0.0
            } else {
                ((num as f64 / den as f64) * 1000.0).round() / 10.0
            }
        };

        let avg_tracks = if total_albums <= 0 {
            0.0
        } else {
            ((sum_tracks.max(total_tracks) as f64 / total_albums as f64) * 10.0).round() / 10.0
        };

        Ok(CatalogSummary {
            total_albums: total_albums as u64,
            total_tracks: total_tracks as u64,
            total_original_songs: total_original_songs as u64,
            total_circle_aliases: total_circle_aliases as u64,
            circle_non_empty_pct: pct(with_circle, total_albums),
            catalog_no_non_empty_pct: pct(with_cat, total_albums),
            release_date_non_empty_pct: pct(with_date, total_albums),
            cover_non_empty_pct: pct(with_cover, total_albums),
            avg_tracks_per_album: avg_tracks,
            tracks_with_lineage: with_lineage as u64,
            lineage_pct: pct(with_lineage, total_tracks),
        })
    }

    /// Return the total and a page of albums by source and keyword.
    pub fn query_catalog_albums(
        &self,
        provider: Option<&str>,
        keyword: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<(u64, Vec<CatalogAlbumRow>)> {
        self.query_filtered_catalog_albums(
            CatalogAlbumFilters {
                provider,
                keyword,
                ..Default::default()
            },
            limit,
            offset,
        )
    }

    /// Search local `catalog_albums` + `catalog_tracks` by catalog number and/or album title,
    /// returning structured `AlbumMetadata` candidates ordered by `providers` preference.
    pub fn search_catalog_candidates(
        &self,
        catalog_number: Option<&str>,
        title: &str,
        providers: &[ProviderKind],
        limit: usize,
    ) -> Result<Vec<AlbumMetadata>> {
        let max_hits = limit.clamp(1, 32);
        let mut keys: Vec<(String, String)> = Vec::new();
        let mut seen: HashSet<(String, String)> = HashSet::new();

        let allow_provider = |p: &str| -> bool {
            if providers.is_empty() {
                true
            } else {
                ProviderKind::from_str(p)
                    .map(|k| providers.contains(&k))
                    .unwrap_or(false)
            }
        };

        if let Some(raw_cat) = catalog_number.map(str::trim).filter(|s| !s.is_empty()) {
            let compact: String = raw_cat
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .map(|c| c.to_ascii_uppercase())
                .collect();

            let mut exact_stmt = self.conn.prepare(
                "SELECT provider, album_id FROM catalog_albums
                 WHERE catalog_number = ?1 COLLATE NOCASE
                    OR (?2 != '' AND catalog_number = ?2 COLLATE NOCASE)
                 LIMIT 24",
            )?;
            let exact_rows = exact_stmt.query_map(params![raw_cat, compact], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for pair in exact_rows {
                let (p, aid) = pair?;
                if allow_provider(&p) && seen.insert((p.clone(), aid.clone())) {
                    keys.push((p, aid));
                }
            }

            if keys.len() < 4 && compact.len() >= 4 {
                let mut norm_stmt = self.conn.prepare(
                    "SELECT provider, album_id FROM catalog_albums
                     WHERE catalog_number IS NOT NULL
                       AND catalog_number != ''
                       AND UPPER(REPLACE(REPLACE(catalog_number, '-', ''), ' ', '')) = ?1
                     LIMIT 24",
                )?;
                let norm_rows = norm_stmt.query_map(params![compact], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for pair in norm_rows {
                    let (p, aid) = pair?;
                    if allow_provider(&p) && seen.insert((p.clone(), aid.clone())) {
                        keys.push((p, aid));
                    }
                }
            }
        }

        let clean_title = title.trim();
        if !clean_title.is_empty() && keys.len() < max_hits {
            let mut title_stmt = self.conn.prepare(
                "SELECT provider, album_id FROM catalog_albums
                 WHERE title = ?1 OR title = ?1 COLLATE NOCASE
                 LIMIT 24",
            )?;
            let title_rows = title_stmt.query_map(params![clean_title], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for pair in title_rows {
                let (p, aid) = pair?;
                if allow_provider(&p) && seen.insert((p.clone(), aid.clone())) {
                    keys.push((p, aid));
                }
            }

            if keys.len() < max_hits && clean_title.chars().count() >= 3 {
                let like_pat = format!("%{clean_title}%");
                let mut like_stmt = self.conn.prepare(
                    "SELECT provider, album_id FROM catalog_albums
                     WHERE title LIKE ?1
                     ORDER BY track_count DESC, updated_at DESC
                     LIMIT 16",
                )?;
                let like_rows = like_stmt.query_map(params![like_pat], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for pair in like_rows {
                    let (p, aid) = pair?;
                    if allow_provider(&p) && seen.insert((p.clone(), aid.clone())) {
                        keys.push((p, aid));
                    }
                }
            }
        }

        if !providers.is_empty() {
            keys.sort_by_key(|(p, _)| {
                ProviderKind::from_str(p)
                    .ok()
                    .and_then(|k| providers.iter().position(|x| *x == k))
                    .unwrap_or(usize::MAX)
            });
        }
        keys.truncate(max_hits);

        let mut candidates = Vec::with_capacity(keys.len());
        for (prov_str, album_id) in keys {
            let Ok(kind) = ProviderKind::from_str(&prov_str) else {
                continue;
            };
            let Some(alb_row) = self
                .conn
                .query_row(
                    "SELECT title, circle, album_artist, catalog_number,
                            event_name, release_date, cover_url, source_url
                     FROM catalog_albums
                     WHERE provider = ?1 AND album_id = ?2",
                    params![prov_str, album_id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, Option<String>>(1)?,
                            r.get::<_, Option<String>>(2)?,
                            r.get::<_, Option<String>>(3)?,
                            r.get::<_, Option<String>>(4)?,
                            r.get::<_, Option<String>>(5)?,
                            r.get::<_, Option<String>>(6)?,
                            r.get::<_, Option<String>>(7)?,
                        ))
                    },
                )
                .optional()?
            else {
                continue;
            };

            let (
                alb_title,
                circle,
                album_artist,
                cat_no,
                event_name,
                release_date,
                cover_url,
                source_url,
            ) = alb_row;

            let mut circle_aliases = Vec::new();
            if let Some(ref canon) = circle {
                let mut alias_stmt = self.conn.prepare(
                    "SELECT alias_raw FROM circle_aliases
                     WHERE canonical_name = ?1
                     LIMIT 32",
                )?;
                let alias_rows = alias_stmt.query_map(params![canon], |r| r.get::<_, String>(0))?;
                for a in alias_rows {
                    let val = a?;
                    if Some(val.as_str()) != circle.as_deref() {
                        circle_aliases.push(val);
                    }
                }
            }

            let raw_tracks = self.get_catalog_album_tracks(&prov_str, &album_id)?;
            let tracks: Vec<TrackMetadata> = raw_tracks
                .into_iter()
                .map(|t| {
                    let original = t
                        .original_title
                        .filter(|ot| !ot.trim().is_empty())
                        .map(|ot| OriginalTrackLineage {
                            title: ot,
                            artist: t.original_artist,
                            source_work: t.original_work,
                            source_url: t.original_url,
                            relation_type: None,
                        });
                    TrackMetadata {
                        disc_number: t.disc_number,
                        track_number: t.track_number,
                        title: t.title,
                        artist: t.artist,
                        duration_seconds: t.duration_seconds,
                        original,
                    }
                })
                .collect();

            candidates.push(AlbumMetadata {
                provider: kind,
                source_id: album_id,
                source_url,
                title: alb_title,
                circle: circle.clone(),
                circle_aliases,
                album_artist: album_artist.or(circle),
                catalog_number: cat_no,
                event_name,
                release_date,
                cover_url,
                tracks,
                confidence: 0.0,
            });
        }

        Ok(candidates)
    }
}

fn map_cursor_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SyncCursorRecord> {
    Ok(SyncCursorRecord {
        task_key: r.get(0)?,
        provider: r.get(1)?,
        entity_kind: r.get(2)?,
        next_offset: r.get::<_, i64>(3)? as u64,
        total_count: r.get::<_, Option<i64>>(4)?.map(|v| v as u64),
        inserted_items: r.get::<_, i64>(5)? as u64,
        duplicate_items: r.get::<_, i64>(6)? as u64,
        failed_pages: r.get::<_, i64>(7)? as u64,
        status: r.get(8)?,
        speed_per_sec: r.get(9)?,
        eta_seconds: r.get::<_, Option<i64>>(10)?.map(|v| v as u64),
        last_error: r.get(11)?,
        started_at: r.get(12)?,
        updated_at: r.get(13)?,
    })
}

fn write_cursor_in_tx(tx: &rusqlite::Transaction<'_>, rec: &SyncCursorRecord) -> Result<()> {
    tx.execute(
        "INSERT INTO sync_cursors (
            task_key, provider, entity_kind, next_offset, total_count,
            inserted_items, duplicate_items, failed_pages, status,
            speed_per_sec, eta_seconds, last_error, started_at, updated_at
         )
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
         ON CONFLICT(task_key) DO UPDATE SET
           next_offset = excluded.next_offset,
           total_count = COALESCE(excluded.total_count, sync_cursors.total_count),
           inserted_items = excluded.inserted_items,
           duplicate_items = excluded.duplicate_items,
           failed_pages = excluded.failed_pages,
           status = excluded.status,
           speed_per_sec = excluded.speed_per_sec,
           eta_seconds = excluded.eta_seconds,
           last_error = excluded.last_error,
           updated_at = excluded.updated_at",
        params![
            rec.task_key,
            rec.provider,
            rec.entity_kind,
            rec.next_offset as i64,
            rec.total_count.map(|v| v as i64),
            rec.inserted_items as i64,
            rec.duplicate_items as i64,
            rec.failed_pages as i64,
            rec.status,
            rec.speed_per_sec,
            rec.eta_seconds.map(|v| v as i64),
            rec.last_error,
            rec.started_at,
            rec.updated_at,
        ],
    )?;
    Ok(())
}

/// Normalize a doujin circle / artist alias for collision-free matching:
/// - NFKC width folding + ASCII lowercase
/// - Kyujitai / variant kanji folding (`櫻->桜`, `幻想鄕->幻想郷`, `樂->楽`, `黑->黒`)
/// - Strip spaces, middle-dots (`・`), hyphens, quotes, brackets
pub fn normalize_circle_key(input: &str) -> String {
    const IGNORED_PUNCT: &[char] = &[
        '・', '･', '-', '_', '.', ',', '\'', '"', '`', '’', '“', '”', '(', ')', '[', ']', '【',
        '】', '〜', '～', '~',
    ];
    let mut out = String::with_capacity(input.len());
    for ch in input.nfkc() {
        if ch.is_whitespace() || IGNORED_PUNCT.contains(&ch) {
            continue;
        }
        let folded = fold_variant_kanji(ch);
        for lower in folded.to_lowercase() {
            out.push(lower);
        }
    }
    out
}

fn fold_variant_kanji(ch: char) -> char {
    match ch {
        '櫻' => '桜',
        '鄕' | '乡' => '郷',
        '樂' | '乐' => '楽',
        '發' | '发' => '発',
        '黑' => '黒',
        '兔' | '兎' => '兎',
        '團' | '团' => '団',
        '聲' | '声' => '声',
        '戀' | '恋' => '恋',
        '夢' | '梦' => '夢',
        '龍' | '龙' => '竜',
        '國' | '国' => '国',
        '華' | '华' => '華',
        '葉' | '叶' => '葉',
        '風' | '风' => '風',
        '紅' | '红' => '紅',
        '魔' => '魔',
        '館' | '馆' => '館',
        '電' | '电' => '電',
        '協' | '协' => '協',
        '会' | '會' => '会',
        other => other,
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
