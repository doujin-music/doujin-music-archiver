//! Read optional biographies separately from provider-managed metadata.

use crate::cache::artist::CatalogArtist;
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::ffi::OsStr;
use std::path::Path;
use std::time::Duration;

const ARCHIVE: &str = "biographies/progress.db";
const BUSY_TIMEOUT: Duration = Duration::from_millis(50);
const LICENSE: &str = "https://creativecommons.org/licenses/by-sa/4.0/";

struct Biography {
    body: String,
    source_url: String,
    language: Option<String>,
    fetched_at: i64,
}

fn lookup(catalog: &Path, artist: &CatalogArtist) -> Result<Option<Biography>> {
    if catalog.file_name() != Some(OsStr::new("cache.db")) || catalog.is_symlink() {
        return Ok(None);
    }
    let path = catalog.canonicalize()?.with_file_name(ARCHIVE);
    if !path.try_exists()? {
        return Ok(None);
    }
    ensure!(
        path.canonicalize()? == path && path.is_file(),
        "expected a regular biography database without symlinks"
    );
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(BUSY_TIMEOUT)?;
    Ok(db
        .query_row(
            "SELECT body, source_url, language, fetched_at FROM biographies
             WHERE provider = ?1 AND artist_id = ?2",
            params![artist.provider, artist.artist_id],
            |row| {
                Ok(Biography {
                    body: row.get(0)?,
                    source_url: row.get(1)?,
                    language: row.get(2)?,
                    fetched_at: row.get(3)?,
                })
            },
        )
        .optional()?)
}

/// Merge a matching supplement into just this HTTP response.
pub(super) fn supplement(catalog: &Path, artist: &mut CatalogArtist) -> Result<()> {
    let musicbrainz = artist.provider == "musicbrainz";
    let original = artist
        .description
        .as_deref()
        .filter(|s| !s.trim().is_empty());
    if !musicbrainz && original.is_some() {
        return Ok(());
    }
    let Some(mut entry) = lookup(catalog, artist)? else {
        return Ok(());
    };
    ensure!(
        !entry.body.trim().is_empty() && !entry.source_url.trim().is_empty(),
        "biography text or attribution missing"
    );
    // Older clients render only description. Keep attribution alongside
    // the original introduction, even when they ignore the new fields.
    if entry.language.is_some() {
        entry.body.push_str(&format!(
            "\n\n维基百科贡献者 · {}\nCC BY-SA 4.0 · {LICENSE}",
            entry.source_url
        ));
    }
    if musicbrainz {
        artist.disambiguation = original.map(str::to_owned);
    }
    artist.description = Some(entry.body);
    artist.description_url = Some(entry.source_url);
    artist.description_language = entry.language;
    artist.description_fetched_at = Some(entry.fetched_at);
    Ok(())
}
