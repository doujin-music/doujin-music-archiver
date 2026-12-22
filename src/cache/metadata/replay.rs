//! Offline replay of locally cached VocaDB-family responses.

use super::write::{apply_album, apply_song, save_artist, WriteMode};
use super::MetadataCache;
use crate::providers::ProviderEndpoints;
use crate::sync::{
    convert_voca_album_entry, voca_song_details, VocaAlbumEntry, VocaArtistEntry,
    VocaPagedResponse, VocaSongEntry,
};
use anyhow::{ensure, Context, Result};
use flate2::read::MultiGzDecoder;
use reqwest::Url;
use rusqlite::{params, Connection};
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::Path;

const MAX_DETAIL_BYTES: u64 = 16 * 1024 * 1024;
const BATCH_SIZE: usize = 64;

/// Counts for one offline run. Missing files may arrive in a later run.
#[derive(Debug, Default)]
pub struct ReplayReport {
    pub applied: usize,
    pub unchanged: usize,
    pub missing: usize,
    pub mismatched: usize,
}

fn providers(endpoints: &ProviderEndpoints) -> [(&'static str, &str); 3] {
    [
        ("touhoudb", endpoints.touhoudb_base.trim_end_matches('/')),
        ("utaitedb", endpoints.utaitedb_base.trim_end_matches('/')),
        ("vocadb", endpoints.vocadb_base.trim_end_matches('/')),
    ]
}

fn read_limited(reader: impl Read) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    let size = reader.take(MAX_DETAIL_BYTES + 1).read_to_end(&mut body)?;
    ensure!(
        u64::try_from(size)? <= MAX_DETAIL_BYTES,
        "album detail exceeds 16 MiB"
    );
    Ok(body)
}

fn read_detail(root: &Path, provider: &str, id: &str) -> Result<Option<Vec<u8>>> {
    ensure!(
        !id.is_empty() && id.bytes().all(|ch| ch.is_ascii_digit()),
        "invalid {provider} album ID"
    );
    let shard = &id[id.len().saturating_sub(2)..];
    let path = root
        .join(provider)
        .join(shard)
        .join(format!("{id}.json.gz"));
    let resolved = match path.canonicalize() {
        Ok(path) => path,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    ensure!(
        resolved.starts_with(root),
        "album cache path escapes its root"
    );
    Ok(Some(read_limited(File::open(resolved)?)?))
}

fn completed(conn: &Connection, key: &str, digest: &[u8]) -> Result<bool> {
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM catalog_backfill_progress
            WHERE task_key=?1 AND fingerprint=?2)",
        )?
        .query_row(params![key, digest], |row| row.get(0))?)
}

fn mark_completed(conn: &Connection, key: &str, digest: &[u8]) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO catalog_backfill_progress (task_key, next_offset, fingerprint)
         VALUES (?1, 1, ?2)
         ON CONFLICT(task_key) DO UPDATE SET fingerprint=excluded.fingerprint",
    )?
    .execute(params![key, digest])?;
    Ok(())
}

impl MetadataCache {
    /// Replay the sharded gzip cache produced by data_enrichment.
    /// Each successful batch commits its content fingerprints atomically.
    pub fn backfill_details(
        &self,
        root: &Path,
        endpoints: &ProviderEndpoints,
    ) -> Result<ReplayReport> {
        let root = root
            .canonicalize()
            .context("cannot locate album detail cache")?;
        ensure!(root.is_dir(), "expected an album detail cache directory");
        let mut report = ReplayReport::default();
        for (provider, base) in providers(endpoints) {
            let mut after = String::new();
            let mut select = self.conn.prepare(
                "SELECT a.album_id, a.title, json_group_array(
                    json_array(t.disc_number, t.track_number, t.title, t.song_id)
                    ORDER BY t.disc_number, t.track_number
                 )
                 FROM catalog_albums AS a LEFT JOIN catalog_tracks AS t USING (provider, album_id)
                 WHERE a.provider=?1 AND a.album_id>?2
                 GROUP BY a.album_id ORDER BY a.album_id LIMIT ?3",
            )?;
            loop {
                let batch = select
                    .query_map(params![provider, after, BATCH_SIZE], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                if batch.is_empty() {
                    break;
                }
                let mut pending = Vec::new();
                for (id, title, tracks) in batch {
                    after.clone_from(&id);
                    let Some(bytes) = read_detail(&root, provider, &id)
                        .with_context(|| format!("reading {provider} album {id}"))?
                    else {
                        report.missing += 1;
                        continue;
                    };
                    // Directory order changes as new downloads arrive.
                    let mut digest = Sha256::new();
                    digest.update(Sha256::digest(&bytes));
                    digest.update(Sha256::digest(tracks.as_bytes()));
                    digest.update(title.as_bytes());
                    let hash = digest.finalize();
                    let key = format!("{provider}:detail:v1:{id}");
                    if completed(&self.conn, &key, &hash)? {
                        report.unchanged += 1;
                        continue;
                    }
                    let raw = read_limited(MultiGzDecoder::new(bytes.as_slice()))
                        .with_context(|| format!("decompressing {provider} album {id}"))?;
                    let item: VocaAlbumEntry = serde_json::from_slice(&raw)
                        .with_context(|| format!("parsing {provider} album {id}"))?;
                    ensure!(
                        item.id.to_string() == id,
                        "{provider} album {id} returned {}",
                        item.id
                    );
                    pending.push((key, hash, convert_voca_album_entry(provider, base, item)));
                }
                let tx = self.conn.unchecked_transaction()?;
                for (key, hash, (album, details)) in pending {
                    if apply_album(
                        &tx,
                        (provider, &album.album_id),
                        &album.title,
                        &details,
                        WriteMode::Backfill,
                    )? {
                        mark_completed(&tx, &key, &hash)?;
                        report.applied += 1;
                    } else {
                        report.mismatched += 1;
                    }
                }
                tx.commit()?;
            }
        }
        Ok(report)
    }

