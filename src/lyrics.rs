//! Import and read lyrics by provider and exact track position.

mod lrc;
pub mod sync;
mod vocadb;

pub use lrc::LyricLine;
pub use vocadb::import_song_lyrics;

use crate::cache::MetadataCache;
use anyhow::{bail, ensure, Context, Result};
use lrc::parse_lrc;
use rusqlite::{params, Transaction};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

const MAX_RECORD_BYTES: u64 = 1024 * 1024;

/// A single attributed version of the lyrics.
#[derive(Debug, Serialize)]
pub struct Lyric {
    /// Language tag, including script or region when supplied.
    pub language: String,
    /// One of original, translation or timeline.
    pub kind: String,
    /// Author or upstream reference supplied with the text.
    pub source: String,
    /// Verbatim text, including any LRC tags.
    pub body: String,
    /// Chronological LRC cues. Empty for plain text.
    pub lines: Vec<LyricLine>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Original,
    Translation,
    Timeline,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    provider: String,
    song_id: Option<String>,
    album_id: Option<String>,
    disc_number: Option<u32>,
    track_number: Option<u32>,
    language: String,
    kind: Kind,
    source: String,
    body: String,
}

fn language_tag(tag: &str) -> Result<String> {
    let mut parts = tag.split('-').peekable();
    let language = parts.next().context("missing language")?;
    ensure!(
        (2..=3).contains(&language.len()) && language.bytes().all(|b| b.is_ascii_alphabetic()),
        "expected a language code such as ja or und"
    );
    let mut canonical = language.to_ascii_lowercase();
    if let Some(script) = parts.next_if(|part| part.len() == 4) {
        ensure!(
            script.bytes().all(|b| b.is_ascii_alphabetic()),
            "expected a script code such as Hans"
        );
        canonical.push('-');
        canonical.push_str(&script[..1].to_ascii_uppercase());
        canonical.push_str(&script[1..].to_ascii_lowercase());
    }
    if let Some(region) = parts.next() {
        ensure!(
            (region.len() == 2 && region.bytes().all(|b| b.is_ascii_alphabetic()))
                || (region.len() == 3 && region.bytes().all(|b| b.is_ascii_digit())),
            "expected a region code such as TW or 419"
        );
        canonical.push('-');
        canonical.push_str(&region.to_ascii_uppercase());
    }
    ensure!(parts.next().is_none(), "unexpected language tag suffix");
    Ok(canonical)
}

impl Record {
    fn write(self, tx: &Transaction<'_>) -> Result<usize> {
        let language = language_tag(&self.language)?;
        let source = self.source.trim();
        ensure!(!source.is_empty(), "source must not be blank");
        ensure!(!self.body.trim().is_empty(), "body must not be blank");
        let kind = match self.kind {
            Kind::Original => "original",
            Kind::Translation => "translation",
            Kind::Timeline => {
                parse_lrc(&self.body)?;
                "timeline"
            }
        };

        if let Some(id) = &self.song_id {
            ensure!(!id.trim().is_empty(), "song_id must not be blank");
        }
        match (&self.album_id, self.disc_number, self.track_number) {
            (None, None, None) if self.song_id.is_some() => {}
            (Some(id), Some(1..), Some(1..)) if !id.trim().is_empty() => {}
            _ => bail!("supply song_id or album_id with positive disc_number and track_number"),
        }

        // Keep the song index and the track primary key independently
        // usable. A song ID on a positional import is an extra guard.
        let changed = tx
            .prepare_cached(
                "WITH targets AS (
                    SELECT album_id, disc_number, track_number FROM catalog_tracks
                    WHERE provider = ?1 AND song_id = ?2 AND ?3 IS NULL
                    UNION ALL
                    SELECT album_id, disc_number, track_number FROM catalog_tracks
                    WHERE provider = ?1 AND album_id = ?3 AND disc_number = ?4
                      AND track_number = ?5 AND (?2 IS NULL OR song_id = ?2)
                )
                INSERT INTO catalog_lyrics(provider, album_id, disc_number, track_number,
                                           language, kind, source, body)
                SELECT ?1, album_id, disc_number, track_number, ?6, ?7, ?8, ?9
                FROM targets WHERE true
                ON CONFLICT DO UPDATE SET body = excluded.body
                WHERE catalog_lyrics.body <> excluded.body",
            )?
            .execute(params![
                self.provider,
                self.song_id,
                self.album_id,
                self.disc_number,
                self.track_number,
                language,
                kind,
                source,
                self.body,
            ])?;
        if changed == 0 {
            // An unchanged version is valid. An unmatched key should
            // fail the whole import instead of silently losing text.
            let found: bool = tx
                .prepare_cached(
                    "SELECT EXISTS(
                        SELECT 1 FROM catalog_tracks
                        WHERE provider = ?1 AND song_id = ?2 AND ?3 IS NULL
                        UNION ALL
                        SELECT 1 FROM catalog_tracks
                        WHERE provider = ?1 AND album_id = ?3 AND disc_number = ?4
                          AND track_number = ?5 AND (?2 IS NULL OR song_id = ?2)
                    )",
                )?
                .query_row(
                    params![
                        self.provider,
                        self.song_id,
                        self.album_id,
                        self.disc_number,
                        self.track_number,
                    ],
                    |row| row.get(0),
                )?;
            ensure!(found, "no matching track for the supplied provider and IDs");
        }
        Ok(changed)
    }
}

