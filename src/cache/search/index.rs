//! Incrementally maintained album documents for interactive search.

use super::super::fold_variant_kanji;
use anyhow::Result;
use rusqlite::{params, Connection, Row, Transaction, TransactionBehavior};
use std::fmt::Write;
use unicode_normalization::UnicodeNormalization;

const SEARCH_VERSION: i64 = 1;
const ALBUM_BATCH: usize = 1024;
const KANA_OFFSET: u32 = 'ァ' as u32 - 'ぁ' as u32;

pub(super) fn normalize(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    append_text(&mut output, text);
    output
}

fn append_text(output: &mut String, text: &str) {
    // Whitespace in metadata must never masquerade as a field/row break.
    for ch in text.trim().nfkc().flat_map(char::to_lowercase) {
        let folded = match ch {
            'ァ'..='ヶ' => char::from_u32(u32::from(ch) - KANA_OFFSET)
                .expect("hiragana range is valid Unicode"),
            '樱' => '桜',
            c if c.is_whitespace() && output.ends_with(' ') => continue,
            c if c.is_whitespace() => ' ',
            c => fold_variant_kanji(c),
        };
        output.push(folded);
    }
}

// Existing alias keys preserve the original syllabary. Keep those
// keys unchanged because automatic resolution also depends on them.
pub(super) fn katakana(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            'ぁ'..='ゖ' => char::from_u32(u32::from(ch) + KANA_OFFSET)
                .expect("katakana range is valid Unicode"),
            _ => ch,
        })
        .collect()
}

pub(super) fn compact_number(text: &str) -> String {
    text.replace(['-', ' '], "")
}

fn needs_migration(conn: &Connection) -> Result<bool> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    Ok(version < SEARCH_VERSION)
}

/// Give search a consistent snapshot, taking the writer lock only when dirty.
pub(super) fn snapshot(conn: &Connection) -> Result<Transaction<'_>> {
    loop {
        let read = conn.unchecked_transaction()?;
        if !needs_migration(&read)?
            && !read.query_row(
                "SELECT EXISTS(SELECT 1 FROM catalog_search_pending)",
                [],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Ok(read);
        }
        read.rollback()?;

        // Commit in batches so a sync can make progress during the first
        // build. Recheck the queue in the same snapshot used for reads.
        let write = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        if needs_migration(&write)? {
            write.execute_batch(include_str!("v1.sql"))?;
        }
        rebuild_pending(&write)?;
        write.commit()?;
    }
}

fn append_fields(body: &mut String, row: &Row<'_>, fields: std::ops::Range<usize>) -> Result<()> {
    for column in fields {
        if let Some(value) = row.get_ref(column)?.as_str_or_null()? {
            append_text(body, value);
        }
        body.push('\t');
    }
    Ok(())
}

fn rebuild_pending(conn: &Connection) -> Result<()> {
    // One ordered join handles initial import, track-only updates and
    // lineage backfills. Only one album is assembled in memory at a time.
    let mut select = conn.prepare(
        "SELECT a.provider, a.album_id, a.updated_at,
                a.title, a.circle, a.album_artist, a.catalog_number, a.event_name,
                t.title, t.artist, t.original_title, t.original_artist, t.original_work,
                t.disc_number, t.track_number
         FROM (SELECT provider, album_id FROM catalog_search_pending
               ORDER BY provider, album_id LIMIT ?1) AS p
         INNER JOIN catalog_albums AS a USING (provider, album_id)
         LEFT JOIN catalog_tracks AS t USING (provider, album_id)
         ORDER BY p.provider, p.album_id, t.disc_number, t.track_number",
    )?;
    let mut save = conn.prepare(
        "INSERT INTO catalog_search (provider, album_id, updated_at, circle, body)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(provider, album_id) DO UPDATE SET
            updated_at = excluded.updated_at, circle = excluded.circle, body = excluded.body",
    )?;
    let mut rows = select.query([ALBUM_BATCH])?;
    let mut next = rows.next()?;
    let mut body = String::new();
    while let Some(first) = next {
        let provider: String = first.get(0)?;
        let album_id: String = first.get(1)?;
        let updated: i64 = first.get(2)?;
        let circle = first.get_ref(4)?.as_str_or_null()?.map(normalize);
        body.clear();
        append_fields(&mut body, first, 3..8)?;
        if let Some(number) = first.get_ref(6)?.as_str_or_null()? {
            body.push_str(&compact_number(&normalize(number)));
        }
        while let Some(track) = next {
            if track.get_ref(0)?.as_str()? != provider || track.get_ref(1)?.as_str()? != album_id {
                break;
            }
            if let Some(disc) = track.get::<_, Option<u32>>(13)? {
                body.push('\n');
                append_fields(&mut body, track, 8..13)?;
                write!(body, "{disc}\t{}", track.get::<_, u32>(14)?)?;
            }
            next = rows.next()?;
        }
        save.execute(params![provider, album_id, updated, circle, body])?;
    }
    conn.execute(
        "DELETE FROM catalog_search_pending WHERE (provider, album_id) IN (
            SELECT provider, album_id FROM catalog_search_pending
            ORDER BY provider, album_id LIMIT ?1
        )",
        [ALBUM_BATCH],
    )?;
    Ok(())
}
