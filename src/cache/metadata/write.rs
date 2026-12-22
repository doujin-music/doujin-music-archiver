//! Keep metadata, credit replacements and their checkpoints atomic.

use super::{AlbumDetails, AlbumPatch, ArtistProfile, CreditInput, MetadataCache, TrackDetails};
use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteMode {
    Sync,
    Backfill,
}

impl MetadataCache {
    pub(crate) fn upsert_artist_profiles(
        &self,
        provider: &str,
        artists: &[ArtistProfile],
    ) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for artist in artists {
            save_artist(&tx, provider, artist)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn has_artist_profile(&self, provider: &str, artist_id: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM catalog_artists WHERE provider=?1 AND artist_id=?2)",
            params![provider, artist_id],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn has_song_tracks(&self, provider: &str, song_id: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM catalog_tracks WHERE provider=?1 AND song_id=?2)",
            params![provider, song_id],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn update_song_tracks(&self, provider: &str, details: &TrackDetails) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        apply_song(&tx, provider, details, WriteMode::Sync)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn backfill_offset(&self, key: &str) -> Result<u64> {
        let offset = self
            .conn
            .prepare_cached("SELECT next_offset FROM catalog_backfill_progress WHERE task_key=?1")?
            .query_row([key], |row| row.get(0))
            .optional()?;
        Ok(offset.unwrap_or(0))
    }

    pub(crate) fn commit_album_patches(
        &self,
        provider: &str,
        patches: &[AlbumPatch],
        key: &str,
        next_offset: u64,
    ) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        let mut matched = 0;
        for patch in patches {
            matched += usize::from(apply_album(
                &tx,
                (provider, &patch.album_id),
                &patch.title,
                &patch.details,
                WriteMode::Backfill,
            )?);
        }
        save_progress(&tx, key, next_offset)?;
        tx.commit()?;
        Ok(matched)
    }
}

pub(crate) fn save_progress(conn: &Connection, key: &str, offset: u64) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO catalog_backfill_progress (task_key, next_offset) VALUES (?1, ?2)
         ON CONFLICT(task_key) DO UPDATE SET next_offset=excluded.next_offset",
    )?
    .execute(params![key, offset])?;
    Ok(())
}

pub(crate) fn save_artist(conn: &Connection, provider: &str, artist: &ArtistProfile) -> Result<()> {
    conn.prepare_cached(
        "INSERT INTO catalog_artists
            (provider, artist_id, name, artist_type, image_url, description, source_url)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(provider, artist_id) DO UPDATE SET
            name=excluded.name,
            artist_type=COALESCE(excluded.artist_type, artist_type),
            image_url=COALESCE(excluded.image_url, image_url),
            description=COALESCE(excluded.description, description),
            source_url=COALESCE(excluded.source_url, source_url)",
    )?
    .execute(params![
        provider,
        artist.artist_id,
        artist.name,
        artist.artist_type,
        artist.image_url,
        artist.description,
        artist.source_url,
    ])?;
    Ok(())
}