/// Import a UTF-8 JSONL file atomically and count changed track versions.
/// An invalid record or unmatched target rolls back the entire file.
pub fn import_lyrics(cache: &MetadataCache, path: &Path) -> Result<usize> {
    let file = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    let mut reader = BufReader::new(file);
    let tx = cache.conn.unchecked_transaction()?;
    let mut changed = 0;
    let mut row = String::new();
    for number in 1.. {
        row.clear();
        let mut limited = std::io::Read::take(&mut reader, MAX_RECORD_BYTES + 1);
        let size = limited
            .read_line(&mut row)
            .with_context(|| format!("cannot read lyrics line {number}"))?;
        if size == 0 {
            break;
        }
        ensure!(
            limited.limit() > 0,
            "lyrics line {number} exceeds {MAX_RECORD_BYTES} bytes"
        );
        let text = row.trim_start_matches('\u{feff}').trim();
        if text.is_empty() {
            continue;
        }
        let record: Record = serde_json::from_str(text)
            .with_context(|| format!("invalid lyrics JSON on line {number}"))?;
        changed += record
            .write(&tx)
            .with_context(|| format!("cannot import lyrics on line {number}"))?;
    }
    tx.commit()?;
    Ok(changed)
}

/// Read every version for one track, including parsed cues for timelines.
/// Returns an empty list when the track has no lyrics.
pub fn get_lyrics(
    cache: &MetadataCache,
    provider: &str,
    album_id: &str,
    disc: u32,
    track: u32,
) -> Result<Vec<Lyric>> {
    let mut statement = cache.conn.prepare_cached(
        "SELECT language, kind, source, body FROM catalog_lyrics
         WHERE provider = ?1 AND album_id = ?2 AND disc_number = ?3 AND track_number = ?4
         ORDER BY CASE kind WHEN 'original' THEN 0 WHEN 'translation' THEN 1 ELSE 2 END,
                  language, source",
    )?;
    let mut rows = statement.query(params![provider, album_id, disc, track])?;
    let mut lyrics = Vec::new();
    while let Some(row) = rows.next()? {
        let kind: String = row.get("kind")?;
        let body: String = row.get("body")?;
        let lines = if kind == "timeline" {
            parse_lrc(&body)?
        } else {
            Vec::new()
        };
        lyrics.push(Lyric {
            language: row.get("language")?,
            kind,
            source: row.get("source")?,
            body,
            lines,
        });
    }
    Ok(lyrics)
}
