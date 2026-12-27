//! Find albums with overlapping album and track credits in a single catalog.

use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{artist::load_albums, CatalogAlbumRow, MetadataCache};

const RELATED_LIMIT: usize = 10;

/// One shared role per contributor, using the selected album's credited name.
#[derive(Debug, Serialize, Deserialize)]
pub struct SharedCredit {
    pub artist_id: String,
    pub name: String,
    pub role: String,
}

/// A complete album row and the distinct contributors behind its ranking.
#[derive(Debug, Serialize)]
pub struct RelatedAlbum {
    pub album: CatalogAlbumRow,
    pub shared: Vec<SharedCredit>,
}

impl MetadataCache {
    /// Return up to ten related albums, or None for an unknown source album.
    /// Resolve both the ranking and album details in the same read snapshot.
    pub fn related_albums(
        &self,
        provider: &str,
        album_id: &str,
    ) -> Result<Option<Vec<RelatedAlbum>>> {
        let snapshot = self.conn.unchecked_transaction()?;
        let source = snapshot
            .query_row(
                "SELECT release_key FROM catalog_albums WHERE provider = ?1 AND album_id = ?2",
                params![provider, album_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        let Some(release) = source else {
            return Ok(None);
        };

        let mut select = snapshot.prepare(include_str!("related.sql"))?;
        let mut rows = select.query(params![provider, album_id, release, RELATED_LIMIT])?;
        let mut ids = Vec::new();
        let mut matches = Vec::new();
        while let Some(row) = rows.next()? {
            ids.push(row.get(0)?);
            matches.push(serde_json::from_str::<Vec<SharedCredit>>(
                &row.get::<_, String>(1)?,
            )?);
        }
        let albums = load_albums(&snapshot, &ids)?;
        Ok(Some(
            albums
                .into_iter()
                .zip(matches)
                .map(|(album, shared)| RelatedAlbum { album, shared })
                .collect(),
        ))
    }
}
