//! Bounded VocaDB-family lyric refreshes, independent of catalog cursors.

use crate::cache::MetadataCache;
use crate::lyrics::import_song_lyrics;
use crate::models::ProviderKind;
use crate::providers::{ProviderEndpoints, DEFAULT_USER_AGENT};
use anyhow::{bail, ensure, Context, Result};
use reqwest::{blocking::Client, StatusCode};
use rusqlite::params;
use std::io::Read;
use std::thread;
use std::time::Duration;

const MAX_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;
const REQUEST_DELAY: Duration = Duration::from_secs(1);
const TIMEOUT: Duration = Duration::from_secs(20);

/// Results count requests separately from changed track versions.
#[derive(Debug, Default)]
pub struct LyricSyncReport {
    pub checked: usize,
    pub unavailable: usize,
    pub changed: usize,
}

fn linked_songs(
    cache: &MetadataCache,
    provider: &str,
    song_id: Option<u64>,
    limit: u32,
) -> Result<Vec<String>> {
    if let Some(song_id) = song_id {
        let id = song_id.to_string();
        let linked: bool = cache.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM catalog_tracks WHERE provider=?1 AND song_id=?2)",
            params![provider, id],
            |row| row.get(0),
        )?;
        ensure!(
            linked && song_id > 0,
            "no linked track for {provider} song {id}"
        );
        return Ok(vec![id]);
    }
    // One request can cover many releases. Prioritize those songs,
    // and revisit aging entries only after all unseen IDs.
    let mut select = cache.conn.prepare(
        "SELECT t.song_id
         FROM catalog_tracks AS t
         LEFT JOIN catalog_lyric_sync AS s ON s.provider=t.provider AND s.song_id=t.song_id
         WHERE t.provider=?1 AND t.song_id IS NOT NULL
           AND t.song_id GLOB '[1-9]*' AND t.song_id NOT GLOB '*[^0-9]*'
           AND (s.checked_at IS NULL OR s.checked_at < unixepoch('now', '-30 days'))
         GROUP BY t.song_id
         ORDER BY s.checked_at IS NOT NULL, count(*) DESC, t.song_id LIMIT ?2",
    )?;
    let rows = select.query_map(params![provider, limit], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Fetch up to 100 linked songs or force a single ID refresh.
/// HTTP and parse failures leave the failing song due for retry.
pub fn sync_lyrics(
    cache: &MetadataCache,
    endpoints: &ProviderEndpoints,
    provider: ProviderKind,
    song_id: Option<u64>,
    limit: u32,
) -> Result<LyricSyncReport> {
    ensure!(
        (1..=100).contains(&limit),
        "expected a limit of 1 to 100 songs"
    );
    let base = match provider {
        ProviderKind::TouhouDb => &endpoints.touhoudb_base,
        ProviderKind::VocaDb => &endpoints.vocadb_base,
        ProviderKind::UtaiteDb => &endpoints.utaitedb_base,
        _ => bail!("lyrics sync requires touhoudb, vocadb or utaitedb"),
    }
    .trim_end_matches('/');
    let provider = provider.as_str();
    let ids = linked_songs(cache, provider, song_id, limit)?;
    let client = Client::builder()
        .user_agent(DEFAULT_USER_AGENT)
        .timeout(TIMEOUT)
        .build()?;
    let mut report = LyricSyncReport::default();
    for (index, id) in ids.iter().enumerate() {
        if index > 0 {
            thread::sleep(REQUEST_DELAY);
        }
        let response = client
            .get(format!("{base}/api/songs/{id}"))
            .query(&[("fields", "Lyrics")])
            .send()
            .with_context(|| format!("fetching {provider} song {id}"))?;
        if response.status() == StatusCode::NOT_FOUND {
            report.unavailable += 1;
        } else {
            let mut body = String::new();
            let bytes = response
                .error_for_status()?
                .take(MAX_RESPONSE_BYTES + 1)
                .read_to_string(&mut body)?;
            ensure!(
                u64::try_from(bytes)? <= MAX_RESPONSE_BYTES,
                "oversize response for song {id}"
            );
            report.changed += import_song_lyrics(cache, provider, id, &body)
                .with_context(|| format!("importing {provider} song {id}"))?;
        }
        // An interrupted checkpoint can only cause an idempotent replay.
        cache.conn.execute(
            "INSERT INTO catalog_lyric_sync(provider, song_id, checked_at)
             VALUES (?1, ?2, unixepoch())
             ON CONFLICT DO UPDATE SET checked_at=excluded.checked_at",
            params![provider, id],
        )?;
        report.checked += 1;
    }
    Ok(report)
}
