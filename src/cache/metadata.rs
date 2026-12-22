//! Structured catalog metadata shared by streaming sync and offline replay.

mod replay;
pub(super) mod write;

pub use replay::ReplayReport;

use super::{CatalogAlbumRow, CatalogTrackRow, MetadataCache};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, Row, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};

pub(super) fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS catalog_schema_migrations (
            version INTEGER PRIMARY KEY CHECK (version > 0)
        );",
    )?;
    let version = |db: &Connection| {
        db.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM catalog_schema_migrations",
            [],
            |row| row.get::<_, u32>(0),
        )
    };
    const LATEST: u32 = 4;
    if version(conn)? != LATEST {
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        let current = version(&tx)?;
        ensure!(
            current <= LATEST,
            "unsupported catalog schema version {current}"
        );
        if current == 0 {
            tx.execute_batch(include_str!("metadata/v1.sql"))?;
        }
        if current < 2 {
            tx.execute_batch(include_str!("metadata/v2.sql"))?;
        }
        if current < 3 {
            tx.execute_batch(include_str!("metadata/v3.sql"))?;
        }
        if current < 4 {
            tx.execute_batch(include_str!("metadata/v4.sql"))?;
        }
        tx.commit()?;
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ArtistProfile {
    pub artist_id: String,
    pub name: String,
    pub artist_type: Option<String>,
    pub image_url: Option<String>,
    pub description: Option<String>,
    pub source_url: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CreditInput {
    pub artist: Option<ArtistProfile>,
    pub name: String,
    pub role: String,
    pub raw_role: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct AlbumPatch {
    pub album_id: String,
    pub title: String,
    pub details: AlbumDetails,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct AlbumDetails {
    pub release: crate::releases::ReleaseEvidence,
    pub title_cn: Option<String>,
    pub title_en: Option<String>,
    pub description: Option<String>,
    pub album_type: Option<String>,
    pub duration_raw: Option<String>,
    pub label: Option<String>,
    pub publisher: Option<String>,
    pub circle: Option<String>,
    pub album_artist: Option<String>,
    pub disc_count: Option<u32>,
    pub duration_seconds: Option<u32>,
    pub version: Option<u32>,
    // None means no evidence. Only a complete list may replace credits.
    pub credits: Option<Vec<CreditInput>>,
    pub tracks: Vec<TrackDetails>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TrackDetails {
    pub disc_number: u32,
    pub track_number: u32,
    pub title: Option<String>,
    pub title_cn: Option<String>,
    pub title_en: Option<String>,
    pub description: Option<String>,
    pub track_type: Option<String>,
    pub source_track_id: Option<String>,
    pub duration_source: Option<String>,
    pub source_url: Option<String>,
    pub song_id: Option<String>,
    pub artist: Option<String>,
    pub duration_seconds: Option<u32>,
    pub version: Option<u32>,
    pub credits: Option<Vec<CreditInput>>,
}

/// One artist's credited name and role, in source order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatalogCredit {
    pub artist_id: Option<String>,
    pub name: String,
    pub role: String,
    pub raw_role: Option<String>,
    pub source: String,
    pub sort_order: u32,
}

fn credit(row: &Row<'_>) -> rusqlite::Result<CatalogCredit> {
    Ok(CatalogCredit {
        artist_id: row.get("artist_id")?,
        name: row.get("credited_name")?,
        role: row.get("role")?,
        raw_role: row.get("raw_role")?,
        source: row.get("source")?,
        sort_order: row.get("sort_order")?,
    })
}

pub(super) fn load_album_credits(conn: &Connection, albums: &mut [CatalogAlbumRow]) -> Result<()> {
    let keys: Vec<_> = albums.iter().map(|a| (&a.provider, &a.album_id)).collect();
    let mut select = conn.prepare(
        "SELECT k.key, c.artist_id, c.credited_name, c.role, c.raw_role, c.source, c.sort_order
         FROM json_each(?1) AS k
         INNER JOIN catalog_album_credits AS c
           ON c.provider=json_extract(k.value, '$[0]') AND c.album_id=json_extract(k.value, '$[1]')
         ORDER BY k.key, c.sort_order",
    )?;
    let mut rows = select.query([serde_json::to_string(&keys)?])?;
    while let Some(row) = rows.next()? {
        albums[row.get::<_, usize>(0)?].credits.push(credit(row)?);
    }
    Ok(())
}

impl MetadataCache {
    /// Fetch every track with ordered credits in a single snapshot.
    pub fn get_catalog_album_tracks(
        &self,
        provider: &str,
        album_id: &str,
    ) -> Result<Vec<CatalogTrackRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT t.disc_number, t.track_number, t.title, t.artist, t.duration_seconds,
                    t.original_title, t.original_artist, t.original_work, t.original_url,
                    t.title_cn, t.title_en, t.track_type, t.description, t.source_track_id,
                    t.duration_source, t.source_url, t.song_id, t.original_song_id,
                    c.artist_id, c.credited_name, c.role, c.raw_role, c.source, c.sort_order,
                    EXISTS (SELECT 1 FROM catalog_lyrics AS l
                            WHERE l.provider = t.provider AND l.album_id = t.album_id
                              AND l.disc_number = t.disc_number
                              AND l.track_number = t.track_number) AS has_lyrics
             FROM catalog_tracks AS t
             LEFT JOIN catalog_track_credits AS c
               USING (provider, album_id, disc_number, track_number)
             WHERE t.provider = ?1 AND t.album_id = ?2
             ORDER BY t.disc_number, t.track_number, c.sort_order",
        )?;
        let mut rows = stmt.query(params![provider, album_id])?;
        let mut tracks: Vec<CatalogTrackRow> = Vec::new();
        while let Some(row) = rows.next()? {
            let disc_number = row.get(0)?;
            let track_number = row.get(1)?;
            let last = tracks.last().map(|t| (t.disc_number, t.track_number));
            if last != Some((disc_number, track_number)) {
                tracks.push(CatalogTrackRow {
                    disc_number,
                    track_number,
                    title: row.get(2)?,
                    artist: row.get(3)?,
                    duration_seconds: row.get(4)?,
                    original_title: row.get(5)?,
                    original_artist: row.get(6)?,
                    original_work: row.get(7)?,
                    original_url: row.get(8)?,
                    title_cn: row.get(9)?,
                    title_en: row.get(10)?,
                    track_type: row.get(11)?,
                    description: row.get(12)?,
                    source_track_id: row.get(13)?,
                    duration_source: row.get(14)?,
                    source_url: row.get(15)?,
                    song_id: row.get(16)?,
                    original_song_id: row.get(17)?,
                    has_lyrics: row.get("has_lyrics")?,
                    credits: Vec::new(),
                });
            }
            if row.get::<_, Option<u32>>("sort_order")?.is_some() {
                let track = tracks
                    .last_mut()
                    .expect("each joined row has a parent track");
                track.credits.push(credit(row)?);
            }
        }
        Ok(tracks)
    }
}
