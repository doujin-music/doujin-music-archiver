//! Enrich existing music albums from an official Bangumi Archive ZIP.

mod credits;
mod releases;
#[cfg(test)]
mod tests;

pub use releases::backfill_bangumi_releases;
pub(crate) use releases::rest_release;

use crate::cache::{AlbumDetails, AlbumPatch, ArtistProfile, MetadataCache, TrackDetails};
use crate::scanner::sha256_file;
use anyhow::{ensure, Context, Result};
use regex::Regex;
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::Number;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;

const PROVIDER: &str = "bangumi";
const MUSIC: u32 = 3;
const BATCH_SIZE: usize = 128;
const BUFFER_SIZE: usize = 256 * 1024;

#[derive(Deserialize)]
struct Subject {
    id: u64,
    #[serde(rename = "type")]
    kind: u32,
    name: String,
    #[serde(default)]
    name_cn: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    infobox: String,
}

#[derive(Deserialize)]
struct Person {
    id: u64,
    name: String,
    #[serde(rename = "type")]
    kind: Option<u32>,
    #[serde(default)]
    summary: String,
}

#[derive(Deserialize)]
struct Link {
    subject_id: u64,
    person_id: u64,
    position: u32,
    #[serde(default)]
    appear_eps: String,
}

#[derive(Deserialize)]
struct Episode {
    id: u64,
    subject_id: u64,
    #[serde(rename = "type")]
    kind: u32,
    #[serde(default)]
    disc: u32,
    ep: Option<Number>,
    sort: Option<Number>,
    name: String,
    #[serde(default)]
    name_cn: String,
    #[serde(default)]
    duration: String,
    #[serde(default)]
    description: String,
}

// Episode rows are not grouped by album. Keep only matched fields,
// not the original JSON or large per-track credit/profile objects.
struct Track {
    key: (u32, u32),
    id: u64,
    title: Box<str>,
    title_cn: Box<str>,
    description: Box<str>,
    duration: Option<u32>,
    eligible: bool,
}

struct AlbumRows {
    max_disc: u32,
    links: Vec<Link>,
    tracks: Vec<Track>,
}

/// Resume an offline metadata import and return the number of albums
/// processed this run. Archive, decoding and database errors propagate.
pub fn backfill_bangumi(cache: &MetadataCache, archive: &Path) -> Result<usize> {
    let archive = archive
        .canonicalize()
        .with_context(|| format!("cannot locate Bangumi Archive {}", archive.display()))?;
    let (key, mut albums) = catalog_snapshot(cache, &archive)?;
    let total = u64::try_from(albums.len())?;
    let offset = cache.backfill_offset(&key)?;
    if offset == total {
        return Ok(0);
    }

    let people = load_people(&archive, &mut albums)?;
    read_member(&archive, "episode.jsonlines", |episode: Episode| {
        if let Some(album) = albums.get_mut(&episode.subject_id) {
            let track = episode.into_track()?;
            album.max_disc = album.max_disc.max(track.key.0);
            album.tracks.push(track);
        }
        Ok(())
    })?;

    let mut written = 0;
    let mut visited = 0;
    let mut batch = Vec::with_capacity(BATCH_SIZE);
    read_member(&archive, "subject.jsonlines", |subject: Subject| {
        if subject.kind != MUSIC {
            return Ok(());
        }
        let Some(rows) = albums.remove(&subject.id) else {
            return Ok(());
        };
        // Hold the final batch until unzip confirms the member CRC.
        if batch.len() == BATCH_SIZE {
            written += cache.commit_album_patches(PROVIDER, &batch, &key, visited)?;
            batch.clear();
        }
        visited += 1;
        if visited > offset {
            batch.push(rows.patch(subject, &people));
        }
        Ok(())
    })?;
    // A local REST catalog can include albums absent from this ZIP.
    written += cache.commit_album_patches(PROVIDER, &batch, &key, total)?;
    Ok(written)
}

