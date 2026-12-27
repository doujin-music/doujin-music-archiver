//! Artist profiles and album credits scoped to a single provider.

use std::collections::HashMap;

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{
    load_album_credits, search::album_row, AlbumPageRequest, AlbumSort, CatalogAlbumRow,
    MetadataCache,
};

const MAX_PAGE_SIZE: usize = 200;

/// A provider's artist profile, independent of any credited alias.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogArtist {
    pub provider: String,
    pub artist_id: String,
    pub name: String,
    pub artist_type: Option<String>,
    pub image_url: Option<String>,
    pub description: Option<String>,
    pub source_url: Option<String>,
    /// Origin of a supplemental biography, distinct from the artist page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description_url: Option<String>,
    /// Language of a Wikipedia introduction, if available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description_language: Option<String>,
    /// Time the biography was retrieved, in Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description_fetched_at: Option<i64>,
    /// Original MusicBrainz note when a biography is available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disambiguation: Option<String>,
}

/// Number of distinct albums on which the artist has this role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistRole {
    pub role: String,
    pub album_count: usize,
}

/// An artist's profile, complete role counts and filtered album page.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtistPage {
    pub artist: CatalogArtist,
    pub roles: Vec<ArtistRole>,
    /// Distinct albums matching the selected role before pagination.
    pub total: usize,
    pub limit: usize,
    pub offset: usize,
    pub items: Vec<CatalogAlbumRow>,
}

impl MetadataCache {
    /// Look up an exact provider and artist ID, returning None if absent.
    /// A blank role selects all works. Albums are newest first, with
    /// at most 200 items returned after skipping `offset` distinct albums.
    pub fn catalog_artist(
        &self,
        provider: &str,
        artist_id: &str,
        role: Option<&str>,
        limit: usize,
        offset: usize,
    ) -> Result<Option<ArtistPage>> {
        self.artist_page(
            provider,
            artist_id,
            role,
            AlbumPageRequest {
                sort: AlbumSort::ReleaseDesc,
                limit,
                offset,
            },
        )
    }

    pub(crate) fn artist_page(
        &self,
        provider: &str,
        artist_id: &str,
        role: Option<&str>,
        mut page: AlbumPageRequest,
    ) -> Result<Option<ArtistPage>> {
        let snapshot = self.conn.unchecked_transaction()?;
        let artist = snapshot
            .query_row(
                "SELECT provider, artist_id, name, artist_type, image_url, description, source_url
                 FROM catalog_artists WHERE provider = ?1 AND artist_id = ?2",
                params![provider, artist_id],
                |row| {
                    Ok(CatalogArtist {
                        provider: row.get(0)?,
                        artist_id: row.get(1)?,
                        name: row.get(2)?,
                        artist_type: row.get(3)?,
                        image_url: row.get(4)?,
                        description: row.get(5)?,
                        source_url: row.get(6)?,
                        description_url: None,
                        description_language: None,
                        description_fetched_at: None,
                        disambiguation: None,
                    })
                },
            )
            .optional()?;
        let Some(artist) = artist else {
            return Ok(None);
        };
        let role = role.map(str::trim).filter(|value| !value.is_empty());
        page.limit = page.limit.min(MAX_PAGE_SIZE);
        if page.sort == AlbumSort::Default {
            page.sort = AlbumSort::ReleaseDesc;
        }
        let (roles, total, ids) = credited_albums(&snapshot, &artist, role, page)?;
        let items = load_albums(&snapshot, &ids)?;
        Ok(Some(ArtistPage {
            artist,
            roles,
            total,
            limit: page.limit,
            offset: page.offset,
            items,
        }))
    }
}

fn credited_albums(
    conn: &Connection,
    artist: &CatalogArtist,
    role: Option<&str>,
    page: AlbumPageRequest,
) -> Result<(Vec<ArtistRole>, usize, Vec<i64>)> {
    // UNION counts each (album, role) once across both credit levels.
    // Without statistics SQLite may scan all works by provider.
    // Pin the artist indexes and drive the join from those credits.
    let mut select = conn.prepare(&format!(
        "WITH credited AS (
             SELECT album_id, role FROM catalog_album_credits INDEXED BY album_credits_artist
             WHERE provider = ?1 AND artist_id = ?2
             UNION
             SELECT album_id, role FROM catalog_track_credits INDEXED BY track_credits_artist
             WHERE provider = ?1 AND artist_id = ?2
         )
         SELECT a.rowid, c.role
         FROM credited AS c
         CROSS JOIN catalog_albums AS a ON a.provider = ?1 AND a.album_id = c.album_id
         ORDER BY {}",
        page.sort.order_by()
    ))?;
    let mut rows = select.query(params![artist.provider, artist.artist_id])?;
    let mut counts = HashMap::<String, usize>::new();
    let mut total = 0;
    let mut ids = Vec::new();
    let mut previous_album = None;
    while let Some(row) = rows.next()? {
        let id = row.get::<_, i64>(0)?;
        let credit_role = row.get::<_, String>(1)?;
        let excluded = role.is_some_and(|filter| !filter.eq_ignore_ascii_case(&credit_role));
        *counts.entry(credit_role).or_default() += 1;
        // The album ID tie-breaker keeps all roles of one album together.
        if excluded || previous_album == Some(id) {
            continue;
        }
        previous_album = Some(id);
        if total >= page.offset && ids.len() < page.limit {
            ids.push(id);
        }
        total += 1;
    }
    let mut roles: Vec<_> = counts
        .into_iter()
        .map(|(role, album_count)| ArtistRole { role, album_count })
        .collect();
    roles.sort_unstable_by(|a, b| {
        b.album_count
            .cmp(&a.album_count)
            .then_with(|| a.role.cmp(&b.role))
    });
    Ok((roles, total, ids))
}

pub(super) fn load_albums(conn: &Connection, ids: &[i64]) -> Result<Vec<CatalogAlbumRow>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut select = conn.prepare(
        "SELECT a.provider, a.album_id, a.title, a.circle, a.album_artist, a.catalog_number,
                a.event_name, a.release_date, a.cover_url, a.track_count, a.source_url,
                a.title_cn, a.title_en, a.description, a.album_type, a.disc_count,
                a.duration_seconds, a.duration_raw, a.label, a.publisher
         FROM json_each(?1) AS k
         INNER JOIN catalog_albums AS a ON a.rowid = k.value
         ORDER BY k.key",
    )?;
    let rows = select.query_map([serde_json::to_string(ids)?], album_row)?;
    let mut items = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    load_album_credits(conn, &mut items)?;
    Ok(items)
}