    /// Replay successful album, song and artist responses, including
    /// expired entries. No network access or sync cursor writes.
    pub fn backfill_http(&self, endpoints: &ProviderEndpoints) -> Result<usize> {
        let mut applied = 0;
        for (provider, base) in providers(endpoints) {
            let mut select = self.conn.prepare(
                "SELECT url, response_json, cache_key FROM http_cache
                 WHERE provider=?1 AND status_code=200 ORDER BY fetched_at, cache_key",
            )?;
            let mut rows = select.query([provider])?;
            while let Some(row) = rows.next()? {
                let url = Url::parse(row.get_ref(0)?.as_str()?)?;
                let Some(path) = url.path().strip_prefix("/api/") else {
                    continue;
                };
                let (kind, id) = match path.trim_end_matches('/').split_once('/') {
                    Some((kind, suffix)) => {
                        let Ok(id) = suffix.parse::<u64>() else {
                            continue;
                        };
                        (kind, Some(id))
                    }
                    None => (path.trim_end_matches('/'), None),
                };
                if !matches!(kind, "albums" | "songs" | "artists") {
                    continue;
                }
                let body = row.get_ref(1)?.as_str()?;
                let hash = Sha256::digest(body.as_bytes());
                let key = format!("{provider}:http:v1:{}", row.get_ref(2)?.as_str()?);
                if completed(&self.conn, &key, &hash)? {
                    continue;
                }
                let tx = self.conn.unchecked_transaction()?;
                replay_response(&tx, provider, base, (kind, id), body)
                    .with_context(|| format!("replaying {provider} {kind} response"))?;
                mark_completed(&tx, &key, &hash)?;
                tx.commit()?;
                applied += 1;
            }
        }
        Ok(applied)
    }

    /// Fill missing times from the exact same song, never its original.
    pub fn backfill_song_durations(&self) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE catalog_tracks AS t
             SET duration_seconds=s.length_seconds, duration_source='catalog_songs.length_seconds'
             FROM catalog_songs AS s
             WHERE s.provider=t.provider AND s.song_id=t.song_id AND t.song_id NOT IN ('', '0')
               AND s.length_seconds>0 AND (t.duration_seconds IS NULL OR t.duration_seconds=0)",
            [],
        )?)
    }
}

fn entries<T: DeserializeOwned>(
    body: &str,
    id: Option<u64>,
    get_id: impl Fn(&T) -> u64,
) -> Result<Vec<T>> {
    if let Some(id) = id {
        let entry = serde_json::from_str(body)?;
        ensure!(
            get_id(&entry) == id && id > 0,
            "cached detail ID mismatch for {id}"
        );
        Ok(vec![entry])
    } else {
        Ok(serde_json::from_str::<VocaPagedResponse<T>>(body)?.items)
    }
}

fn replay_response(
    conn: &Connection,
    provider: &str,
    base: &str,
    route: (&str, Option<u64>),
    body: &str,
) -> Result<()> {
    let (kind, id) = route;
    match kind {
        "albums" => {
            for item in entries(body, id, |a: &VocaAlbumEntry| a.id)? {
                let (album, details) = convert_voca_album_entry(provider, base, item);
                apply_album(
                    conn,
                    (provider, &album.album_id),
                    &album.title,
                    &details,
                    WriteMode::Backfill,
                )?;
            }
        }
        "songs" => {
            for song in entries(body, id, |s: &VocaSongEntry| s.id)? {
                apply_song(
                    conn,
                    provider,
                    &voca_song_details(base, &song),
                    WriteMode::Backfill,
                )?;
            }
        }
        "artists" => {
            for artist in entries(body, id, |a: &VocaArtistEntry| a.id)? {
                save_artist(conn, provider, &artist.profile(base))?;
            }
        }
        _ => unreachable!("only catalog endpoints are selected"),
    }
    Ok(())
}