fn catalog_snapshot(
    cache: &MetadataCache,
    archive: &Path,
) -> Result<(String, HashMap<u64, AlbumRows>)> {
    let mut digest = Sha256::new();
    digest.update(sha256_file(archive)?);
    let mut stmt = cache.conn.prepare(
        "SELECT a.album_id, MAX(t.disc_number), COUNT(t.track_number),
                json_array(a.title, json_group_array(
                    json_array(t.disc_number, t.track_number, t.title, t.song_id)
                    ORDER BY t.disc_number, t.track_number
                ))
         FROM catalog_albums AS a LEFT JOIN catalog_tracks AS t USING (provider, album_id)
         WHERE a.provider = ?1 GROUP BY a.album_id ORDER BY a.album_id",
    )?;
    let mut rows = stmt.query([PROVIDER])?;
    let mut albums = HashMap::new();
    while let Some(row) = rows.next()? {
        let id: u64 = row.get_ref(0)?.as_str()?.parse()?;
        let identity = row.get_ref(3)?.as_str()?.as_bytes();
        // A renamed track can match on a later run even at the same
        // position. Exclude the fields modified by the import itself.
        digest.update(id.to_be_bytes());
        digest.update(u64::try_from(identity.len())?.to_be_bytes());
        digest.update(identity);
        albums.insert(
            id,
            AlbumRows {
                max_disc: row.get::<_, Option<u32>>(1)?.unwrap_or(0),
                links: Vec::new(),
                tracks: Vec::with_capacity(row.get(2)?),
            },
        );
    }
    Ok((
        format!("bangumi:archive:v1:{:x}", digest.finalize()),
        albums,
    ))
}

fn read_member<T: DeserializeOwned>(
    archive: &Path,
    member: &str,
    mut consume: impl FnMut(T) -> Result<()>,
) -> Result<()> {
    let mut child = Command::new("unzip")
        .arg("-p")
        .arg(archive)
        .arg(member)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .context("cannot start unzip for Bangumi Archive")?;
    let stdout = child.stdout.take().context("missing unzip stdout")?;
    let read = BufReader::with_capacity(BUFFER_SIZE, stdout)
        .lines()
        .enumerate()
        .try_for_each(|(index, line)| {
            let record = serde_json::from_str(&line?)
                .with_context(|| format!("invalid {member} at line {}", index + 1))?;
            consume(record).with_context(|| format!("{member} at line {}", index + 1))
        });
    let status = child.wait()?;
    read?;
    ensure!(status.success(), "unzip failed for {member} ({status})");
    Ok(())
}

fn load_people(
    archive: &Path,
    albums: &mut HashMap<u64, AlbumRows>,
) -> Result<HashMap<u64, ArtistProfile>> {
    let mut needed = HashSet::new();
    read_member(archive, "subject-persons.jsonlines", |link: Link| {
        if let Some(album) = albums.get_mut(&link.subject_id) {
            needed.insert(link.person_id);
            album.links.push(link);
        }
        Ok(())
    })?;
    let mut people = HashMap::new();
    read_member(archive, "person.jsonlines", |person: Person| {
        if !needed.contains(&person.id) || person.name.trim().is_empty() {
            return Ok(());
        }
        let artist_type = match person.kind {
            Some(1) => Some("person"),
            Some(2) => Some("company"),
            Some(3) => Some("group"),
            _ => None,
        };
        people.insert(
            person.id,
            ArtistProfile {
                artist_id: person.id.to_string(),
                name: person.name,
                artist_type: artist_type.map(str::to_owned),
                description: text(&person.summary),
                image_url: None,
                source_url: Some(format!("https://bgm.tv/person/{}", person.id)),
            },
        );
        Ok(())
    })?;
    Ok(people)
}

