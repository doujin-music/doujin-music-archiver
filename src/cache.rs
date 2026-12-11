use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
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

pub struct MetadataCache {
    conn: Connection,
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
            ",
        )?;
        Ok(())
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
             ORDER BY canonical_name ASC, alias_raw ASC",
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

    pub fn list_checkpoints(&self) -> Result<Vec<CheckpointRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT job_id, album_key, source_dir, status, target_dir,
                    tracks_written, tracks_duplicate, error_msg
             FROM checkpoints
             ORDER BY updated_at DESC",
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
