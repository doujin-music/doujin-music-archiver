//! Incrementally maintained album documents for interactive search.

use super::super::fold_variant_kanji;
use anyhow::Result;
use rusqlite::{params, Connection, Row, Transaction, TransactionBehavior};
use std::collections::HashMap;
use std::fmt::Write;
use unicode_normalization::UnicodeNormalization;

const SEARCH_VERSION: i64 = 2;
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

fn version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
}

/// Give search a consistent snapshot, taking the writer lock only when dirty.
pub(super) fn snapshot(conn: &Connection) -> Result<Transaction<'_>> {
    loop {
        let read = conn.unchecked_transaction()?;
        if version(&read)? >= SEARCH_VERSION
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
        let current = version(&write)?;
        if current < 1 {
            write.execute_batch(include_str!("v1.sql"))?;
        }
        if current < 2 {
            write.execute_batch(include_str!("v2.sql"))?;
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

#[derive(Default)]
struct Credits {
    album: String,
    tracks: HashMap<(u32, u32), String>,
}

// Fetch both credit levels separately from the tracks. Joining all
// three would multiply each track by both sets of contributors.
fn pending_credits(conn: &Connection) -> Result<HashMap<(String, String), Credits>> {
    let mut select = conn.prepare(
        "WITH pending AS MATERIALIZED (
             SELECT provider, album_id FROM catalog_search_pending
             ORDER BY provider, album_id LIMIT ?1
         )
         SELECT p.provider, p.album_id, NULL, NULL, c.sort_order, c.role, c.credited_name
         FROM pending AS p INNER JOIN catalog_album_credits AS c USING (provider, album_id)
         UNION ALL
         SELECT p.provider, p.album_id, c.disc_number, c.track_number,
                c.sort_order, c.role, c.credited_name
         FROM pending AS p INNER JOIN catalog_track_credits AS c USING (provider, album_id)
         ORDER BY 1, 2, 3, 4, 5",
    )?;
    let mut rows = select.query([ALBUM_BATCH])?;
    let mut batch = HashMap::new();
    while let Some(row) = rows.next()? {
        let album = batch
            .entry((row.get(0)?, row.get(1)?))
            .or_insert_with(Credits::default);
        let body = match row.get::<_, Option<u32>>(2)? {
            Some(disc) => album.tracks.entry((disc, row.get(3)?)).or_default(),
            None => &mut album.album,
        };
        write!(body, "\t{}\t", row.get::<_, u32>(4)?)?;
        append_text(body, row.get_ref(5)?.as_str()?);
        body.push('\t');
        append_text(body, row.get_ref(6)?.as_str()?);
    }
    Ok(batch)
}

fn rebuild_pending(conn: &Connection) -> Result<()> {
    let mut credits = pending_credits(conn)?;
    let mut select = conn.prepare(
        "SELECT a.provider, a.album_id, a.updated_at,
                a.title, a.circle, a.album_artist, a.catalog_number, a.event_name, a.title_cn, a.title_en,
                t.title, t.artist, t.original_title, t.original_artist, t.original_work, t.title_cn, t.title_en,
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
        let key = (first.get(0)?, first.get(1)?);
        let album_credits = credits.remove(&key).unwrap_or_default();
        let (provider, album_id) = key;
        let updated: i64 = first.get(2)?;
        let circle = first.get_ref(4)?.as_str_or_null()?.map(normalize);
        body.clear();
        append_fields(&mut body, first, 3..10)?;
        if let Some(number) = first.get_ref(6)?.as_str_or_null()? {
            body.push_str(&compact_number(&normalize(number)));
        }
        body.push_str(&album_credits.album);
        while let Some(track) = next {
            if track.get_ref(0)?.as_str()? != provider || track.get_ref(1)?.as_str()? != album_id {
                break;
            }
            if let Some(disc) = track.get::<_, Option<u32>>(17)? {
                let number = track.get::<_, u32>(18)?;
                body.push('\n');
                append_fields(&mut body, track, 10..17)?;
                write!(body, "{disc}\t{number}")?;
                if let Some(credits) = album_credits.tracks.get(&(disc, number)) {
                    body.push_str(credits);
                }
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