fn replace_credits(
    conn: &Connection,
    provider: &str,
    album_id: &str,
    track: Option<(u32, u32)>,
    credits: &[CreditInput],
) -> Result<()> {
    let mut insert = match track {
        Some((disc, number)) => {
            conn.prepare_cached(
                "DELETE FROM catalog_track_credits WHERE provider=?1 AND album_id=?2
                    AND disc_number=?3 AND track_number=?4",
            )?
            .execute(params![provider, album_id, disc, number])?;
            conn.prepare_cached(
                "INSERT INTO catalog_track_credits (
                    provider, album_id, artist_id, credited_name, role, raw_role, sort_order,
                    source, disc_number, track_number
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?
        }
        None => {
            conn.prepare_cached(
                "DELETE FROM catalog_album_credits WHERE provider=?1 AND album_id=?2",
            )?
            .execute(params![provider, album_id])?;
            conn.prepare_cached(
                "INSERT INTO catalog_album_credits (
                    provider, album_id, artist_id, credited_name, role, raw_role, sort_order, source
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?
        }
    };
    let mut seen = HashSet::new();
    for credit in credits {
        let artist_id = credit
            .artist
            .as_ref()
            .map(|artist| artist.artist_id.as_str());
        // Unlinked names and linked IDs live in separate namespaces.
        let identity = (artist_id.is_some(), artist_id.unwrap_or(&credit.name));
        if !seen.insert((identity, &credit.role)) {
            continue;
        }
        if let Some(artist) = &credit.artist {
            save_artist(conn, provider, artist)?;
        }
        let order = seen.len() - 1;
        let values = params![
            provider,
            album_id,
            artist_id,
            credit.name,
            credit.role,
            credit.raw_role,
            order,
            credit.source
        ];
        for (index, value) in values.iter().enumerate() {
            insert.raw_bind_parameter(index + 1, value)?;
        }
        if let Some((disc, number)) = track {
            insert.raw_bind_parameter(9, disc)?;
            insert.raw_bind_parameter(10, number)?;
        }
        insert.raw_execute()?;
    }
    Ok(())
}

pub(crate) fn apply_album(
    conn: &Connection,
    (provider, album_id): (&str, &str),
    title: &str,
    album: &AlbumDetails,
    mode: WriteMode,
) -> Result<bool> {
    let recording = album
        .credits
        .iter()
        .flatten()
        .find(|credit| credit.role == "recording")
        .map(|credit| &credit.name);
    let matched = conn.prepare_cached(
        "UPDATE catalog_albums SET
            title_cn=COALESCE(?4, title_cn), title_en=COALESCE(?5, title_en),
            description=COALESCE(?6, description), album_type=COALESCE(?7, album_type),
            disc_count=COALESCE(?8, disc_count), duration_seconds=COALESCE(?9, duration_seconds),
            duration_raw=COALESCE(?10, duration_raw), label=COALESCE(?11, label),
            publisher=COALESCE(?12, publisher),
            circle=CASE WHEN circle IN (?11, ?12, ?16) THEN ?13 ELSE COALESCE(circle, ?13) END,
            album_artist=COALESCE(album_artist, ?14), metadata_version=COALESCE(?15, metadata_version)
         WHERE provider=?1 AND album_id=?2 AND title=?3
           AND (metadata_version IS NULL OR ?15 >= metadata_version)",
    )?.execute(params![
        provider, album_id, title, album.title_cn, album.title_en, album.description,
        album.album_type, album.disc_count, album.duration_seconds, album.duration_raw,
        album.label, album.publisher, album.circle, album.album_artist, album.version, recording,
    ])?;
    if matched == 0 {
        return Ok(false);
    }
    crate::releases::ingest(conn, provider, album_id, title, &album.release)?;
    if let Some(credits) = &album.credits {
        replace_credits(conn, provider, album_id, None, credits)?;
    }
    for track in &album.tracks {
        if track.song_id.is_some() {
            apply_song(conn, provider, track, mode)?;
            // A source track ID belongs only to this occurrence.
            if let Some(id) = &track.source_track_id {
                conn.prepare_cached(
                    "UPDATE catalog_tracks SET source_track_id=?6
                     WHERE provider=?1 AND album_id=?2 AND disc_number=?3 AND track_number=?4
                        AND song_id=?5",
                )?
                .execute(params![
                    provider,
                    album_id,
                    track.disc_number,
                    track.track_number,
                    track.song_id,
                    id
                ])?;
            }
        } else {
            apply_track(conn, provider, album_id, track)?;
        }
    }
    Ok(true)
}

fn apply_track(
    conn: &Connection,
    provider: &str,
    album_id: &str,
    track: &TrackDetails,
) -> Result<()> {
    let matched = conn.prepare_cached(
        "UPDATE catalog_tracks SET
            title_cn=COALESCE(?6, title_cn), title_en=COALESCE(?7, title_en),
            description=COALESCE(?8, description), track_type=COALESCE(?9, track_type),
            source_track_id=COALESCE(?10, source_track_id), source_url=COALESCE(?11, source_url),
            artist=COALESCE(artist, ?12), duration_seconds=COALESCE(NULLIF(duration_seconds,0), ?13),
            duration_source=CASE WHEN ?13 IS NOT NULL
                AND (duration_seconds IS NULL OR duration_seconds IN (0, ?13)) THEN ?14
                ELSE duration_source END
         WHERE provider=?1 AND album_id=?2 AND disc_number=?3 AND track_number=?4
           AND title=?5 AND song_id IS NULL",
    )?.execute(params![
        provider, album_id, track.disc_number, track.track_number, track.title,
        track.title_cn, track.title_en, track.description, track.track_type,
        track.source_track_id, track.source_url, track.artist, track.duration_seconds, track.duration_source
    ])?;
    if let (1, Some(credits)) = (matched, &track.credits) {
        replace_credits(
            conn,
            provider,
            album_id,
            Some((track.disc_number, track.track_number)),
            credits,
        )?;
    }
    Ok(())
}

pub(crate) fn apply_song(
    conn: &Connection,
    provider: &str,
    track: &TrackDetails,
    mode: WriteMode,
) -> Result<()> {
    let id = track
        .song_id
        .as_deref()
        .context("song details are missing the song ID")?;
    let mut update = conn.prepare_cached(
        "UPDATE catalog_tracks SET
            title_cn=COALESCE(?3, title_cn), title_en=COALESCE(?4, title_en),
            description=COALESCE(?5, description), track_type=COALESCE(?6, track_type),
            source_url=COALESCE(?7, source_url),
            artist=CASE WHEN ?12 THEN COALESCE(?8, artist) ELSE COALESCE(artist, ?8) END,
            duration_seconds=CASE WHEN ?12 THEN COALESCE(?9, duration_seconds)
                ELSE COALESCE(NULLIF(duration_seconds, 0), ?9) END,
            duration_source=CASE WHEN ?9 IS NOT NULL
                AND (?12 OR duration_seconds IS NULL OR duration_seconds IN (0, ?9)) THEN ?10
                ELSE duration_source END,
            metadata_version=COALESCE(?11, metadata_version)
         WHERE provider=?1 AND song_id=?2 AND song_id NOT IN ('', '0')
           AND (metadata_version IS NULL OR ?11 >= metadata_version)
         RETURNING album_id, disc_number, track_number",
    )?;
    let mut rows = update.query(params![
        provider,
        id,
        track.title_cn,
        track.title_en,
        track.description,
        track.track_type,
        track.source_url,
        track.artist,
        track.duration_seconds,
        track.duration_source,
        track.version,
        mode == WriteMode::Sync
    ])?;
    while let Some(row) = rows.next()? {
        if let Some(credits) = &track.credits {
            let album_id = row.get_ref(0)?.as_str()?;
            replace_credits(
                conn,
                provider,
                album_id,
                Some((row.get(1)?, row.get(2)?)),
                credits,
            )?;
        }
    }
    Ok(())
}