impl Episode {
    fn into_track(self) -> Result<Track> {
        let position = self.ep.or(self.sort).context("missing episode position")?;
        // Legacy catalog keys round fractional specials to the nearest
        // track. Reserve that key for collision detection only.
        let (number, integral) = if let Some(value) = position.as_u64() {
            (u32::try_from(value.max(1))?, value > 0)
        } else {
            let value = position.as_f64().context("invalid episode position")?;
            let rounded = value.round().max(1.0);
            (rounded.to_string().parse()?, value == rounded)
        };
        Ok(Track {
            key: (self.disc.max(1), number),
            id: self.id,
            eligible: integral && self.kind == 0 && !self.name.trim().is_empty(),
            title: self.name.into_boxed_str(),
            title_cn: self.name_cn.into_boxed_str(),
            description: self.description.into_boxed_str(),
            duration: duration_seconds(&self.duration),
        })
    }
}

impl AlbumRows {
    fn patch(mut self, subject: Subject, people: &HashMap<u64, ArtistProfile>) -> AlbumPatch {
        let mut details = AlbumDetails {
            title_cn: text(&subject.name_cn),
            description: text(&subject.summary),
            release: releases::archive_release(&subject),
            ..Default::default()
        };
        credits::fill_album(&mut details, &subject.infobox, &self.links, people);
        let max_disc = self.max_disc.max(details.disc_count.unwrap_or(0));
        details.disc_count = details.disc_count.or((max_disc > 0).then_some(max_disc));
        self.tracks.sort_unstable_by_key(|track| track.key);
        for group in self.tracks.chunk_by(|left, right| left.key == right.key) {
            let [track] = group else { continue };
            if !track.eligible {
                continue;
            }
            details.tracks.push(TrackDetails {
                disc_number: track.key.0,
                track_number: track.key.1,
                title: Some(track.title.to_string()),
                title_cn: text(&track.title_cn),
                description: text(&track.description),
                source_track_id: Some(track.id.to_string()),
                source_url: Some(format!("https://bgm.tv/ep/{}", track.id)),
                duration_seconds: track.duration,
                duration_source: track.duration.map(|_| "episode.duration".to_owned()),
                credits: credits::track_credits(track, max_disc, &self.links, people),
                ..Default::default()
            });
        }
        AlbumPatch {
            album_id: subject.id.to_string(),
            title: subject.into_title(),
            details,
        }
    }
}

impl Subject {
    fn into_title(self) -> String {
        if self.name.trim().is_empty() {
            self.name_cn
        } else {
            self.name
        }
    }
}

fn text(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// Parse explicit Bangumi time units and clock notation.
pub(crate) fn duration_seconds(raw: &str) -> Option<u32> {
    static UNITS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"(?i)^(?:([0-9]+)\s*(?:h|時間|小时)\s*)?",
            r"(?:([0-9]+)\s*(?:min|m|分钟?|分鐘?)\s*)?",
            r"(?:([0-9]+)\s*(?:s|秒))?$",
        ))
        .expect("valid duration unit pattern")
    });
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let (hours, minutes, seconds): (u32, u32, u32) = if raw.contains([':', '：']) {
        let mut parts = raw.rsplit([':', '：']);
        let seconds = parts.next()?.parse().ok()?;
        let minutes = parts.next()?.parse().ok()?;
        let hours = parts.next().map(str::parse).transpose().ok()?;
        if parts.next().is_some() || seconds >= 60 || hours.is_some() && minutes >= 60 {
            return None;
        }
        (hours.unwrap_or(0), minutes, seconds)
    } else {
        let caps = UNITS.captures(raw)?;
        let part = |index| {
            caps.get(index)
                .map(|v| v.as_str().parse())
                .unwrap_or(Ok(0))
                .ok()
        };
        (part(1)?, part(2)?, part(3)?)
    };
    let minutes = hours.checked_mul(60)?.checked_add(minutes)?;
    let seconds = minutes.checked_mul(60)?.checked_add(seconds)?;
    (seconds > 0).then_some(seconds)
}
